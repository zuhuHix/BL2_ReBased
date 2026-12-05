# `holds` and `Object.GetFuncName` remaining `NotRead` gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-HOLDS-AND-FUNC-NAME-GAPS`, decision `2026-12-05-60`. The native rules were read from the game executable with Ghidra (`tools/ghidra/run.ps1 -ReadOnly`, under the machine lock) alongside whole-executable virtual-table censuses across all nine cooked script packages (`Core`, `Engine`, `GameFramework`, `GFxUI`, `IpDrv`, `OnlineSubsystemSteamworks`, `AkAudio`, `GearboxFramework`, `WillowGame`), and property layouts were verified against the installed packages (`ow-package` and `tools/ghidra/class_layout.py`). Everything here is written in our own words: no decompiler output, pseudo-code, addresses, offsets, bit positions, vtable indices, or listing structure is reproduced here, and all raw outputs remain under ignored `local/analysis/`. **Every behavioral rule below is UNVERIFIED in the running game** until confirmed by the live `bl-sdk` session in section 6.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules in `crates/ow-vm/src/func_name.rs`, `crates/ow-combat/src/holds.rs`, and `crates/ow-combat/src/pawn_interface.rs` (for `WillowGame.ActionSkill`) from this note alone, together with the base rules in [NATIVE_AI_HOLDS.md](NATIVE_AI_HOLDS.md), [NATIVE_GEARBOXMIND_GETAICOMPONENT.md](NATIVE_GEARBOXMIND_GETAICOMPONENT.md), and [NATIVE_PAWN_INTERFACE_GAPS.md](NATIVE_PAWN_INTERFACE_GAPS.md).

**What this note closes.** Every remaining `NotRead` stop in `crates/ow-vm/src/func_name.rs` (3 sites) and `crates/ow-combat/src/holds.rs` (12 sites) on `origin/main` (`36afe7232`). After these rules and port-boundary reclassifications land, **zero `NotRead` stops remain in either file**; the only remaining `NotYet` refusals are typed `NotPorted` port-architecture guards (unloaded definition handles under load-free reads, class-default template components while actor subobject instancing is incomplete, and Off-only `pawn_interface` routing if `apply_hold_behavior` is invoked directly under `ParityMode::Reference`).

## Summary

| Area / native | Native rule (own words) | What it retires in `ow-vm` / `ow-combat` | Confidence | Status |
|---|---|---|---|---|
| `Core.Object.GetFuncName()` (`ow-vm/src/func_name.rs`) | Reads the active frame's node; when no frame is active returns the `'None'` name; otherwise returns the node's own name (function leaf name inside a function, or state leaf name inside state code). An undeclared frame identifier cannot occur natively | Retires all 3 `NotRead` sites (`NO_FRAME` returns `'None'`, `STATE_CODE` returns the state's leaf name, `UNKNOWN` becomes a script error) | high | UNVERIFIED |
| Hold removal order (`ReleaseMovement`, `ReleaseDemigod`, `ReleaseGod`, `ReleaseDialog`, `ReleasePhaseLock`, plus `ReleaseHeadLook` and `ReleaseTarget`) | Shared array-removal helper removes every entry whose `HoldName` and `Tag` match while preserving the exact relative order of all remaining entries | Retires both non-last removal `NotRead` sites in `holds.rs` (`release` and `release_phase_lock`) | high | UNVERIFIED |
| `AIComponent.HoldMovement` motion side effect | When a new `(HoldName, Tag)` pair is appended and `Owner` is an `Engine.Controller` (or subclass) whose `Controller.Pawn` is set, writes the zero vector `(0.0, 0.0, 0.0)` to `Pawn.Velocity` and `Pawn.Acceleration` | Retires `HoldMovement`'s post-append `NotRead` and replaces it with write-free preflight plus exact zeroing of `Velocity` and `Acceleration` | high | UNVERIFIED |
| `AIComponent` and `WillowAIComponent` subtree hold virtuals | Across all 9 cooked script packages, `AIComponent` has exactly 5 classes (`AIComponent`, `WillowAIComponent`, `WillowAIBlackboardComponent`, `WillowAIDenComponent`, `WillowAIEncounterComponent`); all 5 share identical hold virtuals for `Movement`/`Demigod`/`God`/`Dialog`/`Target`, and all 4 Willow classes share identical virtuals for `PhaseLock`/`HeadLook` | Retires all 3 subclass-allowlist `NotRead` sites in `holds.rs` (`this`, `typed_hold_query_off`, `willow_hold_list_prop`); wrong-class receivers fail with a script error | high | UNVERIFIED |
| Non-`Pawn` contexts with `Controller` or `MyWillowMind` (`ActionSkill` `QueryInterface`) | Across all 9 cooked script packages, `Controller` exists only on `Pawn`; non-`Pawn` `MyWillowMind` exists only on 4 subtrees (56 classes): `WillowAIComponent` (uses `ActorComponent`'s rule), `WillowActionSequencePawn` + 42 `Action_*` subclasses (plain `Object` answer), `WillowNavigationHandle` + subclass (plain `Object` answer), and `ActionSkill` + 6 subclasses (delegates to `MyWillowPawn` whenever the asked interface derives from `Engine.IWorldBody` or `Actor`'s plain answer declines) | Registers `WillowGame.ActionSkill`'s `QueryInterface` rule (ordinary + read-only) and retires `judge_context`'s non-`Pawn` `NotRead` loop in Off | high | UNVERIFIED |
| Residency, template-component, and `Reference`-mode boundaries in `holds.rs` | Native `GetAIComponent` and hold queries read resident objects without loading and never check for templates; `Pawn` `IAIInterface` routing is read and intentionally Off-only | Reclassifies all 5 remaining `NotRead` sites in `holds.rs` (`mind_ai_component` unloaded mind and template component, `judge_context` non-`Off` pawn/link guard, and `typed_hold_query_off` / `willow_hold_list_prop` unloaded handles) to `NotPorted` | high | UNVERIFIED |

## 1. `Core.Object.GetFuncName()` (`crates/ow-vm/src/func_name.rs`, UNVERIFIED)

### 1.1 Native behavior

`Object.GetFuncName()` is a static final native on `Core.Object` that takes no arguments and returns a `Name`. It inspects the active script call frame's execution node (a `UStruct` pointer representing either a `UFunction` or a `UState`):

- **No active script frame (null node):** returns the `'None'` name (`NameId::NONE`), performing zero heap writes and zero name-table mutations.
- **Active function frame (`UFunction`):** returns that function's own name (its leaf name, including for state-scoped functions).
- **Active state-code frame (`UState`):** does not treat state code differently from a function; it reads the node's own name directly, returning the **state's own leaf name** (or, if a class's top-level body executes as state code, that class's leaf name).
- **Undeclared frame identifier:** cannot occur in the game executable because the frame holds a direct pointer to a resident `UStruct` object or null.

### 1.2 Off contract and closing all 3 `NotRead` sites

`func_name::register` remains Off-only and first-wins (`ParityMode::Reference` binds nothing). In `func_name::get_func_name`:

1. **Empty script stack (`NO_FRAME`, previously `NotRead`):** return the `'None'` name (`NameId::NONE`) without mutating the name table or heap.
2. **State-code frame (`STATE_CODE`, previously `NotRead`):** when `is_state_code(vm, f)` is true, look up the frame's declaration path (`vm.function(f)`). State code is declared by `ow-vm/src/states.rs` with path `<state_path>.<state code>`. Strip the trailing `.<state code>` suffix and extract the leaf name of `<state_path>` (after the last `.` or `:`). If the frame has no declaration or its path does not end with a non-empty parent segment before `.<state code>`, fail with a script error (zero writes, zero name-table mutations). Otherwise find or intern that state leaf name and return it as a `Name`.
   - Preserve the existing distinction between a true state-code frame (flagged by `declare_state_code`) and an ordinary script function whose name happens to be spelled `<state code>`: an ordinary function is not flagged as state code and still returns its own leaf name unchanged.
3. **Undeclared frame `FuncId` (`UNKNOWN`, previously `NotRead`):** if `vm.function(f)` is absent for a `FuncId` on `vm.code.stack`, return a script error (`VmError::Script`, zero writes, zero name-table mutations) rather than `NotRead`, because an undeclared identifier on the active call stack represents a malformed synthetic VM state rather than an unread native rule.

## 2. Hold list removal order and `HoldMovement` side effect (`crates/ow-combat/src/holds.rs`, UNVERIFIED)

### 2.1 Removal order across all hold kinds (closes `holds.rs:479` and `holds.rs:772`)

Every native hold release routine — `AIComponent.ReleaseMovement`, `ReleaseDemigod`, `ReleaseGod`, `ReleaseDialog`, `ReleaseTarget`, and `WillowAIComponent.ReleasePhaseLock` and `ReleaseHeadLook` — executes the same rule:

1. If `Tag` is absent (`None`), do nothing (zero writes).
2. Search the kind's `AIHoldData` array for an entry whose `HoldName` and `Tag` both match the arguments. If no entry matches, do nothing (zero writes).
3. Otherwise invoke the shared array-removal helper, which removes **every** entry matching both `HoldName` and `Tag` while **preserving the exact relative order of all remaining entries** (shifting subsequent non-matching runs forward in place, never swapping with the tail).

In `holds.rs`, both `release` (serving `ReleaseMovement`, `ReleaseDemigod`, `ReleaseGod`, `ReleaseDialog`) and `release_phase_lock` (serving `ReleasePhaseLock`) retire their non-last `NotRead` checks and perform order-preserving removal of all matching `(HoldName, Tag)` entries after write-free preflight (receiver admission, residency, array schema, element validation, and write permission check).

### 2.2 `AIComponent.HoldMovement` side effect (closes `holds.rs:455`)

When `AIComponent.HoldMovement(HoldName, Tag)` is called:

1. If `Tag` is absent (`None`), do nothing.
2. Search `MovementHolds` for an entry whose `HoldName` and `Tag` both match. If an entry is already present, do nothing — **no append and no motion change**.
3. Otherwise append `(HoldName, Tag)` to `MovementHolds`.
4. **Motion zeroing:** read `ActorComponent.Owner`.
   - If `Owner` is absent, do nothing further.
   - Ask `Owner` its native controller self-accessor (`GetAController`): across all 329 resolved native `Actor` virtual tables in the nine cooked script packages, all 10 native `Controller` classes (`Controller`, `AIController`, `PlayerController`, `DebugCameraController`, `GamePlayerController`, `GearboxAIController`, `GearboxMind`, `GearboxPlayerController`, `WillowMind`, `WillowPlayerController`) return themselves, and every non-`Controller` `Actor` class returns null. In Off, test whether `Owner`'s class derives from `Engine.Controller` (treating an absent `Engine.Controller` class in minimal synthetic worlds as non-controller).
   - If `Owner` is a `Controller` (or subclass), read **`Controller.Pawn`** (specifically the base `Engine.Controller.Pawn` property, **not** `MyWillowPawn`).
   - If `Controller.Pawn` is set, write the engine's zero vector **`(0.0, 0.0, 0.0)`** (`X` = `0.0`, `Y` = `0.0`, `Z` = `0.0`, confirmed from an uninitialized zero-filled global vector read across hundreds of call sites with zero writers anywhere in the executable) first to **`Pawn.Velocity`** and then to **`Pawn.Acceleration`**.
   - If `Owner` is not a `Controller` or `Controller.Pawn` is absent, no motion property is written.

**Write-free preflight in Off (no partial writes).** Before writing `MovementHolds`, preflight every check required by the new-pair path:
- validate the receiver, `MovementHolds` array schema, the new `AIHoldData` entry, and write permission on `MovementHolds`;
- validate `Owner` property declaration (object reference; undeclared or mistyped is a script error) and read `Owner`;
- if `Owner` is set, check `Owner` residency (unloaded, failed, or short-slot handle returns **`NotPorted`** before any write);
- if `Owner` derives from `Engine.Controller`, validate `Controller.Pawn` property declaration (object reference; undeclared or mistyped is a script error) and read `Pawn`;
- if `Controller.Pawn` is set, check `Pawn` residency (unloaded, failed, or short-slot handle returns **`NotPorted`** before any write), validate that both `Velocity` and `Acceleration` are declared as scalar vector structs with scalar float `X`, `Y`, and `Z` fields, construct the zero vector values, and verify write permissions on both properties.
- Only after every preflight check passes, commit the three writes in native order: `MovementHolds`, then `Pawn.Velocity`, then `Pawn.Acceleration`. Because no error or refusal can occur after the first write, `HoldMovement` no longer raises a `PARTIAL_WRITES` refusal on itself.

## 3. Complete `AIComponent` subclass census and non-`Pawn` `Behavior_AIHold` contexts (UNVERIFIED)

### 3.1 `AIComponent` and `WillowAIComponent` subtree census (closes `holds.rs:360`, `511`, and `596`)

Across all nine cooked script packages, the entire `GearboxFramework.AIComponent` subtree consists of **exactly five classes**:

- `GearboxFramework.AIComponent` (native)
- `WillowGame.WillowAIComponent` (native, extends `AIComponent`)
- `WillowGame.WillowAIBlackboardComponent` (native, extends `WillowAIComponent`)
- `WillowGame.WillowAIDenComponent` (native, extends `WillowAIComponent`)
- `WillowGame.WillowAIEncounterComponent` (script-only, extends `WillowAIDenComponent`)

Virtual-table comparison across all four native classes confirms:
- All four native classes (and script-only `WillowAIEncounterComponent`) share identical native virtual implementations for `Movement`, `Demigod`, `God`, `Dialog`, and `Target` (`Hold*`, `Release*`, `*OnHold`).
- All three native `WillowAIComponent` classes (and script-only `WillowAIEncounterComponent`) share identical native virtual implementations for `PhaseLock` (`HoldPhaseLock`, `ReleasePhaseLock`, `PhaseLockOnHold`) and `HeadLook` (`HoldHeadLook`, `ReleaseHeadLook`, `HeadLookOnHold`).

Because no other native `AIComponent` subclass exists anywhere in the game, replace the exact-class allowlist and its `NotRead` refusals in `this`, `typed_hold_query_off`, and `willow_hold_list_prop` with standard class-hierarchy admission (`is_child_of` against `GearboxFramework.AIComponent` for the base four kinds, and `is_child_of` against `WillowGame.WillowAIComponent` for `PhaseLock` and `HeadLook`). A receiver whose class does not derive from the declaring class fails with a script error (`VmError::Script`) rather than `NotRead`.

### 3.2 Non-`Pawn` `Controller` / `MyWillowMind` census and `WillowGame.ActionSkill.QueryInterface` (closes `holds.rs:326`)

A whole-package scan across all nine cooked script packages for every class declaring or inheriting a property named `Controller` or `MyWillowMind` found:

- **`Controller`** is declared **only** on `Engine.Pawn` (zero non-`Pawn` classes declare or inherit it).
- **`MyWillowMind`** on non-`Pawn` classes appears in **only four subtrees** (56 classes total), whose native `QueryInterface` virtuals are 100 percent resolved:
  1. **`WillowGame.WillowAIComponent` and its 3 subclasses** (`WillowAIBlackboardComponent`, `WillowAIDenComponent`, `WillowAIEncounterComponent`): all 4 share `ActorComponent`'s `QueryInterface` rule (already covered by [NATIVE_PAWN_INTERFACE_GAPS.md](NATIVE_PAWN_INTERFACE_GAPS.md)).
  2. **`WillowGame.WillowActionSequencePawn` and its 42 `Action_*` subclasses** (9 native, 33 script-only): all 43 use plain `Object.QueryInterface` (no override).
  3. **`WillowGame.WillowNavigationHandle` and `WillowClientNavigationHandle`**: both use plain `Object.QueryInterface` (no override).
  4. **`WillowGame.ActionSkill` and its 6 subclasses** (native `ScorpioActionSkill` plus script-only `BuzzaxeActionSkill`, `DeathtrapActionSkill`, `DualWieldActionSkill`, `ExecuteActionSkill`, and `LiftActionSkill`): all 7 share **`ActionSkill`'s `QueryInterface` override**, specified below.

**`WillowGame.ActionSkill` `QueryInterface` rule (UNVERIFIED).** Asked for an interface class `I`, an `ActionSkill` `S` answers as follows (purely read-only: zero heap writes, zero loads, zero random draws):

1. **Per-action-skill repeat guard.** If `S` is already answering a `QueryInterface` call through `ActionSkill`'s rule further up the current chain, return none immediately, regardless of which interface each call asked for. Otherwise mark `S` under `ActionSkill`'s own guard tag until return.
2. **Superclass (`Actor`) plain answer.** Ask `S`'s own class chain for `I` (the plain `Object` answer; on failure or refusal, unmark and propagate unchanged). Call this result `own_answer`.
3. **`Engine.IWorldBody` override or decline fallback.** Test whether `I` is or derives from `Engine.IWorldBody` (if `Engine.IWorldBody` is absent from the class table in a minimal synthetic world, `I` does not derive from it).
   - If `I` is or derives from `Engine.IWorldBody`, **or** `own_answer` is none:
     - Read `MyWillowPawn` on `S` (declared on `WillowGame.ActionSkill` as an object reference to `WillowPawn`; undeclared or non-object is a script error; unloaded `S` is `NotPorted`).
     - If `MyWillowPawn` is set: verify `MyWillowPawn` is resident (unloaded is `NotPorted`), delegate `QueryInterface(I)` to `MyWillowPawn` through the active dispatch, unmark, and return `MyWillowPawn`'s answer (none included — overriding `own_answer` even when `MyWillowPawn` declines!).
     - If `MyWillowPawn` is absent: unmark and return `own_answer` (which is none when step 3 was entered because `own_answer` was none, or `S` itself if `S` declared `IWorldBody` and has no `MyWillowPawn`).
   - Otherwise (`I` does not derive from `Engine.IWorldBody` and `own_answer` is set): unmark and return `own_answer` without reading `MyWillowPawn`.

**Registration and retiring `holds.rs:326`.**
- Register `ActionSkill`'s rule on `WillowGame.ActionSkill` (both ordinary and read-only forms) inside `crate::pawn_interface::register` in `ParityMode::Off`, and add `WillowGame.ActionSkill` and `Engine.IWorldBody` to `read_only::SETUP_CLASSES` (`MyWillowPawn` is already in `read_only::SETUP_FIELDS`).
- In `holds::judge_context`: in `ParityMode::Off`, `vm.query_interface(context, AI_INTERFACE)` now executes the exact native `QueryInterface` rule for every `Pawn`, every `Controller`, every `ActorComponent`, and every one of the 56 non-`Pawn` classes with `MyWillowMind` (including all 7 `ActionSkill` classes), so the old `for link in ["Controller", "MyWillowMind"]` `NotRead` loop is **completely retired in Off**.

## 4. Residency, template-component, and `Reference` reclassifications (`NotPorted`, zero `NotRead` left)

### 4.1 Complete accounting of all 15 closed `NotRead` sites

- **`crates/ow-vm/src/func_name.rs` (3 of 3 closed):**
  1. `NO_FRAME` (line 52): **retired** — returns `'None'` (`NameId::NONE`).
  2. `STATE_CODE` (line 55): **retired** — returns the running state's own leaf name.
  3. `UNKNOWN` (line 58): **retired** — returns a script error (`VmError::Script`) for a malformed synthetic stack.
- **`crates/ow-combat/src/holds.rs` (12 of 12 closed):**
  1. `mind_ai_component` unloaded mind handle (line 181): **reclassified to `NotPorted`** (lazy-load residency boundary; native `GetAIComponent` never loads).
  2. `mind_ai_component` class-default template component (line 201): **reclassified to `NotPorted`** (port-completeness guard while actor subobject instancing is incomplete; native `GetAIComponent` never checks for templates).
  3. `judge_context` `Pawn` context when not in `ParityMode::Off` (line 305): **reclassified to `NotPorted`** (`Pawn` `IAIInterface` routing is read, and `pawn_interface` rules are intentionally Off-only; `run.rs` does not call `apply_hold_behavior` in `Reference`, so `Reference` gameplay runs are unaffected).
  4. `judge_context` non-`Pawn` context with `Controller` or `MyWillowMind` set (line 326): **retired in `Off`** via the 56-class census and `ActionSkill` `QueryInterface` rule; if `apply_hold_behavior` is invoked directly under `ParityMode::Reference` on such a context, refuse **`NotPorted`** (because Off `QueryInterface` rules are not registered under `Reference`).
  5. `this` component class allowlist (line 360): **retired** via the 5-class `AIComponent` subtree census (`is_child_of` `GearboxFramework.AIComponent`, non-descendant is a script error).
  6. `hold` `HoldMovement` with non-null `Owner` (line 455): **retired** via `Owner` `GetAController` (`Engine.Controller`), `Controller.Pawn`, and zeroing `Velocity` and `Acceleration` to `(0.0, 0.0, 0.0)` with write-free preflight.
  7. `release` non-last removal (line 479): **retired** via order-preserving `TArray::RemoveItem` removal of all matching entries.
  8. `typed_hold_query_off` component class allowlist (line 511): **retired** via the 5-class `AIComponent` subtree census (`is_child_of` `GearboxFramework.AIComponent`, non-descendant is a script error).
  9. `typed_hold_query_off` unloaded/failed/short-slot handle (line 519): **reclassified to `NotPorted`** (load-free residency boundary).
  10. `willow_hold_list_prop` component class allowlist (line 596): **retired** via the 4-class `WillowAIComponent` subtree census (`is_child_of` `WillowGame.WillowAIComponent`, non-descendant is a script error).
  11. `willow_hold_list_prop` unloaded/failed/short-slot handle (line 624): **reclassified to `NotPorted`** (load-free residency boundary).
  12. `release_phase_lock` non-last removal (line 772): **retired** via order-preserving `TArray::RemoveItem` removal of all matching entries.

### 4.2 Write-free preflight, `after_partial_writes`, and `ParityMode::Reference`

- **Single-call atomicity:** `Object.GetFuncName`, `GearboxMind.GetAIComponent`, `<Kind>OnHold`, `PhaseLockOnHold`, `HeadLookOnHold`, `ActionSkill.QueryInterface`, `Hold<Kind>`, `Release<Kind>`, `HoldPhaseLock`, and `ReleasePhaseLock` all complete every validation, residency, and write-permission preflight check before mutating any heap property. None of them leaves partial writes on error or refusal.
- **Multi-context `apply_hold_behavior`:** retains its existing `preflight_hold_contexts` (all contexts judged before any script runs) and `after_partial_writes` wrapping if a script running on context `k` (after context `0` already ran) raises a runtime `NotYet`.
- **`ParityMode::Reference` invariance:** `func_name::register`, `holds::register`, and `pawn_interface::register` continue to bind nothing under `ParityMode::Reference`, and `run.rs` continues to use `hit::ai_interface_for` unchanged under `Reference`.

## 5. Synthetic test plan for the implementer

All tests use synthetic classes and objects (no game data):

1. **`Object.GetFuncName()` (`ow-vm/src/func_name.rs`):**
   - Empty `vm.code.stack`: returns `'None'` (`NameId::NONE`) with zero heap or name-table changes.
   - Innermost frame is state code (`declare_state_code` with path `Toy.ToySkill.ToyState.<state code>`): returns `'ToyState'`.
   - Innermost frame is an ordinary (non-state-code) function spelled `Toy.ToySkill.OtherState.<state code>`: still returns `'<state code>'`.
   - Innermost frame is a state-code frame with a malformed path lacking a parent state segment before `.<state code>`, or an undeclared `FuncId` on `vm.code.stack`: returns a script error (`VmError::Script`) with zero heap or name-table changes.
   - Under `ParityMode::Reference`, `func_name::register` binds nothing.
2. **Hold release order (`holds.rs`):**
   - On `MovementHolds`, `DemigodHolds`, `GodHolds`, `DialogHolds`, and `PhaseLockHolds`: push `[A, B, C]`, release `A` (first) and assert `[B, C]` in exact order; push `D` to `[B, C, D]`, release `C` (middle) and assert `[B, D]` in exact order.
   - Pre-populate duplicate matching entries `[A, B, A, C]`, release `A` and assert `[B, C]` (every matching entry removed, relative order preserved).
   - Release absent pair or `None` tag: exact no-op (zero writes).
3. **`HoldMovement` motion side effect (`holds.rs`):**
   - `Owner` is a `Controller` (or `WillowMind` subclass) with `Controller.Pawn` set (and non-zero `Velocity` / `Acceleration`): newly appended hold appends `(HoldName, Tag)` and sets both `Pawn.Velocity` and `Pawn.Acceleration` to `(0.0, 0.0, 0.0)`.
   - Verify `HoldMovement` reads `Controller.Pawn` (NOT `MyWillowPawn`): on a `WillowMind` where `Pawn` is absent and `MyWillowPawn` is set, `MovementHolds` appends and `MyWillowPawn`'s `Velocity`/`Acceleration` remain untouched.
   - Duplicate `(HoldName, Tag)` on an already-held `MovementHolds`: no-op and `Pawn.Velocity`/`Acceleration` remain untouched!
   - `Owner` absent, or `Owner` is a non-`Controller` `Actor` (such as a `Pawn`), or `Controller.Pawn` is absent: `MovementHolds` appends and no motion property is touched.
   - Preflight failure (unloaded `Owner` or unloaded `Controller.Pawn` returns `NotPorted`; missing or mistyped `Velocity` or `Acceleration` returns a script error): fails **before** mutating `MovementHolds` (zero partial writes).
4. **`AIComponent` / `WillowAIComponent` hierarchy admission (`holds.rs`):**
   - `AIComponent`, `WillowAIComponent`, `WillowAIBlackboardComponent`, `WillowAIDenComponent`, `WillowAIEncounterComponent`, and a synthetic script subclass of `WillowAIComponent` all succeed for all hold natives and queries.
   - Non-`AIComponent` receiver on base hold natives/queries, and `AIComponent` (non-`WillowAIComponent`) receiver on `PhaseLock`/`HeadLook` natives/queries: fail with a script error (not `NotRead`).
5. **`WillowGame.ActionSkill` `QueryInterface` and `judge_context` (`pawn_interface.rs`, `read_only.rs`, `holds.rs`):**
   - `ActionSkill` (and synthetic `LiftActionSkill`) asked for `IAIInterface`: if `ActionSkill` does not declare it and `MyWillowPawn` is set, delegates to `MyWillowPawn` (which delegates to its `Controller`, e.g. `WillowMind` or `WillowPlayerController`); if `MyWillowPawn` is absent, returns none.
   - `ActionSkill` asked for `Engine.IWorldBody` (or a subclass of `IWorldBody`): when `MyWillowPawn` is set, delegates to `MyWillowPawn` ahead of `ActionSkill`'s own declared interfaces (and returns none if `MyWillowPawn` declines, even if `ActionSkill` declares `IWorldBody`); when `MyWillowPawn` is absent, returns `ActionSkill`'s own plain answer.
   - Cross-interface re-entrancy cycle (`MyWillowPawn` asks back to the `ActionSkill`): returns none via `ActionSkill`'s repeat guard on the read-only path.
   - `apply_hold_behavior` in Off on an `ActionSkill` context with `MyWillowMind` set, on a `WillowActionSequencePawn` context with `MyWillowMind` set, and on a `WillowNavigationHandle` context with `MyWillowMind` set: all execute cleanly without `NotRead`.
6. **Residency, template, and `Reference` `NotPorted` assertions:**
   - Unloaded `GearboxMind` in `GetAIComponent`, class-default template `AIComponent` in `GetAIComponent`, unloaded/failed/short-slot components in `typed_hold_query_off` / `willow_hold_list_prop`, and direct `apply_hold_behavior` on a `Pawn` or linked non-`Pawn` under `ParityMode::Reference`: all return **`NotPorted`** (zero `NotRead` remains in `holds.rs` or `func_name.rs`).
   - `holds::register` and `pawn_interface::register` under `ParityMode::Reference` bind nothing.

## 6. Live `bl-sdk` confirmation checks (not yet run)

Every rule in sections 1 through 3 is **UNVERIFIED in the running game**. A dedicated maintainer-approved `bl-sdk` session can confirm them directly without altering saves:

1. **`Object.GetFuncName()`:** call `GetFuncName()` from a script function, from inside a state's body code (expecting the state's leaf name), and from a native/console call outside a script frame (expecting `'None'`).
2. **Hold removal order:** on a live AI's `WillowAIComponent`, add three holds `[A, B, C]` to `DemigodHolds` and `PhaseLockHolds`, release `A`, and inspect the array order (expecting `[B, C]`).
3. **`HoldMovement` motion side effect:** on a moving AI enemy, call `HoldMovement('TestHold', Pawn)` on its `WillowAIComponent` and read `Pawn.Velocity` and `Pawn.Acceleration` immediately (expecting both `(0, 0, 0)`), then call `HoldMovement` again with the same pair while the pawn has non-zero velocity and verify velocity is untouched on the duplicate call.
4. **`ActionSkill.QueryInterface`:** while Maya's `LiftActionSkill` is active, call `QueryInterface` on it for `Engine.IWorldBody` and `GearboxFramework.IAIInterface` and compare against `MyWillowPawn.QueryInterface(...)`.
