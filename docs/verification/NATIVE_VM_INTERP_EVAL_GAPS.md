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
| 4 | `eval.rs:1350` (`classify_component_field`, `NEW_COMPONENT_INSTANCING`) | `new` class has `CLASS_HasComponents` (bit 23) and a non-null component field | **Full algorithm read** — implement `FObjectInstancingGraph` pass (or `NotPorted` for any deferred recursive construction / unported native component override) (section 5) |
| 5–8 | `eval.rs:133`, `894`, `1559`, `1587` (`check_alias_write`, `store_property`, `is_child`, `is_a_named`) | Class hierarchy query or typed assignment crosses an engine-native stand-in class (`through_native`) | **`NotPorted`** — host stand-in class-chain boundary, not an unread native rule (section 6) |
| 9–14 | `eval.rs:1200`, `1206`, `1268`, `1271`, `1296`, `1347` (`eval_new`, `template_preflight`, `flags_preflight`, `classify_component_field`) | Missing class flags (decode failure), unbuilt class default object, unloaded template handle, unloaded class property table, or undefined property target class | **`NotPorted`** — host residency / decode-failure boundary, not an unread native rule (section 7) |

All **14** runtime `NotRead` stops in `crates/ow-vm/src/interp/eval.rs` are closed (**0 `NotRead` remaining**).

---

## 2. `GotoLabel` inside a non-state function (`eval.rs:596`)

### 2.1 Native behaviour (`UNVERIFIED` in game)

1. **`UObject::execGotoLabel`:**
   - Increments the script runaway-loop counter; if the counter exceeds one million, logs a runaway-loop error and
     resets the counter.
   - Evaluates the single label-name argument expression unconditionally.
   - Calls virtual `UObject::GotoLabel(Label)` on the receiver object (`self`).
   - If `GotoLabel` returns false, logs a diagnostic warning (`GotoLabel (<label>): Label not found`).
   - **Does not modify the currently executing function frame's code cursor.** Control returns normally to the next
     statement of the calling function.
2. **`UObject::GotoLabel`:**
   - Operates **exclusively** on the receiver object's `StateFrame`, never on a function call frame.
   - If the receiver has no active `StateFrame` (it is not currently in a state), returns false immediately with no
     state change.
   - Otherwise clears any pending latent action on the receiver's `StateFrame`, then searches the label tables of the
     active state and its super-state chain for the requested label name (treating an empty/none name as not found):
     - **Match:** updates the receiver's `StateFrame` node and code cursor to the matched label and returns true.
     - **Miss:** clears the receiver's `StateFrame` code cursor (stopping state-body execution) and returns false.

### 2.2 Clean-room Off contract (`eval.rs:596`)

When `GOTO_LABEL` executes with no enclosing state body (inside a regular function):

1. Evaluate the label argument expression against the receiver (`f.this`).
2. Apply the receiver state-frame transition on `f.this`:
   - If `f.this` has an active state frame, delegate to `states::goto_label` (repositioning `f.this`'s state cursor on
     match, or clearing `f.this`'s state cursor on miss).
   - If `f.this` has no active state frame, perform no state mutation.
3. Advance the calling function's statement counter to the next statement (`pc += 1`).

No `NotRead` and no `NotPorted` refusal remains at `eval.rs:596`. Note that existing unit test
`goto_label_steps_over_and_a_state_variable_reads_as_an_instance_variable` in `crates/ow-vm/src/interp/tests.rs`
previously asserted a not-read refusal in Off mode and should be updated by the implementing lane to verify the
receiver state-frame transition plus function continuation.

---

## 3. `new` with a template of another class (`eval.rs:1274`, `NEW_TEMPLATE_OTHER_CLASS`)

### 3.1 Native behaviour (`UNVERIFIED` in game)

1. **`UObject::execNew`:** evaluates all five operands in order (outer, name, flags, class, template). It rejects a
   null class and rejects any `Actor` subclass, and passes `CopyTransientsFromClassDefaults = true` whenever a non-null
   template is given. It performs **no class-equality or inheritance check** on the template.
2. **`UObject::StaticAllocateObject`:** zero-fills the entire property allocation for the new class, stores the
   template as the new object's `ObjectArchetype`, takes the template's class property-buffer size as the defaults
   count, and invokes `UObject::InitProperties`. Again, there is **no runtime class check** in the shipping executable.
3. **`UObject::InitProperties`:**
   - **Step 1 (bulk copy):** copies the raw property region (past the base `UObject` header) from the template up to
     the template class's property size. Any property declared only on a more-derived new class lies past that size
     and stays zeroed from allocation.
   - **Step 2 (transient reset):** when `CopyTransientsFromClassDefaults` is active (always true for script `new` with
     a template), walks the new class's transient-property chain and copies or deep-copies each such property from the
     new class's own class default object.
   - **Step 3 (constructed-property deep copy):** walks the new class's constructor-property chain and, for each
     property whose offset falls within the template class's property size (skipping transient and duplicate-transient
     properties when `CopyTransientsFromClassDefaults` is active), zero-initializes and deep-copies the property value
     from the template (strings, dynamic arrays, delegates, and structs with constructors).
4. **Consequence for non-matching template classes:**
   - **Template's class is an ancestor (superclass) of the new class:** every property of the template sits at the same
     layout position in the new class. All non-transient properties inherited from the template's class come from the
     template; transient properties of the new class are reset from the new class's default object; non-transient
     properties declared strictly on the new derived class (beyond the template's class) remain zero-initialized rather
     than copied from the new class's default object.
   - **Template's class is a strict subclass of the new class, or an unrelated class:** the shipping executable has no
     runtime guard (debug assertions are stripped) and copies the template class's full property buffer straight over
     the destination allocation. For a larger subclass this overflows the destination object in memory, and for an
     unrelated class it reinterprets unrelated property bytes (undefined behaviour in native C++).

### 3.2 Clean-room Off contract (`eval.rs:1274`)

1. **Same class (`template_class == new_class`):** existing behaviour (copy template properties, reset transient
   properties from the new class's default object, set `ObjectArchetype` to the template).
2. **Strict superclass (`new_class` inherits from `template_class`):** implement directly without refusal:
   - Start the new object's properties zero-valued (default zero per property type).
   - Copy every property declared on `template_class` or its superclasses from the template.
   - Reset every transient (and duplicate-transient) property declared on `new_class` (or its superclasses) to
     `new_class`'s class default object value.
   - Set `ObjectArchetype` to the template.
   - Leave non-transient properties declared strictly below `template_class` on `new_class` at their zero values (do
     not overwrite them from `new_class`'s class default object).
   - Run the normal post-allocation flags preflight / component-instancing pass against those would-be values.
3. **Strict subclass or unrelated class:** refuse with **`NotPorted`** (not `NotRead`), documenting that the shipping
   executable has no guard and would perform unchecked raw-memory copying / buffer overflow that a typed-slot VM host
   intentionally does not reproduce.

Note that `new_tests.rs:351` currently tests a subclass template expecting `NotRead`; the implementing lane should
update that assertion to `NotPorted` and add a positive test covering a strict superclass template.

---

## 4. `new` on a `CLASS_PerObjectConfig` class (`eval.rs:1306`, `NEW_CONFIG`)

### 4.1 Native behaviour (`UNVERIFIED` in game)

In `UObject::StaticConstructObject`, after invoking the class constructor, the configuration / localization step runs
only when the new object is not being loaded from a package (`!RF_NeedLoad`), the process is not running under a
commandlet/UCC tool, the new class has **`CLASS_PerObjectConfig`** (bit 10) set, and the new object is neither a class
default object nor an archetype object. When those guards pass, it calls two methods in order:

1. **`UObject::LoadConfig(NULL, NULL, 0, NULL)`:**
   - **Immediate early return (no-op)** if the class does **not** have **`CLASS_Config`** (bit 2) set.
   - Otherwise walks the class's config-property chain (`CPF_Config` properties). If that chain is empty, no config
     keys are queried and nothing is written.
   - For each config property, formats the per-object section name (`<ObjectName> <ClassName>` when the object's
     outermost is the transient package, or `<OutermostPath> <ClassName>` otherwise), queries the engine's loaded
     `.ini` configuration store (`GConfig`), and applies any found value via property text import.
2. **`UObject::LoadLocalized(NULL, false)`:**
   - **Immediate early return (no-op)** if the class does **not** have **`CLASS_Localized`** (bit 5) set.
   - Otherwise queries the engine's `.int` localization store for localized property overrides and applies them.

### 4.2 Clean-room Off contract (`eval.rs:1306`)

1. If the new class has `CLASS_PerObjectConfig` (bit 10) set, check whether either:
   - `CLASS_Config` (bit 2) is set **and** the class (or its superclasses) declares at least one config property
     (`CPF_Config`), or
   - `CLASS_Localized` (bit 5) is set.
2. If **neither** condition holds, the post-constructor pass is a **pure no-op** — proceed with construction without
   refusal.
3. If **either** condition holds, refuse with **`NotPorted`** (not `NotRead`): the native rules are fully read, and
   the sole missing piece is the host's external `.ini` / `.int` configuration and localization file store.

Note that `new_tests.rs:358` and `new_tests.rs:602` construct synthetic bit-10 classes; the implementing lane should
update those tests to cover both the no-op path (bit 10 alone) and the `NotPorted` path (bit 10 with `CLASS_Config` +
config property, or with `CLASS_Localized`).

---

## 5. `new` component instancing (`eval.rs:1350`, `NEW_COMPONENT_INSTANCING`)

This closes the unread items listed in `NATIVE_NEW_COMPONENT_INSTANCING.md` section 2.2 and "Open questions" item 2
(engine-state branches, exact property virtuals, and template header refresh).

### 5.1 Native behaviour (`UNVERIFIED` in game)

1. **Trigger and graph setup (`UObject::StaticConstructObject` and `UObject::StaticAllocateObject`):**
   - When the new class has **`CLASS_HasComponents`** (bit 23) set and the caller did not supply an existing
     instancing graph, `StaticConstructObject` allocates a fresh `FObjectInstancingGraph` with instancing enabled by
     default.
   - During `StaticAllocateObject`, the graph registers `SourceRoot = template` (or the class default object when no
     template was supplied) mapped to `DestinationRoot = new_obj`, and records whether `DestinationRoot` carries
     `RF_ArchetypeObject`.
   - After the class constructor runs, if the new object is not being loaded from a package (`!RF_NeedLoad`), is not a
     class default object (`!RF_ClassDefaultObject`), and the graph has instancing enabled, `StaticConstructObject`
     calls `UClass::InstanceComponentTemplates(new_obj, defaults, defaults_size, new_obj, graph)`.
2. **Property walk (`UClass::InstanceComponentTemplates` and property virtuals):**
   - Walks the class's `ComponentPropertyLink` chain and invokes each property's `InstanceComponents` virtual.
   - Plain `UObjectProperty::InstanceComponents` is an **empty no-op** (confirming that only true component
     properties participate).
   - `UComponentProperty::InstanceComponents`, `UArrayProperty::InstanceComponents`, and
     `UStructProperty::InstanceComponents` all **return immediately as a no-op if the property carries the
     `CPF_Native` flag (bit 12)**.
   - `UArrayProperty::InstanceComponents` recurses over array elements only when its inner property carries the
     contains-instanced-reference flag (`CPF_ContainsInstancedReference`, bit 19).
   - `UStructProperty::InstanceComponents` recurses into the struct's `ComponentPropertyLink` for each fixed-array
     element of the struct property.
   - For each fixed-array element of a `UComponentProperty` whose slot currently holds a non-null component
     `CurrentValue`:
     - Looks up `SourceComponent` from the matching slot of the defaults/template object (if present and non-null).
     - **If no matching template slot value exists:** sets `SourceComponent = CurrentValue`. If `CurrentValue.Outer`
       is not the new object itself, walks the new object's `ObjectArchetype` chain; if `CurrentValue.Outer` matches
       any archetype in that chain, clears the slot directly to `None` without calling the graph.
     - **Otherwise (non-null template slot):** for normal non-archetype runtime construction (as in script `new`),
       passes `(SourceComponent, CurrentValue, Owner)` to `FObjectInstancingGraph::GetInstancedSubobject`.
     - If `GetInstancedSubobject` returns anything other than the "leave unchanged" sentinel, writes the returned
       object pointer (or `None`) into the slot.
3. **Subobject instancing decision (`FObjectInstancingGraph::GetInstancedSubobject`):**
   - **Leave slot unchanged (sentinel):** returned immediately when `SourceComponent` is null, `CurrentValue` is null,
     instancing is disabled on the graph, or `CurrentValue` is **not** owned (via its `Outer` chain) by `SourceRoot`
     and its `Outer` is not `Owner`'s `ObjectArchetype`. **Crucially, external or shared components owned by another
     actor or package outside the template's outer hierarchy are left untouched as shared references.**
   - **Already instanced in this graph:** if `SourceComponent` is already present in the graph's
     `Source -> Destination` map, returns the previously created destination instance immediately (preserving internal
     sharing when multiple properties on the same template point to the same owned subobject).
   - **Already owned by destination (`CurrentValue != SourceComponent` and `CurrentValue.Outer == Owner`):** reuses
     `CurrentValue` without allocating a new object; if `CurrentValue` carries a template name and its outer is not a
     class default object, refreshes its template metadata (`TemplateOwnerClass` and `TemplateName`) from
     `SourceComponent` and updates its archetype.
   - **Runtime non-editor filtering (shipping game):**
     - If `SourceComponent` is an instance of `DistributionFloat` or `DistributionVector`, returns **`None`** (clears
       the slot; distributions are not instanced at runtime outside the editor).
     - Calls the component's virtual `NeedsLoadForClient` and `NeedsLoadForServer` checks; if neither client nor
       server load applies under the active engine mode (or the global skip-instancing flag is set), returns
       **`None`**.
   - **Fresh subobject allocation:**
     - Looks up `SourceComponent.Outer` in the graph's `Source -> Destination` map to determine the new component's
       `Outer` (mapping `SourceRoot -> DestinationRoot` for direct subobjects, or a previously instanced parent
       component to its fresh instance for nested subobjects).
     - Recursively constructs the new component via `StaticConstructObject` with `Class = SourceComponent.Class`,
       `Outer = mapped_outer`, `Template = SourceComponent`, and the **same `FObjectInstancingGraph`** (so nested
       components inside the component are instanced in the same pass and share the same map).
     - Inserts `SourceComponent -> NewComponent` into the graph's map and updates `TemplateName` when appropriate.
     - Returns `NewComponent`.

### 5.2 Clean-room Off contract (`eval.rs:1350`)

Because the entire native instancing pass is now read, `eval.rs:1350` is **no longer `NotRead`**:

1. **Skip `CPF_Native` (bit 12) properties** during the component walk (including arrays and structs marked native).
2. **External / non-owned components:** if a component field's value is not owned (via its `Outer` chain) by the
   template (or class default object on the no-template path) and its `Outer` is not the new object's archetype,
   **leave the reference unchanged** — no instancing and no refusal.
3. **Runtime distribution stripping:** if an owned component's class is `DistributionFloat` or `DistributionVector`
   (or a subclass), clear the slot to `None` without constructing an instance.
4. **Owned components:**
   - **Full implementation:** run the recursive `FObjectInstancingGraph` pass (deduplicating via a per-`new`
     `source -> dest` map, mapping `Outer` through the graph, copying properties from `SourceComponent` with transient
     reset, setting `ObjectArchetype = SourceComponent`, and recursing into the component's own component fields).
   - **Bounded fallback / unported C++ overrides:** if an owned component's class requires an unported native C++
     constructor or a custom `NeedsLoadForClient` / `NeedsLoadForServer` override not yet ported in the host (or if
     recursive component allocation is staged in a follow-up PR), stop with **`NotPorted`** rather than `NotRead`.

---

## 6. Engine-native stand-in class boundaries (`eval.rs:133`, `894`, `1559`, `1587`)

### 6.1 Native behaviour (`UNVERIFIED` in game)

In `UObject::execDynamicCast`, `UObject::execMetaCast`, and `UObject::IsA`, every `UClass` in the running executable —
including all C++-only engine-native classes with no UPK script export — is registered at engine startup with its real
`SuperStruct` pointer. Subclass checks simply walk `SuperStruct` until a match or null; there is no "stand-in class"
concept in the binary.

### 6.2 Clean-room Off contract (`eval.rs:133`, `894`, `1559`, `1587`)

In `ow-object` / `ow-vm`, the 38 C++-only engine-native classes that lack a UPK export are created as stand-in classes
directly under `Core.Object` (`is_native == true`) whenever no overlay or native pack supplies their real C++
inheritance chain (decision `2026-11-15-08`).

Refusing when an inheritance test (`is_child` at `eval.rs:1559`, `is_a_named` at `eval.rs:1587`) or a typed property
/ alias write (`check_alias_write` at `eval.rs:133`, `store_property` at `eval.rs:894`) crosses a stand-in class is
therefore a **host stand-in class-hierarchy port boundary**, not an unread native rule. All four sites change from
`NotRead` to **`NotPorted`**.

---

## 7. Host residency and decode-failure boundaries in `eval_new` (`eval.rs:1200`, `1206`, `1268`, `1271`, `1296`, `1347`)

### 7.1 Native behaviour (`UNVERIFIED` in game)

Across `UObject::execNew`, `UObject::StaticConstructObject`, `UObject::StaticAllocateObject`, and
`UClass::InstanceComponentTemplates`, the engine operates strictly on resident `UClass` and `UObject` pointers already
in memory. None of these routines ever triggers lazy package loading, on-demand class-body decoding, or disk reads for
a template, class default object, or property target class during `new`:

- The requested `UClass` is already linked with its `ClassFlags`, property chains, and `ClassDefaultObject`.
- Any non-null `Template` expression has already resolved to a resident `UObject` pointer.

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
