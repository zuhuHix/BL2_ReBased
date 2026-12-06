# Remaining `NotRead` stops in the VM expression evaluator (2026-12-05)

AI-assisted (Antigravity). Analyst-only clean-room documentation lane (`ANALYST-VM-INTERP-EVAL-GAPS`, branch
`docs/native-vm-interp-eval-gaps`, decision `2026-12-05-76`). No runtime code is edited here; a separate clean-room
implementer lane applies these contracts to `crates/ow-vm/src/interp/eval.rs`. Every native rule below is drawn from
local executable inspection and is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

## 1. Inventory of all 14 runtime `NotRead` stops in `eval.rs`

`crates/ow-vm/src/interp/eval.rs` contains **14** runtime `NotRead` call sites (15 lines mentioning `not_read`,
counting the local closure helper shared by lines 1268, 1271, and 1274). Every site falls into one of six groups:

| # | Site in `eval.rs` | Current trigger | Disposition in Off mode |
|---|---|---|---|
| 1 | `eval.rs:596` (`run`, `GOTO_LABEL`) | `GotoLabel` executed inside a non-state function | **Implement directly** — evaluate label, apply receiver state-frame transition, continue function at next statement (section 2) |
| 2 | `eval.rs:1274` (`template_preflight`, `NEW_TEMPLATE_OTHER_CLASS`) | `new` template has a class other than the new class | **Implement superclass templates; `NotPorted` for incompatible subclass or unrelated templates** (section 3) |
| 3 | `eval.rs:1306` (`flags_preflight`, `NEW_CONFIG`) | `new` class has `CLASS_PerObjectConfig` (bit 10) set | **No-op when neither `CLASS_Config` (with config properties) nor `CLASS_Localized` is set; `NotPorted` otherwise** (section 4) |
| 4 | `eval.rs:1350` (`classify_component_field`, `NEW_COMPONENT_INSTANCING`) | `new` class has `CLASS_HasComponents` (bit 23) and a non-null component field | **Contract documented** — implement subobject instancing graph pass (or `NotPorted` for any deferred recursive construction / unported native component override) (section 5) |
| 5–8 | `eval.rs:133`, `894`, `1559`, `1587` (`check_alias_write`, `store_property`, `is_child`, `is_a_named`) | Class hierarchy query or typed assignment crosses an engine-native stand-in class (`through_native`) | **`NotPorted`** — host stand-in class-chain boundary, not an unread native rule (section 6) |
| 9–14 | `eval.rs:1200`, `1206`, `1268`, `1271`, `1296`, `1347` (`eval_new`, `template_preflight`, `flags_preflight`, `classify_component_field`) | Missing class flags (decode failure), unbuilt class default object, unloaded template handle, unloaded class property table, or undefined property target class | **`NotPorted`** — host residency / decode-failure boundary, not an unread native rule (section 7) |

All **14** runtime `NotRead` stops in `crates/ow-vm/src/interp/eval.rs` are closed (**0 `NotRead` remaining**).

---

## 2. `GotoLabel` inside a non-state function (`eval.rs:596`)

### 2.1 Native behavioural contract (`UNVERIFIED` in game)

- **Inputs:** the receiver object (`self`), its active state frame (if any), and a label-name expression evaluated in the calling frame.
- **Observable results:**
  - `Core.Object.GotoLabel` acts **exclusively** on the receiver's active `StateFrame`, never on a function call frame.
  - When the receiver is not in a state (no active `StateFrame`), `GotoLabel` returns `false` with no state mutation.
  - When the receiver has an active `StateFrame` and the label name (non-empty / non-`None`) matches a label on the active state or its super-state chain, the receiver's `StateFrame` node and code cursor move to the matched label and `GotoLabel` returns `true`.
  - When the receiver has an active `StateFrame` and the label name is empty/`None` or not found on the active state or its super-state chain, the receiver's `StateFrame` code cursor is cleared (stopping state-body execution) and `GotoLabel` returns `false`.
  - The calling function frame's code cursor is never altered; execution continues at the next statement of the calling function regardless of whether `GotoLabel` succeeded or failed.
- **Side effects and observable ordering constraints:**
  - The label-name argument expression is always evaluated (including any argument side effects), even when the receiver has no active state.
  - Whenever the receiver has an active `StateFrame`, any pending latent action on that `StateFrame` is cleared before applying the label lookup outcome.
  - Each `GotoLabel` opcode execution counts toward the script runaway-loop limit (1,000,000 iterations, after which a runaway-loop diagnostic is logged and the counter resets), and a `false` return logs a diagnostic warning (`GotoLabel (<label>): Label not found`).

### 2.2 Clean-room Off contract (`eval.rs:596`)

When `GOTO_LABEL` executes with no enclosing state body (inside a regular function):

- **Label argument:** evaluate the label argument expression against the receiver (`f.this`).
- **Receiver state frame:** if `f.this` has an active state frame, delegate to `states::goto_label` (clearing any pending latent action and repositioning `f.this`'s state cursor on match, or clearing it on miss); if `f.this` has no active state frame, perform no state mutation.
- **Caller continuation:** advance the calling function's statement counter to the next statement (`pc += 1`).

No `NotRead` and no `NotPorted` refusal remains at `eval.rs:596`. Note that existing unit test
`goto_label_steps_over_and_a_state_variable_reads_as_an_instance_variable` in `crates/ow-vm/src/interp/tests.rs`
previously asserted a not-read refusal in Off mode and should be updated by the implementing lane to verify the
receiver state-frame transition plus function continuation.

---

## 3. `new` with a template of another class (`eval.rs:1274`, `NEW_TEMPLATE_OTHER_CLASS`)

### 3.1 Native behavioural contract (`UNVERIFIED` in game)

- **Inputs:** the five `new` expression operands (outer, name, flags, requested `new_class`, and an optional non-null `template` object) together with `new_class`'s class default object.
- **Observable results:**
  - A null `new_class` or any `Engine.Actor` subclass is rejected.
  - **Template of the same class (`template_class == new_class`):** non-transient properties come from `template` (with deep copies for strings, dynamic arrays, delegates, and structs with constructors), transient and duplicate-transient properties are reset from `new_class`'s class default object, and `ObjectArchetype` is set to `template`.
  - **Template of a strict superclass (`new_class` inherits from `template_class`):** all non-transient properties declared on `template_class` or its ancestors take their values from `template` (deep-copied for constructed types); transient and duplicate-transient properties declared anywhere on `new_class` (or its ancestors) are reset from `new_class`'s class default object; non-transient properties declared strictly on `new_class` (below `template_class`) remain zero-initialized rather than copied from `new_class`'s class default object; and `ObjectArchetype` is set to `template`.
  - **Template of a strict subclass or unrelated class:** the shipping executable performs **no runtime class-compatibility check** on `template` (debug assertions are stripped) and initializes the allocation using `template`'s class property extent, causing out-of-bounds overwrites for larger subclasses or reinterpretation of unrelated property storage for unrelated classes (undefined behaviour in native code).
- **Side effects and observable ordering constraints:**
  - All five `new` operands evaluate in source order (outer, name, flags, class, template) before class rejection or allocation.
  - Copying transient properties from `new_class`'s class default object is always enabled whenever script `new` supplies a non-null template, so transient defaults override any template values in those slots.
  - Property initialization completes before post-constructor passes (config/localization and component instancing) inspect the newly constructed object.

### 3.2 Clean-room Off contract (`eval.rs:1274`)

- **Same class (`template_class == new_class`):** keep existing behaviour (copy template properties, reset transient properties from `new_class`'s class default object, set `ObjectArchetype` to `template`).
- **Strict superclass (`new_class` inherits from `template_class`):** implement directly without refusal:
  - Zero-initialize all properties of the new object.
  - Copy every non-transient property declared on `template_class` or its superclasses from `template`.
  - Reset every transient (and duplicate-transient) property declared on `new_class` (or its superclasses) to `new_class`'s class default object value.
  - Leave non-transient properties declared strictly below `template_class` on `new_class` at their zero values (do not overwrite them from `new_class`'s class default object).
  - Set `ObjectArchetype` to `template`, then run the normal post-allocation flags preflight and component-instancing pass against those values.
- **Strict subclass or unrelated class:** refuse with **`NotPorted`** (not `NotRead`), documenting that the shipping executable has no runtime guard and would perform unchecked raw-memory copying / buffer overflow that a typed-slot VM host intentionally does not reproduce.

Note that `new_tests.rs:351` currently tests a subclass template expecting `NotRead`; the implementing lane should
update that assertion to `NotPorted` and add a positive test covering a strict superclass template.

---

## 4. `new` on a `CLASS_PerObjectConfig` class (`eval.rs:1306`, `NEW_CONFIG`)

### 4.1 Native behavioural contract (`UNVERIFIED` in game)

- **Inputs:** a newly constructed runtime object (not being package-loaded, not under a commandlet/UCC tool, and neither a class default object nor an archetype), its class flags (`CLASS_PerObjectConfig` bit 10, `CLASS_Config` bit 2, `CLASS_Localized` bit 5), its declared `CPF_Config` properties, its outermost/object name, and the engine's loaded `.ini` / `.int` stores.
- **Observable results:**
  - When `CLASS_PerObjectConfig` (bit 10) is set **without** `CLASS_Config` (bit 2) — or with `CLASS_Config` set but zero `CPF_Config` properties on the class and its ancestors — configuration loading is an exact no-op (no `.ini` keys are queried and no properties are modified).
  - When both `CLASS_PerObjectConfig` (bit 10) and `CLASS_Config` (bit 2) are set and the class (or an ancestor) has at least one `CPF_Config` property, each config property is queried from the loaded `.ini` store under the per-object section `<ObjectName> <ClassName>` (when the outermost package is the transient package) or `<OutermostPath> <ClassName>` (otherwise), and any matching value is imported into the property.
  - When `CLASS_Localized` (bit 5) is unset, localization loading is an exact no-op; when `CLASS_Localized` is set, localized property overrides are queried from the engine's `.int` localization store and applied.
- **Side effects and observable ordering constraints:**
  - The pass runs after the class constructor finishes.
  - Configuration loading (`.ini`) runs before localization loading (`.int`), so localized overrides see and may overwrite config-loaded values.
  - When neither (`CLASS_Config` with at least one `CPF_Config` property) nor `CLASS_Localized` applies, the entire `CLASS_PerObjectConfig` post-constructor pass produces zero observable side effects.

### 4.2 Clean-room Off contract (`eval.rs:1306`)

When the new class has `CLASS_PerObjectConfig` (bit 10) set:

- **No-op case:** if `CLASS_Localized` (bit 5) is unset and either `CLASS_Config` (bit 2) is unset or the class (and its superclasses) declare no `CPF_Config` properties, proceed with construction without refusal.
- **External store boundary:** if either (`CLASS_Config` is set and at least one `CPF_Config` property exists) or `CLASS_Localized` is set, refuse with **`NotPorted`** (not `NotRead`): the native rules are documented, and the sole missing piece is the host's external `.ini` / `.int` configuration and localization file store.

Note that `new_tests.rs:358` and `new_tests.rs:602` construct synthetic bit-10 classes; the implementing lane should
update those tests to cover both the no-op path (bit 10 alone) and the `NotPorted` path (bit 10 with `CLASS_Config` +
config property, or with `CLASS_Localized`).

---

## 5. `new` component instancing (`eval.rs:1350`, `NEW_COMPONENT_INSTANCING`)

This closes the unread items listed in `NATIVE_NEW_COMPONENT_INSTANCING.md` section 2.2 and "Open questions" item 2
(engine-state branches, exact property virtuals, and template header refresh).

### 5.1 Native behavioural contract (`UNVERIFIED` in game)

- **Inputs:** a newly constructed non-CDO, non-package-loaded runtime object `DestinationRoot` whose class has **`CLASS_HasComponents`** (bit 23) set; its source defaults object `SourceRoot` (`template`, or the class default object when no template was supplied); the class's component-bearing properties (`ComponentProperty`, `ArrayProperty`, `StructProperty`); and an optional caller-supplied subobject instancing graph (otherwise created fresh with instancing enabled and `SourceRoot -> DestinationRoot` registered).
- **Observable results by property kind:**
  - **Plain `ObjectProperty`:** never instanced (exact no-op).
  - **Any property carrying `CPF_Native` (bit 12):** skipped as a no-op (applies to `ComponentProperty`, `ArrayProperty`, and `StructProperty`).
  - **`ArrayProperty`:** recurses over array elements only when its inner property carries `CPF_ContainsInstancedReference` (bit 19).
  - **`StructProperty`:** recurses into the struct's component-bearing properties for each fixed-array element of the struct property.
  - **`ComponentProperty` (per fixed-array element holding a non-null `CurrentValue`):**
    - **No matching non-null slot on the template/defaults object:** if `CurrentValue.Outer` is not the new object itself and matches any object in the new object's `ObjectArchetype` chain, the slot is cleared to `None`; otherwise it is evaluated with `SourceComponent = CurrentValue`.
    - **External or shared component (not owned by `SourceRoot`):** if `CurrentValue` is not owned (via its `Outer` chain) by `SourceRoot` and `CurrentValue.Outer` is not the owner's `ObjectArchetype` (or if instancing is disabled on the graph), the slot is **left unchanged as a shared reference**.
    - **Already instanced in the same graph:** if `SourceComponent` was already instanced earlier in this `new` operation, the slot receives the previously created destination instance (preserving internal sharing when multiple properties reference the same owned subobject).
    - **Already owned by destination (`CurrentValue != SourceComponent` and `CurrentValue.Outer == Owner`):** `CurrentValue` is reused without allocating a new object; when `CurrentValue` carries a template name and its outer is not a class default object, its template metadata (`TemplateOwnerClass`, `TemplateName`) and archetype are refreshed from `SourceComponent`.
    - **Shipping runtime distribution / load-eligibility filtering:** if `SourceComponent` is a `Core.DistributionFloat` or `Core.DistributionVector` (or subclass), or if neither client-load nor server-load eligibility applies under the active engine mode (or the global skip-instancing flag is set), the slot is cleared to **`None`**.
    - **Fresh subobject allocation:** otherwise a new component is constructed with `Class = SourceComponent.Class`, `Outer` mapped from `SourceComponent.Outer` through the graph (`SourceRoot -> DestinationRoot` for direct subobjects, or parent template -> parent instance for nested subobjects), `Template = SourceComponent`, and `ObjectArchetype = SourceComponent`, sharing the same instancing graph so nested components are instanced and deduplicated in the same pass, and the slot is updated to the new component.
- **Side effects and observable ordering constraints:**
  - Component-template instancing runs after the class constructor completes and only when the instancing graph has instancing enabled.
  - Because every fresh component allocation records `SourceComponent -> NewComponent` in the shared graph and passes the same graph recursively, multi-reference sharing across sibling and nested properties is preserved without duplicating subobjects, and nested components receive the newly instanced parent component as their `Outer`.
  - Refreshing `TemplateName` / `TemplateOwnerClass` occurs on reused or freshly allocated components as part of the instancing pass.

### 5.2 Clean-room Off contract (`eval.rs:1350`)

Because the native instancing contract is documented above, `eval.rs:1350` is **no longer `NotRead`**:

- **`CPF_Native` properties:** skip properties carrying `CPF_Native` (bit 12) during the component walk (including arrays and structs marked native).
- **External / non-owned components:** if a component field's value is not owned (via its `Outer` chain) by the template (or class default object on the no-template path) and its `Outer` is not the new object's archetype, **leave the reference unchanged** — no instancing and no refusal.
- **Runtime distribution stripping:** if an owned component's class is `DistributionFloat` or `DistributionVector` (or a subclass), clear the slot to `None` without constructing an instance.
- **Owned components:**
  - **Full implementation:** run the recursive subobject instancing graph pass (deduplicating via a per-`new` source-to-destination map, mapping `Outer` through the graph, copying properties from `SourceComponent` with transient reset, setting `ObjectArchetype = SourceComponent`, and recursing into the component's own component fields).
  - **Bounded fallback / unported native overrides:** if an owned component's class requires an unported native constructor or a custom client/server load-eligibility override not yet ported in the host (or if recursive component allocation is staged in a follow-up PR), stop with **`NotPorted`** rather than `NotRead`.

---

## 6. Engine-native stand-in class boundaries (`eval.rs:133`, `894`, `1559`, `1587`)

### 6.1 Native behaviour (`UNVERIFIED` in game)

During dynamic cast, metaclass cast, and `Core.Object.IsA`, every class object in the running executable — including
all native-only engine classes with no UPK script export — is registered at engine startup with its real superclass
link. Subclass checks simply walk the superclass chain until a match or null; there is no "stand-in class" concept in
the binary.

### 6.2 Clean-room Off contract (`eval.rs:133`, `894`, `1559`, `1587`)

In `ow-object` / `ow-vm`, the 38 native-only engine classes that lack a UPK export are created as stand-in classes
directly under `Core.Object` (`is_native == true`) whenever no overlay or native pack supplies their real inheritance
chain (decision `2026-11-15-08`).

Refusing when an inheritance test (`is_child` at `eval.rs:1559`, `is_a_named` at `eval.rs:1587`) or a typed property
/ alias write (`check_alias_write` at `eval.rs:133`, `store_property` at `eval.rs:894`) crosses a stand-in class is
therefore a **host stand-in class-hierarchy port boundary**, not an unread native rule. All four sites change from
`NotRead` to **`NotPorted`**.

---

## 7. Host residency and decode-failure boundaries in `eval_new` (`eval.rs:1200`, `1206`, `1268`, `1271`, `1296`, `1347`)

### 7.1 Native behaviour (`UNVERIFIED` in game)

Across the `new` expression opcode, object construction, object allocation, and component-template instancing, the
engine operates strictly on resident class and object instances already in memory. None of these routines ever triggers
lazy package loading, on-demand class-body decoding, or disk reads for a template, class default object, or property
target class during `new`:

- The requested class is already linked with its class flags, property chains, and class default object.
- Any non-null `Template` expression has already resolved to a resident object.

### 7.2 Clean-room Off contract (`eval.rs:1200`, `1206`, `1268`, `1271`, `1296`, `1347`)

All six refusals are **host residency / package-decode boundaries** where the VM store has not yet loaded or decoded
metadata that is always resident in the engine:

1. `eval.rs:1200` (`eval_new`): class flags absent because the class body failed to decode (`NEW_INSTANCING`).
2. `eval.rs:1206` (`eval_new`): class default object not built on the no-template flagged path
   (`NEW_DEFAULT_NOT_BUILT`).
3. `eval.rs:1268` (`template_preflight`): template handle not yet loaded in the store (`NEW_TEMPLATE_NOT_LOADED`).
4. `eval.rs:1271` (`template_preflight`): class default object not built on the templated path
   (`NEW_DEFAULT_NOT_BUILT`).
5. `eval.rs:1296` (`flags_preflight`): class property table unavailable because the class or an ancestor is not loaded
   (`NEW_CLASSIFY_NOT_LOADED`).
6. `eval.rs:1347` (`classify_component_field`): property target class or ancestor not defined in the class table
   (`NEW_CLASSIFY_NOT_LOADED`).

All six sites change from `NotRead` to **`NotPorted`**.

---

## 8. Existing unit tests affected in `crates/ow-vm`

When the implementing lane applies sections 2–7 to `crates/ow-vm/src/interp/eval.rs`, the following existing test
assertions expecting `NotRead` should be updated to match the new contracts:

- `crates/ow-vm/src/interp/tests.rs` (around lines 1782, 2386–2398, 2445, 2747, 2757): `GotoLabel` in a non-state
  function and `through_native` stand-in class assertions.
- `crates/ow-vm/src/interp/tests/new_tests.rs` (around lines 341–358, 489–557, 600–602): `NEW_TEMPLATE_NOT_LOADED`,
  `NEW_DEFAULT_NOT_BUILT`, `NEW_TEMPLATE_OTHER_CLASS`, `NEW_INSTANCING`, `NEW_CONFIG`, `NEW_CLASSIFY_NOT_LOADED`, and
  `NEW_COMPONENT_INSTANCING`.

## 9. Live checks that would confirm these rules (`bl-sdk`, none run — no session granted)

1. Call `GotoLabel` from a regular function on an actor currently in a state with a known label, and again with an
   unknown label: confirm the calling function continues to its next statement in both cases while the actor's state
   cursor moves to the matched label or clears on miss.
2. Construct an object via `new class'Derived'(BaseTemplate)` where `BaseTemplate` is an instance of a strict
   superclass: confirm inherited non-transient fields match `BaseTemplate`, transient fields match `Derived`'s class
   default object, and `ObjectArchetype` is `BaseTemplate`.
3. Construct an object of a class with `CLASS_PerObjectConfig` set and neither `CLASS_Config` nor `CLASS_Localized`:
   confirm construction succeeds without reading `.ini` or `.int` overrides.
4. Construct a `CLASS_HasComponents` object from a template holding both an external shared component (owned by an
   actor) and an owned subobject component: confirm the external component reference is preserved unchanged while the
   owned subobject is instanced with its `Outer` set to the new object and its `ObjectArchetype` set to the template's
   subobject.
