# `class_route` (`GBXDefinition.GetDefinition` and `LoadPlayerPawnDataAsync`) remaining `NotRead` gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-CLASS-ROUTE-GAPS`, decision `2026-12-05-65`. The native rules were read from the game executable with Ghidra (`tools/ghidra/run.ps1 -ReadOnly`, under the machine lock), and cooked function signatures and class hierarchies were verified against the installed packages (`ow-package`). Everything here is written in our own words: no decompiler output, pseudo-code, addresses, offsets, bit positions, vtable indices, or listing structure is reproduced here, and all raw outputs remain under ignored `local/analysis/`. **Every behavioral rule below is UNVERIFIED in the running game** until confirmed by the live `bl-sdk` session in section 5.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules in `crates/ow-world/src/world/class_route.rs` from this note alone, together with the base rules in [NATIVE_PLAYER_CLASS.md](NATIVE_PLAYER_CLASS.md).

**What this note closes.** Every remaining `NotRead` stop in `crates/ow-world/src/world/class_route.rs` (all 11 runtime `not_read` call sites) on `origin/main` (`36afe7232`). After these rules and port-boundary reclassifications land, **zero `NotRead` stops remain in `class_route.rs`**; the only remaining `NotYet` refusals are typed `NotPorted` port-architecture boundaries (asynchronous background package streaming in `LoadPlayerPawnDataAsync`, and any unnameable non-top-level object path).

## Summary

| Native / gap | Native rule (own words) | What it retires in `class_route.rs` | Confidence | Status |
|---|---|---|---|---|
| `GBXDefinition.GetDefinition` class filter | Both the in-memory search (`StaticFindObject` with `ExactClass` false) and the load-by-name (`StaticLoadObject`) filter by **`IsA(DefinitionClass)`** (exact class or any subclass). Unrelated classes are skipped in memory and rejected without loading on disk (returning `None`) | Retires class-filter `NotRead`s (`class_route.rs:158`, `164`, `193`) | high | UNVERIFIED |
| `GBXDefinition.GetDefinition` bare object names (no `.`) | In-memory `StaticFindObject` searches with `ANY_PACKAGE`, matching live objects in any package whose name matches (case-insensitively) and whose class `IsA(DefinitionClass)` (most recently allocated object wins under UE3's hash-chain head insertion). If none is in memory, neither load-by-name nor the retry can load a bare-name `GBXDefinition` from disk, so it returns `None` | Retires bare-name `NotRead` (`class_route.rs:132`) | high | UNVERIFIED |
| `GBXDefinition.GetDefinition` retry fixed text | The retry splits `DefinitionName` on `"."`, takes the package prefix before the first `"."`, calls `LoadPackage` on that package name, and if it loads retries `StaticLoadObject`. Because `DefStore` already indexes all installed packages, when memory and `DefStore` both miss, the retry also misses and returns `None` | Retires both retry `NotRead` sites (`class_route.rs:153`, `180`) | high | UNVERIFIED |
| `WillowPlayerPawnDataManager.LoadPlayerPawnDataAsync` bare paths (no `.`) | Calls `FindAlreadyLoadedObject`, which runs `StaticFindObject` with `InOuter` null (not `ANY_PACKAGE`), so a bare name matches **only** a live top-level object with no `Outer` (such as a package) and never matches an object inside a package. On a miss with no `.`, `LoadPlayerPawnDataAsync` is an exact no-op | Retires bare-path `NotRead` (`class_route.rs:282`) | high | UNVERIFIED |
| `LoadPlayerPawnDataAsync` async miss, `IStreamingDataEvent`, and callback signature | On a dotted-path miss, checks the shipping-false editor flag (`GIsEditor`), then queues an asynchronous package load (`LoadPackageAsync`, appending `_SF` when seek-free loading is enabled and not already present) whose completion callback looks up the loaded `WillowPlayerPawn` and reports via `QueryInterface(GearboxFramework.IStreamingDataEvent)` to `RunStreamingDataEvent(name, object, object, int, float)` (no-op when `QueryInterface` returns none) | Reclassifies async-load miss (`297`) and unnameable non-top-level object path (`239`) to `NotPorted`; retires `IStreamingDataEvent` "no" (`320`) using `Vm::query_interface`; turns bad callback signature (`349`) into `VmError::Script` | high | UNVERIFIED |

## 1. `GBXDefinition.GetDefinition(DefinitionClass, DefinitionName)` (UNVERIFIED)

### 1.1 Native behavior

Static native on `Engine.GBXDefinition` taking `(class DefinitionClass, string DefinitionName)` and returning an `Object` (or `None`):

1. **Null class or empty name:** if `DefinitionClass` is absent (`None`) or `DefinitionName` is empty (case-insensitive comparison against empty string), return `None` immediately.
2. **Step 1 — In-memory lookup (`StaticFindObject` with `ANY_PACKAGE` and `ExactClass` false):**
   - **Class filter:** matches any live, non-pending-kill object whose class **`IsA(DefinitionClass)`** (exact class or any subclass). Objects of unrelated classes (or superclasses of `DefinitionClass`) are simply skipped and never cause an error or abort the scan.
   - **Bare name (no `.`):** searches across all packages regardless of `Outer` for a live object whose leaf name matches `DefinitionName` (case-insensitively) and whose class `IsA(DefinitionClass)`. Because UE3 prepends new objects to the head of its global object-name hash bucket, when multiple live objects match, the **most recently allocated** matching live object wins.
   - **Qualified path (contains `.`):** matches a live object whose full path matches `DefinitionName` (case-insensitively, supporting `.` and `:` separators and optional `Class'...'` wrapper) and whose class `IsA(DefinitionClass)`. Note that a top-level runtime object with no `Outer` has a bare name with no `.` and therefore can never match a dotted path.
3. **Step 2 — Load by name (`StaticLoadObject` with `InOuter` null and `ExactClass` false):**
   - For a **bare name** (no `.`), `StaticLoadObject` with null `InOuter` resolves no outer package and fails immediately without loading anything.
   - For a **qualified path**, loads the object at that path from its package only if it matches **`IsA(DefinitionClass)`** (exact class or any subclass). If no export exists at the path or the export's class does not derive from `DefinitionClass`, nothing matching is returned and execution moves to Step 3.
4. **Step 3 — Package-load retry (`ParseIntoArray(".")` + `LoadPackage` + retry `StaticLoadObject`):**
   - Splits `DefinitionName` on the fixed delimiter **`"."`**, takes the first segment (the package name before the first `"."`), and calls `LoadPackage` on that package name.
   - If `LoadPackage` succeeds, retries `StaticLoadObject` with the same `DefinitionClass` (`ExactClass` false) and `DefinitionName`.
   - If `LoadPackage` fails or the retry still finds no matching `IsA(DefinitionClass)` object, returns **`None`**.

### 1.2 Off contract (retiring all 7 `NotRead` sites in `get_definition` / `checked` / `in_memory`)

- **Null class or empty name:** return `None`.
- **Step 1 (`in_memory`):**
  - Filter candidates by **`vm.space.classes.is_child_of(obj_class, class)`** (exact class or any subclass) so unrelated classes are skipped rather than causing a refusal.
  - **Bare name (no `.`):** scan live instances of `class` (including subclasses) in reverse allocation order (newest first, matching UE3's hash-bucket head insertion) and return the first whose object name matches `DefinitionName` case-insensitively. If none matches, return **`None`** directly (neither Step 2 nor Step 3 can load a bare-name `GBXDefinition` from disk).
  - **Qualified path (contains `.`):** scan live instances of `class` (including subclasses) whose leaf name matches the final segment of `DefinitionName` case-insensitively and whose `Outer` is **present** (skipping top-level objects with no `Outer`, since they have no `.` in their path). Compare `path_name(vm, o)` case-insensitively against `DefinitionName`. If a candidate with a non-`None` `Outer` still causes `path_name` to return `NotYet`, refuse with **`NotPorted`** (replacing `class_route.rs:239`'s `NotRead`).
- **Step 2 and Step 3 (definition-store load, retiring `153`, `158`, `164`, `180`, `193`):**
  - Parse `DefinitionName` as an `ObjectPath`; if it does not parse, return **`None`**.
  - Query `DefStore::holder_class(&mut vm.space, &path)` before loading the export (preserving the #431 invariant that a wrong-class export is never loaded into the heap):
    - If no holder exists (`None`), `DefStore` already indexes all installed packages, so Step 3's package-load retry cannot find one either: return **`None`**.
    - If a holder class exists: determine whether it derives from `class` (`code.super_chain(held)` contains `wanted` when `class` has a `CodeIndex` key, or `space.classes.is_child_of` on the class table when `class` is a synthetic class without a package export).
      - If it does **not** derive from `class`: do **not** load it, and return **`None`**.
      - If it **does** derive from `class`: load via `DefStore::find(&mut vm.space, &path)`; if absent return **`None`**, otherwise verify `vm.space.classes.is_child_of(found_class, class)` and return the object (or **`None`** if it does not derive).

## 2. `WillowPlayerPawnDataManager.LoadPlayerPawnDataAsync(...)` (UNVERIFIED)

### 2.1 Native behavior

Parameters in cooked order: `(string PawnDataPath, Object PlayerContext, Object Payload, Object Instigator, int IntParam, float FloatParam, name CallbackCustomEventName)`. No return value.

1. **Locate first `"."`:** searches `PawnDataPath` for `"."` to separate the optional package prefix before the first `"."`.
2. **In-memory lookup (`FindAlreadyLoadedObject`):** calls `StaticFindObject(UObject::StaticClass(), NULL, PawnDataPath, ExactClass=false)` — crucially with **`InOuter` null** (not `ANY_PACKAGE`):
   - For a **bare name** (no `"."`), `StaticFindObject` with null `InOuter` and `bAnyPackage` false matches **only** a live object whose **`Outer` is null** (a top-level object such as a `UPackage`) with matching case-insensitive name. It never matches an object inside a package.
   - For a **qualified path** (contains `"."`), matches the live loaded object at that full path (any class).
3. **Found in memory (synchronous report):**
   - If `PlayerContext` is set, calls **`PlayerContext.QueryInterface(GearboxFramework.IStreamingDataEvent)`** (native interface query, **not** merely a static class-table `implements` check).
   - If `QueryInterface` returns an answering object `target`, invokes `target.RunStreamingDataEvent(CallbackCustomEventName, Payload, FoundObject, IntParam, FloatParam)` (`Instigator` is not passed; the cooked signature on `GearboxFramework.IStreamingDataEvent.RunStreamingDataEvent` is verified as `(name EventName, Object EventInstigator, Object OtherEventParticipantObject, int IntParam, float FloatParam)`).
   - If `PlayerContext` is absent or `QueryInterface` returns none, **no report is sent** and the call returns cleanly.
4. **Not found in memory, no `"."` (no package part):** does nothing and returns cleanly (no load, no queue, no report).
5. **Not found in memory, with a `"."` (package part present):**
   - Extracts `PackageName` (substring before the first `"."`) and allocates a request carrying all seven arguments (tagged as pawn-data request type).
   - Checks the global editor flag (`GIsEditor`, always `false` in the shipping game `Borderlands2.exe`):
     - Only in the editor (`GIsEditor` true): loads synchronously via `LoadPlayerPawnData(PawnDataPath, PlayerContext)` and invokes `RunStreamingDataEvent` immediately.
     - In the shipping game (`GIsEditor` false): calls `LoadDataPackageAsync(PackageName, Request)`, which appends `"_SF"` when seek-free loading (`GUseSeekFreeLoading`) is enabled and `PackageName` does not already contain `"_SF"`, and queues `UObject::LoadPackageAsync` with a completion callback.
   - When the asynchronous package load later finishes, the completion callback registers the package, strips `"_SF"` for logical package tracking, notifies clients/referencers, looks up the loaded `WillowGame.WillowPlayerPawn` at `PawnDataPath` via `StaticFindObject`, queries `PlayerContext` for `GearboxFramework.IStreamingDataEvent` via `QueryInterface`, and if non-null invokes `RunStreamingDataEvent(CallbackCustomEventName, Payload, LoadedPawn, IntParam, FloatParam)`.

### 2.2 Off contract (closing all 4 `NotRead` sites in `load_async`)

- **Bare path (no `"."`, retiring `class_route.rs:282`):**
  - Search only live objects with **`Outer` absent (`None`)** whose name matches `PawnDataPath` case-insensitively (newest first if multiple).
  - If none matches (the normal case for every pawn archetype path), return immediately with no value (exact no-op).
  - If one matches, proceed to Step 3 (synchronous report).
- **Dotted path not found in memory (`class_route.rs:297`):**
  - Look up in memory via `pawn_data::lookup(vm, me, &path)`.
  - If not found in memory (or `pawn_data::lookup` returns `NotYet`), refuse with **`NotPorted`** (asynchronous background package streaming via `LoadPackageAsync` and deferred completion callbacks is not ported in `ow-world`, rather than unread).
- **`IStreamingDataEvent` dispatch (retiring `class_route.rs:320`):**
  - When `PlayerContext` is absent, return with no value.
  - Resolve `GearboxFramework.IStreamingDataEvent` (script error if undeclared) and call **`vm.query_interface(context, streaming_iface)`** (so both direct implementers and delegating objects such as a `Pawn` delegating to its `WillowPlayerController` follow the native `QueryInterface` rule; any `NotYet` from `query_interface` propagates unchanged).
  - If `query_interface` returns **`None`**, return cleanly with no value (no report sent, retiring the old `NotRead`).
  - If `query_interface` returns an answering object `target`, look up `RunStreamingDataEvent` on `target`'s class and active state (script error if absent) and invoke it on `target`.
- **`RunStreamingDataEvent` parameter shape check (retiring `class_route.rs:349`):**
  - Validate the declared parameter list begins with `(name, object/interface, object/interface, int, float)` (zero-filling any extra optional parameters as before). If the declared parameters do not match, fail with a script error (**`VmError::Script`**) rather than `NotRead`, because the cooked signature is proven and any mismatch is malformed synthetic script metadata.

## 3. Complete accounting of all 11 closed `NotRead` call sites, write-free preflight, and `ParityMode::Reference`

Every `not_read(...)` call site in `crates/ow-world/src/world/class_route.rs` on `origin/main` (`36afe7232`) is accounted for:

1. `get_definition` bare name (`class_route.rs:132`): **retired** (section 1.2).
2. `get_definition` missing `holder_class` retry (`class_route.rs:153`): **retired** — returns `None` (section 1.2).
3. `get_definition` requested class absent from `CodeIndex` (`class_route.rs:158`): **retired** — uses class-table `is_child_of` check, returning `None` on mismatch (section 1.2).
4. `get_definition` held export class mismatch (`class_route.rs:164`): **retired** — `IsA` subclass check; loads subclasses, returns `None` without loading for unrelated classes (section 1.2).
5. `get_definition` `DefStore::find` miss / unparseable path retry (`class_route.rs:180`): **retired** — returns `None` (section 1.2).
6. `checked` found object class mismatch (`class_route.rs:193`): **retired** — `IsA` subclass check (`is_child_of`), skipping unrelated objects in `in_memory` (section 1.2).
7. `in_memory` unnameable candidate (`class_route.rs:239`): **retired / reclassified** — top-level objects with absent `Outer` are skipped for dotted paths; any remaining unnameable non-top-level `path_name` refusal is **`NotPorted`** (section 1.2).
8. `load_async` bare path with no `"."` (`class_route.rs:282`): **retired** — top-level (absent `Outer`) lookup, else exact no-op (section 2.2).
9. `load_async` dotted path not in memory (`class_route.rs:297`): **reclassified to `NotPorted`** — async background package streaming not ported (section 2.2).
10. `load_async` context not implementing `IStreamingDataEvent` (`class_route.rs:320`): **retired** — uses `Vm::query_interface`; `None` is a clean no-op (section 2.2).
11. `load_async` `RunStreamingDataEvent` signature mismatch (`class_route.rs:349`): **retired** — returns `VmError::Script` (section 2.2).

**Write-free preflight and `after_partial_writes`:**
- `GetDefinition` checks `holder_class` (`IsA`) before calling `DefStore::find`, so a wrong-class or missing export never mutates the heap or loads stray definitions.
- `LoadPlayerPawnDataAsync` performs all argument checks, in-memory lookup, `QueryInterface(IStreamingDataEvent)`, and `RunStreamingDataEvent` method and parameter checks before calling `RunStreamingDataEvent`, so every error or `NotPorted` refusal occurs before any script write (`after_partial_writes` does not apply to either native's preflight).

**`ParityMode::Reference` invariance:** `class_route::register` remains unbound in `ParityMode::Reference` (unchanged).

## 4. Synthetic test plan for the implementer

All tests use synthetic classes and objects (no game data):

1. **`GBXDefinition.GetDefinition`:**
   - Exact class match and **subclass** (`IsA`) match both in memory and via `DefStore::find` succeed and return the object.
   - Unrelated class in memory at the requested path is skipped (does not refuse), and an unrelated export on disk returns `None` **without** loading that export into the heap.
   - Bare name (no `"."`): finds a live `IsA(DefinitionClass)` object in any package (newest wins when two live objects share the bare name, skipping unrelated classes); returns `None` when no live `IsA` object matches (never loads from disk).
   - Missing dotted path (not in memory and not in `DefStore`) and unparseable dotted path return `None` (no `NotRead`).
   - Top-level runtime object with absent `Outer` sharing the leaf name of a dotted path does not block the lookup or refuse.
   - Requested synthetic class with no `CodeIndex` package export still checks `is_child_of` cleanly and returns `None` on mismatch without loading.
2. **`WillowPlayerPawnDataManager.LoadPlayerPawnDataAsync`:**
   - Bare path (no `"."`) with no live top-level (absent `Outer`) object: exact no-op (returns `None`, zero loads, zero callbacks); with a live top-level (absent `Outer`) object matching the bare name: delivers the synchronous callback.
   - Bare path matching a packaged object (non-`None` `Outer`): does **not** match and is an exact no-op.
   - Dotted path not in memory: returns **`NotPorted`** (not `NotRead`), zero writes.
   - Dotted path found in memory:
     - `PlayerContext` implementing `IStreamingDataEvent`: calls `RunStreamingDataEvent(event, payload, found, int_param, float_param)` on `PlayerContext`.
     - `PlayerContext` delegating `IStreamingDataEvent` via `QueryInterface` (e.g. a `Pawn` whose `Controller` implements `IStreamingDataEvent`): invokes `RunStreamingDataEvent` on the answering controller!
     - `PlayerContext` whose `QueryInterface(IStreamingDataEvent)` returns `None`: clean no-op (zero callbacks, no `NotRead`).
     - `RunStreamingDataEvent` declared with wrong parameter kinds: returns `VmError::Script` (zero calls).
3. **`ParityMode::Reference`:** neither native is bound under `Reference`.

## 5. Live `bl-sdk` confirmation checks (not yet run)

Every rule in sections 1 and 2 is **UNVERIFIED in the running game**. A dedicated maintainer-approved `bl-sdk` session can confirm them directly without altering saves:

1. **`GBXDefinition.GetDefinition`:** call `GetDefinition(class'GBXDefinition', "GD_Siren.Character.CharClass_Siren")` (superclass `IsA` check), `GetDefinition(class'PlayerClassDefinition', "CharClass_Siren")` (bare-name in-memory lookup), `GetDefinition(class'WeaponTypeDefinition', "GD_Siren.Character.CharClass_Siren")` (unrelated class returns `None`), and `GetDefinition(class'PlayerClassDefinition', "NonExistent.Pkg.Obj")` (missing returns `None`).
2. **`LoadPlayerPawnDataAsync`:** invoke with a bare object name of an already-loaded packaged pawn archetype (expecting no-op), and with a loaded full path and a `PlayerContext` that does not implement `IStreamingDataEvent` (expecting no callback and no error).
