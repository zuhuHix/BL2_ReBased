## 2026-12-05: Body composition unread native gaps in `ParityMode::Off`

AI-assisted (Antigravity). Clean-room implementation of every remaining unread native gap in `crates/ow-world/src/world/body_composition.rs` for `ParityMode::Off`, coded strictly from the published note `docs/verification/NATIVE_BODY_COMPOSITION_GAPS.md` (docs PR `#904`, decision `2026-12-05-31`, merge dependency for this PR). `ParityMode::Reference` is unchanged (registers neither `InitializePawnMeshes` nor `InitializeBodyComposition`). Every rule stays **UNVERIFIED** in the running game.

### What changed

- **Decode-skip, ancestry-order, and partial-write hardening:**
  - Wired `DefStore::is_skipped_or_inherited` (+ 64-hop runtime `archetype`) into `read_prop` so decoded property skips refuse write-free with typed `NotRead`; checked ancestry before residency in `plan_reattach` and `plan_hit_region`, checked `!vm.is_bound_unaudited(f)` before inlining `ReattachWeapons`, and included `class_code_loads` in `after_writes`.
- **`ReattachWeapons` and `MESH_NOT_SKELETAL`:**
  - `ParentAttachmentIdentifier == 'Mesh'` on a non-skeletal component writes `Pawn.Mesh = None`, skips skeletal writes, clears `CollisionComponent = None` when `BodyClass.bUseMeshForCollision` is true, and still runs `ReattachWeapons`.
  - Missing `ReattachWeapons` (`Some(None)`) is an exact no-op; canonical `WillowPawn.ReattachWeapons` skips non-`WillowWeapon` objects, sets `Instigator = owner` when `ThirdPersonMesh == None` and `Instigator == None`, and refuses `ThirdPersonMesh != None` with `NotYet::NotPorted` (`HELD_WEAPON`) write-free; script overrides and cold-state receivers dispatch `ReattachWeapons` through `actors::send_event` in the write phase.
- **Skeletal socket attach (`SOCKET_DETACH`, `SOCKET_PARENT_ANIM`, `SOCKET_DECAL`), `ACTOR_SOCKETS`, and `other_target`:**
  - `bAttached == true` on a socket-attached child (`SOCKET_DETACH`) or an old `Mesh`/`CylinderComponent` (`releasing_old`) refuses write-free with `NotYet::LayerAbsent(SCENE_LAYER)`; unattached old `Mesh`/`CylinderComponent` components are detached cleanly (`Owner.Components` / skeletal `Attachments` removal and `Owner = None`).
  - `ParentAnimComponent != None` (`SOCKET_PARENT_ANIM`) skips `Attachments` and `AttachedToSkelComponent` writes while returning `true` (so the owner retry `attach_to_actor` does not run and the child is not published as attached).
  - Exact `Engine.DecalComponent` (subclasses excluded) when `parent.bAcceptsDynamicDecals == false` (`SOCKET_DECAL`) preflights and applies `component_setters::apply_flag(parent, "bAcceptsDynamicDecals", true)` (setting `bNeedsReattach = true`) before `write_socket_attach`.
  - `Parent::Owner` with non-`None` `MeshSocketName` (`ACTOR_SOCKETS`) searches existing and earlier actor-attached `Engine.SocketComponent`s in `Owner.Components`, adding local `Translation`/`Rotation` to a made `PrimitiveComponent`; on miss delegates to `Pawn.Mesh` (planned or existing skeletal mesh) or falls back to `attach_to_actor`.
  - Non-skeletal actor-attached parent components (`other_target`) delegate to `Owner` with `SocketName = None` and the parent's local `Translation`/`Rotation`; bone-attached non-skeletal parents refuse with `NotYet::LayerAbsent(BONE_TRANSFORM_LAYER)` write-free.
- **Call-wide and walk gaps (`REBUILD`, `CLIENT_APPLY`, `MENU_MODES`, `OBJECT_TEMPLATES`, `unknown_type`, `HIT_REGION`):**
  - `REBUILD` tears down non-empty `InstanceDataState.Data` in reverse order for switches, customs, and unattached components, empties `Data`, and runs the fresh build; attached components refuse `LayerAbsent(SCENE_LAYER)`, deferred `ParticleSystemComponent` (`DeleteByOwner == false`) refuses `NotPorted`, `IDT_Object` `SkelControlBase` refuses `LayerAbsent(ANIM_LAYER)`, and `IDT_Actor` refuses `NotPorted`.
  - `CLIENT_APPLY` unpacks `SwitchStateBitField` / `ActiveSwitchValues` (respecting `BitsRequiredForMaxSwitchValue` / `Float` fallback and `MaxSwitchValue` clamping), applies zero-time switch changes, updates `bNeedToApplyThisState`, and refuses timed switch transitions (`Float >= 1e-8 && BitsRequiredForMaxSwitchValue != 0`) with `NotPorted`.
  - `MENU_MODES` applies `DepthPriorityGroup`, `bOnlyOwnerSee`, `HiddenGame`, and (modes 1/2) `TranslucencySortPriority = 255` via `component_setters`, gates `Mesh`/`CylinderComponent`/gear-likeness to modes 0 & 3 and `owner_no_see` to mode 0, and refuses modes 1/2 on `WillowPlayerPawn` with `NotPorted`.
  - `unknown_type`, non-`SkelControlBase` `IDT_Object`, `Object == None` templates, non-`Actor` `IDT_ActorTemplate`, and `IDR_Server` (0) templates on `NM_Client` (3) resolve to `Made::No`; `SkelControlBase` on a skeletal parent refuses `LayerAbsent(ANIM_LAYER)`, and active actor/pickup templates refuse `NotPorted`.
  - `HIT_REGION` is an exact no-op when `HitRegionDefinition` is not a `WillowGame.BodyHitRegionDefinition`, `BehaviorProviderDefinition == None`, or `BehaviorSequences` is empty; non-empty `BehaviorSequences` refuses `NotPorted` write-free.

### Verification

- Synthetic unit tests in `crates/ow-world/src/world/body_composition_tests.rs` and `crates/ow-world/src/world/body_composition_socket_tests.rs` (117 tests, 0 failures; `ParityMode::Reference` unchanged).
- All rules remain **UNVERIFIED** in the running game (no real-game session run).
