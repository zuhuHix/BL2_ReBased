# Body composition remaining gaps (`InstanceDataHelper.InitializeBodyComposition`, 2026-12-05)

AI-assisted (Antigravity). Lane `ANALYST-BODY-COMPOSITION-GAPS`, analyst only (placeholder decision
`2026-12-05-NNN-native-body-composition-gaps.md`).

- **Scope.** Closes every remaining `NotRead` stop in `crates/ow-world/src/world/body_composition.rs`:
  1. Made-`Mesh` `ReattachWeapons` trio: `REATTACH_UNREAD`, `REATTACH_OVERRIDE`, and `HELD_WEAPON` (plus
     `MESH_NOT_SKELETAL` and cross-reference to `releasing_old`).
  2. Component and actor attachment gaps: `SOCKET_DETACH`, `SOCKET_PARENT_ANIM`, `SOCKET_DECAL`, `ACTOR_SOCKETS`, and
     `other_target`.
  3. Call-wide and walk gaps: `REBUILD`, `CLIENT_APPLY`, `MENU_MODES`, `OBJECT_TEMPLATES` (`IDT_Object`,
     `IDT_ActorTemplate`, `IDT_PickupTemplate`), `unknown_type`, and `HIT_REGION`.
- **Method.** Local read-only headless Ghidra 12.1.4 queries against `Borderlands2.exe` under `tools/ue_lock.ps1`,
  paired with a constructor dispatch scan across all native `Actor` and `ActorComponent` subclasses in
  `Borderlands2.exe`, cooked package symbol/enum/layout verification against `Core.upk`, `Engine.upk`,
  `GearboxFramework.upk`, and `WillowGame.upk` (`tools/ghidra/class_layout.py` and cooked enum/export inspection), and
  read-only UnrealScript inspection across all nine code packages (`research/script_disasm.py`). All raw analysis files
  stay under ignored `local/analysis/bodycomp_gaps/`.
- **Clean room.** Docs only; zero production code edits. Own-words behavioral descriptions only: no decompiler output,
  pseudocode, addresses, offsets, storage widths, alignment, vtable indices, listing structure, or pasted script bodies
  appear here.
- **Verification status.** No real-game session was run. **Every rule in this note is UNVERIFIED in the running game.**
  Any field identified by layout fit rather than named registration is additionally noted as `UNVERIFIED (fitted)`.

---

## 1. Made-`Mesh` `ReattachWeapons` trio (`REATTACH_UNREAD`, `REATTACH_OVERRIDE`, `HELD_WEAPON`) and `MESH_NOT_SKELETAL` (UNVERIFIED)

Refers to `crates/ow-world/src/world/body_composition.rs` (`mesh_rest`, `REATTACH_UNREAD`, `REATTACH_OVERRIDE`,
`HELD_WEAPON`, `MESH_NOT_SKELETAL`), building on `NATIVE_MESH_REST.md`.

### 1.1 Exact read behavior

- **Event dispatch (`ReattachWeapons`):**
  - Across all nine cooked code packages (`Core`, `Engine`, `GameFramework`, `GearboxFramework`, `GFxUI`, `IpDrv`,
    `OnlineSubsystemSteamworks`, `WillowGame`, `AkAudio`), `WillowGame.WillowPawn.ReattachWeapons` is the **only**
    definition of `ReattachWeapons` (no subclass and no state defines an override).
  - `WillowPawn::PostInitBodyComposition` raises `ReattachWeapons` with no arguments through standard actor event
    dispatch (active state, parent states, then class chain) at the end of the `Mesh` branch in modes `EBCAM_Game (0)`
    and `EBCAM_EditorPreview (3)` — whether or not the made object is a `SkeletalMeshComponent`. If no function exists
    for `ReattachWeapons` on a synthetic actor class, native event dispatch is a clean no-op.
- **What `WillowPawn.ReattachWeapons` does when a weapon is held:**
  - If `Pawn.Weapon` is non-`None`, casts it to `WillowWeapon` and invokes
    `AttachThirdPersonMeshToComponent(Mesh, IsLocallyControlled() && IsFirstPerson(), false)`.
  - If `Pawn.OffHandWeapon` is non-`None`, casts it to `WillowWeapon` and invokes the same method with the off-hand flag
    set to `true`.
  - If a held weapon is not a `WillowWeapon`, the cast yields `None` and the call is a no-op.
- **What `WillowWeapon.AttachThirdPersonMeshToComponent` does (from cooked `WillowGame.upk`):**
  1. If `Weapon.Instigator` is `None`, assigns `Weapon.Instigator` to `Pawn(SkeletalMesh.Owner)`.
  2. **Early exit:** if `Weapon.ThirdPersonMesh` is `None`, returns immediately with no further writes.
  3. **When `Weapon.ThirdPersonMesh` is non-`None`:** clears `bSwappingWeaponAfterPutDown`, calls `InitExtraMeshes`,
     calls `DetachThirdPersonMesh` (which clears `bAttachedToInstigator`, invokes `NotifyWeaponBoneControl`, disables
     animations, runs `PreRemoveNotify`, calls `DetachFromAny`, and clears `LightEnvironment` on `ThirdPersonMesh` and
     every `ExtraSlots` entry), sets `bAttachedToInstigator = true`, optionally runs `InitMeshAnimations`,
     `AttachMuzzleFlash`, and `EnableAnimations(true)` when `bInitAnimationsOnAttach` is true, reads
     `ThirdPersonAttachmentSocket` (or `ThirdPersonOffHandAttachmentSocket` when off-hand) from
     `DefinitionData.WeaponTypeDefinition.AttachmentData`, attaches `ThirdPersonMesh` to the pawn's `Mesh` via
     `SkeletalMeshComponent.AttachComponentToSocket`, applies `SetShadowParent`, `SetOwnerNoSee`, `PostInitNotify`, and
     `SetLightEnvironment` (repeating those presentation calls for each `ExtraSlots` mesh), and on authority when not
     locally controlled replays `BarrelSpinStateChanged` / `MagazineSpinStateChanged` if spin states differ from the
     last processed values.
- **Non-skeletal `Mesh` attachment (`MESH_NOT_SKELETAL`):**
  - Already read in `NATIVE_MESH_REST.md` §3: when `ParentAttachmentIdentifier == 'Mesh'` and the made component is not
    a `SkeletalMeshComponent`, `Pawn.Mesh` is set to `None`, the skeletal-mesh sub-steps (`MeshBodyCompositionIndex`,
    `bSkipAllUpdateWhenPhysicsAsleep`, the five animation fields, `SlotNodes`, `RepMeshScale`) are skipped,
    `CollisionComponent` is still set to `None` when `BodyClass.bUseMeshForCollision` is true, and `ReattachWeapons` is
    still dispatched.

### 1.2 `ParityMode::Off` contract

- **Pure reflected state:**
  - Retire `REATTACH_UNREAD`, `REATTACH_OVERRIDE`, and `MESH_NOT_SKELETAL` as `NotRead`:
    - For `MESH_NOT_SKELETAL`: write `Pawn.Mesh = None`, skip the skeletal-mesh writes, write `CollisionComponent = None`
      if `BodyClass.bUseMeshForCollision` is true, and run the `ReattachWeapons` rule below.
    - When `ow_vm::states::find_loaded_event(vm, owner, "ReattachWeapons")` returns `Some(None)` (no definition on the
      class chain): exact no-op.
    - When it returns `Some(Some(f))` matching `WillowGame.WillowPawn.ReattachWeapons`:
      - If `Weapon == None` and `OffHandWeapon == None`: exact no-op (fast-path preserved, zero writes, no event call).
      - If either `Weapon` or `OffHandWeapon` is non-`None`, inspect the resident weapon(s): any non-`WillowWeapon` is a
        no-op; any `WillowWeapon` whose `ThirdPersonMesh == None` only writes `Instigator = owner` (when `Instigator` is
        `None`) during the write phase and returns cleanly.
    - When `find_loaded_event` returns `Some(Some(f))` for an override function, or `None` (class code not loaded yet):
      invoke `ReattachWeapons` through normal VM event dispatch in the write phase right after the made-`Mesh` writes
      (if the event hits an unported native, the existing `after_writes` tracker marks it `after_partial_writes`).
- **Presentation / mesh boundary (replaces `HELD_WEAPON` `NotRead`):**
  - When a held `WillowWeapon` has `ThirdPersonMesh != None`, attaching third-person weapon meshes, shadow parents,
    extra weapon slots, muzzle flashes, and weapon animations is third-person visual presentation. Either refuse in
    write-free preflight with `NotYet::not_ported` (no longer `NotRead`) naming `AttachThirdPersonMeshToComponent` on a
    non-`None` `ThirdPersonMesh`, or dispatch `ReattachWeapons` in the write phase so script fields update and stop at
    the first unported third-person mesh presentation native.

---

## 2. Skeletal socket attach (`SOCKET_DETACH`, `SOCKET_PARENT_ANIM`, `SOCKET_DECAL`), `ACTOR_SOCKETS`, and `other_target` (UNVERIFIED)

Refers to `crates/ow-world/src/world/body_composition.rs` (`socket_plan`, `SOCKET_DETACH`, `SOCKET_PARENT_ANIM`,
`SOCKET_DECAL`, `ACTOR_SOCKETS`, `other_target`), extending `NATIVE_BODYCOMP_SOCKET_BONE_TABLES.md`.

### 2.1 `SOCKET_DETACH` — `UActorComponent::DetachFromAny` before socket attach

- **Read behavior (`USkeletalMeshComponent::AttachComponent` -> `UActorComponent::DetachFromAny`):**
  - Before checking `ParentAnimComponent` or modifying `Attachments`, `USkeletalMeshComponent::AttachComponent` calls
    `Component->DetachFromAny()`:
    1. If `Component.bAttached` is `false`: exact no-op.
    2. If `Component.bAttached` is `true` and `Component.Owner == None`: invokes the component's virtual scene
       `Detach(false)` and clears `Component.Scene = None` and `Component.Owner = None`.
    3. If `Component.bAttached` is `true` and `Component.Owner != None`:
       - Calls `Owner.DetachComponent(Component)`: removes every copy of `Component` from `Owner.Components`; when at
         least one copy was removed, sends a render/streaming detach notice for `PrimitiveComponent`, runs virtual
         `Detach(false)` if `bAttached`, and clears `Owner = None` and `Scene = None`.
       - If `Component.bAttached` is still `true` after `Owner.DetachComponent` (meaning `Component` was attached inside
         a skeletal attachment tree under `Owner` rather than directly in `Owner.Components`), scans `Owner.Components`
         for `SkeletalMeshComponent` instances and recursively searches their `Attachments` trees via
         `SkeletalMeshComponent::DetachComponent`: removes the matching `Attachments` entry, sends the streaming notice,
         runs virtual `Detach(false)` and clears `Owner`/`Scene`, and clears `Component.AttachedToSkelComponent = None`
         if `Component` is a `SkeletalMeshComponent`, stopping at the first match that cleared `bAttached`.
- **`ParityMode::Off` contract:**
  - Retire `SOCKET_DETACH` as `NotRead`.
  - **Pure reflected state:** when `Component.bAttached` is `false`, exact no-op (already handled).
  - **Scene-layer boundary:** when `Component.bAttached` is `true`, the reflected-state removals (`Owner.Components`,
    `SkeletalMeshComponent.Attachments`, `Owner = None`, `AttachedToSkelComponent = None`, `bAttached = false`) are
    fully specified, while the virtual scene `Detach(false)` belongs to the rendering/scene layer and refuses with
    `NotYet::layer_absent` for the scene layer (aligning with `NATIVE_POSTINIT_BODYCOMP_SLOTNODE.md` §4's
    `releasing_old` attached-component boundary).

### 2.2 `SOCKET_PARENT_ANIM` — parent `SkeletalMeshComponent.ParentAnimComponent != None`

- **Read behavior (`USkeletalMeshComponent::AttachComponent`):**
  - Confirmed against `SkeletalMeshComponent` layout (`UNVERIFIED (fitted)`): right after `Component->DetachFromAny()`,
    `USkeletalMeshComponent::AttachComponent` checks whether `this.ParentAnimComponent != None`.
  - When `ParentAnimComponent != None`, `AttachComponent` **returns immediately** without appending or overwriting any
    `Attachments` entry, without setting `AttachedToSkelComponent`, without placing the component, and without sending
    the streaming notice.
  - Crucially, `USkeletalMeshComponent::WorldBodyAttachComponent` **still returns `true`**, so
    `InitializeBodyComposition` does **not** fall back to the owner retry (`attach_to_actor`).
  - Note: in native execution, the `Engine.DecalComponent` flag/reattach step (§2.3) runs in `WorldBodyAttachComponent`
    **before** `AttachComponent`, and `DetachFromAny` (§2.1) runs **before** the `ParentAnimComponent` early return.
- **`ParityMode::Off` contract (pure reflected state):**
  - Retire `SOCKET_PARENT_ANIM` (`NotRead`).
  - When the socket/bone matched and `parent.ParentAnimComponent != None`: still run the decal check/write (§2.3) and
    `DetachFromAny` check (§2.1), then skip writing `parent.Attachments` and skip writing
    `child.AttachedToSkelComponent`, while treating the first attach attempt as having returned **`true`** (so the owner
    retry `attach_to_actor` does not run and the component is not published as attached to the parent).

### 2.3 `SOCKET_DECAL` — exact `Engine.DecalComponent` when `parent.bAcceptsDynamicDecals` is clear

- **Read behavior (`USkeletalMeshComponent::WorldBodyAttachComponent` -> `UActorComponent::BeginDeferredReattach`):**
  - When the attached component's exact class is `Engine.DecalComponent` (subclasses excluded) and the skeletal parent's
    `bAcceptsDynamicDecals` is `false`:
    1. Sets `parent.bAcceptsDynamicDecals = true`.
    2. Calls `parent.BeginDeferredReattach()`: sets `parent.bNeedsReattach = true`; if `parent.Owner != None` and
       `(Owner.bStatic || Owner.bTickIsDisabled) && !Owner.bDeleteMe && !IsPendingKill && !IsTemplate`, calls
       `Owner.ForceUpdateComponents(false)`; if `parent.Owner == None` and `parent.Scene != None`, detaches and
       reattaches the component on its scene.
    3. Continues into `USkeletalMeshComponent::AttachComponent` as normal.
- **`ParityMode::Off` contract:**
  - Retire `SOCKET_DECAL` (`NotRead`).
  - Delegate directly to the existing shared deferred-reattach planner and setter in
    `crates/ow-world/src/world/component_setters.rs`:
    - In preflight, validate `parent.bAcceptsDynamicDecals` and `component_setters::reattach_check` on the parent's
      planned slots (which passes for a normal dynamic pawn owner and reuses the existing `REATTACH_OWNER` /
      `REATTACH_SCENE` boundaries otherwise).
    - In the write phase (before `write_socket_attach`), run `component_setters::apply_flag` setting
      `parent.bAcceptsDynamicDecals = true` and `parent.bNeedsReattach = true`, then continue with the normal socket
      attach (respecting §2.2 if `ParentAnimComponent != None`).

### 2.4 `ACTOR_SOCKETS` — `AActor::WorldBodyAttachComponent` with non-`None` `MeshSocketName`

- **Read behavior (`AActor::WorldBodyAttachComponent` and `AActor::FindSocket`):**
  1. **Cycle guard:** tracks active `(Actor, SocketName)` calls on an internal stack and returns `false` if the same
     `(Actor, SocketName)` pair is already active.
  2. If `Component == None`, returns `false`.
  3. When `SocketName != None`:
     - Walks `Actor.Components` in order for the first non-`None` component that is an **`Engine.SocketComponent`** (or
       subclass) whose `SocketName` (`NameProperty` on `Engine.SocketComponent`) equals the requested `SocketName`.
     - **If found:** reads the `SocketComponent`'s local `Translation` and `Rotation` relative to the actor (adding and
       subtracting `Actor.Location` / `Actor.Rotation`, leaving the socket component's local `Translation` and
       `Rotation` as the effective offsets in place of the passed zero offsets), adds those offsets to
       `Component.Translation` and `Component.Rotation` when `Component` is a `PrimitiveComponent`, attaches `Component`
       to the actor (`Owner = Actor`, appended to `Actor.Components` if not present), and returns **`true`**.
     - **If not found:** calls `Actor.GetWorldBodyAttachmentBase()` (`IWorldBody` virtual; on `Pawn` subclasses this
       returns `Pawn.Mesh` as an `IWorldBody`; on plain `Actor` it returns `None` or the actor itself). If that base is
       non-`None` and distinct from `Actor`, delegates `Base.WorldBodyAttachComponent(Component, LocationOffset,
       RotationOffset, SocketName)` and returns its result; otherwise returns **`false`** (triggering
       `InitializeBodyComposition`'s owner retry with `SocketName = None` and zero offsets).
- **`ParityMode::Off` contract (pure reflected state):**
  - Retire `ACTOR_SOCKETS` (`NotRead`).
  - In preflight for `Parent::Owner` with `MeshSocketName != None`:
    1. Walk the owner's planned `Components` (existing plus earlier appends in this build) in order for the first
       `Engine.SocketComponent` (or subclass) whose `SocketName` matches `MeshSocketName`.
    2. **Hit:** plan an actor attach with `SocketComp.Translation` and `SocketComp.Rotation` added onto `made.Translation`
       and `made.Rotation` (component-wise wrapping `i32` for rotator components) whenever the made component is a
       `PrimitiveComponent`.
    3. **Miss:** check the owner's attachment base (`Pawn.Mesh` — using the planned `Mesh` if an earlier attachment in
       this build assigned it, else existing `Pawn.Mesh` — for `Pawn` subclasses; `None` for plain `Actor`):
       - If `None`: first attempt returns `false`, so the existing owner retry (`attach_to_actor` with zero offsets)
         handles it cleanly.
       - If a `SkeletalMeshComponent`: delegate to `socket_plan` on that skeletal component; on `Some`, use
         `write_socket_attach`; on `None`, fall back to the owner retry (`attach_to_actor`).
       - If any other non-skeletal component, delegate via §2.5 below.

### 2.5 `other_target` — `IWorldBody::WorldBodyAttachComponent` on non-`SkeletalMeshComponent` parents

- **Complete constructor census (`Borderlands2.exe`):**
  - Across all native `ActorComponent` subclasses registered in `Borderlands2.exe`, **only `Engine.SkeletalMeshComponent`
    and its six subclasses** (`CustomSkeletalMeshComponent`, `GearLikenessMeshComponent`, `GearboxSkeletalMeshComponent`,
    `PerchPreviewComponent`, `PhysicsJumpPreviewComponent`, `WillowPopulationPointPreviewComponent`,
    `WillowPreviewComponent`) implement skeletal socket/bone attachment.
  - **Every other `ActorComponent` subclass** (130+ classes, including `StaticMeshComponent`, `PrimitiveComponent`,
    `CylinderComponent`, `ParticleSystemComponent`, `SocketComponent`, `LightComponent`, `AudioComponent`, etc.)
    inherits **`UActorComponent::WorldBodyAttachComponent`** unchanged.
- **Read behavior (`UActorComponent::WorldBodyAttachComponent`):**
  - Reads `this.Owner` and queries it for `Engine.IWorldBody`. If `Owner == None` or does not implement `IWorldBody`,
    returns **`false`** (which triggers `InitializeBodyComposition`'s owner retry).
  - Otherwise computes `(this.GetWorldBodyLocation() - Owner.GetWorldBodyLocation()) + LocationOffset` and
    `(this.GetWorldBodyRotation() - Owner.GetWorldBodyRotation()) + RotationOffset`, and delegates to
    **`Owner.WorldBodyAttachComponent(Component, adjustedLoc, adjustedRot, None)`** — explicitly dropping `SocketName`
    to `None`!
- **`ParityMode::Off` contract:**
  - Retire `other_target` (`NotRead`).
  - For a non-skeletal parent component created earlier in the same build:
    - If the parent component was **actor-attached** (not socket-attached to a skeletal bone): its local offset relative
      to `Owner` is its `Translation` / `Rotation` (zero for non-`PrimitiveComponent` or default-placed primitives).
      Add that offset onto `made.Translation` / `made.Rotation` (when `made` is a `PrimitiveComponent`) and perform
      `attach_to_actor(owner, made)` (since `SocketName` is dropped to `None`).
    - If the parent component was **socket-attached to a skeletal bone**: computing its world location/rotation delta
      requires bone transforms -> refuse with `NotYet::layer_absent` (`BONE_TRANSFORM_LAYER`), no longer `NotRead`.

---

## 3. Call-wide and walk gaps (`REBUILD`, `CLIENT_APPLY`, `MENU_MODES`, `OBJECT_TEMPLATES`, `unknown_type`, `HIT_REGION`) (UNVERIFIED)

### 3.1 `REBUILD` — non-empty `InstanceDataState.Data` on entry

- **Read behavior (`UInstanceDataHelper::InitializeBodyComposition` step 2):**
  1. Copies `InstanceDataState.Data` into a temporary list.
  2. Iterates the temporary list **in reverse order** (from last index down to 0) and tears down each entry by
     `Entry.Type`:
     - **`IDT_ActorComponent (5)`:** reads `ComponentData.Component`. If non-`None`:
       - If the component is a `ParticleSystemComponent` with `DeleteByOwner == false` and not yet completed:
         deactivates the emitter and binds `OnSystemFinished` to `InstanceDataHelper.ForceDetachDelegate` so it detaches
         asynchronously when particles finish.
       - Otherwise: stops/deactivates the component and calls `Component->DetachFromAny()` (§2.1).
       - Clears `ComponentData.Component = None` and removes the entry from the temporary list.
     - **`IDT_Object (4)`:** casts `Entry.Object` to `Engine.SkelControlBase`; if non-`None` with a non-`None` outer,
       calls `SkeletalMeshComponent::RemoveSkelControl(ComponentData.MeshSocketName, obj)` to unlink it from
       `AnimTree.SkelControlLists` and refresh the control map; clears `Object = None` and removes the entry.
     - **`IDT_Actor (6)`:** casts `Entry.Object` to `Engine.Actor`; if non-`None` and the world is live:
       - When `DeleteByOwner == true` and the actor is not pending-kill: calls `UWorld::DestroyActor(actor, false, true)`.
       - When `DeleteByOwner == false`: unbases the actor (`SetBase(None)`) and sets `SetPhysics(PHYS_Falling)`.
       - Clears `Object = None` and removes the entry.
     - **`IDT_Switch (9)`, `IDT_CustomHead (11)`, `IDT_CustomSkin (12)`:** removes the entry with no external teardown.
  3. Empties `InstanceDataState.Data` and reserves capacity (`MaxExpectedComponents`, or `Attachments.len()` when zero).
  4. Runs the fresh build walk (per-attachment records start fresh with none marked made, so the walk's "already made
     and removed" teardown helper is not triggered during `InitializeBodyComposition` itself). Note: this rebuild path
     does **not** unregister hit-region behavior providers or call `PreDestroyBodyComposition` on the old entries.
- **`ParityMode::Off` contract:**
  - Retire `REBUILD` (`NotRead`).
  - **Pure reflected state:** for `IDT_Switch`, `IDT_CustomHead`, `IDT_CustomSkin`, and unattached (`bAttached == false`)
    non-deferred `IDT_ActorComponent` entries, tear down in reverse order (removing any component from `Owner.Components`
    or parent `SkeletalMeshComponent.Attachments` and clearing `Owner` / `AttachedToSkelComponent`), empty
    `InstanceDataState.Data`, and proceed with the fresh build.
  - **Typed non-`NotRead` boundaries:**
    - Attached component (`bAttached == true`) requiring scene `Detach(false)` -> `NotYet::layer_absent` (scene layer,
      matching §2.1 and `releasing_old`);
    - Active `ParticleSystemComponent` with `DeleteByOwner == false` needing async `ForceDetachDelegate` ->
      `NotYet::not_ported` (particle presentation);
    - `IDT_Actor (6)` -> delegate to existing `actors::destroy` (when `DeleteByOwner == true`) or `set_base(None)` +
      `set_physics(PHYS_Falling)` (when `DeleteByOwner == false`);
    - `IDT_Object (4)` (`SkelControlBase`) -> unlink from `AnimTree.SkelControlLists` when modeled, else
      `NotYet::layer_absent` (`ANIM_LAYER`).

### 3.2 `CLIENT_APPLY` — `!authority && ReplicatedInstanceDataState.bNeedToApplyThisState`

- **Read behavior (`UInstanceDataHelper::ApplyReplicatedInstanceDataState`):**
  1. Walks `BodyComposition.Attachments` in order, tracking switch index `k` (up to 32 switches) and packed bit offset
     `bit_off` (starting at 0):
     - For each `IDT_Switch (9)` attachment whose bit `k` is set in `ReplicatedState.SwitchStateBitField`:
       - Finds the first `IDT_Switch (9)` entry in `InstanceDataState.Data` with `BodyCompositionIndex - 1 == i`. If no
         matching entry exists, records failure and stops the switch scan.
       - Reads `width = BitsRequiredForMaxSwitchValue` (falling back to `(int)Float` if zero), extracts
         `val = (ActiveSwitchValues >> bit_off) & ((1 << width) - 1)` (using 5-bit shift width), advances
         `bit_off += width`, and clamps `val = 0` if `MaxSwitchValue != 0 && val > MaxSwitchValue`.
       - If `entry.Int != val`, applies the switch change (`SetInstanceDataSwitch`):
         - For every matching named `IDT_Switch` entry where `val <= MaxSwitchValue`:
           - If the attachment template's `Float` (transition time) is `< 1e-8` or `BitsRequiredForMaxSwitchValue == 0`:
             recursively tears down all dependent children of that switch in reverse order (unregistering hit-region
             behavior providers, calling `IBodyCompositionInstance::PreDestroyBodyComposition`, and running single-entry
             teardown), updates `entry.Int = val`, and re-runs the walk to create children for the new switch value.
           - Otherwise (timed transition with non-zero `Float` and `BitsRequiredForMaxSwitchValue != 0`): writes
             `entry.Float = template.Float`, tears down dependent children if the direct child count is not 1, or for a
             single `PrimitiveComponent` child clears matching timers and installs a tick timer on `Actor.Timers` for
             `TickInstanceDataAttachment`, and updates `entry.Int = val`.
  2. Rebuilds the temporary per-attachment record table from the live `InstanceDataState.Data` and
     `RemovedBodyCompositionPartsBitField`, then runs the build walk with `mode = EBCAM_Game (0)`: any already-made
     attachment whose bit is set in `RemovedBodyCompositionPartsBitField` is recursively torn down (with hit-region
     unregistration and `PreDestroyBodyComposition`), and any newly eligible attachment is created.
  3. **Return value (stored back into `ReplicatedState.bNeedToApplyThisState`):**
     - Returns `false` (clearing `bNeedToApplyThisState`) whenever `SwitchStateBitField != 0` and
       `BodyComposition.Attachments` is non-empty; otherwise returns `true` (keeping `bNeedToApplyThisState` set when
       `SwitchStateBitField == 0` or `Attachments` is empty, unless a switch lookup failed on an empty list).
- **`ParityMode::Off` contract:**
  - Retire `CLIENT_APPLY` (`NotRead`).
  - **Pure reflected state:** when `SwitchStateBitField` has no changed switch values and
    `RemovedBodyCompositionPartsBitField` removes no already-made attachment (or removes/switches only zero-transition
    pure-state entries), execute the exact switch unpack, `entry.Int` updates, recursive teardown / walk creation, and
    `bNeedToApplyThisState` update.
  - **Typed boundary:** timed switch transitions (`template.Float >= 1e-8 && BitsRequiredForMaxSwitchValue != 0`
    scheduling `TickInstanceDataAttachment`) and `PreDestroyBodyComposition` hooks on non-trivial teardowns refuse with
    `NotYet::not_ported` (no longer `NotRead`).

### 3.3 `MENU_MODES` — `EBodyCompositionApplicationMode` (`mode != 0`)

- **Cooked enum (`Engine.InstanceDataHelper.EBodyCompositionApplicationMode`):**
  - `0 = EBCAM_Game`, `1 = EBCAM_BackMenu`, `2 = EBCAM_BackMenuInspection`, `3 = EBCAM_EditorPreview`,
    `4 = EBCAM_Frontend`, `5 = EBCAM_Foreground`.
- **Read behavior (inside the walk, for every made `IDT_ActorComponent (5)` whose made object is a `PrimitiveComponent`
  and `!= Owner`):**
  - **`EBCAM_BackMenu (1)`:** `SetDepthPriorityGroup(SDPG_Foreground (2))`, `SetOnlyOwnerSee(true)`, `SetHidden(false)`,
    and `TranslucencySortPriority = 255`.
  - **`EBCAM_BackMenuInspection (2)`:** `SetDepthPriorityGroup(SDPG_World (1))`, `SetOnlyOwnerSee(true)`,
    `SetHidden(false)`, and `TranslucencySortPriority = 255`.
  - **`EBCAM_Frontend (4)`:** `SetOnlyOwnerSee(false)`, `SetHidden(false)`.
  - **`EBCAM_Foreground (5)`:** `SetDepthPriorityGroup(SDPG_Foreground (2))`, `SetOnlyOwnerSee(false)`,
    `SetHidden(false)`.
  - **`EBCAM_Game (0)` and `EBCAM_EditorPreview (3)`:** no menu visibility toggles run.
  - Each setter (`SetDepthPriorityGroup`, `SetOnlyOwnerSee`, `SetHidden`) writes its reflected `PrimitiveComponent`
    field (`DepthPriorityGroup`, `bOnlyOwnerSee`, `HiddenGame`) only when the value changes, and calls
    `BeginDeferredReattach()` (`bNeedsReattach = true` plus the owner/scene rule in `component_setters.rs`).
- **`PostInitBodyComposition` mode gating:**
  - `WillowPawn::PostInitBodyComposition` runs the `Mesh`, `CylinderComponent`, and gear-likeness steps only in modes
    `EBCAM_Game (0)` and `EBCAM_EditorPreview (3)`, runs hook 2 (`owner_no_see`) only in mode `EBCAM_Game (0)`, and runs
    `CustomHead` (`HeadMesh`) and `LightEnvironment` in all modes.
  - `WillowPlayerPawn::PostInitBodyComposition` in modes `EBCAM_BackMenu (1)` and `EBCAM_BackMenuInspection (2)` adds a
    menu foot-IK step (`bOverrideAttachmentOwnerVisibility` and `WillowFootIK` controls; presentation/menu-only).
- **`ParityMode::Off` contract:**
  - Retire `MENU_MODES` (`NotRead`).
  - For modes `3`, `4`, `5` (and mode `1`/`2` on non-`WillowPlayerPawn` owners): apply the exact `PrimitiveComponent`
    reflected-state writes (`DepthPriorityGroup`, `bOnlyOwnerSee`, `HiddenGame`, `TranslucencySortPriority`, and
    `bNeedsReattach` via `component_setters::reattach_check`) and mode-gated `PostInitBodyComposition` steps.
  - For modes `1` and `2` on a `WillowPlayerPawn`: the extra menu foot-IK step is menu/animation presentation ->
    `NotYet::not_ported` (no longer `NotRead`).

### 3.4 `OBJECT_TEMPLATES` (`IDT_Object`, `IDT_ActorTemplate`, `IDT_PickupTemplate`) and `unknown_type`

- **Cooked enum (`Engine.IInstanceData.EInstanceDataType`):** `0 = IDT_Bool`, `1 = IDT_Int`, `2 = IDT_Float`,
  `3 = IDT_Vector`, `4 = IDT_Object`, `5 = IDT_ActorComponent`, `6 = IDT_Actor`, `7 = IDT_ActorTemplate`,
  `8 = IDT_String`, `9 = IDT_Switch`, `10 = IDT_PickupTemplate`, `11 = IDT_CustomHead`, `12 = IDT_CustomSkin`.
- **Read behavior:**
  - **`IDT_Object (4)` — `SkelControlBase` attachment to a skeletal parent's `AnimTree`:**
    - If `Data.Object == None`, or the parent is not a `SkeletalMeshComponent`, or `Data.Object` is not an
      `Engine.SkelControlBase`: nothing is made (record stays not made).
    - Otherwise calls `SkeletalMeshComponent::AddSkelControl(ComponentData.MeshSocketName, template)`: requires
      `parent.SkeletalMesh != None` and `parent.Animations` (`AnimTree`) non-`None`; constructs a copy of the
      `SkelControlBase` template (outer = `AnimTree`), initializes it, links `SkelComponent = parent`, appends it to
      `AnimTree.SkelControlLists` for the bone name (appending a new `SkelControlListHead` or chaining via
      `NextControl`), and appends an `InstanceDataUnion` entry (`Name`, `Type = IDT_Object (4)`, `DeleteByOwner = true`,
      `Object = newControl`, `ComponentData.MeshSocketName`, `BodyCompositionIndex`).
  - **`IDT_ActorTemplate (7)` — actor spawn and attachment:**
    - Skipped when `Owner == None`, or when `Data.Replication == IDR_Server (0)` on a client (`WorldInfo.NetMode ==
      NM_Client (3)`), or when `Data.Object` is not an `Engine.Actor` template.
    - Computes spawn transform from parent `IWorldBody` socket location/rotation (when parent `IWorldBody` is present
      and `ComponentData.MeshSocketName != None`) or `Owner.Location`/`Rotation`, adding the template's `Location` and
      `Rotation`; spawns the actor with `bNoCollisionFail = true`, `Owner = Owner`, `ActorTemplate = template`.
    - Marks the spawned actor transient and `bKillDuringLevelTransition = true`, clears `RemoteRole = ROLE_None` when
      `Data.Replication == IDR_Client (1)`, appends an `InstanceDataUnion` entry with **`Type = IDT_Actor (6)`** (note:
      stored as `IDT_Actor`, not `IDT_ActorTemplate`), copies `Name`, `DeleteByOwner`, `ComponentData`, and
      `BodyCompositionIndex`, applies `ComponentData.CollisionType` to the actor and its `CollisionComponent`, and
      attaches the actor to the parent `IWorldBody` via `WorldBodyAttachActor` (setting `bReplicateMovement` and
      `bUpdateSimulatedPosition` when `IDR_Server` with `ROLE_SimulatedProxy`), or `SetBase(Owner)` when no parent
      `IWorldBody` is present.
  - **`IDT_PickupTemplate (10)` — pickup spawn via globals and attachment:**
    - Skipped when `Owner == None`, `Data.Object == None`, or `Data.Replication == IDR_Server (0)` on `NM_Client`.
    - Calls the `GearboxEngineGlobals` (`WillowGlobals`) pickup-template spawn virtual on `(Data.Object, Owner)`, then
      runs the exact same entry-append (`Type = IDT_Actor (6)`), collision-flag, and `WorldBodyAttachActor` tail as
      `IDT_ActorTemplate`.
  - **`unknown_type` (any `EInstanceDataType` byte outside `4, 5, 7, 9, 10, 11, 12`, including `IDT_MAX` and beyond):**
    - The creation switch handles only `{4, 5, 7, 9, 10, 11, 12}`; every other value falls out returning no object (no
      entry appended, record stays not made, zero writes).
- **`ParityMode::Off` contract:**
  - Retire `unknown_type(n)` (`NotRead`) -> treat as `Made::No` (exact no-op, matching `Kind::Plain`).
  - Retire `OBJECT_TEMPLATES` (`NotRead`):
    - `IDT_Object (4)` when `Data.Object` is `None`, parent is not a `SkeletalMeshComponent`, or `Data.Object` is not a
      `SkelControlBase` -> exact `Made::No`. When a `SkelControlBase` attaches to a `SkeletalMeshComponent` with an
      `AnimTree` -> `NotYet::layer_absent` (`ANIM_LAYER`, skeletal control instancing) until `AnimTree.SkelControlLists`
      runtime insertion is ported.
    - `IDT_ActorTemplate (7)` and `IDT_PickupTemplate (10)` when skipped by `None` template or `IDR_Server` on
      `NM_Client` -> exact `Made::No`; otherwise -> `NotYet::not_ported` (actor/pickup body-composition spawn and
      `WorldBodyAttachActor` wiring, no longer `NotRead`).

### 3.5 `HIT_REGION` — `ComponentData.HitRegionDefinition != None`

- **Read behavior (per-entry hook in the walk, right before `PostInitBodyComposition`):**
  1. **Visual gore replay (when the game loop is active and the gore/effects manager is present):** looks up `Owner` in
     the gore manager; if `Owner` has **no** active gore/damage record (`-1`), returns immediately with zero writes. If
     `Owner` does have active gore damage records, reapplies particle visibility, decal/material overlays, and viewport
     material offsets to the newly made component (pure visual presentation).
  2. **Behavior-provider registration (always runs):**
     - Requires `ComponentData.HitRegionDefinition != None`, `Owner` implementing `GearboxFramework.IBehaviorConsumer`,
       a live `BehaviorKernel` singleton, and `ComponentData.HitRegionDefinition` being a
       `WillowGame.BodyHitRegionDefinition`.
     - Reads `BodyHitRegionDefinition.BehaviorProviderDefinition` and calls
       `BehaviorKernel::InitializeBehaviorProviderForConsumer` with `Owner`'s behavior-consumer handle.
     - **Exact no-op condition:** `BodyHitRegionDefinition.BehaviorProviderDefinition == None`, OR
       `BehaviorProviderDefinition.BehaviorSequences` is empty, OR `Owner` does not implement `IBehaviorConsumer`, OR no
       `BehaviorKernel` is active.
  3. **Hit-region lookup itself:** `InitializeBodyComposition` creates **no** separate hit-region map; later hit-region
     queries (`HitRegionHelper`) read `ComponentData.HitRegionDefinition` directly from the `InstanceDataState.Data`
     entry that was already appended in step 4.1!
- **`ParityMode::Off` contract:**
  - Retire `HIT_REGION` (`NotRead`).
  - **Pure reflected state / exact no-op:**
    - If `ComponentData.HitRegionDefinition` is resident and is either not a `WillowGame.BodyHitRegionDefinition`, or
      its `BehaviorProviderDefinition` is `None`, or `BehaviorProviderDefinition.BehaviorSequences` is empty (or `Owner`
      does not implement `IBehaviorConsumer`, or no `BehaviorKernel` is active): the registration is an **exact no-op**
      with zero writes (and `InstanceDataState.Data` already carries `ComponentData.HitRegionDefinition` for
      `HitRegionHelper`)!
    - If `BehaviorProviderDefinition` is non-`None` with non-empty `BehaviorSequences` and `Owner` implements
      `IBehaviorConsumer` with a live `BehaviorKernel`: initialize the behavior provider on `Owner`'s consumer handle in
      `BehaviorKernel` (or refuse with `NotYet::not_ported` if consumer-handle provider attachment for hit regions is
      not yet wired in `ow-behavior`).
    - If `ComponentData.HitRegionDefinition` (or its `BehaviorProviderDefinition`) is an unloaded store handle during
      write-free preflight: refuse with the existing unloaded-definition refusal (`lazy_template` / unloaded handle)
      rather than `HIT_REGION`.
    - Active gore-manager visual replay is pure visual presentation (absent/empty in headless worlds, so exact no-op;
      when populated, `NotYet::layer_absent` for the rendering layer or `HeadlessPresentation` if later governed).

### 3.6 `releasing_old` (`Mesh` / `CylinderComponent`) — cross-reference

- Already read in `NATIVE_POSTINIT_BODYCOMP_SLOTNODE.md` §§2 and 4 (`Actor.DetachComponent` removes every copy from
  `Owner.Components`, sends the streaming detach notice, clears `Owner` and `Scene`, and only invokes virtual scene
  `Detach(false)` when `bAttached == true`). Shares the exact same scene-layer boundary as `SOCKET_DETACH` (§2.1) and
  `REBUILD` (§3.1): an unattached old component in `Owner.Components` is pure reflected state (remove from `Components`,
  clear `Owner = None`), while an attached old component (`bAttached == true`) is `NotYet::layer_absent` for the scene
  layer (no longer `NotRead`).

---

## 4. Summary table: disposition of every `NotRead` in `crates/ow-world/src/world/body_composition.rs` (UNVERIFIED)

| Existing `NotRead` site | Read disposition | Pure reflected state vs presentation / layer boundary |
|---|---|---|
| `REATTACH_UNREAD` / `REATTACH_OVERRIDE` | Single definition (`WillowPawn.ReattachWeapons`) in all 9 UPKs; `Some(None)` is no-op; overrides dispatch via VM in write phase | Pure reflected state / normal VM event dispatch |
| `HELD_WEAPON` | `WillowWeapon.AttachThirdPersonMeshToComponent`: sets `Instigator` if `None`, returns immediately if `ThirdPersonMesh == None`; else third-person visual mesh/anim attach | `ThirdPersonMesh == None`: pure reflected state; `ThirdPersonMesh != None`: `NotPorted` (third-person visual presentation) |
| `MESH_NOT_SKELETAL` | `Pawn.Mesh = None`, skip skeletal writes, apply `bUseMeshForCollision` (`CollisionComponent = None`), still dispatch `ReattachWeapons` | Pure reflected state |
| `SOCKET_DETACH` | `UActorComponent::DetachFromAny` (`Owner.DetachComponent` then recursive `SkeletalMeshComponent.DetachComponent`) | `bAttached == false`: no-op; `bAttached == true`: reflected-state unlink + `LayerAbsent` (scene `Detach(false)`) |
| `SOCKET_PARENT_ANIM` | `ParentAnimComponent != None` returns early from `AttachComponent` (no `Attachments`/`AttachedToSkelComponent` write) while `WorldBodyAttachComponent` still returns `true` | Pure reflected state (exact no-op returning `true`) |
| `SOCKET_DECAL` | Sets `parent.bAcceptsDynamicDecals = true` and calls `BeginDeferredReattach()` before `AttachComponent` | Pure reflected state via existing `component_setters::reattach_check` + `apply_flag` |
| `ACTOR_SOCKETS` | Searches `Actor.Components` for `Engine.SocketComponent` matching `SocketName` (adds local `Translation`/`Rotation`, attaches to actor); on miss delegates to `GetWorldBodyAttachmentBase()` (`Pawn.Mesh`) | Pure reflected state (delegates to `socket_plan` on `Pawn.Mesh` miss, else owner retry) |
| `other_target` | All 130+ non-`SkeletalMeshComponent` classes inherit `UActorComponent::WorldBodyAttachComponent`: delegates to `Owner.WorldBodyAttachComponent(..., None)` with relative transform delta | Actor-attached parent: pure reflected state; bone-attached parent: `LayerAbsent` (`BONE_TRANSFORM_LAYER`) |
| `REBUILD` | Copies `Data`, tears down entries in reverse (`IDT_ActorComponent`, `IDT_Object`, `IDT_Actor`, switches/customs), empties `Data`, runs fresh build | Unattached components/switches/customs: pure reflected state; attached scene detach -> `LayerAbsent`; async particle `ForceDetachDelegate` -> `NotPorted` |
| `CLIENT_APPLY` | `ApplyReplicatedInstanceDataState`: unpacks `SwitchStateBitField`/`ActiveSwitchValues`, runs zero-time switch rebuilds, applies `RemovedBodyCompositionPartsBitField`, updates `bNeedToApplyThisState` | Zero-time switches + removals: pure reflected state; timed switch transition timers -> `NotPorted` |
| `MENU_MODES` | Modes `1, 2, 4, 5` call `SetDepthPriorityGroup`, `SetOnlyOwnerSee`, `SetHidden`, and (`1, 2`) `TranslucencySortPriority = 255`; `PostInitBodyComposition` skips `Mesh`/`Cylinder`/gear-likeness outside modes `0, 3` | Modes `3, 4, 5` (and `1, 2` on non-`WillowPlayerPawn`): pure reflected state via `component_setters`; modes `1, 2` `WillowPlayerPawn` foot-IK -> `NotPorted` |
| `OBJECT_TEMPLATES` | `IDT_Object` attaches `SkelControlBase` to `AnimTree.SkelControlLists`; `IDT_ActorTemplate`/`IDT_PickupTemplate` spawn actors as `IDT_Actor (6)` entries and call `WorldBodyAttachActor` | Non-matching/client-skipped cases: `Made::No`; `SkelControlBase` -> `LayerAbsent` (`ANIM_LAYER`); actor/pickup spawn -> `NotPorted` |
| `unknown_type` | Any enum byte outside `{4, 5, 7, 9, 10, 11, 12}` is ignored (`Made::No`) | Pure reflected state (`Made::No`) |
| `HIT_REGION` | Visual gore replay (no-op if no active gore record) + `BodyHitRegionDefinition.BehaviorProviderDefinition` registration in `BehaviorKernel` (no-op if `None` or empty `BehaviorSequences`) | Empty/`None` provider: pure reflected state (exact no-op); active provider: `BehaviorKernel` register (`NotPorted` until wired) |
| `releasing_old` | Cross-ref `NATIVE_POSTINIT_BODYCOMP_SLOTNODE.md` §§2, 4 (`Actor.DetachComponent`) | Unattached: pure reflected state; `bAttached == true`: `LayerAbsent` (scene layer) |

**No Hub ruling needed:** every rule above is direct read native behavior with clean separation between pure reflected
state and explicit `LayerAbsent` / `NotPorted` boundaries for unported presentation/scene/spawn layers.

---

## 5. Synthetic test plan for the implementer (AGENTS.md rule 9)

All tests use invented classes and objects built with existing synthetic test helpers, zero game payloads:

1. **`ReattachWeapons` and `MESH_NOT_SKELETAL`:**
   - Held `WillowWeapon` with `ThirdPersonMesh == None` and `Instigator == None` -> sets `Instigator = owner` and
     succeeds; with `ThirdPersonMesh != None` -> refuses with `NotYet::NotPorted` (not `NotRead`).
   - Synthetic pawn class without `ReattachWeapons` (`Some(None)`) -> no-op; synthetic override of `ReattachWeapons` ->
     runs in write phase.
   - `ParentAttachmentIdentifier == 'Mesh'` on a non-skeletal component -> sets `Pawn.Mesh = None`, sets
     `CollisionComponent = None` when `bUseMeshForCollision == true`, skips skeletal writes, still runs `ReattachWeapons`.
2. **Socket and actor attachment (`SOCKET_PARENT_ANIM`, `SOCKET_DECAL`, `SOCKET_DETACH`, `ACTOR_SOCKETS`, `other_target`):**
   - `ParentAnimComponent != None` on skeletal parent -> skips `Attachments` and `AttachedToSkelComponent` writes, does
     **not** fall back to `attach_to_actor`, and returns success.
   - Exact `Engine.DecalComponent` on skeletal parent with `bAcceptsDynamicDecals == false` -> sets
     `bAcceptsDynamicDecals = true` and `bNeedsReattach = true` before writing the `Attachments` entry; decal subclass
     leaves `bAcceptsDynamicDecals` false.
   - `Parent::Owner` with `MeshSocketName` matching an `Engine.SocketComponent` in `Owner.Components` -> adds
     `SocketComp.Translation` / `Rotation` to the made `PrimitiveComponent` and attaches to `Owner`; missing socket
     delegates to `Pawn.Mesh` (if set) or falls back to `attach_to_actor`.
   - Non-skeletal actor-attached parent component (`StaticMeshComponent` / `CylinderComponent`) -> delegates to `Owner`
     with `SocketName = None` and parent's local `Translation`/`Rotation`.
   - `bAttached == true` on new component -> refuses with `NotYet::LayerAbsent` (scene layer), not `NotRead`.
3. **`REBUILD`, `CLIENT_APPLY`, `MENU_MODES`, `OBJECT_TEMPLATES`, `unknown_type`, `HIT_REGION`:**
   - Non-empty `InstanceDataState.Data` with switches, customs, and unattached components -> tears down in reverse
     (removing old components from `Owner.Components` and clearing `Owner`), empties `Data`, and rebuilds cleanly.
   - Non-authority owner with `bNeedToApplyThisState == true` and `SwitchStateBitField != 0` -> unpacks
     `ActiveSwitchValues`, updates switch `Int`, tears down old branch children, builds new branch children, and clears
     `bNeedToApplyThisState = false`.
   - Modes `1, 2, 4, 5` on a synthetic non-`WillowPlayerPawn` owner -> verifies `DepthPriorityGroup`, `bOnlyOwnerSee`,
     `HiddenGame`, `TranslucencySortPriority`, and `bNeedsReattach` match §3.3, and verifies `Mesh`/`CylinderComponent`
     hooks are skipped outside modes `0` and `3`.
   - Unknown `EInstanceDataType` byte (e.g., `13` / `99`) -> `Made::No`, zero writes; `IDT_Object` with non-`SkelControlBase`
     object -> `Made::No`; `IDT_ActorTemplate` with `IDR_Server` on `NM_Client` -> `Made::No`.
   - `ComponentData.HitRegionDefinition` pointing to a synthetic `BodyHitRegionDefinition` with
     `BehaviorProviderDefinition == None` (or empty `BehaviorSequences`) -> exact no-op, entry keeps
     `HitRegionDefinition` intact.

---

## 6. Real-game `bl-sdk` live-check plan (not run yet)

Follow `docs/verification/REALGAME_GROUND_TRUTH.md` (back up saves first, restore byte-identical saves/config/SDK
settings afterwards, run only in an explicit maintainer-approved real-game session):

1. **Rebuild and `ReattachWeapons`:** trigger `InitializePawnMeshes` on a spawned Maya pawn holding an equipped weapon
   and verify `InstanceDataState.Data` is replaced cleanly, `Weapon.bAttachedToInstigator` remains `true`, and
   `Pawn.Components` contains no duplicate old components.
2. **Hit region registration:** inspect a `WillowAIPawn` whose `BodyClassDefinition` attachments carry
   `BodyHitRegionDefinition` entries (e.g., a skag or loader critical spot) right after `InitializePawnMeshes`: verify
   `InstanceDataState.Data[i].ComponentData.HitRegionDefinition` holds the definition directly and that
   `BehaviorProviderDefinition` is registered only when non-`None` with non-empty `BehaviorSequences`.
3. **Menu mode toggles:** open the inventory/character menu (`SetInstanceDataMenuState`) so Maya's menu stand-in builds
   in `EBCAM_BackMenu (1)` / `EBCAM_BackMenuInspection (2)`, and inspect `DepthPriorityGroup`, `bOnlyOwnerSee`,
   `HiddenGame`, and `TranslucencySortPriority` (`255`) on the stand-in's made `PrimitiveComponent` entries.
4. **Skeletal parent with `ParentAnimComponent` and `SocketComponent`:** inspect an actor with an `Engine.SocketComponent`
   (or a body attachment attached to a skeletal child whose `ParentAnimComponent` is set) and verify the attachment
   offsets and `Attachments` array match §§2.2 and 2.4.
