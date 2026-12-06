# `holds` and `Object.GetFuncName` remaining `NotRead` gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-HOLDS-AND-FUNC-NAME-GAPS`, decision `2026-12-05-60`. The native rules were read from the game executable with Ghidra (`tools/ghidra/run.ps1 -ReadOnly`, under the machine lock) alongside whole-executable class-hierarchy censuses across all nine cooked script packages (`Core`, `Engine`, `GameFramework`, `GFxUI`, `IpDrv`, `OnlineSubsystemSteamworks`, `AkAudio`, `GearboxFramework`, `WillowGame`), and property layouts were verified against the installed packages (`ow-package` and `tools/ghidra/class_layout.py`). Everything here is written in our own words as behavioral contracts: no decompiler output, pseudo-code, addresses, offsets, bit positions, vtable indices, or listing structure is reproduced here, and all raw outputs remain under ignored `local/analysis/`. **Every behavioral rule below is UNVERIFIED in the running game** until confirmed by the live `bl-sdk` session in section 6.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules in `crates/ow-vm/src/func_name.rs`, `crates/ow-combat/src/holds.rs`, and `crates/ow-combat/src/pawn_interface.rs` (for `WillowGame.ActionSkill`) from this note alone, together with the base rules in [NATIVE_AI_HOLDS.md](NATIVE_AI_HOLDS.md) and [NATIVE_GEARBOXMIND_GETAICOMPONENT.md](NATIVE_GEARBOXMIND_GETAICOMPONENT.md).

**What this note covers.** All 15 listed `NotRead` stops across `crates/ow-vm/src/func_name.rs` (3 sites) and `crates/ow-combat/src/holds.rs` (12 sites) on `origin/main` (`36afe7232`). This branch is docs-only: runtime `NotRead` refusals remain on `main` until an implementer PR lands. Once implemented, zero `NotRead` stops remain in either file; the only remaining `NotYet` refusals are typed `NotPorted` port-architecture guards (unloaded definition handles under load-free reads, class-default template components while actor subobject instancing is incomplete, and Off-only `pawn_interface` routing if `apply_hold_behavior` is invoked directly under `ParityMode::Reference`).

## Summary

| Area / native | Behavioral rule (own words) | What it retires in `ow-vm` / `ow-combat` | Confidence | Status |
|---|---|---|---|---|
| `Core.Object.GetFuncName()` (`ow-vm/src/func_name.rs`) | Reads the active frame's execution node; when no frame is active returns the `'None'` name; otherwise returns the node's own name (function leaf name inside a function, or state leaf name inside state code). An undeclared frame identifier cannot occur natively | Retires all 3 `NotRead` sites (`NO_FRAME` returns `'None'`, `STATE_CODE` returns the state's leaf name, `UNKNOWN` becomes a script error) | high | UNVERIFIED |
| Hold removal order (`ReleaseMovement`, `ReleaseDemigod`, `ReleaseGod`, `ReleaseDialog`, `ReleasePhaseLock`, plus `ReleaseHeadLook` and `ReleaseTarget`) | Removes every entry whose `HoldName` and `Tag` match while preserving the exact relative order of all remaining entries | Retires both non-last removal `NotRead` sites in `holds.rs` (`release` and `release_phase_lock`) | high | UNVERIFIED |
| `AIComponent.HoldMovement` motion side effect | When a new `(HoldName, Tag)` pair is appended and `Owner` is an `Engine.Controller` (or subclass) whose `Controller.Pawn` is set, writes the zero vector `(0.0, 0.0, 0.0)` to `Pawn.Velocity` and `Pawn.Acceleration` | Retires `HoldMovement`'s post-append `NotRead` and replaces it with write-free preflight plus exact zeroing of `Velocity` and `Acceleration` | high | UNVERIFIED |
| `AIComponent` and `WillowAIComponent` subtree hold behaviors | Across all 9 cooked script packages, `AIComponent` has exactly 5 classes (`AIComponent`, `WillowAIComponent`, `WillowAIBlackboardComponent`, `WillowAIDenComponent`, `WillowAIEncounterComponent`); all 5 share identical hold behaviors for `Movement`/`Demigod`/`God`/`Dialog`/`Target`, and all 4 Willow classes share identical behaviors for `PhaseLock`/`HeadLook` | Retires all 3 subclass-allowlist `NotRead` sites in `holds.rs` (`this`, `typed_hold_query_off`, `willow_hold_list_prop`); wrong-class receivers fail with a script error | high | UNVERIFIED |
| Non-`Pawn` contexts with `Controller` or `MyWillowMind` (`ActionSkill` `QueryInterface`) | Across all 9 cooked script packages, `Controller` exists only on `Pawn`; non-`Pawn` `MyWillowMind` exists only on 4 subtrees (56 classes): `WillowAIComponent` (uses `ActorComponent`'s `QueryInterface` rule), `WillowActionSequencePawn` + 42 `Action_*` subclasses (plain `Object` answer), `WillowNavigationHandle` + subclass (plain `Object` answer), and `ActionSkill` + 6 subclasses (delegates to `MyWillowPawn` whenever the asked interface derives from `Engine.IWorldBody` or `Actor`'s plain answer declines) | Registers `WillowGame.ActionSkill`'s `QueryInterface` rule (ordinary + read-only) and retires `judge_context`'s non-`Pawn` `NotRead` loop in Off | high | UNVERIFIED |
| Residency, template-component, and `Reference`-mode boundaries in `holds.rs` | Native `GetAIComponent` and hold queries read resident objects without loading and never check for templates; `Pawn` `IAIInterface` routing is read and intentionally Off-only | Reclassifies all 5 remaining `NotRead` sites in `holds.rs` (`mind_ai_component` unloaded mind and template component, `judge_context` non-`Off` pawn/link guard, and `typed_hold_query_off` / `willow_hold_list_prop` unloaded handles) to `NotPorted` | high | UNVERIFIED |

## 1. `Core.Object.GetFuncName()` (`crates/ow-vm/src/func_name.rs`, UNVERIFIED)

### 1.1 Behavioral contract

Static final native on `Core.Object` taking no arguments and returning a `Name`:

- **Inputs:** the active script call frame's execution node (absent, a function, or a state body).
- **Observable results:**
  - **No active script frame:** returns the `'None'` name (`NameId::NONE`).
  - **Active function frame:** returns that function's leaf name (including for state-scoped functions).
  - **Active state-code frame:** returns the **state's own leaf name** (or, if a class's top-level body executes as state code, that class's leaf name).
  - **Undeclared frame identifier:** cannot occur natively because the frame directly references a resident execution node or null.
- **Side effects and observable ordering constraints:** read-only; zero heap writes and zero name-table mutations on `'None'` or error.

### 1.2 Off contract (retiring all 3 `NotRead` sites)

`func_name::register` remains Off-only and first-wins (`ParityMode::Reference` binds nothing). In `func_name::get_func_name`:

- **Empty script stack (`NO_FRAME`):** return `'None'` (`NameId::NONE`) without mutating the name table or heap.
- **State-code frame (`STATE_CODE`):** when `is_state_code(vm, f)` is true, look up `vm.function(f)` (`<state_path>.<state code>` declared by `ow-vm/src/states.rs`), strip the trailing `.<state code>` suffix, and extract the leaf name of `<state_path>` (after the last `.` or `:`). If the declaration is absent or lacks a non-empty parent segment before `.<state code>`, fail with a script error (zero writes, zero name-table mutations); otherwise find or intern that state leaf name and return it. Preserve the distinction between true state-code frames and ordinary script functions spelled `<state code>` (which keep returning their own leaf name).
- **Undeclared frame `FuncId` (`UNKNOWN`):** if `vm.function(f)` is absent for a `FuncId` on `vm.code.stack`, return a script error (`VmError::Script`, zero writes, zero name-table mutations) rather than `NotRead`.

## 2. Hold list removal order and `HoldMovement` side effect (`crates/ow-combat/src/holds.rs`, UNVERIFIED)

### 2.1 Hold release removal order (`holds.rs:479` and `holds.rs:772`)

Applies identically across `AIComponent.ReleaseMovement`, `ReleaseDemigod`, `ReleaseGod`, `ReleaseDialog`, `ReleaseTarget`, and `WillowAIComponent.ReleasePhaseLock` and `ReleaseHeadLook`:

- **Inputs:** receiver component, the kind's `AIHoldData` array, `HoldName`, and `Tag`.
- **Observable results:**
  - When `Tag` is `None`, or no array entry matches both `HoldName` and `Tag`, exact no-op (zero writes).
  - When one or more entries match both `HoldName` and `Tag`, **every** matching entry is removed and the **exact relative order of all remaining entries is preserved** (never swap-removing with the tail).
- **Side effects and Off contract:** in `holds.rs`, both `release` and `release_phase_lock` retire their non-last `NotRead` checks and perform order-preserving removal of all matching `(HoldName, Tag)` pairs after write-free preflight (receiver admission, residency, array schema, element validation, and write permission).

### 2.2 `AIComponent.HoldMovement` motion side effect (`holds.rs:455`)

- **Inputs:** receiver `AIComponent` (`MovementHolds`, `ActorComponent.Owner`), `HoldName`, `Tag`, and when `Owner` derives from `Engine.Controller`, `Controller.Pawn` (`Velocity`, `Acceleration`).
- **Observable results:**
  - When `Tag` is `None`, or `MovementHolds` already contains an entry matching both `HoldName` and `Tag`: exact no-op (**no append and no motion change**).
  - When `(HoldName, Tag)` is new: appends `(HoldName, Tag)` to `MovementHolds`, and if `Owner` is an `Engine.Controller` (or subclass — across all 329 resolved native `Actor` classes in the nine cooked script packages, all 10 native `Controller` classes return themselves from `GetAController` and every non-`Controller` `Actor` returns null) and base **`Controller.Pawn`** (specifically `Pawn`, **not** `MyWillowPawn`) is non-null, writes the zero vector **`(0.0, 0.0, 0.0)`** (`X = 0.0`, `Y = 0.0`, `Z = 0.0`) to **`Pawn.Velocity`** and **`Pawn.Acceleration`**.
  - When `Owner` is absent, non-`Controller`, or has `Controller.Pawn == None`: `MovementHolds` still appends, and no motion property is written.
- **Side effects and observable ordering constraints (Off write-free preflight):**
  - Before writing `MovementHolds`, preflight every check required by the new-pair path: receiver admission, `MovementHolds` schema/entry/write permission, `Owner` declaration (`VmError::Script` if missing/mistyped) and residency (`NotPorted` if unloaded/failed/short), and when `Owner` derives from `Engine.Controller` (treating an absent `Engine.Controller` class in minimal synthetic worlds as non-controller), `Controller.Pawn` declaration (`VmError::Script` if missing/mistyped), `Pawn` residency (`NotPorted` if unloaded/failed/short), `Velocity` and `Acceleration` vector declarations (`X`, `Y`, `Z` scalar floats), and write permissions on both properties.
  - Only after every preflight check passes, commit the writes in order: `MovementHolds`, then `Pawn.Velocity`, then `Pawn.Acceleration` (no partial writes on error or refusal).

## 3. Complete `AIComponent` subclass census and non-`Pawn` `Behavior_AIHold` contexts (UNVERIFIED)

### 3.1 `AIComponent` and `WillowAIComponent` subtree census (`holds.rs:360`, `511`, and `596`)

Across all nine cooked script packages, the entire `GearboxFramework.AIComponent` subtree consists of **exactly five classes**:

- `GearboxFramework.AIComponent` (native)
- `WillowGame.WillowAIComponent` (native, extends `AIComponent`)
- `WillowGame.WillowAIBlackboardComponent` (native, extends `WillowAIComponent`)
- `WillowGame.WillowAIDenComponent` (native, extends `WillowAIComponent`)
- `WillowGame.WillowAIEncounterComponent` (script-only, extends `WillowAIDenComponent`)

Class-hierarchy comparison across all four native classes confirms:
- All five classes share identical hold behaviors for `Movement`, `Demigod`, `God`, `Dialog`, and `Target` (`Hold*`, `Release*`, `*OnHold`).
- All four `WillowAIComponent` classes share identical hold behaviors for `PhaseLock` (`HoldPhaseLock`, `ReleasePhaseLock`, `PhaseLockOnHold`) and `HeadLook` (`HoldHeadLook`, `ReleaseHeadLook`, `HeadLookOnHold`).

Replace the exact-class allowlist and its `NotRead` refusals in `this`, `typed_hold_query_off`, and `willow_hold_list_prop` with standard class-hierarchy admission (`is_child_of` against `GearboxFramework.AIComponent` for the base four kinds, and `is_child_of` against `WillowGame.WillowAIComponent` for `PhaseLock` and `HeadLook`). A receiver whose class does not derive from the declaring class fails with a script error (`VmError::Script`) rather than `NotRead`.

### 3.2 Non-`Pawn` `Controller` / `MyWillowMind` census and `WillowGame.ActionSkill.QueryInterface` (`holds.rs:326`)

A whole-package scan across all nine cooked script packages for every class declaring or inheriting a property named `Controller` or `MyWillowMind` found:

- **`Controller`** is declared **only** on `Engine.Pawn` (zero non-`Pawn` classes declare or inherit it).
- **`MyWillowMind`** on non-`Pawn` classes appears in **only four subtrees** (56 classes total), whose `QueryInterface` contracts are 100 percent resolved:
  - **`WillowGame.WillowAIComponent` and its 3 subclasses** (`WillowAIBlackboardComponent`, `WillowAIDenComponent`, `WillowAIEncounterComponent`): all 4 inherit `ActorComponent`'s `QueryInterface` behavior.
  - **`WillowGame.WillowActionSequencePawn` and its 42 `Action_*` subclasses** (9 native, 33 script-only): all 43 use plain `Object.QueryInterface` (no override).
  - **`WillowGame.WillowNavigationHandle` and `WillowClientNavigationHandle`**: both use plain `Object.QueryInterface` (no override).
  - **`WillowGame.ActionSkill` and its 6 subclasses** (native `ScorpioActionSkill` plus script-only `BuzzaxeActionSkill`, `DeathtrapActionSkill`, `DualWieldActionSkill`, `ExecuteActionSkill`, and `LiftActionSkill`): all 7 share **`ActionSkill`'s `QueryInterface` override**.

**`WillowGame.ActionSkill.QueryInterface` behavioral contract (UNVERIFIED):**

- **Inputs:** receiver `ActionSkill` `S` (`MyWillowPawn`), requested interface class `I`, and active re-entrancy guard set.
- **Observable results:**
  - **Re-entrancy guard:** if `S` is already answering a `QueryInterface` call through `ActionSkill`'s rule higher on the current call chain, returns `None` immediately (regardless of which interface each call requested).
  - **Own plain answer vs. `MyWillowPawn` delegation:**
    - When `I` does **not** derive from `Engine.IWorldBody` (treating an absent `Engine.IWorldBody` class in a minimal synthetic world as not deriving from it) and `S`'s own `Actor` plain answer (`Object.QueryInterface`) succeeds (`Some(own_answer)`): returns `own_answer` **without reading `MyWillowPawn`**.
    - When `I` derives from `Engine.IWorldBody`, **or** `S`'s own plain answer is `None`:
      - If `MyWillowPawn` is non-null: delegates `QueryInterface(I)` to `MyWillowPawn` and returns `MyWillowPawn`'s answer verbatim (`None` included — overriding `own_answer` even when `MyWillowPawn` declines).
      - If `MyWillowPawn` is absent: returns `own_answer` (`None` when entered on plain-answer decline, or `S` itself if `S` declared `IWorldBody` and has no `MyWillowPawn`).
- **Side effects and observable ordering constraints:**
  - Purely read-only (zero heap writes, zero loads, zero random draws); the per-object repeat guard mark is always cleared on return or error.
  - Unloaded `S` or unloaded `MyWillowPawn` refuses with `NotPorted`; undeclared or non-object `MyWillowPawn` fails with `VmError::Script`.
- **Registration and retiring `holds.rs:326`:**
  - Register `ActionSkill`'s rule on `WillowGame.ActionSkill` (ordinary + read-only) inside `crate::pawn_interface::register` in `ParityMode::Off`, adding `WillowGame.ActionSkill` and `Engine.IWorldBody` to `read_only::SETUP_CLASSES` (`MyWillowPawn` is already in `read_only::SETUP_FIELDS`).
  - In `holds::judge_context` under `ParityMode::Off`, `vm.query_interface(context, AI_INTERFACE)` now covers every `Pawn`, `Controller`, `ActorComponent`, and all 56 non-`Pawn` `MyWillowMind` classes (including all 7 `ActionSkill` classes), retiring the old `for link in ["Controller", "MyWillowMind"]` `NotRead` loop in Off.

## 4. Residency, template-component, and `Reference` reclassifications (`NotPorted`, zero `NotRead` left once implemented)

### 4.1 Complete accounting of all 15 listed `NotRead` sites

- **`crates/ow-vm/src/func_name.rs` (3 of 3):**
  1. `NO_FRAME` (line 52): **retired** — returns `'None'` (`NameId::NONE`).
  2. `STATE_CODE` (line 55): **retired** — returns the running state's own leaf name.
  3. `UNKNOWN` (line 58): **retired** — returns a script error (`VmError::Script`) for a malformed synthetic stack.
- **`crates/ow-combat/src/holds.rs` (12 of 12):**
  1. `mind_ai_component` unloaded mind handle (line 181): **reclassified to `NotPorted`** (lazy-load residency boundary; native `GetAIComponent` never loads).
  2. `mind_ai_component` class-default template component (line 201): **reclassified to `NotPorted`** (port-completeness guard while actor subobject instancing is incomplete; native `GetAIComponent` never checks for templates).
  3. `judge_context` `Pawn` context when not in `ParityMode::Off` (line 305): **reclassified to `NotPorted`** (`Pawn` `IAIInterface` routing is read, and `pawn_interface` rules are intentionally Off-only; `run.rs` does not call `apply_hold_behavior` in `Reference`, so `Reference` gameplay runs are unaffected).
  4. `judge_context` non-`Pawn` context with `Controller` or `MyWillowMind` set (line 326): **retired in `Off`** via the 56-class census and `ActionSkill` `QueryInterface` rule; if `apply_hold_behavior` is invoked directly under `ParityMode::Reference` on such a context, refuse **`NotPorted`** (because Off `QueryInterface` rules are not registered under `Reference`).
  5. `this` component class allowlist (line 360): **retired** via the 5-class `AIComponent` subtree census (`is_child_of` `GearboxFramework.AIComponent`, non-descendant is a script error).
  6. `hold` `HoldMovement` with non-null `Owner` (line 455): **retired** via `Owner` `GetAController` (`Engine.Controller`), `Controller.Pawn`, and zeroing `Velocity` and `Acceleration` to `(0.0, 0.0, 0.0)` with write-free preflight.
  7. `release` non-last removal (line 479): **retired** via order-preserving array removal of all matching entries.
  8. `typed_hold_query_off` component class allowlist (line 511): **retired** via the 5-class `AIComponent` subtree census (`is_child_of` `GearboxFramework.AIComponent`, non-descendant is a script error).
  9. `typed_hold_query_off` unloaded/failed/short-slot handle (line 519): **reclassified to `NotPorted`** (load-free residency boundary).
  10. `willow_hold_list_prop` component class allowlist (line 596): **retired** via the 4-class `WillowAIComponent` subtree census (`is_child_of` `WillowGame.WillowAIComponent`, non-descendant is a script error).
  11. `willow_hold_list_prop` unloaded/failed/short-slot handle (line 624): **reclassified to `NotPorted`** (load-free residency boundary).
  12. `release_phase_lock` non-last removal (line 772): **retired** via order-preserving array removal of all matching entries.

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
   - Duplicate `(HoldName, Tag)` on an already-held `MovementHolds`: no-op and `Pawn.Velocity`/`Acceleration` remain untouched.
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
   - Unloaded `GearboxMind` in `GetAIComponent`, class-default template `AIComponent` in `GetAIComponent`, unloaded/failed/short-slot components in `typed_hold_query_off` / `willow_hold_list_prop`, and direct `apply_hold_behavior` on a `Pawn` or linked non-`Pawn` under `ParityMode::Reference`: all return **`NotPorted`**.
   - `holds::register` and `pawn_interface::register` under `ParityMode::Reference` bind nothing.

## 6. Live `bl-sdk` confirmation checks (not yet run)

Every rule in sections 1 through 3 is **UNVERIFIED in the running game**. A dedicated maintainer-approved `bl-sdk` session can confirm them directly without altering saves:

1. **`Object.GetFuncName()`:** call `GetFuncName()` from a script function, from inside a state's body code (expecting the state's leaf name), and from a native/console call outside a script frame (expecting `'None'`).
2. **Hold removal order:** on a live AI's `WillowAIComponent`, add three holds `[A, B, C]` to `DemigodHolds` and `PhaseLockHolds`, release `A`, and inspect the array order (expecting `[B, C]`).
3. **`HoldMovement` motion side effect:** on a moving AI enemy, call `HoldMovement('TestHold', Pawn)` on its `WillowAIComponent` and read `Pawn.Velocity` and `Pawn.Acceleration` immediately (expecting both `(0, 0, 0)`), then call `HoldMovement` again with the same pair while the pawn has non-zero velocity and verify velocity is untouched on the duplicate call.
4. **`ActionSkill.QueryInterface`:** while Maya's `LiftActionSkill` is active, call `QueryInterface` on it for `Engine.IWorldBody` and `GearboxFramework.IAIInterface` and compare against `MyWillowPawn.QueryInterface(...)`.
