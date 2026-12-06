## 2026-12-05: Clean-room analysis of remaining `particle_activation` `NotRead` gaps

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-PARTICLE-ACTIVATION-GAPS`, branch
`docs/native-particle-activation-gaps`); no runtime code is edited here, and a separate clean-room implementer lane
codes these contracts from [NATIVE_PARTICLE_ACTIVATION_GAPS.md](../../verification/NATIVE_PARTICLE_ACTIVATION_GAPS.md)
alone. Every behavioral rule is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Record clean-room native rules and port-boundary reclassifications analyzing the 14 listed `NotRead` stops in
`crates/ow-inventory/src/attach_mesh/particle_activation.rs` on `origin/main` (`36afe7232`) (docs-only; the runtime
`NotRead` refusals remain present on `main` until an implementer PR lands):

1. **`StopAudio` and `LoopingAkPlayingInfo` (`particle_activation.rs:423`, `404`):**
   - Native `LoopingAkPlayingInfo` playing test requires **both** `SourceComponent` non-null **and** `AkPlayingId`
     non-zero before querying the audio component; either field null/zero is immediately not playing (retiring
     `LOOPING_UNREAD`).
   - `StopLoopingAudioEvent` is posted only when the looping sound is playing; `StopAudioEvent` is posted only when
     `!destroyed`, `Template` is non-null, `StopAudioEvent` is non-null, and (in a game session) `Owner` is non-null.
   - When `destroyed` is true, `Template` is not read at all (skip template residency check), while `bStartEventPlayed`
     and `LoopingAkPlayingInfo` are still cleared. When `!destroyed`, an unloaded/failed/stand-in template is
     reclassified from `NotRead` to `NotPorted`.
2. **`PhysxParticleSystemRef` swap (`particle_activation.rs:450`):**
   - Native `SetTemplate` calls `ParticleSystem.EffectiveParticleSystemAfterPhysXMutator()`, which performs a
     single-hop swap to `PhysxParticleSystemRef` iff `PhysxParticleSystemRef` is set and `Engine.PhysXLevel` (0, 1, or
     2 — the same `EngineObject.PhysXLevel` int already modeled by `ow-world`'s `physx_level`) matches the
     corresponding `bLoadIfPhysXLevel0`, `bLoadIfPhysXLevel1`, or `bLoadIfPhysXLevel2` bool.
   - In Off: no swap (and no `EngineObject` lookup) when `PhysxParticleSystemRef` is absent or all three flags are
     false; otherwise read `EngineObject.PhysXLevel` (`LayerAbsent` for missing `EngineObject`, `NotPorted` if
     unloaded, `VmError::Script` if wrong kind) and single-hop swap when matched (retiring `PHYSX` `NotRead`).
3. **Conditional update, deferred reattach, and `UpdateTransform` (`particle_activation.rs:362`, `365`, `509`, `513`,
   `523`, `525`, `621`):**
   - `ConditionalUpdateComponent` (`362`, `365`) directly runs `ParticleSystemComponent` detach and immediate reattach
     when `bAttached && bNeedsReattach` -> single **`NotPorted`** refusal (scene detach/reattach not ported).
   - `BeginDeferredReattach` and `BeginDeferredUpdateTransform` owned branch (`509`, `523`): refine `static_owner` to
     require residency (`NotPorted` if unloaded) and exclude `destroyed` (pending-kill) and template/CDO owners;
     when triggered -> **`NotPorted`** (immediate `Owner.ForceUpdateComponents` body already read in
     `NATIVE_ATTACH_MESH_TO_PICKUP.md` section 2.1, scene update not ported).
   - `BeginDeferredReattach` ownerless branch (`513`): exact no-op (only `bNeedsReattach := true`) when `Scene` is zero
     OR (`!bAttached && !destroyed`); **`NotPorted`** when `Scene` is non-zero and (`bAttached || destroyed`).
   - `ParticleSystemComponent.UpdateTransform` (`525`, `621`): exact no-op when `!bIsActive`; **`NotPorted`** when
     `bIsActive` (recomputes transform matrices, `Bounds`, octree, scene proxy, and physics kinematic data).
4. **Residency guards and `ParticleEngineFlags` (`particle_activation.rs:677`, `689`):**
   - Reclassify `require_resident_particle` (`689`) from `NotRead` to **`NotPorted`** (lazy-load/stand-in host
     boundary; native `ConditionalPostLoad` does not lazy-load from disk).
   - Audit all nine engine session/render settings read by `SetTemplate` and `ActivateSystem` (and verify
     `ParticleSystemLODMethod` and `EDetailMode` enum values from `Engine.upk`); reclassify missing
     `ParticleEngineFlags` (`677`) from `NotRead` to **`LayerAbsent`**.
5. **`SetTemplate(None)` (`particle_activation.rs:703`) and `ActivateSystem` with `Template == None` (`756`):**
   - Implement `SetTemplate(None)` in full: `!particles_allowed` writes only `Template := None`; otherwise writes
     `bIsViewRelevanceDirty := true`, `bWasCompleted := false`, runs `ResetParticles(old != None)` on non-template
     components (`bIsActive := false`, empties `SMComponents`/`SMMaterialInterfaces` when `old` was non-null, runs
     `StopAudio` on `old`), writes `Template := None`, `bAcceptsLights := false`, `WarmupTime := 0.0`, and skips
     `ConditionalUpdateComponent`, `ActivateSystem`, `InitParticles`, and `BeginDeferredReattach`.
   - Implement `ActivateSystem` with `Template == None` in full: skips step 4 (timings/`StopAudio`), turns LOD distance
     and `SetLODLevel` and inner `InitParticles` into no-ops, sets `automatic` to `bOverrideLODMethod && LODMethod != 1`,
     and executes all component-level flag writes, deferred transform update, owner conditional update / ownerless
     `UpdateTransform`, forced-lowest override writes, component `WarmupTime` check, `AccumTickTime := 0.0`, and
     `LastRenderTime`.
6. **`ParityMode::Reference`:** remains unbound. Analysis covers all 14 listed stops in `particle_activation.rs` (runtime refusals remain on `main` until implemented).

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, `git diff --check`, LF/no-BOM blob verification,
  `NATIVE_INDEX.md` pipe-count verification, and clean-room prose hygiene checks.
- All behavioral rules remain **UNVERIFIED** in the running game until a live `bl-sdk` session confirms section 9 of
  `NATIVE_PARTICLE_ACTIVATION_GAPS.md`.
