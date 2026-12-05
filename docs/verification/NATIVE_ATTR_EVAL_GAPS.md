# `ow-attr` evaluator (`eval.rs`) remaining `NotRead` gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-ATTR-EVAL-GAPS`, decision `2026-12-05-63`. The native rules were read from the game executable with Ghidra (`tools/ghidra/run.ps1 -ReadOnly`, under the machine lock) alongside whole-executable virtual-table censuses across all nine cooked script packages (`Core`, `Engine`, `GameFramework`, `GFxUI`, `IpDrv`, `OnlineSubsystemSteamworks`, `AkAudio`, `GearboxFramework`, `WillowGame`), and property layouts were verified against the installed packages (`ow-package` and `tools/ghidra/class_layout.py`). Everything here is written in our own words: no decompiler output, pseudo-code, addresses, offsets, bit positions, vtable indices, or listing structure is reproduced here, and all raw outputs remain under ignored `local/analysis/`. **Every behavioral rule below is UNVERIFIED in the running game** until confirmed by the live `bl-sdk` session in section 6.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules in `crates/ow-attr/src/eval.rs` from this note alone, together with the base rules in [NATIVE_ATTRIBUTES.md](NATIVE_ATTRIBUTES.md).

**What this note closes.** Every remaining `NotRead` stop in `crates/ow-attr/src/eval.rs` (13 sites) on `origin/main` (`36afe7232`). After these rules and port-boundary reclassifications land, **zero `NotRead` stops remain in `eval.rs`**; the only remaining `NotYet` refusals are typed `NotPorted` lazy-loading and unhydrated-stand-in residency guards (plus `LayerAbsent` when a world has no definition store).

## Summary

| Area / native | Native rule (own words) | What it retires in `eval.rs` | Confidence | Status |
|---|---|---|---|---|
| `None` entry in `ValueResolverChain` on read (`GetValue`, `GetBaseValue`, `GetValueFromContext`, `GetBaseValueFromContext`, `GetValues`, `GetBaseValues`) | Every native read walk over `ValueResolverChain` skips null entries, leaving the running value unchanged and continuing to the next entry (a chain of only null entries returns `0.0`) | Retires all 4 read-path `None` `NotRead` sites (`eval.rs:684`, `713`, `891`, `1350`) and keeps `walk_set_base_value` in lockstep with `preflight_set_base_value` | high | UNVERIFIED |
| `Engine.AttributeDefinitionMultiContext.ResolveContexts` and `AttributeMultiContextResolver` subtree (all 2 cooked classes) | Only one multi-context attribute class (`Engine.AttributeDefinitionMultiContext`, extending `AttributeDefinitionBase`, not `AttributeDefinition`) and two multi-context resolver classes exist: base `Engine.AttributeMultiContextResolver` (no-op, appends nothing) and `Engine.WeaponAttributeMultiContextResolver` (resolves `Controller.Pawn` or `Pawn`, then if `Pawn.Weapon` is set appends `Weapon` and, if set, `OffHandWeapon`). If `MultiContextResolver` is absent, `ResolveContexts` returns an empty list without running `ContextResolverChain`; otherwise it runs `ContextResolverChain` first and passes the result to `MultiContextResolver` | Retires `resolve_contexts` and `SetBaseValue` `check_definition` multi-context `NotRead`s (`eval.rs:652`, `1333` when `set` is true) | high | UNVERIFIED |
| `AttributeDefinitionMultiContext` passed to single-value `GetValue` / `GetBaseValue` | `AttributeDefinitionMultiContext` extends `AttributeDefinitionBase`, not `AttributeDefinition`, and has no single-value `GetValue` or `GetBaseValue` method (its read API is multi-value `GetValues` / `GetBaseValues`) | Retires single-value multi-context `NotRead`s (`eval.rs:673`, `701`, `778`, `1333` when `set` is false) as `BadData` | high | UNVERIFIED |
| Unloaded handle, `load_free`, and slotless stand-in residency checks | Native attribute evaluation walks resident in-memory object pointers and performs zero lazy package loads (`NATIVE_TARGETABLE_RESOLVER.md` section 5.1) | Reclassifies all 4 residency/load-free `NotRead` sites (`eval.rs:211`, `280`, `739`, `1231`) to `NotPorted` | high | UNVERIFIED |

## 1. `None` entries in `ValueResolverChain` on reads (closes `eval.rs:684`, `713`, `891`, `1350`, UNVERIFIED)

### 1.1 Native behavior

Every native value-reading loop on `AttributeDefinitionBase`, `AttributeDefinition`, and `AttributeDefinitionMultiContext` — `GetValue`, `GetBaseValue`, `GetValueFromContext`, `GetBaseValueFromContext`, `GetValues`, and `GetBaseValues` — walks `ValueResolverChain` left to right starting from `0.0`:

- When an entry is null (`None`), the loop **skips it** and moves on to the next entry without altering the running value (`previous`).
- When the chain is empty or contains only null entries, the read returns `0.0`.

Note for future `effects.rs` work (outside `eval.rs`'s `NotRead` scope): native `UAttributeDefinitionBase.SetAttributeBaseValue` also skips null entries in `ValueResolverChain` rather than returning false at the first null entry; however, `crates/ow-attr/src/effects.rs` (`set_base_in`) currently returns `false` on the first `None` entry. Therefore in `eval.rs::check_definition`, keep the existing early break on `None` only when `set` is true (so `preflight_set_base_value` and `walk_set_base_value` stay aligned with `effects.rs`'s current `set_base_in`), while skipping `None` entries (`continue`) whenever `set` is false (the read form) in **both** `preflight_set_base_value` (`checks` true) and `walk_set_base_value` (`checks` false) so preload and preflight always visit the exact same objects in the exact same order.

### 1.2 Off contract

- In `fold_chain` (`eval.rs:891`): skip `None` entries in `ValueResolverChain`, keeping `previous` unchanged and continuing to the next entry.
- In `preflight_read` (`eval.rs:684`) and `preflight_read_resident` (`eval.rs:713`): skip `None` entries in `ValueResolverChain` and continue checking subsequent entries.
- In `check_definition` (`eval.rs:1350`): when `set` is false, skip `None` entries and continue checking/visiting subsequent entries (regardless of `checks`); when `set` is true, break at the first `None` entry to match `effects.rs::set_base_in`.

## 2. `Engine.AttributeDefinitionMultiContext` and `AttributeMultiContextResolver` (closes `eval.rs:652`, `673`, `701`, `778`, `1333`, UNVERIFIED)

### 2.1 Complete 9-package class census

Across all nine installed cooked script packages:

- **`AttributeDefinitionBase` subtree (7 classes):**
  - `Engine.AttributeDefinitionBase` (declares `ContextResolverChain`, `ValueResolverChain`, `ResolveContext`, `ResolveContexts`, `GetValueFromContext`, `GetBaseValueFromContext`, `AddAttributeModifier`, `RemoveAttributeModifier`, `SetAttributeBaseValue`)
  - `Engine.AttributeDefinition` (extends `AttributeDefinitionBase`; declares single-value `GetValue` and `GetBaseValue`), with subclasses `Engine.NestedAttributeDefinition`, `WillowGame.DesignerAttributeDefinition`, `WillowGame.InventoryAttributeDefinition`, and `WillowGame.ResourcePoolAttributeDefinition`
  - `Engine.AttributeDefinitionMultiContext` (extends `AttributeDefinitionBase` directly — **not** `AttributeDefinition`; zero subclasses; declares `MultiContextResolver`, `GetValues`, and `GetBaseValues`, and overrides `ResolveContexts`)
- **`AttributeMultiContextResolver` subtree (2 classes total):**
  1. `Engine.AttributeMultiContextResolver` (base class, extends `Core.Object`): its `ResolveContexts` virtual is an empty no-op that appends zero contexts.
  2. `Engine.WeaponAttributeMultiContextResolver` (only subclass in the entire game): overrides `ResolveContexts` to expand a controller or pawn into its active weapons (section 2.2).

### 2.2 Exact `ResolveContexts` rule for `AttributeDefinitionMultiContext`

Given an `AttributeDefinitionMultiContext` `attr` and optional `source`:

1. Read `MultiContextResolver` on `attr` (must be declared as a scalar object property, else `BadData`).
2. **Absent resolver:** if `MultiContextResolver` is absent (`None`), return an empty list immediately. Do **not** run `ContextResolverChain`.
3. **Present resolver:**
   - Load `MultiContextResolver` in `ParityMode::Off` via `load_entry` (respecting `load_free` scopes, which refuse unloaded handles as `NotPorted`).
   - Validate `MultiContextResolver`'s class chain through the class table (capped at 256 steps):
     - if it derives from `Engine.AttributeMultiContextResolver`, proceed;
     - if the chain reaches `Core.Object` without hitting `Engine.AttributeMultiContextResolver`, return `BadData`;
     - if the chain hits a missing layout, stops short of `Core.Object` with no superclass, or exceeds 256 steps, refuse with **`NotPorted`**.
   - **Intermediate single-context step:** run `resolve_context(sys, attr, source, cx)` (walking `ContextResolverChain` from `source`) to obtain `intermediate` (an optional object). Note that this step runs even when `MultiContextResolver` is the base `AttributeMultiContextResolver` no-op, matching the native call order.
   - **Expansion dispatch:**
     - **Base `Engine.AttributeMultiContextResolver`** (or any subclass other than `WeaponAttributeMultiContextResolver`): appends nothing and returns an empty list.
     - **`Engine.WeaponAttributeMultiContextResolver`** (and any subclass):
       1. If `intermediate` is absent (`None`), return an empty list.
       2. Classify `intermediate` by its class chain (same complete-chain walk: missing layout, import-only chain short of `Core.Object`, or chain past 256 steps refuses with **`NotPorted`**):
          - If `intermediate` derives from `Engine.Controller`: check residency (an unloaded or slotless handle refuses with **`NotPorted`** without loading), then read the base `Engine.Controller.Pawn` property (specifically `Pawn`, **not** `MyWillowPawn`; undeclared or non-object is `BadData`) to obtain `pawn`.
          - Else if `intermediate` derives from `Engine.Pawn`: take `intermediate` itself as `pawn`.
          - Else (neither `Controller` nor `Pawn`): `pawn` is absent; return an empty list.
       3. If `pawn` is absent, return an empty list.
       4. Check `pawn` residency (unloaded or slotless handle refuses with **`NotPorted`** without loading), then read `Pawn.Weapon` (undeclared or non-object is `BadData`).
       5. If `Pawn.Weapon` is absent, return an empty list **without** reading `Pawn.OffHandWeapon`.
       6. If `Pawn.Weapon` is set: append `Pawn.Weapon` to the result list, then read `Pawn.OffHandWeapon` (undeclared or non-object is `BadData`); if `Pawn.OffHandWeapon` is set, append `Pawn.OffHandWeapon` as the second entry. Return the resulting list of one or two weapon contexts.

**Preflight and preload (`check_definition` when `set` is true):**
- When `attr` is an `AttributeDefinitionMultiContext` and `set` is true (the `SetBaseValue` destination path):
  - Read `MultiContextResolver` on `attr` (`BadData` if undeclared or non-object).
  - If `MultiContextResolver` is set: visit it with the walk visitor (so `preflight_set_base_value` checks residency and `walk_set_base_value` preloads it); when `checks` is true, verify its class derives from `Engine.AttributeMultiContextResolver` (`BadData` if not; `NotPorted` on an incomplete or capped class chain), and check `ContextResolverChain` as before.
  - If `MultiContextResolver` is absent: skip `ContextResolverChain` (since `ResolveContexts` returns empty without reading it).
  - Check `ValueResolverChain` as before (breaking at the first `None` when `set` is true to match `effects.rs::set_base_in`).

### 2.3 Single-value reads vs. native multi-value `GetValues` / `GetBaseValues`

- **Single-value read APIs (`preflight_read`, `preflight_read_resident`, `value_context`, and `check_definition` with `set` false):** `Engine.AttributeDefinitionMultiContext` does not inherit from `Engine.AttributeDefinition` and exposes no single-value `GetValue` or `GetBaseValue` method. Passing an `AttributeDefinitionMultiContext` to any single-value read entry point is therefore a data/type error (**`AttrError::BadData`**), retiring the four single-value `multi_context_not_read` sites (`eval.rs:673`, `701`, `778`, and `1333` when `set` is false).
- **Native multi-value `GetValues` and `GetBaseValues` (recorded for completeness):** on `UAttributeDefinitionMultiContext`, `GetValues(Source, out Values, out Contexts, OverrideContext)` and `GetBaseValues(...)` first select the input to `ResolveContexts`: if `OverrideContext` is set and `ResolveContext(OverrideContext)` (running `ContextResolverChain` on `OverrideContext`) yields a non-null object `O`, pass `O` into `ResolveContexts`; otherwise pass `Source` directly into `ResolveContexts`. Then, for each resolved context in order, evaluate `ValueResolverChain` left to right (skipping null entries, starting from `0.0`, using `GetValue` for `GetValues` and `GetBaseValue` for `GetBaseValues`) and append the float result to `Values` in parallel with `Contexts`.

## 3. Residency, `load_free`, and slotless stand-in reclassifications (`NotPorted`, zero `NotRead` left)

Native `UAttributeDefinitionBase` walks resident in-memory `UObject` pointers and never triggers lazy loads (`NATIVE_TARGETABLE_RESOLVER.md` section 5.1). All four remaining `NotRead` sites in `eval.rs` are port lazy-loading / residency boundaries and are reclassified from `NotRead` to **`NotPorted`**:

1. `load_free_refusal` (`eval.rs:211`): unloaded definition handle met inside a `load_free` scope.
2. `slotless_refusal` (`eval.rs:280`): slotless `Origin::Resource` stand-in that `DefStore` leaves unloaded (such as a subobject inside a class default object) when a store is present. (Without a store, `LayerAbsent("ow-defs")` remains unchanged.)
3. `resident` (`eval.rs:739`): unloaded definition handle met in load-free `preflight_read_resident`. (`BadData` for a failed handle remains unchanged.)
4. `refuse_unloaded` (`eval.rs:1231`, `PREFLIGHT_UNLOADED`): unloaded definition handle met in load-free `preflight_set_base_value`.

### Complete accounting of all 13 closed `NotRead` sites in `crates/ow-attr/src/eval.rs`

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
   - `load_free_refusal`, `slotless_refusal` (with a store), `preflight_read_resident` (`resident`), and `preflight_set_base_value` (`PREFLIGHT_UNLOADED`) each return **`NotPorted`** with zero loads and zero writes (and `slotless_refusal` without a store still returns `LayerAbsent`). Zero `NotRead` remains in `eval.rs`.

## 6. Live `bl-sdk` confirmation checks (not yet run)

Every rule in sections 1 and 2 is **UNVERIFIED in the running game**. A dedicated maintainer-approved `bl-sdk` session can confirm them directly without altering saves:

1. **`WeaponAttributeMultiContextResolver`:** on Salvador (or Maya) with a weapon equipped (and while Gunzerking with both `Weapon` and `OffHandWeapon` populated), invoke `ResolveContexts` and `GetValues` on a weapon `AttributeDefinitionMultiContext` using both the `WillowPlayerController` and `WillowPlayerPawn` as source, confirming `[Weapon]` single-wielded and `[Weapon, OffHandWeapon]` dual-wielded.
2. **Empty / `None` `ValueResolverChain` entry:** inspect any attribute definition with a cleared slot in `ValueResolverChain` (or construct a transient runtime test attribute) and call `GetValueFromContext`, confirming null entries are skipped without zeroing prior resolver results.
