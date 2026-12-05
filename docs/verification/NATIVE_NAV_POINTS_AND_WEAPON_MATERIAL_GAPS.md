# `WorldInfo.AllNavigationPoints` and `WillowWeapon.BuildWeaponMaterial` remaining `NotRead` gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-NAV-POINTS-AND-WEAPON-MATERIAL-GAPS`, decision `2026-12-05-70`. The
native rules were read from `Borderlands2.exe` locally with the project's Ghidra tooling (`tools/ghidra/run.ps1
-ReadOnly`, under the machine lock) alongside a nine-package class and property census (`research/native_count.py` and
`tools/ghidra/class_layout.py` across `Core`, `Engine`, `GameFramework`, `GearboxFramework`, `WillowGame`, `GFxUI`,
`IpDrv`, `OnlineSubsystemSteamworks`, and `AkAudio`). Everything here is written in our own words: no decompiler
output, pseudo-code, addresses, offsets, bit positions, vtable indices, or listing structure is reproduced here, and
all raw outputs remain under ignored `local/analysis/`. **Every behavioral rule below is UNVERIFIED in the running
game** until confirmed by the live `bl-sdk` session in section 5.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules in
`crates/ow-world/src/world/nav_points.rs` and `crates/ow-inventory/src/equip/weapon_material.rs` from this note alone,
building on [NATIVE_MAP_LOAD.md](NATIVE_MAP_LOAD.md) section 5, [NATIVE_WEAPON_VISUALS.md](NATIVE_WEAPON_VISUALS.md)
section 1, and [NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md](NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md) section 3.

**What this note closes.** Every remaining `NotRead` stop in both files on `origin/main` (`36afe7232`):

- `crates/ow-world/src/world/nav_points.rs`: **all 7 `NotRead` sites closed** (`NONE_BASE`, `LOOP`, `UNPLACED` heap
  and placement checks, `NOT_A_POINT`, `DELETED`, and `UNREACHED`). After these rules land, **zero `NotRead` stops
  remain in `nav_points.rs`** (the only `NotYet` possible is a typed `NotPorted` lazy-load/stand-in residency guard on
  an unloaded list node).
- `crates/ow-inventory/src/equip/weapon_material.rs`: **all 8 `NotRead` sites closed** (`NOT_LOADED`, `class_not_ready`
  on both `MaterialClass` and the family class, `NO_WEAPON`, `MESH_MATERIAL`, `NO_CLASS`, `outside_family`, and
  `VECTOR_SETTER`). After these rules land, **zero `NotRead` stops remain in `weapon_material.rs`** (the only
  remaining `NotYet` stops are typed `NotPorted` residency and class/CDO readiness guards, plus an unported non-skeletal
  `MeshComponent` fallback guard if a synthetic caller bypasses the `SkeletalMeshComponent` parameter type).
- `ParityMode::Reference` remains unbound for both natives.

## Summary

| File / native | Sites closed | Native rule (own words) | New Off behavior | Confidence | Status |
|---|---|---|---|---|---|
| `nav_points.rs` — `WorldInfo.AllNavigationPoints` (`83`) | `NONE_BASE` | When `BaseClass` is `None` or equals `Engine.NavigationPoint`, the iterator takes its unfiltered fast path and yields every entry in `WorldInfo.NavigationPointList` in order. | **Implemented:** `BaseClass == None` yields every entry in `WorldInfo.NavigationPointList`. | high | UNVERIFIED |
| `nav_points.rs` (`110`, `113`, `117`) | `LOOP`, dangling `UNPLACED`, `NOT_A_POINT` | The iterator walks `WorldInfo.NavigationPointList` -> `nextNavigationPoint` with no cycle guard and relies on UE3's static `NavigationPoint` object-property invariant (dangling handles, cycles, and non-`NavigationPoint` entries are corrupt data). | **`VmError::Script`** (data error, write-free before yielding anything; cursor unchanged). Unloaded/short list entry -> **`NotPorted`**. | high | UNVERIFIED |
| `nav_points.rs` (`120`, `123`, `133`) | `UNPLACED` (not in `Actors`), `DELETED`, `UNREACHED` | The iterator never inspects `Level.Actors`, never checks `bDeleteMe` / `bPendingDelete` / pending-kill, and never scans for placed points outside `NavigationPointList` (real levels such as `Sanctuary_Dynamic` legitimately place `NavigationPoint` subclasses outside the saved chain; `NATIVE_MAP_LOAD.md` section 5.1). | **Removed checks:** walk only `WorldInfo.NavigationPointList` -> `nextNavigationPoint`, yielding matching entries regardless of `Actors` membership or deletion flags. | high | UNVERIFIED |
| `weapon_material.rs` — `WillowWeapon.BuildWeaponMaterial` (`79`, `122`, `179`) | `NOT_LOADED`, `class_not_ready` (2 sites) | `BuildWeaponMaterial` performs zero lazy package or class loads from disk; all inputs and classes are already resident in memory. | Reclassify residency and class/CDO readiness guards to **`NotPorted`** (strictly write-free and load-free). | high | UNVERIFIED |
| `weapon_material.rs` (`151`) | `NO_WEAPON` | `BuildWeaponMaterial` maps only C++ `INVALID_OBJECT` (`-1`) to the transient package, **not** script `None` (`0`). With `Weapon == None`, `StaticAllocateObject` sees null `Outer` for a non-`Package` class, logs `"NotPackaged"`, and returns null, so `BuildWeaponMaterial` returns `None` with no allocation. | **Implemented:** after validating `WeaponTypeDefinition`, `parent` reads, and non-null `MaterialClass`, return `None` with zero writes and zero allocations. | high | UNVERIFIED |
| `weapon_material.rs` (`167`) | `MESH_MATERIAL` | `FallbackMeshComp` is typed as `SkeletalMeshComponent` (`WillowGame.upk`) and calls `GetMaterial(0)`. Every concrete `SkeletalMeshComponent` subclass across all nine packages shares `SkeletalMeshComponent.GetMaterial(0)` (`Mesh.Materials[0]`, else `Mesh.SkeletalMesh.Materials[0]`, else `None`). | **Implemented:** resolve slot 0 via `SkeletalMeshComponent.GetMaterial(0)` (`NotPorted` if mesh/skeletal-mesh unloaded or non-skeletal synthetic mesh). | high | UNVERIFIED |
| `weapon_material.rs` (`176`) | `NO_CLASS` | `BuildWeaponMaterial` passes `WeaponTypeDefinition.MaterialClass` unchecked to `StaticConstructObject`, which immediately dereferences it (null-pointer crash on `None`). | **`VmError::Script`** (invalid weapon type definition; zero writes, zero allocations). | high | UNVERIFIED |
| `weapon_material.rs` (`184`) | `outside_family` | `WillowInventoryDefinition.MaterialClass` has `MetaClass = Engine.MaterialInstance`. Across all nine packages, the `MaterialInstance` subtree has only 3 classes: abstract `Engine.MaterialInstance` (`StaticAllocateObject` logs `"Abstract"` and returns null in a game session -> `None`), `Engine.MaterialInstanceConstant`, and `Engine.MaterialInstanceTimeVarying`. | **Implemented for all 3 classes:** non-`MaterialInstance` -> `VmError::Script`; abstract class (`Engine.MaterialInstance`) -> return `None` with zero writes; `MaterialInstanceConstant`, `MaterialInstanceTimeVarying`, and hypothetical concrete base subclasses all supported. | high | UNVERIFIED |
| `weapon_material.rs` (`217`) | `VECTOR_SETTER` | The part loop calls `WillowInventoryPartDefinition.ApplyMaterialParameters` (shared by every part class), which only calls `SetVectorParameterValue` for each entry of `MaterialVectorParameterValues` in slot and array order. `SetVectorParameterValue` is read for all 3 `MaterialInstance` classes. | **Implemented:** fold all 9 non-name part slots' `MaterialVectorParameterValues` onto the constructed instance's `VectorParameterValues` in exact slot and entry order (atomic write-free preflight before creation). | high | UNVERIFIED |

## 1. `WorldInfo.AllNavigationPoints(BaseClass, out N)` (closes all 7 `NotRead` sites in `nav_points.rs`, UNVERIFIED)

### 1.1 Native behavior

`WorldInfo.AllNavigationPoints(class<NavigationPoint> BaseClass, out NavigationPoint N)` walks the receiver's
`WorldInfo.NavigationPointList` linked list directly via `NavigationPoint.nextNavigationPoint`:

1. Read `cur = this.NavigationPointList`. If `cur` is null, skip the loop immediately (zero iterations; the out cursor
   receives no non-null yield).
2. **Unfiltered fast path (`BaseClass == None` OR `BaseClass == Engine.NavigationPoint`):**
   - While `cur` is non-null: assign `out N := cur`, advance `cur := cur.nextNavigationPoint` **before** executing the
     loop body, and run the loop body.
   - When the walk ends cleanly (without `break`), clear `out N := None`.
3. **Filtered path (`BaseClass != None` AND `BaseClass != Engine.NavigationPoint`):**
   - Repeatedly clear `out N := None`, then scan forward along `cur := cur.nextNavigationPoint` until finding an entry
     satisfying `cur.IsA(BaseClass)` (exact class or any subclass).
   - When found, assign `out N := cur`, advance `cur := cur.nextNavigationPoint` **before** running the loop body, and
     run the loop body. When `cur` reaches null without finding a match, exit the loop with `out N == None`.
4. **What the native iterator explicitly does NOT check:**
   - It **never** checks `bDeleteMe`, `bPendingDelete`, or the pending-kill object flag (`DELETED` is visited if still
     linked in `NavigationPointList`).
   - It **never** checks membership in `Level.Actors` (`UNPLACED` live heap entries linked in `NavigationPointList` are
     visited).
   - It **never** scans `Level.Actors` for unlinked `NavigationPoint`s (`UNREACHED`): as already established in
     [NATIVE_MAP_LOAD.md](NATIVE_MAP_LOAD.md) section 5.1, `WorldInfo.NavigationPointList` holds only the levels'
     spliced saved navigation chains (`NavListStart..NavListEnd`), and real game levels legitimately place
     `NavigationPoint` subclasses (such as `Sanctuary_Dynamic`'s `WillowAIMoveNode`s) outside the chain.
   - It has **no cycle guard** (`LOOP`) and performs **no `IsA(NavigationPoint)` check** (`NOT_A_POINT`) because
     `WorldInfo.NavigationPointList` and `NavigationPoint.nextNavigationPoint` are statically typed as `ObjectProperty`
     of `Engine.NavigationPoint` (`Engine.upk`) and maintained as an acyclic singly-linked list by the engine.

*Snapshot caveat:* `ow-vm`'s `IteratorResult` collects the yielded list up front before the loop body executes,
whereas the native iterator advances `cur = cur.nextNavigationPoint` one step ahead of the body. The two agree on
every caller that does not rewrite `nextNavigationPoint` on later nodes inside the loop body (including `FindPlayerStart`
and `ChoosePlayerStart`).

### 1.2 Off contract for `crates/ow-world/src/world/nav_points.rs`

1. Validate `c.this` (`VmError::Script` if missing) and `BaseClass` (a class value or `None`; any other kind is
   `VmError::Script`).
2. **Remove the `Actors` service dependency and `placed` parameter checks** (or ignore `placed` in the public helper if
   its signature is kept for callers): `AllNavigationPoints` does not consult `Actors` at all.
3. Walk `cur = world_info.NavigationPointList` along `nextNavigationPoint` (requiring `NavigationPointList` on
   `world_info` and `nextNavigationPoint` on each visited node to be declared object properties; missing or wrong kind
   is `VmError::Script`):
   - **Cycle (`LOOP`):** track visited `ObjRef`s in a `DetSet`; if `cur` was already visited, return `VmError::Script`
     (corrupt cyclic `NavigationPointList`) before yielding any items.
   - **Dangling handle (`!space.heap.contains(o)`):** return `VmError::Script` (dangling reference in
     `NavigationPointList`) before yielding any items.
   - **Unloaded/failed/short node:** if `cur` is an unloaded/failed `DefStore` handle or a short stand-in, return
     **`NotPorted`** (lazy-load/residency boundary, write-free) before yielding any items.
   - **Wrong class (`NOT_A_POINT`):** if `Engine.NavigationPoint` is loaded and `!is_child_of(class, nav)` (or if the
     node does not descend from `Engine.NavigationPoint`), return `VmError::Script` (corrupt non-`NavigationPoint` entry
     in `NavigationPointList`) before yielding any items.
   - **Do NOT refuse or skip on `destroyed`, `bDeleteMe`, or `bPendingDelete` (`DELETED`):** keep the entry in the
     walk, matching the native iterator.
   - **Do NOT refuse or skip when absent from `Actors` (`UNPLACED`), and do NOT scan `Actors` for `UNREACHED`.**
4. **Class filter (`NONE_BASE` retired):**
   - If `base` is `None`, yield **every** collected entry in list order.
   - If `base` is `Some(base_class)`, yield every collected entry whose class satisfies `is_child_of(class, base_class)`
     in list order.
5. `ParityMode::Reference` remains unbound.

*Note on existing unit tests:* `crates/ow-world/src/world/nav_points_tests.rs` previously asserted `NotRead` for all
six open cases (`NONE_BASE`, `DELETED`, `LOOP`, `NOT_A_POINT`, `UNPLACED`, `UNREACHED`). Update those tests to match
section 1.2: `None` `BaseClass` yields all points; `bDeleteMe` / `bPendingDelete` entries are yielded; unplaced entries
in `NavigationPointList` are yielded; placed points not in `NavigationPointList` are ignored (not refused); and cyclic,
dangling, or non-`NavigationPoint` list entries return `VmError::Script` before the body runs or cursor changes.

## 2. `WillowWeapon.BuildWeaponMaterial` nine-package class and declaration census

From the installed cooked script packages (`Engine.upk`, `GearboxFramework.upk`, `WillowGame.upk`, and the other six
script packages):

- **`WillowWeapon.BuildWeaponMaterial` signature (`WillowGame.upk`):**
  - `MaterialOwner`: `ObjectProperty` (`Engine.Actor`)
  - `FallbackMeshComp`: `ComponentProperty` (`Engine.SkeletalMeshComponent`)
  - `InDefinitionData`: `StructProperty` (`WillowGame.WillowWeapon.WeaponDefinitionData`)
  - `ReturnValue`: `ObjectProperty` (`Engine.MaterialInstance`)
- **`WillowInventoryDefinition.MaterialClass` (`Engine.upk`):** `ClassProperty` with `MetaClass = Engine.MaterialInstance`.
- **Complete `Engine.MaterialInterface` subtree (6 classes total across all 9 packages):**
  - `Engine.MaterialInterface`
    - `Engine.Material` -> `Engine.DecalMaterial`
    - **`Engine.MaterialInstance`** (marked abstract in the executable)
      - **`Engine.MaterialInstanceConstant`** (zero subclasses)
      - **`Engine.MaterialInstanceTimeVarying`** (zero subclasses)
- **Complete `Engine.SkeletalMeshComponent` subtree (8 classes across all 9 packages):**
  - `Engine.SkeletalMeshComponent`
  - `GearboxFramework.GearboxSkeletalMeshComponent`
  - `WillowGame.CustomSkeletalMeshComponent`
  - `WillowGame.GearLikenessMeshComponent`
  - `WillowGame.WillowPreviewComponent` (and its 3 subclasses `PerchPreviewComponent`, `PhysicsJumpPreviewComponent`,
    `WillowPopulationPointPreviewComponent`)
  All concrete subclasses inherit the **exact same** `SkeletalMeshComponent.GetMaterial` native virtual.
- **Complete `Engine.WillowInventoryPartDefinition` subtree (12 classes):**
  `WillowInventoryPartDefinition`, `WeaponPartDefinition`, `WeaponNamePartDefinition`, `ItemPartDefinition`, and its
  eight equipable/usable/mission subclasses all share the **exact same** `ApplyMaterialParameters` native virtual.

## 3. `WillowWeapon.BuildWeaponMaterial` native behavior (closes all 8 `NotRead` sites in `weapon_material.rs`, UNVERIFIED)

In exact execution order:

1. **Null weapon type:** if `InDefinitionData.WeaponTypeDefinition` is null, return `None` immediately without reading
   any other field or allocating anything.
2. **Parent material selection (`MESH_MATERIAL`):**
   - If `InDefinitionData.MaterialPartDefinition` is non-null and its `Material` property is non-null, `parent` is that
     material.
   - Otherwise, if `FallbackMeshComp` is non-null, `parent` is `FallbackMeshComp.GetMaterial(0)`. On every
     `SkeletalMeshComponent` subclass (section 2), `GetMaterial(0)` returns `FallbackMeshComp.Materials[0]` when
     present and non-null, else `FallbackMeshComp.SkeletalMesh.Materials[0]` when `SkeletalMesh` is non-null and slot 0
     is present and non-null, else `None` (identical to [NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md](NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md)
     section 3.1).
   - Otherwise `parent` is `None`.
3. **Material class (`NO_CLASS`):** read `MatClass = WeaponTypeDefinition.MaterialClass`. The native does **not** check
   for null before calling `StaticConstructObject`; a null `MatClass` causes an immediate null-pointer dereference crash
   inside `StaticConstructObject`.
4. **Outer resolution (`NO_WEAPON`) and `StaticConstructObject` / `StaticAllocateObject`:**
   - The native checks whether `MaterialOwner` equals the C++ sentinel `INVALID_OBJECT` (`-1`) and, only in that C++
     case, substitutes the transient package. When UnrealScript passes `None` (`0`), `MaterialOwner` stays null (`0`).
   - `StaticConstructObject` invokes `StaticAllocateObject(MatClass, MaterialOwner, NAME_None, 0, NULL, GError, ...)`.
   - Inside `StaticAllocateObject`:
     - **Abstract class (e.g., `Engine.MaterialInstance` itself) in a non-editor session:** when `MatClass` carries the
       abstract class flag (`CLASS_Abstract`) and neither `RF_ClassDefaultObject` nor `GIsEditor` is set, it logs the
       `"Abstract"` error and **returns null** with no allocation.
     - **Null `Outer` (`Weapon == None`) for any non-`Package` class:** when `InOuter` is null and `MatClass` is not
       `Core.Package`, it logs the `"NotPackaged"` error and **returns null** with no allocation.
   - When `StaticConstructObject` returns null, `BuildWeaponMaterial` skips `SetParent` and the part loop and **returns
     `None`** with zero objects created and zero writes.
5. **Setting `Parent` (`SetParent`, all 3 `MaterialInstance` classes):**
   - `Engine.MaterialInstanceConstant`: if `Parent != parent`, writes `Parent := parent` and triggers a render update
     (no-op when equal; [NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md](NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md) section 3.2).
   - `Engine.MaterialInstanceTimeVarying`: identical — if `Parent != parent`, writes `Parent := parent` and triggers a
     render update (no-op when equal).
   - Base `Engine.MaterialInstance` (if inherited by a concrete subclass): writes `Parent := parent` unconditionally.
6. **Applying part parameters (`VECTOR_SETTER`, all 3 `MaterialInstance` classes):**
   - Walks the 9 non-name part slots of `WeaponDefinitionData` in order (`Body`, `Grip`, `Barrel`, `Sight`, `Stock`,
     `Elemental`, `Accessory1`, `Accessory2`, `Material`), skipping null slots and skipping `PrefixPartDefinition` and
     `TitlePartDefinition`.
   - For each non-null part, invokes `WillowInventoryPartDefinition.ApplyMaterialParameters(instance)`, which iterates
     `part.MaterialVectorParameterValues` in index order and calls
     `instance.SetVectorParameterValue(entry.ParameterName, entry.ParameterValue)` with the stored `LinearColor`
     unchanged. No scalar or texture parameters are touched.
   - **`SetVectorParameterValue(ParameterName, LinearColor)` across the entire `MaterialInstance` subtree:**
     - **`Engine.MaterialInstanceConstant`:** finds the first entry in `VectorParameterValues` (`VectorParameterValue`)
       whose `ParameterName` matches (name and number equal). If found and any of `R`, `G`, `B`, `A` differs (exact
       single-precision float compare), overwrites those four floats and triggers a render update. If not found, appends
       a new entry with `ParameterName`, `ParameterValue`, and zeroed `ExpressionGUID`, and triggers a render update
       ([NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md](NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md) section 3.4).
     - **`Engine.MaterialInstanceTimeVarying`:** finds the first entry in `VectorParameterValues`
       (`VectorParameterValueOverTime`) whose `ParameterName` matches (name and number equal).
       - If **not found**, appends a new `VectorParameterValueOverTime` entry initialized with:
         - `ExpressionGUID`: all zeros;
         - `StartTime`: `-1.0`;
         - `ParameterName`: the given name;
         - `bLoop`: `false`;
         - `bAutoActivate`: `true`;
         - `CycleTime`: `1.0`;
         - `bNormalizeTime`: `false`;
         - `OffsetTime`: `0.0`;
         - `bOffsetFromEnd`: `false`;
         - `ParameterValue`: the given `LinearColor` `(R, G, B, A)`;
         - `ParameterValueCurve`: empty (`Points` empty, `InterpMethod` 0);
         and triggers a render update.
       - If **found** and any of `R`, `G`, `B`, `A` differs (exact single-precision float compare), overwrites
         `ParameterValue` `(R, G, B, A)` and triggers a render update.
     - **Base `Engine.MaterialInstance` (if inherited by a concrete subclass):** empty no-op (writes nothing).
7. Returns the constructed `MaterialInstance`.

## 4. Off contract for `crates/ow-inventory/src/equip/weapon_material.rs`

Every check runs **write-free and load-free** before object construction. No refusal or data error may write to the
heap, draw RNG, trigger a `DefStore` load, trigger a class-code load, or intern a name.

### 4.1 Preflight order

1. **Arguments:** extract `weapon` (`Object` / `None`), `mesh` (`Object` / `None`), and `data` (`WeaponDefinitionData`
   struct); wrong argument types are `VmError::Script`.
2. **`WeaponTypeDefinition`:** read `data.WeaponTypeDefinition`. If `None`, return `None` immediately (zero writes,
   zero further reads).
3. **Weapon-type residency:** require `weapon_type` resident (`NotPorted` if unloaded, failed-load, or short stand-in;
   reclassifies `NOT_LOADED` from `NotRead` to `NotPorted`).
4. **Parent material (`MESH_MATERIAL` retired):**
   - If `data.MaterialPartDefinition` is `Some(part)`: require `part` resident (`NotPorted` if unloaded), read
     `part.Material` (`VmError::Script` if missing or not an object property).
   - If `material` is `Some(m)`: require `m` resident (`NotPorted` if unloaded); `parent = Some(m)`.
   - Else if `mesh` is `Some(mesh_comp)`:
     - require `mesh_comp` resident (`NotPorted` if unloaded);
     - check `mesh_comp`'s class against `Engine.SkeletalMeshComponent` (by loaded class chain; if `mesh_comp` is not a
       `SkeletalMeshComponent` subclass, refuse with `NotPorted` for unported non-skeletal `MeshComponent` fallback if
       it derives from `MeshComponent`, or `VmError::Script` if not a `MeshComponent`);
     - resolve `parent` via the exact `SkeletalMeshComponent.GetMaterial(0)` rule (`Materials[0]` if non-None, else
       resident `SkeletalMesh.Materials[0]` if non-None, else `None`; an unloaded `SkeletalMesh` or unloaded resulting
       material is `NotPorted`; missing or mistyped `Materials`/`SkeletalMesh` declarations are `VmError::Script`).
   - Else: `parent = None`.
5. **`MaterialClass` (`NO_CLASS` and `outside_family` retired):**
   - Read `weapon_type.MaterialClass` (must be a `ClassProperty`, else `VmError::Script`).
   - If `None`: return **`VmError::Script`** (invalid weapon type definition; native dereferences null class).
   - Require `class` layout defined and class code loaded (`ready(vm, class, false)` -> **`NotPorted`** if not ready,
     reclassifying `class_not_ready` from `NotRead` to `NotPorted`).
   - Require `Engine.MaterialInstance` ready (`NotPorted` if not ready). Verify `is_child_of(class, material_instance)`;
     if not, return **`VmError::Script`** (violates `MaterialClass`'s `MetaClass = Engine.MaterialInstance`).
   - **Abstract class check:** if `class` is `Engine.MaterialInstance` itself (or carries the abstract class flag in a
     game session), return **`None`** immediately (zero objects created, zero writes; matches `StaticAllocateObject`
     returning null on `"Abstract"`).
   - **Null weapon check (`NO_WEAPON` retired):** if `weapon` is `None`, return **`None`** immediately (zero objects
     created, zero writes; matches `StaticAllocateObject` returning null on `"NotPackaged"`).
   - Require `class`'s default object already built in the heap (`ready(vm, class, true)` -> **`NotPorted`** if CDO not
     built yet).
   - Determine the material instance kind from `class`'s loaded super chain (without loading any cold class):
     - `Constant` if `class` derives from `Engine.MaterialInstanceConstant` (or its path matches);
     - `TimeVarying` if `class` derives from `Engine.MaterialInstanceTimeVarying`;
     - `Base` otherwise (concrete subclass inheriting `Engine.MaterialInstance` directly).
   - Validate `Parent` property on `class` (scalar `ObjectProperty` accepting `parent`, else `VmError::Script`).
6. **Part vector parameters (`VECTOR_SETTER` retired):**
   - Walk the 9 non-name part slots in `WEAPON_PART_FIELDS` order (`Body`, `Grip`, `Barrel`, `Sight`, `Stock`,
     `Elemental`, `Accessory1`, `Accessory2`, `Material`), skipping `None` slots (and never reading `Prefix` or `Title`).
   - For each non-null `part`:
     - require `part` resident (`NotPorted` if unloaded);
     - read `part.MaterialVectorParameterValues` and validate it is an array of structs containing `Name`
       `ParameterName` and `LinearColor` struct `ParameterValue` with float fields `R`, `G`, `B`, `A`
       (`VmError::Script` if missing or wrongly typed);
     - collect each `(ParameterName, [R, G, B, A])` in slot and array order.
   - If the collected parameter list is non-empty and the instance kind is `Constant` or `TimeVarying`:
     - validate `VectorParameterValues` and its entry struct layout on `class` (`Constant`: `ParameterName`,
       `ParameterValue { R, G, B, A }`, `ExpressionGUID`; `TimeVarying`: those plus `StartTime`, `bLoop`,
       `bAutoActivate`, `CycleTime`, `bNormalizeTime`, `OffsetTime`, `bOffsetFromEnd`, `ParameterValueCurve`;
       `VmError::Script` if missing or wrongly typed);
     - starting from the resident CDO's `VectorParameterValues` array, fold every collected `(ParameterName, LinearColor)`
       in order using section 3 step 6's exact rule for `Constant` or `TimeVarying` (note: later entries with the same
       `ParameterName` overwrite earlier ones via exact float compare);
     - dry-run `heap.check_value` on the resulting planned `VectorParameterValues` array against `class`'s declaration
       (`VmError::Script` on mismatch).
   - If the instance kind is `Base`, no `VectorParameterValues` write is planned (`MaterialInstance.SetVectorParameterValue`
     is a no-op).

### 4.2 Commit and `after_partial_writes`

Only after every preflight check passes:

1. Record entry write/draw/load/class-load counters (`marks(vm)`).
2. Construct the new instance from `class`'s default object with `outer = Some(weapon)`.
3. Write `Parent := parent` (for `Constant` and `TimeVarying`, skip writing if the CDO's `Parent` already equals
   `parent`, matching `SetParent`; for `Base`, always write `Parent`).
4. If the preflight produced a modified `VectorParameterValues` array, write `VectorParameterValues`.
5. Return the constructed instance. Any error after `marks(vm)` has moved is wrapped with
   `ow_world::pools::after_partial_writes`.
6. `ParityMode::Reference` remains unbound.

*Note on existing unit tests:* `crates/ow-inventory/src/equip/weapon_material_tests.rs` previously used a toy
`VectorParameterValue` whose `ParameterValue` was a bare `Float` instead of a `LinearColor { R, G, B, A }` struct, and
asserted `NotRead` on `NOT_LOADED`, `class_not_ready`, `NO_WEAPON`, `MESH_MATERIAL`, `NO_CLASS`, `outside_family`, and
`VECTOR_SETTER`. Update those fixtures and assertions to match section 4.1 (including `LinearColor` in the toy package,
`NotPorted` for lazy/cold readiness guards, `None` for `Weapon == None` and abstract `MaterialInstance`, `VmError::Script`
for `MaterialClass == None` and non-`MaterialInstance` classes, `GetMaterial(0)` fallback for `Mesh`, and full
`VectorParameterValues` application for both `MaterialInstanceConstant` and `MaterialInstanceTimeVarying`).

## 5. Live checks that would confirm these rules (`bl-sdk`, none run, no session granted)

1. **`AllNavigationPoints` with `BaseClass == None`:** run a `foreach WorldInfo.AllNavigationPoints(None, N)` in
   Sanctuary and verify it yields the exact same sequence as `AllNavigationPoints(class'NavigationPoint', N)` and does
   not include unlinked `WillowAIMoveNode` actors.
2. **`AllNavigationPoints` with a pending-delete entry:** link or mark a `NavigationPoint` `bPendingDelete` / `bDeleteMe`
   while still in `NavigationPointList` and confirm whether the iterator still yields it.
3. **`BuildWeaponMaterial` with `Weapon == None`:** call `WillowWeapon.BuildWeaponMaterial(None, FirstPersonMesh, Data)`
   and confirm it returns `None` without allocating an instance.
4. **`BuildWeaponMaterial` fallback mesh material and elemental vector parameters:** call `BuildWeaponMaterial` with an
   empty `MaterialPartDefinition` and a populated `FirstPersonMesh` to verify slot-0 fallback, and with an elemental
   weapon part carrying `p_EmissiveColor` to verify `VectorParameterValues` on the returned `MaterialInstanceConstant`
   (and on a `MaterialInstanceTimeVarying` `MaterialClass`, confirming `StartTime = -1.0`, `bAutoActivate = true`,
   `CycleTime = 1.0`).
