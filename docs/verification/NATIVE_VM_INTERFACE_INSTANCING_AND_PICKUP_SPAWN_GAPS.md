# Native notes: read-only `QueryInterface`, spawn subobject instancing, and L5 pickup-spawn gaps

AI-assisted (Antigravity). Lane `ANALYST-VM-INTERFACE-INSTANCING-AND-PICKUP-SPAWN-GAPS` (decision `2026-12-05-102`),
the analyst half of the clean room: **another lane implements this note.** Raw analysis output stays under ignored
`local/analysis/vm_inst_l5_gaps/`. Written in our own words as behaviour only: no decompiler or disassembler output,
pseudo-code, addresses, byte offsets, table indices, or listing structure.

**Verification status:** **every binary-derived rule in this document is `UNVERIFIED` in the running game** until
confirmed with a live `bl-sdk` session (section 5). All `crates/...:LINE` citations are verified against `origin/main`
(`67c36a1af`).

## 0. Complete disposition map of every `NotRead` stop

This note audits and closes **every remaining runtime `NotRead` stop** across all three target files on `origin/main`
(`67c36a1af`), leaving **zero** remaining `NotRead` stops in any of the three files:

- `crates/ow-vm/src/interface_read_only.rs` (2 literal `NotRead` return sites; 5 `NotRead` mentions including doc comments)
- `crates/ow-world/src/actors/instancing.rs` (2 `NotRead` helper functions at lines 444 and 448, invoked from 10 call sites)
- `crates/ow-combat/src/l5_pickup_spawn.rs` (3 literal `NotRead` return sites; 4 `NotRead` mentions including doc comments)

### 0.1 `crates/ow-vm/src/interface_read_only.rs` (2 literal return sites)

| Line | Site | Current `NotRead` | New disposition | Section / replacement rule |
|---:|---|---|---|---|
| 111 | `plain_interface_read_only` | Interface-table entry on class chain not resolved at set-up | **CLOSED -> `NotPorted` (VM setup / residency)** | Section 1.1: Native `Object.QueryInterface` and interface-table lookup walk resident class interface arrays in memory with zero lazy package loads; an unresolved `CodeIndex` entry is a Rust VM set-up/residency boundary, not unread native behaviour. |
| 192 | `refuse_unloaded` (called at lines 50 and 141) | Unloaded receiver stand-in asked `QueryInterface` | **CLOSED -> `NotPorted` (host residency)** | Section 1.2: Native `QueryInterface` runs only on resident objects with zero lazy loads; refusing an unloaded stand-in in the read-only path is a pure host residency boundary. |

### 0.2 `crates/ow-world/src/actors/instancing.rs` (10 call sites via helpers at lines 444 and 448)

| Line | Site | Current `NotRead` | New disposition | Section / replacement rule |
|---:|---|---|---|---|
| 169 | `plan_components_tracked` (`not_yet`, line 444) | Template component stand-in whose properties are not loaded (short slot count after `ensure_loaded`) | **CLOSED -> `NotPorted` (host residency)** | Section 2.1: Native object construction reads resident template properties directly with no half-loaded stand-in state; pure host loader/residency boundary. |
| 229 | `stand_ins` (`not_yet_inherited`, line 448) | Inherited component stand-in resolves to another export under `IdentityPolicy` | **CLOSED -> `NotPorted` (host package store)** | Section 2.1: Pure Rust `DefStore` cross-file identity collision boundary, not unread native behaviour. |
| 237 | `stand_ins` (`not_yet_inherited`, line 448) | Inherited component stand-in is not owned by the template | **CLOSED -> `NotPorted` (host package store)** | Section 2.1: Pure Rust `DefStore` export-resolution boundary. |
| 244 | `stand_ins` (`not_yet_inherited`, line 448) | Inherited component stand-in is not a `Core.Component` subclass | **CLOSED (exact native rule)** | Section 2.2: Component-instancing pass runs exclusively on component properties (and arrays/structs carrying the component property flag `524288`), whose declared type is `Core.Component` or a subclass; a non-component export in a component slot is invalid schema data (script data error), not `NotRead`. |
| 294 | `Judge.slots` (`not_yet`, line 444) | Reference back to `template` itself (or its `Default__` export) | **CLOSED (exact native rule)** | Section 2.3: Non-delegate references to `template` stay pointing to `template` (never replaced by `NewActor`, because the outer-chain check starts at `Outer` and does not match `template` itself); by contrast, a delegate property whose target object is a class default object matching `NewActor`'s class or superclass IS re-pointed to `NewActor`. |
| 311 | `Judge.slots` (`not_yet`, line 444) | Sub-object of `template` that is not a `Core.Component` | **CLOSED (exact property-flag rule)** | Section 2.4: Non-component sub-objects are instanced during property copy if and only if the declaring object property carries property flag `4194304` (constructor-link / instanced sub-object bit, already parsed in `PropertyDecl.flags`); plain object properties without bit `4194304` copy the reference unchanged (shared). |
| 319 | `Judge.slots` (`not_yet`, line 444) | Sub-object nested inside one of `template`'s components | **CLOSED (exact recursive rule)** | Section 2.5: Component instancing tests whether the referenced object's outer chain reaches `template` at any depth, resolves the copy's `Outer` through the instancing graph's source-to-destination map (so a child of `CompA` gets `Outer = CopyOfCompA`), and recursively instances the copy's own properties and subobjects using the same graph. |
| 326 | `Judge.slots` (`not_yet_inherited`, line 448) | Sub-object nested inside an inherited parent-CDO component | **CLOSED (exact native rule)** | Section 2.5 and 2.6: Once the inherited parent-CDO component resolves to the template's own sub-object, nested components and flag-`4194304` sub-objects inside it instance recursively outered to the copied parent component; objects outside `template`'s outer chain with no template stand-in remain shared. |
| 340 | `Judge.slots` (`not_yet_inherited`, line 448) | Parent-CDO component with more than one template sub-object sharing that archetype | **CLOSED (exact name-match rule)** | Section 2.6: Disambiguate multiple template sub-objects sharing a parent-CDO archetype by exact object name match (`subobject.name == reference.name`); if a synthetic fixture still has no unique match, refuse as `NotPorted` / ambiguous export data rather than `NotRead`. |
| 347 | `Judge.slots` (`not_yet_inherited`, line 448) | Parent-CDO component with no sub-object of `template` made from it | **CLOSED (exact native rule)** | Section 2.6: At spawn time, if a component reference's outer chain does not reach `template` (and its immediate outer is not `NewActor`'s archetype), the instancing graph leaves the reference unchanged (shared) rather than creating a copy or refusing. |

### 0.3 `crates/ow-combat/src/l5_pickup_spawn.rs` (3 literal return sites)

| Line | Site | Current `NotRead` | New disposition | Section / replacement rule |
|---:|---|---|---|---|
| 260 | `resident` helper (shared by all 19 natives) | Unloaded, failed, or short object handle | **CLOSED -> `NotPorted` (host residency)** | Section 3.1: Verified zero lazy package loads across all 19 natives in `l5_pickup_spawn.rs`; pre-write refusal on non-resident handles is a pure host residency boundary (`NotPorted`). |
| 531 | `get_unique_id` (`UNKNOWN_INVENTORY_SUBCLASS`) | `WillowInventory` subclass other than `WillowWeapon`, `WillowItem`, or exact `Engine.WillowInventory` | **CLOSED (complete 15-class census)** | Section 3.2: Complete 15-class `Engine.WillowInventory` census across all 9 script packages and executable class tables confirms `Engine.Weapon` is the sole remaining class and shares `Engine.WillowInventory`'s stub returning `0`; all 4 `WillowWeapon` classes and all 9 `WillowItem` classes return `DefinitionData.UniqueId`. |
| 1094 | `notify_weapon_bone_control` (`WEAPON_BONE_CONTROL_NON_EMPTY`) | Non-empty `WillowWeapon.WeaponPartBoneControllers` | **CLOSED (complete 3-class `IWeaponBoneController` census + all 4 actions)** | Section 3.3: Complete 9-package census finds only 3 classes implementing `IWeaponBoneController` (`WillowSkelControlLerpSingleBone`, `WillowSkelControl_RotateFlapFromFiring`, `WillowSkelControl_RotateWeaponBoneFromFiring`). All 4 action slots (`0..=3`) and the shared `SkelControlBase.ControlName` matcher are completely decoded across all 3 classes. |

---

## 1. `crates/ow-vm/src/interface_read_only.rs`

### 1.1 Unresolved interface-table entry (`plain_interface_read_only`, line 111)

Static inspection of `Object.QueryInterface` and its internal interface-table lookup in `Borderlands2.exe` confirms
(`UNVERIFIED` in game):

- **Inputs:** receiver `Object` and target `InterfaceClass`.
- **Observable results:**
  - If the receiver is already on the active re-entrancy guard list, returns `None` immediately.
  - Requires `InterfaceClass` to be non-`None`, an interface class, and not the base `Core.Interface` class itself;
    otherwise returns `None`.
  - For a non-native interface, checks whether the receiver's class derives from `InterfaceClass` and returns the receiver
    on match (else `None`).
  - For a native interface, walks the receiver's class chain up through superclasses and scans each class's resident
    `Interfaces` table in memory, returning the receiver's interface view if any listed interface class equals or
    derives from `InterfaceClass` (else `None`).
- **Side effects and observable ordering constraints:** performs **zero** package loads, lazy class loads, or table
  resolutions during `QueryInterface`; in the running game, every class's `Interfaces` array holds resident class
  references populated when the package was loaded.
- **Implementer action:** refusing an unresolved `CodeIndex` entry at line 111 is purely a **VM/host setup & residency
  boundary** (the harness did not pre-resolve the interface table with `resolve_interface_tables`), not unread native
  behaviour. Reclassify line 111 from `NotRead` to `NotPorted` (and update doc comments at lines 6, 80).

### 1.2 Unloaded receiver stand-in (`refuse_unloaded`, line 192; called at lines 50 and 141)

Because native `QueryInterface` operates exclusively on resident heap objects and never triggers lazy loads, refusing a
deferred or failed stand-in object in `refuse_unloaded` (line 192) is purely a **host residency boundary**. Reclassify
line 192 from `NotRead` to `NotPorted` (and update doc comments at lines 9, 123, 187).

---

## 2. `crates/ow-world/src/actors/instancing.rs`

Static inspection of `Actor.Spawn` and runtime object construction, property copying, component instancing, and the
object-instancing graph in `Borderlands2.exe`, cross-checked against cooked property flags in `Engine.upk` and
`WillowGame.upk`, settles **all 10 `NotRead` call sites** in `instancing.rs` (`UNVERIFIED` in game).

### 2.1 Host residency and package-store identity boundaries (lines 169, 229, 237)

- **Line 169 (short/unloaded component stand-in after `ensure_loaded`):** native object construction reads resident
  properties directly and has no concept of a slotless stand-in; this is a pure **host residency/loader boundary
  (`NotPorted`)**.
- **Lines 229 and 237 (inherited stand-in resolves to another file under `IdentityPolicy` or has another outer):** pure
  Rust **`DefStore` / package-store identity boundaries (`NotPorted`)**, not unread native behaviour.

### 2.2 Two-pass native instancing behavioral contract and property flags (line 244)

- **Inputs:** template object `Template` (an archetype or class default object), newly allocated runtime actor
  `NewActor`, the actor class's property declarations and cooked property flags (`PropertyDecl.flags`), and an
  object-instancing map seeded with `Template -> NewActor`.
- **Observable results:**
  - **Property-copy pass (Pass 1):** copies template property values into `NewActor` (skipping transient and
    duplicate-transient fields when copying from an archetype), then deep-copies properties carrying cooked property
    flag **`4194304`** (bit 22, constructor-link / instanced sub-object bit):
    - **`ObjectProperty`:** constructs a fresh sub-object copy only when property flag **`4194304`** is set on the
      property (section 2.4); otherwise copies the reference unchanged.
    - **`DelegateProperty`:** re-points class-default delegate targets to `NewActor` (section 2.3).
    - **`ArrayProperty` and `StructProperty`:** recurse into elements/fields only when the inner/struct property carries
      flag `4194304`.
  - **Component-instancing pass (Pass 2, skipped when constructing a class default object):** resolves component
    references across the class's instanced-component properties:
    - **Plain `Property`, `ObjectProperty`, `InterfaceProperty`, and `DelegateProperty`:** no-op in Pass 2.
    - **`ComponentProperty`:** skipped when native-only property flag **`4096`** (bit 12) is set; for each non-`None`
      component value, resolves or creates the instanced copy through the instancing map (sections 2.5 and 2.6).
    - **`ArrayProperty`:** skipped when flag `4096` is set; recurses over elements **only when its inner element
      property carries property flag `524288`** (bit 19, component property bit — confirmed in cooked `Engine.upk` and
      `WillowGame.upk` on `Actor.Components`, `Actor.AllComponents`, `Pawn.Mesh`, `Actor.CollisionComponent`,
      `WillowWeapon.ThirdPersonMesh`, and `WeaponPartDefinition.FirstPersonParticle`, and absent on plain object/struct
      arrays such as `WillowWeapon.WeaponPartBoneControllers`).
    - **`StructProperty`:** skipped when flag `4096` is set; recurses into the struct's own component-instancing fields.
- **Side effects and observable ordering constraints:**
  - Sub-object instancing is active when the class declares instanced properties; the instancing map maps `Template ->
    NewActor` before either pass runs.
  - Pass 1 (property copy, flag-`4194304` sub-objects, and CDO delegate re-pointing) completes before Pass 2 (component
    instancing).
- **Consequence for line 244 (non-component export in a component slot):** Pass 2 operates strictly on `ComponentProperty`
  fields (whose declared class is `Core.Component` or a subclass). An inherited stand-in that is not a `Core.Component`
  subclass cannot legally occupy a component slot — treat as invalid schema/export data (script data error), not `NotRead`.

### 2.3 References back to `template` itself (line 294)

The executable settles both non-delegate and delegate self-references completely (`UNVERIFIED` in game):

1. **Non-delegate references (`ObjectProperty`, `ComponentProperty`, `InterfaceProperty`):**
   - On an `ObjectProperty` without flag `4194304`, Pass 1 copies the pointer verbatim and Pass 2 is a no-op.
   - On a `ComponentProperty`, the instancing graph's ownership test checks whether the referenced object is **strictly
     inside** `Template` (walking `Outer` starting from `ref.Outer`, never comparing `ref == Template` itself) or has
     `ref.Outer == NewActor.Archetype`. Neither holds when `ref == Template`, so the graph returns "do not replace" and
     **the reference stays pointing to `Template`** (it does NOT become `NewActor`).
2. **Delegate references (`DelegateProperty`):**
   - When `Delegate.Object` is non-None and has the class-default-object flag (`Default__<Class>`):
     - if `NewActor` is an instance of `Delegate.Object`'s class, **`Delegate.Object` is re-pointed to `NewActor`**;
     - else if the sub-object root is an instance of that class, it is re-pointed to the sub-object root;
     - else if the instancing graph maps `Delegate.Object` to a destination object, it is re-pointed to that destination;
     - otherwise `Delegate.Object` is left unchanged.
   - When `Delegate.Object` is not a class default object (e.g., an ordinary archetype or another actor), `Delegate.Object`
     is left unchanged (except for copied components re-pointed through the component-instancing swap).

**Proposed Off answer (closing line 294):** stop refusing references back to `template`! Leave non-delegate references
to `template` unchanged, and re-point any delegate whose target is a class default object matching `NewActor`'s class
chain to `NewActor` (matching Pass 1).

### 2.4 Non-component sub-objects of `template` (line 311)

`instancing.rs` previously refused non-component sub-objects because the instancing property flags were unidentified.
Both binary inspection and cooked `Engine.upk`/`WillowGame.upk` verification now identify the exact property flag
(`UNVERIFIED` in game):

- **Property flag `4194304` (bit 22 of `PropertyDecl.flags`, constructor-link / instanced sub-object bit):**
  - On a plain `ObjectProperty`, **`PropertyDecl.flags` having bit `4194304` set** is the exact gate that causes Pass 1
    (`ObjectProperty` copy) to construct a fresh sub-object copy outered to `NewActor` (recursively constructing the
    sub-object with the same instancing map and source template).
  - On a plain `ObjectProperty` **without** bit `4194304` set, Pass 1 copies the reference verbatim and Pass 2 is a
    no-op, so the reference stays **shared** (no copy made, no refusal!).
  - *(Note on cooked flags: `ComponentProperty` fields carry bit `524288` (component property bit) and bit `8`
    (export-object bit) rather than bit `4194304`, and are handled by Pass 2; `ArrayProperty` of components carries both
    `4194304` for the array itself and `524288` on its inner `ComponentProperty`.)*

**Proposed Off answer (closing line 311):** inspect the declaring property's `PropertyDecl.flags` (already decoded by
`ow-package` / `ow-object`) during slot traversal:

- If a non-component sub-object of `template` is referenced by a field **without** bit `4194304` on the `ObjectProperty`
  (or inner `ObjectProperty` of an array/struct): **leave it shared** (no copy, no refusal).
- If it IS referenced by an `ObjectProperty` **with** bit `4194304` set: include it in the instancing plan and copy it
  outered to `NewActor` (recursing into its slots with the same instancing graph), matching Pass 1!

### 2.5 Nested sub-objects inside `template`'s components (lines 319 and 326)

Static inspection of sub-object instancing lookup confirms nested instancing is handled directly by the instancing map
(`UNVERIFIED` in game):

- **Inputs:** referenced sub-object template (`SubobjectTemplate`), actor template `Template`, destination actor
  `NewActor`, and the shared source-to-destination instancing map.
- **Observable results:**
  - **Eligibility:** an object referenced from a `ComponentProperty` (or `ArrayProperty` / `StructProperty` containing a
    component property) is instanced whenever its `Outer` chain reaches `Template` at **any depth** (not only depth 1!),
    or when its immediate `Outer` equals `NewActor`'s archetype.
  - **Deduplication:** each source template object (`SubobjectTemplate`) maps to a single created copy (`NewCopy`), so
    multiple references to the same nested sub-object resolve to the same copy.
  - **Outer placement:** `NewCopy.Outer` is the instancing map's destination for `SubobjectTemplate.Outer` (`NewActor` for
    a direct component with `Outer == Template`; `CopyOfParentComp` for a nested sub-object with `Outer == ParentComp`).
  - **Missing template slot cleanup:** when a `ComponentProperty` has no template value (null or `None` at that field)
    and `CurrentValue.Outer` lies in `NewActor`'s archetype chain while `CurrentValue.Outer != NewActor`, the slot is
    cleared to `None`.
- **Side effects and observable ordering constraints:** each parent copy is registered (`ParentComp -> CopyOfParentComp`)
  in the instancing map before recursively running Pass 1 and Pass 2 on `NewCopy` so nested children find their copied
  outer.

**Proposed Off answer (closing lines 319 and 326):**

- Extend `Plan` so each planned copy records its parent outer (either `NewActor` or an earlier planned copy in the
  discovery queue — since `plan_components` already discovers parents before scanning their slots, topological order is
  automatic!).
- Copy nested components (and flag-`4194304` nested sub-objects) with `Outer = copy_of_parent`, then re-point all
  references across `NewActor` and every copy in `pairs` using the unified swap table.
- For nested sub-objects reached via an inherited parent-CDO component: once the parent-CDO component resolves to
  `template`'s own stand-in sub-object (section 2.6), its nested children are inside `template`'s outer chain and are
  copied by the exact same recursive rule; any object strictly outside `template`'s outer chain with no template
  stand-in stays shared (section 2.6).

### 2.6 Inherited parent-CDO components (lines 340 and 347)

Static inspection of sub-object instancing lookup and package-load post-load instancing settles both remaining
inherited-component stops (`UNVERIFIED` in game):

1. **No template sub-object exists for a parent-CDO component (line 347):**
   - At spawn time, sub-object instancing checks whether `CurrentValue` lies inside `Template`'s outer chain or has
     `CurrentValue.Outer == NewActor.Archetype`.
   - When `Template` is a child CDO or archetype and a slot still points directly to `ParentCDO.Comp0` (whose `Outer` is
     `ParentCDO`, NOT `Template`, and NOT inside `Template`'s outer chain), that test evaluates **false** and instancing
     **leaves the reference unchanged (shared)**!
   - *(When spawning directly from `ParentCDO` itself, `Template == ParentCDO`, so `Comp0.Outer == Template` and it is
     instanced normally as a direct component of `Template`.)*
   - **Proposed Off answer (closing line 347):** when a slot references a component of another CDO and `template` has no
     sub-object for it, **leave the reference unchanged (shared)** instead of refusing with `NotRead`.
2. **Multiple template sub-objects share one parent-CDO archetype (line 340):**
   - In the engine, the instancing map keys copies by exact template object identity, and when a cooked child export
     omits an inherited component slot, UE3 identifies the child's matching sub-object by **object name** within
     `Template`'s outer scope, not by archetype alone.
   - **Proposed Off answer (closing line 340):** when `own_archetypes` yields more than one sub-object of `template`
     sharing `reference`'s archetype export, filter those candidates by exact object name (`candidate.name ==
     reference.name`). If that produces a unique match, use it; if a synthetic fixture still has duplicate same-named
     sub-objects or zero name matches, refuse as `NotPorted` (ambiguous package export), never `NotRead`.

---

## 3. `crates/ow-combat/src/l5_pickup_spawn.rs`

### 3.1 Host residency boundary (`resident`, line 260)

Static inspection across all 19 natives bound in `crates/ow-combat/src/l5_pickup_spawn.rs` confirms **zero lazy package
loads** on any path (`UNVERIFIED` in game):

- `WillowLeviathanService.RecordItemSpawnedEventForAllPlayers` / `ForPlayer` (telemetry), `WillowInventory.GetUniqueID`,
  `RecentDropList.Add` / `Contains`, `SkeletalMeshComponent.GetSocketWorldLocationAndRotation`, `Actor.SpawnForMap` /
  `ISpawnActor.SpawnForMap`, `CylinderComponent.SetCylinderSize`, `Actor.DetachComponent`,
  `ActorComponent.DetachFromAny`, `SkeletalMeshComponent.DetachComponent`, `WillowWeapon.NotifyWeaponBoneControl`,
  `WillowWeapon.PreRemoveNotify`, `WillowWeapon.SetViewDistanceScaleWeaponZoomFactor`, `WillowPickup.InitializeRBPhysics`,
  and `WillowPickup.DestroyPickupParticles` all read resident in-memory object pointers directly.
- Therefore, `resident` at line 260 is a pure **host residency boundary (`NotPorted`)**, not unread native behaviour.
  Reclassify line 260 from `NotRead` to `NotPorted` (and update the module doc comment at line 10).

### 3.2 `WillowInventory.GetUniqueID`: complete 15-class census (`UNKNOWN_INVENTORY_SUBCLASS`, line 531)

A complete hierarchy census across all 9 installed script packages (`Core.upk`, `Engine.upk`, `GameFramework.upk`,
`GFxUI.upk`, `AkAudio.upk`, `IpDrv.upk`, `OnlineSubsystemSteamworks.upk`, `GearboxFramework.upk`, `WillowGame.upk`)
and a sweep of the `GetUniqueID` virtual slot across all 15 primary class tables in `Borderlands2.exe` confirms **only
three native implementations** (`UNVERIFIED` in game):

| Native implementation group | Exact classes in installed packages (15 total) | Native behaviour (`UNVERIFIED` in game) |
|---|---|---|
| Base stub (`Engine.WillowInventory`) | `Engine.WillowInventory`, **`Engine.Weapon`** | Logs a pure-virtual warning for `WillowInventory.GetUniqueID` and returns **`0`**. Reads no properties. |
| `WillowWeapon` family | `WillowGame.WillowWeapon`, `WillowGame.WillowBuzzaxeWeapon`, `WillowGame.WillowTurretWeapon`, `WillowGame.WillowVehicleWeapon` | Returns `DefinitionData.UniqueId` (scalar int on `WeaponDefinitionData`). |
| `WillowItem` family | `WillowGame.WillowItem`, `WillowGame.WillowEquipAbleItem`, `WillowGame.WillowArtifact`, `WillowGame.WillowClassMod`, `WillowGame.WillowGrenadeMod`, `WillowGame.WillowShield`, `WillowGame.WillowUsableItem`, `WillowGame.WillowMissionItem`, `WillowGame.WillowUsableCustomizationItem` | Returns `DefinitionData.UniqueId` (scalar int on `ItemDefinitionData`). |

**Proposed Off answer (closing line 531):**

- Admit **`Engine.Weapon`** alongside `Engine.WillowInventory` in the `0`-returning base branch (covering 100% of all 15
  installed `Engine.WillowInventory` classes).
- Any unexpected synthetic native subclass of `Engine.WillowInventory` outside the 15-class census is an unsupported
  synthetic schema case (`NotPorted` or script data error), never `NotRead`.

### 3.3 `WillowWeapon.NotifyWeaponBoneControl`: complete 3-class `IWeaponBoneController` census (`WEAPON_BONE_CONTROL_NON_EMPTY`, line 1094)

A complete scan of all 9 installed script packages finds **exactly three classes** implementing
`WillowGame.IWeaponBoneController` (all subclasses of `Engine.SkelControlSingleBone`):

1. `WillowGame.WillowSkelControlLerpSingleBone`
2. `WillowGame.WillowSkelControl_RotateFlapFromFiring`
3. `WillowGame.WillowSkelControl_RotateWeaponBoneFromFiring`

Static inspection of `WillowWeapon.NotifyWeaponBoneControl(name BoneControlName, byte Action, optional byte Filter =
255)` and every interface method on all three classes in `Borderlands2.exe` settles the full behaviour with zero unread
paths (`UNVERIFIED` in game):

#### A. Behavioral contract (`WillowWeapon.NotifyWeaponBoneControl`)

- **Inputs:** receiver `WillowWeapon` (holding `WeaponPartBoneControllers`, an array of
  `WillowWeapon.WeaponBoneControllerInstance { BoneController, BoneControlType, SourcePartType }`, plus `FireInterval`
  for `Action == 0` on `WillowSkelControlLerpSingleBone`), `BoneControlName` (`name`), `Action` (`byte`), and optional
  `Filter` (`byte`, defaulting to `255` / signed `-1` when omitted).
- **Observable results (filtering and per-class dispatch):**
  - Entries with `BoneController == None` are skipped.
  - When `Filter != 255`, entries with `entry.SourcePartType != Filter` are skipped *(filter compares against
    `SourcePartType`, confirmed by struct layout)*.
  - When `BoneControlName != None`, entries whose controller's `SkelControlBase.ControlName` (returned by the interface
    name getter on all three classes) does not equal `BoneControlName` (exact `Name` comparison) are skipped.
  - Every remaining matching entry executes the class-specific action below:

| `Action` | `WillowSkelControlLerpSingleBone` | `WillowSkelControl_RotateFlapFromFiring` | `WillowSkelControl_RotateWeaponBoneFromFiring` |
|---:|---|---|---|
| `0` | Reads `Weapon.FireInterval` (float attribute on `Engine.Weapon`). Let `inc = IncrementSize` (float). Updates `DestinationRotation`: `Pitch = StartRotation.Pitch + trunc_i16(RotationExtent.Pitch * inc)`, `Yaw = StartRotation.Yaw + trunc_i16(RotationExtent.Yaw * inc)`, `Roll = StartRotation.Roll + trunc_i16(RotationExtent.Roll * inc)` (each product computed in single-precision float, converted to signed 32-bit int, truncated to signed 16-bit int, sign-extended back to 32-bit int). Sets `RemainingRotations = abs(inc)`. Sets `CurrentRotationRate = RotationRate`; if `bAdjustRotationRateByFireInterval` is true and `FireInterval > 0.0`, overwrites `CurrentRotationRate = RotationRate / FireInterval`. | Empty no-op (writes nothing). | Empty no-op (writes nothing). |
| `1` | Empty no-op (writes nothing). | Resets `BlendPercent = 0.0`, `BlendPercentRate = 0.0`, `BlendPercentRateDelay = 0.0`, and `BoneRotation = (0, 0, 0)` (`SkelControlSingleBone.BoneRotation`). | Resets `BlendPercent = 0.0`, `BlendPercentRate = 0.0`, `BlendPercentRateDelay = 0.0`, and `BoneRotation = (0, 0, 0)` (`SkelControlSingleBone.BoneRotation`). |
| `2` | Empty no-op (writes nothing). | Sets `bPaused = true`. | Sets `bPaused = true`. |
| `3` | Empty no-op (writes nothing). | Sets `bPaused = false`. | Sets `bPaused = false`. |
| `>= 4` | Empty no-op (writes nothing). | Empty no-op (writes nothing). | Empty no-op (writes nothing). |

- **Side effects and observable ordering constraints:** walks `WeaponPartBoneControllers` in ascending index order,
  applying mutations only to entries passing all filters. Performs zero lazy loads and zero RNG draws.

**Proposed Off answer (closing line 1094):**

- Preflight write-free and load-free across all matching entries of `WeaponPartBoneControllers`:
  - verify `WeaponPartBoneControllers` is an array of structs with `BoneController` (interface or object) and
    `SourcePartType` (byte), and `FireInterval` (float attribute) on the weapon when any matching `LerpSingleBone` runs
    `Action == 0`;
  - verify every non-None `BoneController` object is resident (`NotPorted` if unloaded/failed/short);
  - validate `ControlName` (name) when `BoneControlName != None`, and validate every field read/written for the entry's
    class and action (script data error on missing/mistyped fields; dry-run every write before committing);
  - any synthetic `IWeaponBoneController` class outside the complete 3-class installed census -> `NotPorted` (not
    `NotRead`).
- Commit all planned mutations in array order. Zero lazy loads, zero RNG draws, zero `NotRead` stops.

---

## 4. Synthetic test impact (for the implementer lane)

1. **`crates/ow-vm` / `ow-combat` `pawn_interface` read-only tests:**
   - Update assertions on unresolved interface-table entries (`interface_read_only.rs:111`) and unloaded receiver
     stand-ins (`interface_read_only.rs:192`) from `NotRead` to `NotPorted` (preserving zero writes, zero loads, zero
     cache fills, and zero RNG draws).
2. **`crates/ow-world/src/actors/instancing_tests.rs`:**
   - Update residency/store boundaries (`L169`, `L229`, `L237`) from `NotRead` to `NotPorted`, and non-component
     inherited stand-in (`L244`) to a script data error.
   - Replace old `NotRead` assertions on `L294` (self-reference to template -> non-delegate stays `template`, CDO
     delegate re-points to `NewActor`), `L311` (non-component sub-object without bit `4194304` stays shared; with bit
     `4194304` is copied outered to `NewActor`), `L319` / `L326` (nested component inside component is copied outered to
     the copied parent component and re-pointed), `L340` (duplicate archetype disambiguated by exact sub-object name),
     and `L347` (parent-CDO component with no template sub-object stays shared).
3. **`crates/ow-combat/src/l5_pickup_spawn_tests.rs`:**
   - Update `resident` (`L260`) assertions from `NotRead` to `NotPorted`.
   - `GetUniqueID` (`L531`): add test asserting `Engine.Weapon` returns `0` cleanly (matching `Engine.WillowInventory`),
     and any unknown synthetic subclass returns `NotPorted`.
   - `NotifyWeaponBoneControl` (`L1094`): add synthetic tests covering all 3 `IWeaponBoneController` classes across
     `Action = 0, 1, 2, 3, 4`, `Filter` matching (`255` wildcard vs exact `SourcePartType`), `BoneControlName` matching
     (`None` wildcard vs `ControlName`), `LerpSingleBone` `bAdjustRotationRateByFireInterval` division and 16-bit
     truncation, and `RotateFlapFromFiring` / `RotateWeaponBoneFromFiring` reset and pause/unpause writes.

---

## 5. Live checks that would confirm the rules (`bl-sdk`, the RTSE way; none run, no session granted)

1. **Spawn instancing:** spawn a `WillowAIPawn` or `WillowWeapon` from a template carrying a nested component, a
   non-component sub-object on a plain object property, and a delegate bound to the class default object; inspect
   `Outer` and pointer identity on the spawned actor to confirm nested components are copied under their copied parent
   component, plain object sub-objects stay shared, and CDO delegates re-point to the spawned actor.
2. **`Engine.Weapon.GetUniqueID`:** inspect `GetUniqueID()` on a `WillowWeapon`, a `WillowItem`, and a base `Weapon`
   instance to confirm `0` on `Engine.Weapon` and `DefinitionData.UniqueId` on the subclasses.
3. **`WillowWeapon.NotifyWeaponBoneControl`:** equip a weapon with spinning barrels or firing flaps (holding
   `WillowSkelControlLerpSingleBone`, `WillowSkelControl_RotateFlapFromFiring`, or
   `WillowSkelControl_RotateWeaponBoneFromFiring` in `WeaponPartBoneControllers`), invoke `NotifyWeaponBoneControl` with
   actions `0`, `1`, `2`, and `3`, and read `DestinationRotation`, `RemainingRotations`, `CurrentRotationRate`,
   `BlendPercent`, `BoneRotation`, and `bPaused` before and after.
