## 2026-12-05: World level-control, trace, animation lookup, and spawn-balance gaps analysis

AI-assisted (Antigravity). Docs-only clean-room analyst lane `ANALYST-WORLD-LEVEL-CONTROL-AND-SPAWN-GAPS` closing all
14 remaining literal `NotYet.not_read(...)` stops across six `crates/ow-world` files on `origin/main` (`67c36a1af`):
`spawn_balance.rs` (`L62`, `L68`), `touch_trace.rs` (`L60`, `L65`), `world/all_controllers.rs` (`L49`, `L90`),
`world/anim_node_lookup.rs` (`L193`, `L200`, `L211`), `world/control_arrays.rs` (`L167`, `L179`, `L206`), and
`world/physx_level.rs` (`L129`, `L138`).

### Decision

Record the own-words native and UnrealScript findings in
[NATIVE_WORLD_LEVEL_CONTROL_AND_SPAWN_GAPS.md](../../verification/NATIVE_WORLD_LEVEL_CONTROL_AND_SPAWN_GAPS.md), index
them in [NATIVE_INDEX.md](../../verification/NATIVE_INDEX.md), cross-link the six cited `NATIVE_*.md` verification
notes, and hand implementation to separate clean-room implementer lanes:

1. **`spawn_balance.rs` (`L62`, `L68`):** `PopulationFactoryBalancedAIPawn.SetupBalancedPopulationActor` passes its
   explicit `PawnBalanceDefinition` directly to pure-UnrealScript `Pawn.InitializeBalanceDefinitionState` (never
   scanning a package by `AIPawnArchetype`, and tolerating `None`). Reclassify `L62` and `L68` from `NotRead` to
   `LayerAbsent` / `NotPorted` (missing population-factory input and host residency boundaries).
2. **`touch_trace.rs` (`L60`, `L65`):** `DroppedPickup.TouchPickupTrace` delegates to the world single-line and
   multi-line checks, which do not reject `Start == End` and run solid-space CSG BSP classification (`Model` fast
   zero-extent traversal, `0.001` plane tolerance, pullback `0.5 / segment_length`, not one-sided triangles) followed by
   the collision octree's zero-delta-safe zero-extent traversal. Remove `NotRead` on `ZERO_LENGTH` (`L60`) and
   reclassify `LEVEL_PART` (`Sweep.Unsupported`, `L65`) to `LayerAbsent` / `NotPorted` (level BSP collision in the
   collision service).
3. **`world/all_controllers.rs` (`L49`, `L90`):** `WorldInfo.AllControllers` reads resident `ControllerList` /
   `NextController` pointers with zero lazy loads (`L49` -> `LayerAbsent` / `NotPorted`) and uses a single live cursor
   advancing `Cursor = Current.NextController` before executing the loop body in both unfiltered and filtered loops
   (`L90` -> `NotPorted` for VM live-cursor iterator stepping).
4. **`world/anim_node_lookup.rs` (`L193`, `L200`, `L211`):** Across all 58 `AnimNode`-family class tables, only two
   `GetNodes` bodies exist (`AnimNode` leaf append, `AnimNodeBlendBase` pre-order `Children[*].Anim` DFS with search-tag
   dedup), settling `!plan.initialise` (`L193`, with empty `SlotNodes`). `WillowPawn.PostInitBodyComposition` never
   lazy-loads (`L200` -> `LayerAbsent` / `NotPorted` or `VmError.Script`) and tolerates `BodyClass == None` (`L211`):
   `ArmBoneBlend`, `LeftHandIK`, `bUsingFootIK`, and `SlotNodes` run unconditionally, `HeadLookAt` is set to `None`, and
   `AimOffset` looks up `CurrentStance.AimOffsetName` (if non-`None`) else `BodyClass.AimOffsetNodeName` else `None`.
5. **`world/control_arrays.rs` (`L167`, `L179`, `L206`):** `SkeletalMeshComponent.InitSkelControls` truncates list index
   `i` directly to its low 8 bits with no `> 255` bounds check (`L167`, `L179`: mirror truncation or keep an explicit host
   guard, not `NotRead`). `SkelControlBase.ControlTickTag` is `CPF_Transient` in `Engine.upk`, and `InitSkelControls`
   simply skips duplicate `SkelControlTickArray` insertion when `ControlTickTag == Component.TickTag` while still
   testing `bPostPhysicsController` and advancing `NextControl` (`L206`: remove `NotRead`).
6. **`world/physx_level.rs` (`L129`, `L138`):** `SkeletalMeshComponent.SetHasPhysicsAssetInstance` never lazy-loads
   (`L129` -> `LayerAbsent` / `NotPorted`). On `true -> false` (`L138`), it invokes `TermArticulated` with no scene (same body
   across all four `SkeletalMeshComponent` class tables) and clears `bHasPhysicsAssetInstance = false`: if
   `PhysicsAssetInstance == None`, `TermArticulated` is a no-op (clear flag directly); if `PhysicsAssetInstance != None`,
   it tears down PhysX constraints and rigid bodies via `TermInstance` and nulls `PhysicsAssetInstance`
   (`LayerAbsent` on the rigid-body physics layer, not `NotRead`).

### Verification status

- **Verified against packages/script:** `PopulationFactoryBalancedAIPawn.SetupBalancedPopulationActor`,
  `Pawn.InitializeBalanceDefinitionState`, `Pawn.ApplyBalanceDefinitionCustomizations`, `WillowPlayerPawn.PostInitAnimTree`,
  `CPF_Transient` flags in `Engine.upk`, and property declarations in `Engine.upk` / `WillowGame.upk`.
- **UNVERIFIED in the running game:** every binary-derived rule above (from local read-only Ghidra 12.1.4 analysis of
  `Borderlands2.exe`; raw output stays under ignored `local/analysis/world_lvl_ctrl_spawn/`). No bl-sdk session was
  granted; section 8 of the verification record lists the live confirmation checks.
