# Decision 2026-12-05-107: native analysis closing attribute balanced-context, weapon-hold, proxy, and primitive-scale gaps

AI-assisted (Antigravity).

## Context

On `origin/main` (`67c36a1af`), five runtime modules retained **14 literal `NotYet.not_read` stops** (18 call sites)
blocking clean reclassification or implementation:
- `crates/ow-attr/src/resolve_native.rs` (`L78`, `L108`)
- `crates/ow-attr/src/context_resolvers/balanced.rs` (`L89`, `L105`)
- `crates/ow-world/src/world/weapon_hold.rs` (`L68` called at `L97` [from `L163`, `L178`] and `L146` [from `L175`])
- `crates/ow-world/src/world/proxy_natives.rs` (`L114` [at `L160`, `L165`, `L230`], `L175`, `L184`, `L228`, `L253`)
- `crates/ow-world/src/world/primitive_scale.rs` (`L87`, `L119`, `L122`, `L126`)

In addition, three fitted or open items remained in their cited notes: `AttributeDefinitionMultiContext` inheritance of
`ContextResolverChain`, the parent-recursion receiver in `BodyClassDefinition.GetWeaponHoldDef` /
`GetFirstPersonWeaponHoldDef`, and the unnamed `Owner` object-flag bits and 16-byte `Scale` shift in
`PrimitiveComponent.SetScale`.

## Decision

Record the own-words clean-room analysis in
[NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md](../../verification/NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md), index it
in [NATIVE_INDEX.md](../../verification/NATIVE_INDEX.md), add a dated row to [GATES.md](../../verification/GATES.md),
and add brief cross-links in the four cited verification records (`NATIVE_RESOLVE_CONTEXT.md`,
`NATIVE_GET_WEAPON_HOLD_DEF.md`, `NATIVE_PAWN_INTERACTION_PROXY.md`, and `NATIVE_PRIMITIVE_SETSCALE.md`), keeping all
production code edits for separate implementer lanes:

1. **Host residency and code/store boundaries (`resolve_native.rs` `L78`/`L108`, `balanced.rs` `L89`/`L105`,
   `weapon_hold.rs` `L68`, `proxy_natives.rs` `L114`/`L175`, `primitive_scale.rs` `L87`/`L122`):** Confirm zero lazy
   package loads across all five native paths; reclassify unloaded-handle, missing-store-package, and unloaded-event
   stops from `NotRead` to `LayerAbsent` / `NotPorted`. Confirm across all 9 code packages that zero native-only
   stand-in classes implement `Engine.IBalancedActor` (9 direct implementers), `WillowGame.IPlayerBehavior` (2), or
   `WillowGame.IPlayerMaster` (1), and that `CollisionChanged` has only 3 cooked exports (`Actor`, `Volume`,
   `PhysicsVolume`).
2. **`BalancedActorAttributeContextResolver.GetAttributeContext` refinement:** Record that the native calls virtual
   `Object.QueryInterface(Engine.IBalancedActor)` and returns the implementing object (which may be a delegated target
   on `ActorComponent`, `Controller`, `Pawn`, or other `QueryInterface` overrides across the 15 distinct
   `QueryInterface` bodies found in all 2,355 `Object` / `Actor` vtables).
3. **`Actor.SetCollisionSize` (`L184`) and `Actor.SetHardAttach` (`L228`, `L253`):**
   - Decode `Actor.FindTouchingActors` (`ActorOverlapCheck`, cylinder/component `IsOverlapping`, `Actor.IsBlockedBy`,
     `BeginTouch`, and `EndTouch`) in full, closing `L184`.
   - Confirm across all 322 native `Actor` vtables that only 2 `SetHardAttach` implementations exist (`Actor` for 303
     non-`Pawn` actors and `Pawn` for 19 `Pawn` classes, which also preserves `Floor`), closing `L228`.
   - **Correct `NATIVE_PAWN_INTERACTION_PROXY.md` section 4 (`L253`):** both internal `SetBase` calls inside
     `SetHardAttach` pass `bNotifyActor = false`, so `BaseChange()` never fires during `SetHardAttach` (and neither
     `SetHardAttach` nor `SetBase` checks `this.bDeleteMe`).
4. **`PrimitiveComponent.SetScale` (`L119`, `L126`):** Name the exact `Owner` object-flag exclusion
   (`RF_PendingKill | RF_ClassDefaultObject | RF_ArchetypeObject`), explain the 16-byte layout shift (`_LocalToWorld`
   and `CachedParentToWorld` 16-byte alignment), and audit all 6 `PrimitiveComponent.UpdateTransform` bodies (79
   primitives) and all 23 `Actor.ForceUpdateComponents(false)` bodies (322 actors), reclassifying `L119` and `L126`
   from `NotRead` to `NotPorted` / `LayerAbsent`.

## Verification status

- **Verified against cooked packages (9 code packages):** class hierarchies, `AttributeDefinitionMultiContext`
  inheritance of `ContextResolverChain`, `BodyClassDefinition` having 0 subclasses, `CollisionChanged` 3-export
  disassembly, and `UClass` interface-table counts (150 interfaces; 9 `IBalancedActor`, 2 `IPlayerBehavior`, 1
  `IPlayerMaster` direct implementers).
- **UNVERIFIED in the running game:** all binary-derived rules above (no bl-sdk session was run; live checks are
  recorded at the end of `NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md`).
- **Docs-only scope:** no production code or `ROADMAP.md` / `THIRD_PARTY.md` / `LICENSE` edited.
