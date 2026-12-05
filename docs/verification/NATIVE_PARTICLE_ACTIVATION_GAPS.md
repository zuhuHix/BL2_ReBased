# `ParticleSystemComponent` activation and `SetTemplate` remaining `NotRead` gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-PARTICLE-ACTIVATION-GAPS`, decision `2026-12-05-68`. The native
rules were read from `Borderlands2.exe` locally with the project's Ghidra tooling (`tools/ghidra/run.ps1 -ReadOnly`,
under the machine lock), and property layouts and enum values were verified against the installed cooked packages
(`tools/ghidra/class_layout.py` and `research/native_count.py` on `Engine.upk`). Everything here is written in our own
words: no decompiler output, pseudo-code, addresses, offsets, bit positions, vtable indices, or listing structure is
reproduced here, and all raw outputs remain under ignored `local/analysis/`. **Every behavioral rule below is
UNVERIFIED in the running game** until confirmed by the live `bl-sdk` session in section 9.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules in
`crates/ow-inventory/src/attach_mesh/particle_activation.rs` from this note alone, building on
[NATIVE_PARTICLE_ACTIVATION.md](NATIVE_PARTICLE_ACTIVATION.md),
[NATIVE_SPAWN_PICKUP_PARTICLES.md](NATIVE_SPAWN_PICKUP_PARTICLES.md),
[NATIVE_ATTACH_MESH_TO_PICKUP.md](NATIVE_ATTACH_MESH_TO_PICKUP.md), and
[NATIVE_GETPHYSXLEVEL_AND_AFTER.md](NATIVE_GETPHYSXLEVEL_AND_AFTER.md).

**What this note covers.** The 14 listed `NotRead` stops in
`crates/ow-inventory/src/attach_mesh/particle_activation.rs` on `origin/main` (`36afe7232`). This branch is docs-only:
analysis is complete for these 14 listed stops, while the runtime `NotRead` refusals remain present on `main` until a
follow-up implementer PR lands. Once implemented, those 14 stops are replaced by behavior, typed `LayerAbsent` (absent
engine/audio/particle/camera/clock/scene/flags service layers), or typed `NotPorted` (unported scene detach/reattach,
static-owner immediate component refresh, active ownerless transform update, lazy-load/stand-in residency guards,
editor/non-game sessions, delay-range draws, and LOD-level changes). `ParityMode::Reference` remains unbound.

## Summary

| Site in `particle_activation.rs` | Current `NotRead` | Native rule (own words) | New Off behavior | Confidence | Status |
|---|---|---|---|---|---|
| `362`, `365` (`conditional_update`) | `REATTACH_OWNER`, `REATTACH_SCENE` | `ConditionalUpdateComponent` (called only when `Owner` is set) does not call the owner's update; when `bAttached` and `bNeedsReattach` are both set, it directly runs `ParticleSystemComponent` detach (clearing `bAttached`, stopping audio, resetting instances) and immediate reattach (light environment, `bAcceptsLights`, `TickGroup`, scene proxy, optional `InitParticles` / `ActivateSystem`, `bJustAttached`). | Single **`NotPorted`** refusal on `bAttached && bNeedsReattach` inside `conditional_update` (scene detach/reattach not ported). | high | UNVERIFIED |
| `404` (`stop_audio`), `689` (`require_resident_particle`) | `OLD_NOT_LOADED`, `T_NOT_LOADED`, unloaded component/template | Neither `SetTemplate`, `ActivateSystem`, nor `StopAudio` lazy-loads packages from disk (`ConditionalPostLoad` is a no-op on already-loaded objects). In `StopAudio`, when the component is being destroyed (`destroyed`), `Template` is never read at all. | Skip template residency check in `stop_audio` when `destroyed` is true; otherwise reclassify unloaded/failed/short/stand-in residency checks to **`NotPorted`**. | high | UNVERIFIED |
| `423` (`stop_audio`) | `LOOPING_UNREAD` | The looping-sound playing test requires **both** `SourceComponent` non-null **and** `AkPlayingId` non-zero, then queries the audio component. Either field zero/null means not playing; `StopLoopingAudioEvent` is posted only when playing; `StopAudioEvent` is posted only when not destroyed and (in a game session) `Owner` is non-null. | **Implemented** (section 2): `SourceComponent == None` or `AkPlayingId == 0` is not playing; both set -> `LayerAbsent` (`AUDIO_LAYER`). | high | UNVERIFIED |
| `450` (`set_template`) | `PHYSX` | Before the particles-allowed check, when `NewTemplate` is set in a game session (not cooking, engine present), `EffectiveParticleSystemAfterPhysXMutator` swaps to `PhysxParticleSystemRef` in a single hop iff `PhysxParticleSystemRef` is set and the engine's `PhysXLevel` (0, 1, or 2 — the same `EngineObject.PhysXLevel` read by `Engine.GetPhysXLevel`) matches the corresponding `bLoadIfPhysXLevel0`, `bLoadIfPhysXLevel1`, or `bLoadIfPhysXLevel2` bool. | **Implemented** (section 3): no swap if `PhysxParticleSystemRef` is absent or all three flags are false; otherwise read `EngineObject.PhysXLevel` (`LayerAbsent` for missing engine object) and single-hop swap when the level matches. | high | UNVERIFIED |
| `509` (`deferred_reattach`), `523` (`transform_refusals`) | `REATTACH_OWNER`, `C2` | Both `BeginDeferredReattach` and `BeginDeferredUpdateTransform` share the exact same owned branch: they call `Owner`'s immediate component update (`NATIVE_ATTACH_MESH_TO_PICKUP.md` section 2.1 step 3) only when `(bStatic \|\| bTickIsDisabled) && !bDeleteMe && !pending_kill && !is_template_owner`. | Exclude `destroyed` and template/CDO owners (checking `Owner` residency as **`NotPorted`** first); when the refined guard triggers -> **`NotPorted`**. | high | UNVERIFIED |
| `513` (`deferred_reattach`) | `REATTACH_SCENE` | In `BeginDeferredReattach`'s ownerless branch, when `bAttached` is false and the component is not pending kill, the reattach context exits immediately as a no-op even if `Scene` is non-zero. Only when `Scene` is non-zero and (`bAttached` or pending kill) does it run immediate detach/reattach. | When `Scene` is zero, or (`!bAttached && !destroyed`), plan only `bNeedsReattach := true`; otherwise **`NotPorted`**. | high | UNVERIFIED |
| `525` (`transform_refusals`), `621` (`activate_with`) | `D` | Both ownerless `bAttached` paths call `ParticleSystemComponent`'s `UpdateTransform`. When `bIsActive` is **false**, it returns immediately with zero writes. When `bIsActive` is **true**, it recomputes local/world transform matrices (clamping near-zero scale), recomputes `Bounds`, updates physics kinematic data, and (unless `bSkipUpdateDynamicDataDuringTick`) updates octree, scene proxy transform, and active particle list. | When `Owner == None && bAttached`: no-op if `!bIsActive`; **`NotPorted`** if `bIsActive`. | high | UNVERIFIED |
| `677` (`engine_flags`) | `FLAGS` | All nine engine globals read across `SetTemplate` and `ActivateSystem` are audited (section 6); `ParticleEngineFlags` is a host/harness world-configuration service (Hub ruling 1 on #597). | **`LayerAbsent`** (missing particle engine flags service layer). | high | UNVERIFIED |
| `703` (`run_set_template`) | `SetTemplate(None)` | `SetTemplate(None)` is not a bare `Template := None`: when particles are allowed, it writes `bIsViewRelevanceDirty := true`, `bWasCompleted := false`, runs the reset on non-template components (clearing `bIsActive`, emptying `SMComponents`/`SMMaterialInterfaces` when `Template` changed, and running `StopAudio` on the old template), writes `Template := None`, clears `bAcceptsLights := false`, zeros `WarmupTime := 0.0`, and skips `ConditionalUpdateComponent`, `ActivateSystem`, `InitParticles`, and `BeginDeferredReattach`. | **Implemented** (section 7). | high | UNVERIFIED |
| `756` (`run_activate_system`) | `ActivateSystem` with `Template == None` | `ActivateSystem` with `Template == None` is not a no-op: it skips template timings and `StopAudio` (step 4), turns LOD distance/level updates and inner emitter initialization into no-ops, treats `automatic` as false unless `bOverrideLODMethod` is set, and still executes all component-level flag writes, `bJustAttached`, deferred transform update, owner conditional update (or ownerless `UpdateTransform`), forced-lowest LOD override writes, component `WarmupTime` check, `AccumTickTime := 0.0`, and `LastRenderTime`. | **Implemented** (section 8). | high | UNVERIFIED |

## 1. Enum values verified from `Engine.upk`

From the installed `Engine.upk` enum exports (retiring `NATIVE_PARTICLE_ACTIVATION.md`'s unread LOD method names):

- **`Engine.ParticleSystem.ParticleSystemLODMethod`:**
  - `0` = `PARTICLESYSTEMLODMETHOD_Automatic`
  - `1` = `PARTICLESYSTEMLODMETHOD_DirectSet`
  - `2` = `PARTICLESYSTEMLODMETHOD_ActivateAutomatic`
  - `3` = `PARTICLESYSTEMLODMETHOD_MAX`
  This confirms why the binary tests `LODMethod != 1` for "automatic" (both `Automatic` and `ActivateAutomatic`) and
  writes `1` (`PARTICLESYSTEMLODMETHOD_DirectSet`) under forced lowest LOD.
- **`Engine.Scene.EDetailMode`:**
  - `0` = `DM_Low`
  - `1` = `DM_Medium`
  - `2` = `DM_High`
  - `3` = `DM_MAX`

## 2. `StopAudio` and the `LoopingAkPlayingInfo` test (`particle_activation.rs:423` and `404`, UNVERIFIED)

### 2.1 Native behavior

The component's stop-audio helper runs inside both the reset (reading the old `Template`) and activation step 4
(reading the new `Template`). Its exact sequence is:

1. **Entry gate:** if `AudioEnabled` is false, or if neither `GIsGame` is true nor `Owner` is null, return immediately
   with no reads of `Template` or `LoopingAkPlayingInfo` and no writes.
2. **`StopAudioEvent`:** if the component does **not** have the begin-destroy object flag set (`!destroyed`),
   `Template` is non-null, and `Template.StopAudioEvent` is non-null, invoke the component's audio-post helper on
   `Template.StopAudioEvent`:
   - when `Owner` is non-null, it posts the event through the owner's audio path;
   - when `Owner` is null and `GIsGame` is true, the audio-post helper returns immediately without posting (when
     `Owner` is null outside a game session, it posts through the editor audio preview path).
3. **`LoopingAkPlayingInfo` playing test:** inspect `LoopingAkPlayingInfo` (`SourceComponent` and `AkPlayingId`):
   - if **`SourceComponent` is null OR `AkPlayingId` is `0`**, the test returns **false immediately** with no virtual
     call and no audio-layer interaction;
   - only when **both `SourceComponent` is non-null AND `AkPlayingId` is non-zero** does it call the audio component's
     playing query for `AkPlayingId`. If that query reports the sound is still playing:
     - when `!destroyed`, `Template` is non-null, and `Template.StopLoopingAudioEvent` is non-null, it posts
       `Template.StopLoopingAudioEvent` via the same audio-post helper;
     - otherwise (component being destroyed, or `Template` null, or `StopLoopingAudioEvent` null), it stops
       `AkPlayingId` directly through the Wwise audio device and zeroes `LoopingAkPlayingInfo`.
4. **Always inside the entry gate (even when the component is being destroyed):** clear `bStartEventPlayed` to `false`
   and zero both members of `LoopingAkPlayingInfo` (`SourceComponent := None`, `AkPlayingId := 0`).

### 2.2 Off contract

Inside `stop_audio` (after passing the entry gate `AudioEnabled && (is_game || Owner == None)`):

1. **Template residency and declaration check (only when `!destroyed`):**
   - If the component is **not** destroyed on the heap and `template` is present:
     - if `template` is unloaded, failed-load, or a slotless/short stand-in, refuse write-free with **`NotPorted`**
       (reclassifying `OLD_NOT_LOADED` / `T_NOT_LOADED` from `NotRead` to `NotPorted`; see section 5);
     - validate `StopAudioEvent`, `StartLoopingAudioEvent`, and `StopLoopingAudioEvent` declarations (`VmError::Script`
       if missing or wrongly typed).
   - If the component **is** destroyed on the heap, do **not** check or read `template` at all (so an unloaded old
     template on a destroyed component never refuses).
2. **Looping sound check (`LOOPING_UNREAD` retired):**
   - Read `LoopingAkPlayingInfo.SourceComponent` and `LoopingAkPlayingInfo.AkPlayingId` (`VmError::Script` if wrongly
     typed).
   - `looping_active = source.is_some() && id != 0`.
   - When `source` is absent OR `id == 0` (including the previously unread `source.is_some() && id == 0` case),
     `looping_active` is **false** — no audio layer is needed for the looping sound, and `StopLoopingAudioEvent` is
     never posted.
3. **Audio layer refusal check:**
   - `needs_stop_event`: `!destroyed`, `template` is present, `template.StopAudioEvent` is non-null, and (in a game
     session) `Owner` is non-null.
   - If `needs_stop_event || looping_active`, refuse write-free with **`LayerAbsent`** (`AUDIO_LAYER`), keeping the
     existing `OLD_AUDIO` / `TEMPLATE_AUDIO` messages.
4. **Planned writes:** otherwise plan `bStartEventPlayed := false` and `LoopingAkPlayingInfo := zero`.

*Note for the implementer on existing unit tests:* `crates/ow-inventory/src/attach_mesh/pickup_particles_tests.rs`
previously asserted the un-read approximation where `StopLoopingAudioEvent` alone (with zero `LoopingAkPlayingInfo`) or
a non-zero `AkPlayingId` alone (with `SourceComponent` absent) triggered `AUDIO_LAYER`, and where `SourceComponent`
with zero `AkPlayingId` returned `NotRead` (`LOOPING_UNREAD`). Update those tests to match the exact binary rules
above (for example, testing `AUDIO_LAYER` with `StopAudioEvent` on an owned component, or with both `SourceComponent`
and a non-zero `AkPlayingId` set, and asserting that either half alone completes and zeroes `LoopingAkPlayingInfo`).

## 3. `PhysxParticleSystemRef` template swap (`particle_activation.rs:450`, UNVERIFIED)

### 3.1 Native behavior

At the start of `ParticleSystemComponent.SetTemplate(NewTemplate)`, when `NewTemplate` is non-null:

1. When running in a game session, play-in-editor world, or editor without a world, and neither cooking nor lacking an
   engine object (`GEngine`), it calls `NewTemplate.EffectiveParticleSystemAfterPhysXMutator()`.
2. `EffectiveParticleSystemAfterPhysXMutator()` executes a single-hop check (never recursive):
   - if `PhysxParticleSystemRef` is null, returns the original template;
   - otherwise reads the engine's integer `PhysXLevel` (the exact same `Engine.PhysXLevel` field returned by
     `Engine.GetPhysXLevel()`, documented in [NATIVE_GETPHYSXLEVEL_AND_AFTER.md](NATIVE_GETPHYSXLEVEL_AND_AFTER.md)
     section 2.A);
   - when `PhysXLevel` is `0` with `bLoadIfPhysXLevel0` set, `1` with `bLoadIfPhysXLevel1` set, or `2` with
     `bLoadIfPhysXLevel2` set, returns `PhysxParticleSystemRef`;
   - otherwise (including any level outside `0..=2`), returns the original template.
3. If the resulting template pointer is non-null, it calls `ConditionalPostLoad()` (a no-op on already-loaded objects;
   only executes load-time post-load when the need-post-load object flag is set).

### 3.2 Off contract

In `Setup::set_template` (for a present `NewTemplate`, after checking `!f.particles_allowed` — note: in the binary
the swap runs before the `!particles_allowed` check, but when `!particles_allowed` returns `Template := None`
immediately the swapped template is never used; keeping `!particles_allowed` first avoids requiring `EngineObject` on
disabled-particle test paths):

1. Check `PhysxParticleSystemRef` and `bLoadIfPhysXLevel0`, `bLoadIfPhysXLevel1`, `bLoadIfPhysXLevel2` on `t` (already
   validated by `TEMPLATE_FIELDS`).
2. If `PhysxParticleSystemRef` is absent, or all three `bLoadIfPhysXLevel0`/`bLoadIfPhysXLevel1`/`bLoadIfPhysXLevel2`
   bools are false, keep `t` with no `EngineObject` lookup.
3. Otherwise (`PhysxParticleSystemRef` is present as `physx_t` and at least one of the three level flags is true):
   - Look up the world's `EngineObject` service (`ow_world::world::online::EngineObject`). If no `EngineObject` service
     is installed in the world, refuse write-free with **`LayerAbsent`** using `ow_world::world::physx_level::ENGINE_LAYER`
     and `PHYSX`.
   - Require the engine object to be resident (`NotPorted` if unloaded/failed/short) and `PhysXLevel` to be declared as
     an `int` (`VmError::Script` if missing or wrong kind); read `level`.
   - Compute `matches = (level == 0 && b0) || (level == 1 && b1) || (level == 2 && b2)`.
   - If `matches` is false, keep `t`.
   - If `matches` is true, replace `t` with `physx_t` (single hop, no second swap): verify `physx_t` is resident
     (`NotPorted` if unloaded, failed-load, or a short/slotless stand-in) and satisfies `TEMPLATE_FIELDS`
     (`VmError::Script` otherwise), then run the rest of `SetTemplate` using `physx_t` (including `changed = old != Some(physx_t)`,
     `Template := Some(physx_t)`, `WarmupTime`, activation/initialisation, and `LODSettings`).

## 4. Conditional update, deferred reattach, and transform updates (`particle_activation.rs:362`, `365`, `509`, `513`, `523`, `525`, `621`, UNVERIFIED)

### 4.1 `ConditionalUpdateComponent` (`particle_activation.rs:362` and `365`)

**Native behavior.** Both `SetTemplate` (when `!is_template && NewTemplate != None && Owner != None`) and
`ActivateSystem` step 10 (when `Owner != None`) call `ActorComponent.ConditionalUpdateComponent` with the world's scene,
`Owner`, and `Owner`'s world transform (with `bSkipChildUpdate = false`). Inside `ConditionalUpdateComponent`:

- It sets `bSkipChildComponentUpdate` temporarily and clears it before returning, then calls the component's child
  update virtual (which on `ParticleSystemComponent` is an empty no-op).
- When `bAttached` is set and **`bNeedsReattach` is set**, it does **not** call `Owner`'s component update. Instead it
  directly executes:
  1. `ParticleSystemComponent` detach (with `bWillReattach = true`): if `bResetOnDetach` is set it calls
     `ResetParticles(false)`, otherwise it resets each emitter instance; in a game session it removes the component
     from the engine's active particle list; it calls `StopAudio`; then `PrimitiveComponent` detach removes decals,
     collision, scene proxy, and light-environment registration, and `ActorComponent` detach clears `bAttached` and
     unregisters from ticking;
  2. clears `Scene` and `Owner` to null;
  3. falls through to `ConditionalAttach`: clears `bNeedsReattach` and `bNeedsUpdateTransform`, sets `Scene` and
     `Owner`, updates parent-to-world transform, and (when not pending kill) calls `ParticleSystemComponent` attach
     (which checks particles allowed, runs PhysX swap, updates `CachedMaxDrawDistance`, `bAcceptsLights`, light
     environment pooling/creation, `TickGroup` if `bHasPhysics`, clamps `LODLevel` from `-1` to `0`, runs
     `PrimitiveComponent` attach setting `bAttached`, optionally runs `InitParticles` / `ActivateSystem(false)`,
     registers in the active particle list, and sets `bJustAttached := true`), followed by the global primitive attach
     callback.
- When `bAttached` is set, `bNeedsReattach` is clear, and `bNeedsUpdateTransform` is set, it clears
  `bNeedsUpdateTransform`, updates parent-to-world transform, and calls `UpdateTransform` (section 4.3).
- When `bAttached` is set and neither flag is set, it does nothing.
- When `bAttached` is clear, it runs `ConditionalAttach`.

**Off contract.** In `Setup::conditional_update`:

- Because `conditional_update` is only called when `Owner` is present, and `bAttached && bNeedsReattach` unconditionally
  triggers the full detach-and-reattach scene/component lifecycle (which the port's empty `SceneLayer` does not model),
  replace both `NotRead` branches (`362` and `365`) with a single write-free **`NotPorted`** refusal whenever
  `self.attached()? && self.flag(c, "bNeedsReattach")?` is true.
- The `bNeedsUpdateTransform` branch (clearing `bNeedsUpdateTransform := false`) and unattached branch (attaching
  through `SceneLayer`) stay as ruled in `NATIVE_PARTICLE_ACTIVATION.md` section 7.3 step 3.

### 4.2 `BeginDeferredReattach` and `BeginDeferredUpdateTransform` owned & ownerless branches (`particle_activation.rs:509`, `513`, `523`)

**Native behavior.**

- **Owned branch (identical in both `BeginDeferredReattach` and `BeginDeferredUpdateTransform`):** after setting
  `bNeedsReattach := true` (or `bNeedsUpdateTransform := true`), when `Owner` is non-null, it calls `Owner`'s
  immediate component-update virtual (`ForceUpdateComponents(false)`, whose full body is already documented in
  [NATIVE_ATTACH_MESH_TO_PICKUP.md](NATIVE_ATTACH_MESH_TO_PICKUP.md) section 2.1 step 3) **if and only if** all of:
  1. `Owner.bStatic` is true OR `Owner.bTickIsDisabled` is true;
  2. `Owner.bDeleteMe` is false;
  3. `Owner` does not have the pending-kill object flag (`!destroyed`);
  4. `Owner` does not have the class-default or archetype object flags (`!is_template_owner`).
  Otherwise nothing more happens immediately.
- **Ownerless branch of `BeginDeferredReattach`:** constructs and immediately destroys a component reattach context on
  `this`:
  - if `bAttached` is **false** AND the component is valid (not pending kill, i.e., `!destroyed`), the constructor
    sets the context's component pointer to null and **exits immediately as a no-op even when `Scene` is non-zero**;
  - if `Scene` is null, it is also a no-op;
  - only when `Scene` is non-zero AND (`bAttached` is true OR the component is pending kill) does the context detach
    (`ParticleSystemComponent` detach), save/clear/restore `Scene` and `Owner`, reattach (`ParticleSystemComponent`
    attach when not pending kill), and notify the global primitive attach callback.

**Off contract.**

- **`static_owner` (used by `deferred_reattach` and `transform_refusals`):**
  1. Require `owner` to be resident before reading its fields (`NotPorted` if unloaded, failed-load, or a short/slotless
     stand-in).
  2. Check `OWNER_FIELDS` declarations (`VmError::Script` if missing or wrong kind).
  3. Return `true` iff `(bStatic || bTickIsDisabled) && !bDeleteMe && !destroyed && !is_template_owner` (where
     `destroyed` is the heap's `destroyed` flag and `is_template_owner` checks `Origin::Default` or a `Default__` name
     on `owner` itself — matching the binary's self-only class-default/archetype flag test).
- **`deferred_reattach` (`particle_activation.rs:509`, `513`):**
  - If `Owner` is `Some(o)` and `static_owner(o)` is true -> refuse write-free with **`NotPorted`** (the immediate
    owner component update body is read in `NATIVE_ATTACH_MESH_TO_PICKUP.md` section 2.1, but the port has no
    scene-layer `ForceUpdateComponents`).
  - If `Owner` is `None`: when `Scene` is zero, OR when `!bAttached && !destroyed`, do **not** refuse — plan only
    `bNeedsReattach := true`. Only when `Scene` is non-zero AND (`bAttached || destroyed`) -> refuse write-free with
    **`NotPorted`** (ownerless scene detach/reattach not ported).
  - Otherwise plan `bNeedsReattach := true`.
- **`transform_refusals` owned branch (`particle_activation.rs:523`):**
  - If `Owner` is `Some(o)` and `static_owner(o)` is true -> refuse write-free with **`NotPorted`** (same unported
    immediate `Owner.ForceUpdateComponents` scene update).

### 4.3 `ParticleSystemComponent` own `UpdateTransform` (`particle_activation.rs:525` and `621`)

**Native behavior.** Both `BeginDeferredUpdateTransform` (when `Owner` is null and `bAttached` is set) and
`ActivateSystem` step 10 (when `Owner` is null and `old_bWasDeactivated` is set, calling the zero-argument
`ConditionalUpdateTransform` helper which proceeds only when `bAttached` is set) invoke the exact same
`ParticleSystemComponent` `UpdateTransform` virtual:

1. **Inactive fast path:** if **`bIsActive` is false**, `UpdateTransform` **returns immediately with zero writes and
   zero side effects**.
2. **Active path (`bIsActive` is true):**
   - If `bSkipUpdateDynamicDataDuringTick` is set: recomputes local/world transform matrices (`_LocalToWorld`,
     `_WorldToLocal`, `_LocalToWorldDeterminant`, `_LocalToWorldScale`, clamping near-zero `Scale`/`Scale3D`
     components to `0.0001`), recomputes `Bounds`, and updates the rigid-body kinematic transform if a physics body is
     present.
   - If `bSkipUpdateDynamicDataDuringTick` is clear: calls `PrimitiveComponent.UpdateTransform` (recomputing transform
     matrices and `Bounds`, updating collision octree membership if `CollideActors` is set, updating the render scene
     proxy transform when visible and within `DetailMode`, and updating rigid-body kinematic data), then registers the
     component in the engine's active particle list.

**Off contract.**

- In `transform_refusals` (`particle_activation.rs:525`): when `Owner` is `None` and `bAttached` is true:
  - if `self.flag(self.c, "bIsActive")?` is **false** -> succeed with no writes (exact no-op — reachable from
    `SpawnPickupParticles` step 10 when `SetTemplate` took the initialisation branch without activating);
  - if `bIsActive` is **true** -> refuse write-free with **`NotPorted`** (active component `UpdateTransform` matrix,
    bounds, octree, scene proxy, and physics updates are not ported).
- In `activate_with` step 10 (`particle_activation.rs:621`): when `Owner` is `None`, `w` (`old bWasDeactivated`) is
  true, and `bAttached` is true (`bIsActive` was already set to `true` at step 5) -> refuse write-free with the same
  **`NotPorted`** refusal.

## 5. Unloaded, failed, and stand-in residency guards (`particle_activation.rs:404` and `689`, UNVERIFIED)

**Native behavior.** In the game executable, every `UObject` pointer passed into `SetTemplate`, `ActivateSystem`, and
`StopAudio` is already resident in memory. `SetTemplate` calls `ConditionalPostLoad()` on `NewTemplate`, which only
acts on objects still carrying the load-time need-post-load flag and performs no package disk load; `ActivateSystem`
and `StopAudio` never call any package loader at all.

**Off contract.** Every residency guard in `particle_activation.rs` — `require_resident_particle` (`689`, covering the
component and template arguments of `run_set_template` and `run_activate_system`), `stop_audio`'s `!destroyed`
template check (`404`), `static_owner`'s owner residency check, and a swapped `PhysxParticleSystemRef` residency check
— is a port-boundary guard against lazy `DefStore` loading or truncated/slotless stand-ins, not unread native logic.
Reclassify all of them from `NotRead` to **`NotPorted`**, remaining strictly write-free and load-free.

## 6. Engine globals and `ParticleEngineFlags` (`particle_activation.rs:677`, UNVERIFIED)

All nine engine globals read by `SetTemplate`, `ActivateSystem`, and their callees were audited in `Borderlands2.exe`:

| Global (by role / accessor) | Image default / writers in `Borderlands2.exe` | Represented in port |
|---|---|---|
| `GIsGame` (`Engine.IsGame`) | `0` in image; set to `1` for a game session | `ParticleEngineFlags.is_game` |
| `GIsEditor` (`Engine.IsEditor`) | `0` in shipping gameplay | `ParticleEngineFlags.is_editor` |
| `GIsPlayInEditorWorld` (`WorldInfo.IsPlayInEditor`) | `0` in image; 0 writers in shipping executable | always false in gameplay |
| `GIsCooking` | `0` in image; set only from cooking command-line mode | always false in gameplay |
| Particles-allowed flag | `1` in image; only cleared (`0`) by a non-editor debug/console command | `ParticleEngineFlags.particles_allowed` |
| Game-thread LOD flag | `1` in image; only toggled by a debug/console command | `ParticleEngineFlags.game_thread_lod` |
| Force-lowest-LOD flag | `0` in image; 0 direct scalar writers (settings struct) | `ParticleEngineFlags.force_lowest` |
| `ParticleLODBias` | `0` in image; field of `GSystemSettings` | `ParticleEngineFlags.lod_bias` |
| System `DetailMode` (`WorldInfo.GetDetailMode`) | field of `GSystemSettings` (`EDetailMode`: `0..=2`) | `ParticleEngineFlags.system_detail_mode` |

Because every global is read and `ParticleEngineFlags` is a world/harness service (Hub ruling 1 on #597), reclassify
`engine_flags`'s missing-service refusal (`particle_activation.rs:677`) from `NotRead` to **`LayerAbsent`** with a
dedicated layer constant (for example, `"the particle engine flags service (the port's world has none)"`), matching
`SCENE_LAYER`, `CLOCK_LAYER`, and `ENGINE_LAYER`.

## 7. `ParticleSystemComponent.SetTemplate(None)` (`particle_activation.rs:703`, UNVERIFIED)

### 7.1 Native behavior

When `NewTemplate` is null (`None`), `SetTemplate` executes the following steps in exact order (correcting the earlier
shorthand in `NATIVE_SPAWN_PICKUP_PARTICLES.md` section 2):

1. **PhysX swap and `ConditionalPostLoad`:** skipped (`NewTemplate` is null).
2. **Particles not allowed (and not the editor):** write `Template := None` and return immediately (no other writes).
3. Write `bIsViewRelevanceDirty := true`.
4. **Template-object check:** check whether the component is a template object (class default or archetype on its outer
   chain).
5. **`ConditionalUpdateComponent`:** skipped (`NewTemplate` is null).
6. Write `bWasCompleted := false`.
7. Compute `changed = (old_template != None)`.
8. **Reset (`ResetParticles(changed)`, skipped for a template object):**
   - resets any existing `EmitterInstances`;
   - writes `bIsActive := false`;
   - in a game session when `changed` is true (`old_template` was non-null):
     - if `WorldInfo.MyEmitterPool` is present and `SMComponents` is non-empty, returns pool-owned static mesh
       components to `MyEmitterPool` and empties `SMComponents` (an exact no-op when `SMComponents` is already empty);
     - empties `SMComponents` and `SMMaterialInterfaces`;
     - destroys and empties `EmitterInstances`;
   - in a game session when `changed` is false (`old_template` was already `None`): rewinds existing `EmitterInstances`
     and does **not** empty `SMComponents` or `SMMaterialInterfaces`;
   - runs `StopAudio` (section 2) reading `old_template` (before `Template` is overwritten).
9. Write `Template := None`.
10. **Null-template tail:**
    - write **`bAcceptsLights := false`**;
    - write **`WarmupTime := 0.0`**;
    - return immediately — do **not** run `ActivateSystem`, `InitParticles`, or `BeginDeferredReattach`.

### 7.2 Off contract

Extend `Setup::set_template` to accept an optional template (`None` or `Some(t)`) and remove the `NotRead` at
`particle_activation.rs:703`. For `new_template == None`:

1. Require `component` resident (`NotPorted` if unloaded/failed/short), obtain `ParticleEngineFlags` (`LayerAbsent` if
   absent, `NotPorted` outside a game session), and validate `COMPONENT_FIELDS` (`VmError::Script` on schema mismatch).
2. If `!f.particles_allowed`: plan only `Template := None` and finish.
3. Plan `bIsViewRelevanceDirty := true`, then `bWasCompleted := false`.
4. Read `old = c.Template`; `changed = old.is_some()`.
5. If `!template_object`:
   - if `EmitterInstances` is non-empty, refuse write-free with `LayerAbsent` (`PARTICLE_LAYER`, `INSTANCES_RESET`);
   - plan `bIsActive := false`;
   - if `changed`, plan `SMComponents := []` and `SMMaterialInterfaces := []` (note: if `SMComponents` is non-empty,
     `EmitterPool.FreeStaticMeshComponents` return-to-pool is not modeled; on empty `SMComponents` it is an exact
     no-op);
   - run `stop_audio(old, OLD_AUDIO, OLD_NOT_LOADED, RECORD_ACTIVATION)` (section 2.2).
6. Plan `Template := None`, then `bAcceptsLights := false`, then `WarmupTime := 0.0`.
7. Apply all planned writes atomically after the preflight succeeds, marking any error after the first write (`idx > 0`)
   with `after_writes` ("stopped after partial writes: ").

*Note on reset write ordering:* in native `ResetParticles`, `bIsActive := false` is written before emptying
`SMComponents` and `SMMaterialInterfaces` (both before `StopAudio`). Matching that order for both `SetTemplate(None)`
and `SetTemplate(Some(t))` is faithful to the executable (keeping `stop_audio` after `bIsActive := false` and before
`Template := ...`).

## 8. `ParticleSystemComponent.ActivateSystem` with `Template == None` (`particle_activation.rs:756`, UNVERIFIED)

### 8.1 Native behavior

When `ActivateSystem(bFlagAsJustAttached)` runs on a component whose `Template` is null (`None`), it does **not**
return early; it executes the full activation flow with `Template`-dependent substeps guarded by null checks:

- **Step 0 (template object):** returns immediately with zero writes.
- **Step 1 (`!particles_allowed || DetailMode > system_detail_mode`):** jumps straight to step 15 (`LastRenderTime`).
- **Step 2 (`GIsGame && game_thread_lod`):** calls `DetermineLODLevelForLocation`, which immediately returns `0` when
  `Template` is null (no camera/player query); if `0 != LODLevel`, calls `SetLODLevel(0)`, which checks
  `Template != null && Template.LODDistances.Num() != 0` and immediately returns as a **no-op** (neither `LODLevel` nor
  `bRecacheViewRelevance` changes, and no `BeginDeferredReattach` runs).
- **Step 3:** if `bFlagAsJustAttached` is true, writes `bJustAttached := true`.
- **Step 4 (`Template != null` guard):** **skipped completely** — `EmitterDelay` and `AudioEventDelay` are untouched,
  no delay-range draw occurs, and `StopAudio` does **not** run.
- **Step 5:** captures `w = bWasDeactivated`; clears `bWasCompleted`, `bSuppressSpawning`, and `bWasDeactivated` to
  `false`; sets `bIsActive := true`.
- **Step 6 (no render proxy):** calls `BeginDeferredUpdateTransform` — sets `bNeedsUpdateTransform := true` and checks
  owned static/tick-disabled update or ownerless attached `UpdateTransform` (section 4.2 and 4.3).
- **Step 7 (`EmitterInstances`):**
  - if `EmitterInstances` is non-empty -> particle layer (`INSTANCES_RESET`, as native re-initializes or rewinds
    existing instances);
  - if `EmitterInstances` is empty -> calls `InitParticles`: the inner virtual returns immediately with **zero writes**
    when the component is a template object or `Template` is null (leaving `WarmupTime`, `bSkipSpawnCountCheck`,
    `SMComponents`, `SMMaterialInterfaces`, and `bWasCompleted` untouched); the outer helper then writes
    `AccumTickTime := 0.0` whenever `bAttached` is set (the auto-activate check does not recurse because `bIsActive` is
    already `true`).
- **Step 8:** writes `bHasBeenActivated := true`.
- **Step 9 (`automatic`):** if `bOverrideLODMethod` is true, `automatic = (c.LODMethod != 1)`; otherwise, because
  `Template` is null, `automatic` is **false**.
- **Step 10 (owner part):**
  - if `Owner` is present: if `w` is true, sets `bNeedsUpdateTransform := true`; then calls `ConditionalUpdateComponent`
    (section 4.1);
  - if `Owner` is absent: if `w` is true and `bAttached` is true, calls `UpdateTransform` (section 4.3; `bIsActive` is
    true here).
- **Step 11 (LOD level):**
  - if `force_lowest` is true: writes **`bOverrideLODMethod := true`** and **`LODMethod := 1`**
    (`PARTICLESYSTEMLODMETHOD_DirectSet`), then calls `SetLODLevel(0)` (no-op because `Template` is null);
  - otherwise, if `automatic` is true (only possible when `bOverrideLODMethod && c.LODMethod != 1`): calls
    `DetermineLODLevelForLocation` (returns `0`) and, if `game_thread_lod` is true, `SetLODLevel(0)` (no-op because
    `Template` is null; the conditional `bIsActive := true` write is already satisfied by step 5).
- **Step 12 (warm-up):** reads the **component's own** `WarmupTime`; if `c.WarmupTime != 0.0`, runs warm-up ticks
  (`LayerAbsent`, `PARTICLE_LAYER`, `WARM_UP`).
- **Step 13:** writes `AccumTickTime := 0.0`.
- **Step 15:** registers in the engine-wide active particle list (not modeled) and writes `LastRenderTime := world_time`
  (`LayerAbsent`, `CLOCK_LAYER` if no clock).

### 8.2 Off contract

Extend `Setup::activate_with` to take an optional template (`None` or `Some(t)`) and remove the `NotRead` at
`particle_activation.rs:756`. When `Template` on `component` is `None`:

1. Do **not** require a resident template or run `TEMPLATE_FIELDS` checks.
2. Execute the exact steps of section 8.1 over the write-free preflight overlay:
   - skip step 4 (`EmitterDelay`, `AudioEventDelay`, delay-range draw, `StopAudio`);
   - skip `lod_for_location` / `apply_lod_level` (no-ops when `Template` is `None`, even when `force_lowest` sets
     `bOverrideLODMethod := true` and `LODMethod := 1`);
   - in step 7, with empty `EmitterInstances`, skip inner `InitParticles` writes and plan `AccumTickTime := 0.0` only if
     `attached()` is true;
   - in step 9, compute `automatic` as `bOverrideLODMethod && c.LODMethod != 1`;
   - keep step 5, step 6 (`bNeedsUpdateTransform` + `transform_refusals`), step 8 (`bHasBeenActivated`), step 10 (owner
     `conditional_update` / ownerless `UpdateTransform`), step 11 (`force_lowest` writes), step 12 (component
     `WarmupTime != 0.0` check), step 13 (`AccumTickTime := 0.0`), and step 15 (`LastRenderTime`).
3. Apply all planned writes atomically after the preflight passes, marking any error after `idx > 0` with `after_writes`
   ("stopped after partial writes: ").

## 9. Live checks that would confirm these rules (`bl-sdk`, none run, no session granted)

1. **`SetTemplate(None)`:** on a live owned `ParticleSystemComponent` with a non-null `Template`, non-zero `WarmupTime`,
   `bAcceptsLights = true`, `bIsActive = true`, and `bStartEventPlayed = true`, call `SetTemplate(None)` and read before
   and after: `bIsViewRelevanceDirty`, `bWasCompleted`, `bIsActive`, `bStartEventPlayed`, `LoopingAkPlayingInfo`,
   `Template`, `bAcceptsLights`, `WarmupTime`, and `bNeedsReattach`. Expect section 7.1's exact writes and
   `bNeedsReattach` unchanged.
2. **`ActivateSystem` with `Template == None`:** on a component whose `Template` is `None`, call
   `ActivateSystem(true)` with `WarmupTime = 0` and confirm `bJustAttached`, `bIsActive`, `bHasBeenActivated`,
   `bWasCompleted`, `bSuppressSpawning`, `bWasDeactivated`, `AccumTickTime`, and `LastRenderTime` update while
   `EmitterDelay` and `AudioEventDelay` remain unchanged.
3. **`LoopingAkPlayingInfo` mixed states:** test `SetTemplate` / `ActivateSystem` with `SourceComponent != None` and
   `AkPlayingId = 0`, and with `SourceComponent == None` and `AkPlayingId != 0`, confirming no looping audio stop fires
   and both fields are zeroed when `AudioEnabled` is true.
4. **PhysX swap:** on a `ParticleSystem` with `PhysxParticleSystemRef` set and `bLoadIfPhysXLevel0` toggled against
   `Engine.GetPhysXLevel()`, call `SetTemplate` and confirm `Template` becomes `PhysxParticleSystemRef` iff the level
   flag matches.
5. **Inactive ownerless `UpdateTransform`:** on an attached ownerless `ParticleSystemComponent` with `bIsActive = false`,
   trigger `BeginDeferredUpdateTransform` (e.g., `SetAbsolute`) and confirm `Bounds` and `_LocalToWorld` do not update.
