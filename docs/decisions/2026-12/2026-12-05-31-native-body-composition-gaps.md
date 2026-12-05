## 2026-12-05: Record remaining InstanceDataHelper.InitializeBodyComposition native gaps

AI-assisted (Antigravity). Lane `ANALYST-BODY-COMPOSITION-GAPS`, analyst only. Docs only: no code, no dependency, and
no bounds check changed.

- **Why:** `crates/ow-world/src/world/body_composition.rs` holds the largest remaining cluster of `NotRead` stops in
  the workspace (`REATTACH_UNREAD`, `REATTACH_OVERRIDE`, `HELD_WEAPON`, `MESH_NOT_SKELETAL`, `SOCKET_DETACH`,
  `SOCKET_PARENT_ANIM`, `SOCKET_DECAL`, `ACTOR_SOCKETS`, `other_target`, `REBUILD`, `CLIENT_APPLY`, `MENU_MODES`,
  `OBJECT_TEMPLATES`, `unknown_type`, `HIT_REGION`, plus `releasing_old`). Reading the exact native behavior of each
  path in `Borderlands2.exe` separates pure reflected-state rules from presentation, scene, and spawn boundaries so an
  implementation lane can close the `NotRead` stops cleanly.
- **What:**
  - the new note `docs/verification/NATIVE_BODY_COMPOSITION_GAPS.md`;
  - one updated row and three new rows in `docs/verification/NATIVE_INDEX.md`;
  - a docs-only row in `docs/verification/GATES.md`.
- **Evidence:** local read-only headless Ghidra 12.1.4 readings under `tools/ue_lock.ps1` against `Borderlands2.exe`
  (`Engine.InstanceDataHelper.InitializeBodyComposition`, `ApplyReplicatedInstanceDataState`, per-entry teardown,
  `SetInstanceDataSwitch`, `Engine.Actor.WorldBodyAttachComponent`, `Engine.Actor.FindSocket`,
  `Engine.ActorComponent.WorldBodyAttachComponent`, `Engine.SkeletalMeshComponent.WorldBodyAttachComponent`,
  `Engine.SkeletalMeshComponent.AttachComponent`, `Engine.SkeletalMeshComponent.DetachComponent`,
  `Engine.ActorComponent.DetachFromAny`, `Engine.Actor.DetachComponent`, `Engine.ActorComponent.BeginDeferredReattach`,
  `Engine.PrimitiveComponent` menu setters, `SkelControlBase` attachment/removal, `IDT_ActorTemplate` /
  `IDT_PickupTemplate` spawning, and `BodyHitRegionDefinition` behavior-provider registration / gore replay),
  constructor dispatch scan across all native `ActorComponent` subclasses in `Borderlands2.exe`, cooked package layouts
  and enum decoding (`Core.upk`, `Engine.upk`, `GearboxFramework.upk`, `WillowGame.upk`), and UnrealScript inspection
  across all nine code packages (`WillowPawn.ReattachWeapons`, `WillowWeapon.AttachThirdPersonMeshToComponent`,
  `WillowWeapon.DetachThirdPersonMesh`). Raw output stays under ignored `local/analysis/bodycomp_gaps/`.
- **Findings** (all **UNVERIFIED** in the running game):
  - **`ReattachWeapons` and `MESH_NOT_SKELETAL`:** `WillowGame.WillowPawn.ReattachWeapons` is the sole definition in
    all nine cooked code packages; `WillowWeapon.AttachThirdPersonMeshToComponent` sets `Instigator` if `None` and
    returns immediately when `ThirdPersonMesh == None` (pure reflected state), while non-`None` `ThirdPersonMesh` is
    third-person visual presentation (`NotPorted`). Non-skeletal `Mesh` attachments set `Pawn.Mesh = None`, skip
    skeletal writes, apply `bUseMeshForCollision`, and still dispatch `ReattachWeapons`.
  - **Socket, actor, and non-skeletal attachment:** `SOCKET_DETACH` calls `Engine.ActorComponent.DetachFromAny` (no-op
    when `bAttached == false`; reflected-state unlink + scene `Detach(false)` `LayerAbsent` when `bAttached == true`);
    `SOCKET_PARENT_ANIM` (`ParentAnimComponent != None`) returns early from `AttachComponent` with no `Attachments` or
    `AttachedToSkelComponent` writes while `WorldBodyAttachComponent` still returns `true` (pure reflected state);
    `SOCKET_DECAL` sets `parent.bAcceptsDynamicDecals = true` and calls `BeginDeferredReattach` (reusing existing
    `component_setters.rs`); `ACTOR_SOCKETS` searches `Actor.Components` for `Engine.SocketComponent` matching
    `SocketName` (applying local `Translation`/`Rotation`) and on miss delegates to `GetWorldBodyAttachmentBase()`
    (`Pawn.Mesh`); `other_target` is uniform across all 130+ non-`SkeletalMeshComponent` classes (all inherit
    `Engine.ActorComponent.WorldBodyAttachComponent`, delegating to `Owner.WorldBodyAttachComponent(..., None)` with
    relative transform delta).
  - **Rebuild, client apply, menu modes, object/template entries, and hit regions:** `REBUILD` copies and tears down
    old `InstanceDataState.Data` entries in reverse before emptying `Data` and running a fresh build; `CLIENT_APPLY`
    unpacks `SwitchStateBitField` / `ActiveSwitchValues`, runs zero-time switch rebuilds, applies
    `RemovedBodyCompositionPartsBitField`, and updates `bNeedToApplyThisState`; `MENU_MODES` applies
    `SetDepthPriorityGroup`, `SetOnlyOwnerSee`, `SetHidden`, and (`EBCAM_BackMenu` / `EBCAM_BackMenuInspection`)
    `TranslucencySortPriority = 255` via `component_setters.rs` and gates `PostInitBodyComposition` steps by mode;
    `IDT_Object` attaches `SkelControlBase` to `AnimTree.SkelControlLists`; `IDT_ActorTemplate` and `IDT_PickupTemplate`
    spawn actors recorded as `IDT_Actor (6)` entries; unknown `EInstanceDataType` values are `Made::No`; and
    `HIT_REGION` performs optional visual gore replay (no-op without an active gore record) plus
    `BodyHitRegionDefinition.BehaviorProviderDefinition` registration in `BehaviorKernel` (exact no-op when `None` or
    empty `BehaviorSequences`). Zero Hub rulings needed.
- **Verification:** docs only (runtime refusals remain on `main` awaiting implementation);
  `python tools/decisions_index.py --check`, `python -I -S tools/leak_gate.py`, and `git diff --check` pass cleanly
  (no code or tests changed). All rules stay **UNVERIFIED** in the running game until checked with `bl-sdk`.
