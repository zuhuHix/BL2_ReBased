# `ParticleSystemComponent` activation and `SetTemplate` remaining `NotRead` gaps (2026-12-05)

AI-assisted (Antigravity), analyst lane `ANALYST-PARTICLE-ACTIVATION-GAPS`, decision `2026-12-05-68`. The native
rules were read from `Borderlands2.exe` locally with the project's Ghidra tooling (`tools/ghidra/run.ps1 -ReadOnly`,
under the machine lock), and property layouts and enum values were verified against the installed cooked packages
(`tools/ghidra/class_layout.py` and `research/native_count.py` on `Engine.upk`). Everything here is written in our own
words as behavioral contracts: no decompiler output, pseudo-code, addresses, offsets, bit positions, vtable indices, or
listing structure is reproduced here, and all raw outputs remain under ignored `local/analysis/`. **Every behavioral
rule below is UNVERIFIED in the running game** until confirmed by the live `bl-sdk` session in section 9.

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

| Site in `particle_activation.rs` | Current `NotRead` | Behavioral rule (own words) | New Off behavior | Confidence | Status |
|---|---|---|---|---|---|
| `362`, `365` (`conditional_update`) | `REATTACH_OWNER`, `REATTACH_SCENE` | `ConditionalUpdateComponent` (called only when `Owner` is set) does not call the owner's update; when `bAttached` and `bNeedsReattach` are both set, it performs `ParticleSystemComponent` detach (clearing `bAttached`, stopping audio, resetting instances) followed by immediate reattach (light environment, `bAcceptsLights`, `TickGroup`, scene proxy, optional `InitParticles` / `ActivateSystem`, `bJustAttached`). | Single **`NotPorted`** refusal on `bAttached && bNeedsReattach` inside `conditional_update` (scene detach/reattach not ported). | high | UNVERIFIED |
| `404` (`stop_audio`), `689` (`require_resident_particle`) | `OLD_NOT_LOADED`, `T_NOT_LOADED`, unloaded component/template | Neither `SetTemplate`, `ActivateSystem`, nor `StopAudio` lazy-loads packages from disk (`ConditionalPostLoad` is a no-op on already-loaded objects). In `StopAudio`, when the component is being destroyed (`destroyed`), `Template` is never read at all. | Skip template residency check in `stop_audio` when `destroyed` is true; otherwise reclassify unloaded/failed/short/stand-in residency checks to **`NotPorted`**. | high | UNVERIFIED |
| `423` (`stop_audio`) | `LOOPING_UNREAD` | The looping-sound playing test requires **both** `SourceComponent` non-null **and** `AkPlayingId` non-zero before querying the audio component. Either field zero/null means not playing; `StopLoopingAudioEvent` is posted only when playing; `StopAudioEvent` is posted only when not destroyed and (in a game session) `Owner` is non-null. | **Implemented** (section 2): `SourceComponent == None` or `AkPlayingId == 0` is not playing; both set -> `LayerAbsent` (`AUDIO_LAYER`). | high | UNVERIFIED |
| `450` (`set_template`) | `PHYSX` | When `NewTemplate` is set in a game session (not cooking, engine present), `EffectiveParticleSystemAfterPhysXMutator` swaps to `PhysxParticleSystemRef` in a single hop iff `PhysxParticleSystemRef` is set and the engine's `PhysXLevel` (0, 1, or 2 — the same `EngineObject.PhysXLevel` read by `Engine.GetPhysXLevel`) matches the corresponding `bLoadIfPhysXLevel0`, `bLoadIfPhysXLevel1`, or `bLoadIfPhysXLevel2` bool. | **Implemented** (section 3): no swap if `PhysxParticleSystemRef` is absent or all three flags are false; otherwise read `EngineObject.PhysXLevel` (`LayerAbsent` for missing engine object) and single-hop swap when the level matches. | high | UNVERIFIED |
| `509` (`deferred_reattach`), `523` (`transform_refusals`) | `REATTACH_OWNER`, `C2` | Both `BeginDeferredReattach` and `BeginDeferredUpdateTransform` share the same owned contract: they trigger `Owner`'s immediate component update (`NATIVE_ATTACH_MESH_TO_PICKUP.md` section 2.1) only when `(bStatic \|\| bTickIsDisabled) && !bDeleteMe && !pending_kill && !is_template_owner`. | Exclude `destroyed` and template/CDO owners (checking `Owner` residency as **`NotPorted`** first); when the refined guard triggers -> **`NotPorted`**. | high | UNVERIFIED |
| `513` (`deferred_reattach`) | `REATTACH_SCENE` | In `BeginDeferredReattach`'s ownerless contract, when `bAttached` is false and the component is not pending kill, no scene detach/reattach occurs even when `Scene` is non-zero. Only when `Scene` is non-zero and (`bAttached` or pending kill) does immediate detach/reattach run. | When `Scene` is zero, or (`!bAttached && !destroyed`), plan only `bNeedsReattach := true`; otherwise **`NotPorted`**. | high | UNVERIFIED |
| `525` (`transform_refusals`), `621` (`activate_with`) | `D` | Both ownerless `bAttached` paths invoke `ParticleSystemComponent`'s `UpdateTransform`. When `bIsActive` is **false**, it has zero writes and zero side effects. When `bIsActive` is **true**, it recomputes local/world transform matrices (clamping near-zero scale), recomputes `Bounds`, updates physics kinematic data, and (unless `bSkipUpdateDynamicDataDuringTick`) updates octree, scene proxy transform, and active particle list. | When `Owner == None && bAttached`: no-op if `!bIsActive`; **`NotPorted`** if `bIsActive`. | high | UNVERIFIED |
| `677` (`engine_flags`) | `FLAGS` | All nine engine session/render settings read across `SetTemplate` and `ActivateSystem` are audited (section 6); `ParticleEngineFlags` is a host/harness world-configuration service (Hub ruling 1 on #597). | **`LayerAbsent`** (missing particle engine flags service layer). | high | UNVERIFIED |
| `703` (`run_set_template`) | `SetTemplate(None)` | `SetTemplate(None)` is not a bare `Template := None`: when particles are allowed, it writes `bIsViewRelevanceDirty := true`, `bWasCompleted := false`, runs the reset on non-template components (clearing `bIsActive`, emptying `SMComponents`/`SMMaterialInterfaces` when `Template` changed, and running `StopAudio` on the old template), writes `Template := None`, clears `bAcceptsLights := false`, zeros `WarmupTime := 0.0`, and skips `ConditionalUpdateComponent`, `ActivateSystem`, `InitParticles`, and `BeginDeferredReattach`. | **Implemented** (section 7). | high | UNVERIFIED |
| `756` (`run_activate_system`) | `ActivateSystem` with `Template == None` | `ActivateSystem` with `Template == None` is not a no-op: it skips template timings and `StopAudio`, turns LOD distance/level updates and inner emitter initialization into no-ops, treats `automatic` as false unless `bOverrideLODMethod` is set, and still executes all component-level flag writes, `bJustAttached`, deferred transform update, owner conditional update (or ownerless `UpdateTransform`), forced-lowest LOD override writes, component `WarmupTime` check, `AccumTickTime := 0.0`, and `LastRenderTime`. | **Implemented** (section 8). | high | UNVERIFIED |

## 1. Enum values verified from `Engine.upk`

From the installed `Engine.upk` enum exports (retiring `NATIVE_PARTICLE_ACTIVATION.md`'s unread LOD method names):

- **`Engine.ParticleSystem.ParticleSystemLODMethod`:**
  - `0` = `PARTICLESYSTEMLODMETHOD_Automatic`
  - `1` = `PARTICLESYSTEMLODMETHOD_DirectSet`
  - `2` = `PARTICLESYSTEMLODMETHOD_ActivateAutomatic`
  - `3` = `PARTICLESYSTEMLODMETHOD_MAX`
  This confirms why the game tests `LODMethod != 1` for "automatic" (both `Automatic` and `ActivateAutomatic`) and
  writes `1` (`PARTICLESYSTEMLODMETHOD_DirectSet`) under forced lowest LOD.
- **`Engine.Scene.EDetailMode`:**
  - `0` = `DM_Low`
  - `1` = `DM_Medium`
  - `2` = `DM_High`
  - `3` = `DM_MAX`

## 2. `StopAudio` and the `LoopingAkPlayingInfo` test (`particle_activation.rs:423` and `404`, UNVERIFIED)

### 2.1 Behavioral contract

- **Inputs:** receiver `ParticleSystemComponent` (`Owner`, `Template`, `LoopingAkPlayingInfo.SourceComponent`,
  `LoopingAkPlayingInfo.AkPlayingId`, `bStartEventPlayed`, begin-destroy state `destroyed`), `AudioEnabled`, and
  game-session mode (`Engine.IsGame`).
- **Observable results:**
  - **Entry gate:** when `AudioEnabled` is false, or when the session is not a game session and `Owner` is non-null,
    `StopAudio` is an exact no-op (no reads of `Template` or `LoopingAkPlayingInfo`, no writes, no audio calls).
  - **`StopAudioEvent` eligibility:** eligible only when `!destroyed`, `Template` is non-null, and
    `Template.StopAudioEvent` is non-null. In a game session, posting also requires `Owner` to be non-null (a null
    `Owner` in a game session posts nothing; outside a game session it uses editor audio preview).
  - **Looping-sound playing test:** requires **both** `SourceComponent != None` **and** `AkPlayingId != 0` before
    querying the audio component's playing state for `AkPlayingId`. If either `SourceComponent` is null or
    `AkPlayingId` is `0`, the looping sound is immediately treated as not playing with zero audio-layer interaction.
  - **Active looping-sound teardown:** only when the audio component reports `AkPlayingId` is still playing does
    teardown occur: when `!destroyed`, `Template` is non-null, and `Template.StopLoopingAudioEvent` is non-null, it
    posts `Template.StopLoopingAudioEvent` via the same audio-post path; otherwise it stops `AkPlayingId` directly on
    the Wwise audio device.
- **Side effects and observable ordering constraints:**
  - Inside the entry gate, `bStartEventPlayed := false` and `LoopingAkPlayingInfo := { SourceComponent: None, AkPlayingId: 0 }`
    are always written, even when `destroyed` is true or no audio event is posted.
  - When `destroyed` is true, `Template` is never read.
  - When `StopAudio` runs from reset (`SetTemplate`), it observes the **old** `Template` before `Template` is
    overwritten.

### 2.2 Off contract

Inside `stop_audio` (after passing the entry gate `AudioEnabled && (is_game || Owner == None)`):

- **Inputs & residency:**
  - When `!destroyed` and `template` is present: require `template` to be resident (refuse write-free with
    **`NotPorted`** if unloaded, failed-load, or a slotless/short stand-in, reclassifying `OLD_NOT_LOADED` /
    `T_NOT_LOADED` from `NotRead` to `NotPorted`; see section 5) and validate `StopAudioEvent`,
    `StartLoopingAudioEvent`, and `StopLoopingAudioEvent` declarations (`VmError::Script` if missing or wrongly typed).
  - When `destroyed` is true: skip checking and reading `template` entirely (so an unloaded old template on a destroyed
    component never refuses).
- **Observable results (`LOOPING_UNREAD` retired):**
  - Read `LoopingAkPlayingInfo.SourceComponent` and `LoopingAkPlayingInfo.AkPlayingId` (`VmError::Script` if wrongly
    typed).
  - `looping_active = source.is_some() && id != 0`. Either half absent/zero is not playing and needs no audio layer.
  - `needs_stop_event = !destroyed && template.is_some() && template.StopAudioEvent.is_some() && (!is_game || Owner.is_some())`.
  - If `needs_stop_event || looping_active`, refuse write-free with **`LayerAbsent`** (`AUDIO_LAYER`), keeping the
    existing `OLD_AUDIO` / `TEMPLATE_AUDIO` messages.
- **Side effects:** otherwise plan `bStartEventPlayed := false` and `LoopingAkPlayingInfo := zero`.

*Note for the implementer on existing unit tests:* `crates/ow-inventory/src/attach_mesh/pickup_particles_tests.rs`
previously asserted the un-read approximation where `StopLoopingAudioEvent` alone (with zero `LoopingAkPlayingInfo`) or
a non-zero `AkPlayingId` alone (with `SourceComponent` absent) triggered `AUDIO_LAYER`, and where `SourceComponent`
with zero `AkPlayingId` returned `NotRead` (`LOOPING_UNREAD`). Update those tests to match the contract above (for
example, testing `AUDIO_LAYER` with `StopAudioEvent` on an owned component, or with both `SourceComponent` and a
non-zero `AkPlayingId` set, and asserting that either half alone completes and zeroes `LoopingAkPlayingInfo`).

## 3. `PhysxParticleSystemRef` template swap (`particle_activation.rs:450`, UNVERIFIED)

### 3.1 Behavioral contract

- **Inputs:** non-null `NewTemplate` (`PhysxParticleSystemRef`, `bLoadIfPhysXLevel0`, `bLoadIfPhysXLevel1`,
  `bLoadIfPhysXLevel2`), session flags (game session / play-in-editor / worldless editor, not cooking), and the engine
  object's integer `PhysXLevel` (the same `Engine.PhysXLevel` field returned by `Engine.GetPhysXLevel()`, documented in
  [NATIVE_GETPHYSXLEVEL_AND_AFTER.md](NATIVE_GETPHYSXLEVEL_AND_AFTER.md) section 2.A).
- **Observable results:**
  - `EffectiveParticleSystemAfterPhysXMutator()` performs a **single-hop** selection (never recursive): it returns
    `PhysxParticleSystemRef` if and only if `PhysxParticleSystemRef` is non-null AND `PhysXLevel` matches a set level
    flag (`0` with `bLoadIfPhysXLevel0`, `1` with `bLoadIfPhysXLevel1`, or `2` with `bLoadIfPhysXLevel2`).
  - For any other case (null `PhysxParticleSystemRef`, no matching flag, or `PhysXLevel` outside `0..=2`), it returns
    the original `NewTemplate`.
- **Side effects and observable ordering constraints:**
  - The chosen template receives `ConditionalPostLoad()` (a no-op on already-loaded objects; no disk package load).
  - All subsequent `SetTemplate` comparisons and writes (`changed = old != effective`, `Template := effective`,
    `WarmupTime`, activation/initialization, `LODSettings`) operate on the effective template.
  - When particles are disallowed outside the editor, `SetTemplate` writes `Template := None` and returns immediately,
    so the swapped template is never observable in that case.

### 3.2 Off contract

In `Setup::set_template` (for a present `NewTemplate`, after checking `!f.particles_allowed` so disabled-particle test
paths do not require `EngineObject`):

- **Inputs:** `PhysxParticleSystemRef`, `bLoadIfPhysXLevel0`, `bLoadIfPhysXLevel1`, `bLoadIfPhysXLevel2` on `t`
  (already validated by `TEMPLATE_FIELDS`).
- **Observable results:**
  - If `PhysxParticleSystemRef` is absent, or all three level flags are false, keep `t` with no `EngineObject` lookup.
  - Otherwise (`PhysxParticleSystemRef` is `Some(physx_t)` and at least one level flag is true): look up the world's
    `EngineObject` service (`ow_world::world::online::EngineObject`). If absent, refuse write-free with
    **`LayerAbsent`** (`ow_world::world::physx_level::ENGINE_LAYER`, `PHYSX`). Require the engine object to be resident
    (`NotPorted` if unloaded/failed/short) and `PhysXLevel` to be declared as an `int` (`VmError::Script` otherwise).
  - Swap `t := physx_t` (single hop, no second swap) iff `(level == 0 && b0) || (level == 1 && b1) || (level == 2 && b2)`.
- **Side effects and ordering:** when swapped, validate `physx_t` residency (`NotPorted` if unloaded/failed/short) and
  `TEMPLATE_FIELDS` (`VmError::Script` otherwise), then execute the rest of `SetTemplate` using `physx_t`.

## 4. Conditional update, deferred reattach, and transform updates (`particle_activation.rs:362`, `365`, `509`, `513`, `523`, `525`, `621`, UNVERIFIED)

### 4.1 `ConditionalUpdateComponent` (`particle_activation.rs:362` and `365`)

- **Inputs:** receiver `ParticleSystemComponent` (`bAttached`, `bNeedsReattach`, `bNeedsUpdateTransform`, `Scene`,
  `Owner`, `bResetOnDetach`, `bHasPhysics`, `LODLevel`), world scene, non-null `Owner`, and `Owner`'s world transform
  (invoked from `SetTemplate` when `!is_template && NewTemplate != None && Owner != None` and from `ActivateSystem`
  when `Owner != None`).
- **Observable results:**
  - `bSkipChildComponentUpdate` is transiently set around the component's child-update hook (an empty no-op on
    `ParticleSystemComponent`) and restored before returning.
  - When `bAttached` is set and **`bNeedsReattach` is set**: does **not** call `Owner`'s component update; instead
    performs a full `ParticleSystemComponent` detach (resetting particles/emitters, removing from the active particle
    list in a game session, running `StopAudio`, clearing decals/collision/scene proxy/light environment/ticking,
    clearing `bAttached`, `Scene`, and `Owner`) followed immediately by `ConditionalAttach` (clearing `bNeedsReattach`
    and `bNeedsUpdateTransform`, restoring `Scene` and `Owner`, updating transform, checking particles allowed and PhysX
    swap, refreshing `CachedMaxDrawDistance`, `bAcceptsLights`, light environment, `TickGroup` if `bHasPhysics`,
    clamping `LODLevel` from `-1` to `0`, setting `bAttached`, optionally running `InitParticles` /
    `ActivateSystem(false)`, registering in the active particle list, setting `bJustAttached := true`, and firing the
    primitive attach callback).
  - When `bAttached` is set, `bNeedsReattach` is clear, and `bNeedsUpdateTransform` is set: clears
    `bNeedsUpdateTransform`, updates parent-to-world transform, and invokes `UpdateTransform` (section 4.3).
  - When `bAttached` is set and both flags are clear: no-op.
  - When `bAttached` is clear: runs `ConditionalAttach`.
- **Off contract (`Setup::conditional_update`):**
  - Because `conditional_update` is only called when `Owner` is present and `bAttached && bNeedsReattach`
    unconditionally triggers the unported detach/reattach lifecycle, replace both `NotRead` branches (`362` and `365`)
    with a single write-free **`NotPorted`** refusal whenever `self.attached()? && self.flag(c, "bNeedsReattach")?` is
    true.
  - Keep the `bNeedsUpdateTransform` clear and unattached `SceneLayer` attach behavior ruled in
    `NATIVE_PARTICLE_ACTIVATION.md` section 7.3.

### 4.2 `BeginDeferredReattach` and `BeginDeferredUpdateTransform` owned & ownerless branches (`particle_activation.rs:509`, `513`, `523`)

- **Inputs:** receiver `ParticleSystemComponent` (`Owner`, `Scene`, `bAttached`, pending-kill `destroyed`), and when
  `Owner` is present, `Owner` (`bStatic`, `bTickIsDisabled`, `bDeleteMe`, pending-kill `destroyed`, and self-only
  class-default/archetype template flag `is_template_owner`).
- **Observable results:**
  - **Owned contract (shared by both `BeginDeferredReattach` and `BeginDeferredUpdateTransform`):** marks the deferred
    flag (`bNeedsReattach := true` or `bNeedsUpdateTransform := true`) and invokes `Owner`'s immediate component update
    (`ForceUpdateComponents(false)`, documented in [NATIVE_ATTACH_MESH_TO_PICKUP.md](NATIVE_ATTACH_MESH_TO_PICKUP.md)
    section 2.1) **if and only if** `(bStatic || bTickIsDisabled) && !bDeleteMe && !destroyed && !is_template_owner`.
    Otherwise nothing further happens immediately.
  - **Ownerless `BeginDeferredReattach` contract:** marks `bNeedsReattach := true`; immediate scene detach/reattach
    runs **only** when `Scene` is non-zero AND (`bAttached` is true OR the component is pending kill). When `Scene` is
    zero, or when `!bAttached && !destroyed`, no detach/reattach occurs even if `Scene` is non-zero.
- **Off contract:**
  - **`static_owner` (shared by `deferred_reattach` and `transform_refusals`):** require `owner` resident first
    (`NotPorted` if unloaded/failed/short), validate `OWNER_FIELDS` (`VmError::Script` on schema mismatch), and return
    `true` iff `(bStatic || bTickIsDisabled) && !bDeleteMe && !destroyed && !is_template_owner` (checking
    `Origin::Default` or a `Default__` name on `owner` itself).
  - **`deferred_reattach` (`509`, `513`):** if `Owner` is `Some(o)` and `static_owner(o)` is true -> refuse write-free
    with **`NotPorted`**. If `Owner` is `None`: when `Scene` is zero or (`!bAttached && !destroyed`), plan only
    `bNeedsReattach := true`; only when `Scene` is non-zero and (`bAttached || destroyed`) -> refuse write-free with
    **`NotPorted`**.
  - **`transform_refusals` owned branch (`523`):** if `Owner` is `Some(o)` and `static_owner(o)` is true -> refuse
    write-free with **`NotPorted`**.

### 4.3 `ParticleSystemComponent` own `UpdateTransform` (`particle_activation.rs:525` and `621`)

- **Inputs:** receiver `ParticleSystemComponent` (`bIsActive`, `bAttached`, `bSkipUpdateDynamicDataDuringTick`,
  `Scale`, `Scale3D`, `CollideActors`, visibility/`DetailMode`, physics body), reached from ownerless attached
  `BeginDeferredUpdateTransform` (`525`) and from ownerless `ActivateSystem` when `old_bWasDeactivated && bAttached`
  (`621`).
- **Observable results:**
  - **Inactive fast path (`!bIsActive`):** exact no-op — zero writes and zero side effects.
  - **Active path (`bIsActive`):** recomputes local/world transform matrices (`_LocalToWorld`, `_WorldToLocal`,
    `_LocalToWorldDeterminant`, `_LocalToWorldScale`, clamping near-zero scale components to `0.0001`), recomputes
    `Bounds`, and updates rigid-body kinematic transform when a physics body is present; when
    `!bSkipUpdateDynamicDataDuringTick`, also updates collision octree membership (if `CollideActors`), render scene
    proxy transform (when visible and within `DetailMode`), and active particle list registration.
- **Off contract:**
  - In `transform_refusals` (`525`), when `Owner == None && bAttached`: no-op if `!bIsActive`; refuse write-free with
    **`NotPorted`** if `bIsActive`.
  - In `activate_with` (`621`), when `Owner == None && old_bWasDeactivated && bAttached` (`bIsActive` is already `true`
    by that point): refuse write-free with **`NotPorted`**.

## 5. Unloaded, failed, and stand-in residency guards (`particle_activation.rs:404` and `689`, UNVERIFIED)

- **Behavioral contract:** every object passed into `SetTemplate`, `ActivateSystem`, and `StopAudio` is already
  resident in memory. `ConditionalPostLoad()` on `NewTemplate` acts only on objects carrying the load-time
  need-post-load flag and performs no package disk load; `ActivateSystem` and `StopAudio` perform no package loads.
- **Off contract:** every residency guard in `particle_activation.rs` — `require_resident_particle` (`689`),
  `stop_audio`'s `!destroyed` template check (`404`), `static_owner`'s owner check, and a swapped
  `PhysxParticleSystemRef` check — is a port-boundary guard against lazy `DefStore` loading or truncated/slotless
  stand-ins rather than unread native logic. Reclassify all of them from `NotRead` to **`NotPorted`**, remaining
  strictly write-free and load-free.

## 6. Engine session/render settings and `ParticleEngineFlags` (`particle_activation.rs:677`, UNVERIFIED)

All nine engine session/render settings read by `SetTemplate`, `ActivateSystem`, and their callees were audited in
`Borderlands2.exe`:

| Engine setting (by role / script accessor) | Shipping-executable behavior | Represented in port |
|---|---|---|
| Game-session flag (`Engine.IsGame`) | `0` in image; set to `1` for a game session | `ParticleEngineFlags.is_game` |
| Editor-session flag (`Engine.IsEditor`) | `0` in shipping gameplay | `ParticleEngineFlags.is_editor` |
| Play-in-editor flag (`WorldInfo.IsPlayInEditor`) | `0` in image; 0 writers in shipping executable | always false in gameplay |
| Cooking-mode flag | `0` in image; set only in cooking mode | always false in gameplay |
| Particles-allowed flag | `1` in image; only cleared (`0`) by a non-editor debug/console command | `ParticleEngineFlags.particles_allowed` |
| Game-thread LOD flag | `1` in image; only toggled by a debug/console command | `ParticleEngineFlags.game_thread_lod` |
| Force-lowest-LOD flag | `0` in image; settings struct field | `ParticleEngineFlags.force_lowest` |
| Particle LOD bias | `0` in image; system-settings field | `ParticleEngineFlags.lod_bias` |
| System `DetailMode` (`WorldInfo.GetDetailMode`) | system-settings field (`EDetailMode`: `0..=2`) | `ParticleEngineFlags.system_detail_mode` |

Because every setting is accounted for and `ParticleEngineFlags` is a world/harness service (Hub ruling 1 on #597),
reclassify `engine_flags`'s missing-service refusal (`particle_activation.rs:677`) from `NotRead` to **`LayerAbsent`**
with a dedicated layer constant (for example, `"the particle engine flags service (the port's world has none)"`),
matching `SCENE_LAYER`, `CLOCK_LAYER`, and `ENGINE_LAYER`.

## 7. `ParticleSystemComponent.SetTemplate(None)` (`particle_activation.rs:703`, UNVERIFIED)

### 7.1 Behavioral contract

Correcting the earlier shorthand in `NATIVE_SPAWN_PICKUP_PARTICLES.md` section 2:

- **Inputs:** receiver `ParticleSystemComponent` (`Template`, `EmitterInstances`, `SMComponents`,
  `SMMaterialInterfaces`, `bIsActive`, `bIsViewRelevanceDirty`, `bWasCompleted`, `bAcceptsLights`, `WarmupTime`,
  `LoopingAkPlayingInfo`, `bStartEventPlayed`, template-object status), `NewTemplate == None`, and
  `ParticleEngineFlags`.
- **Observable results:**
  - **Particles disallowed (outside the editor):** writes only `Template := None` and stops (no other writes or resets).
  - **Particles allowed:**
    - skips PhysX swap, `ConditionalPostLoad`, `ConditionalUpdateComponent`, `ActivateSystem`, `InitParticles`, and
      `BeginDeferredReattach`;
    - writes `bIsViewRelevanceDirty := true`, `bWasCompleted := false`, `Template := None`, `bAcceptsLights := false`,
      and `WarmupTime := 0.0`;
    - on a **non-template** component, runs particle reset with `changed = (old_template != None)`: clears
      `bIsActive := false`, resets/destroys `EmitterInstances`, when `changed` in a game session returns pool-owned
      static mesh components to `WorldInfo.MyEmitterPool` (exact no-op when `SMComponents` is empty) and empties
      `SMComponents` and `SMMaterialInterfaces` (leaving them intact when `!changed`), and runs `StopAudio` (section 2)
      against `old_template`.
- **Side effects and observable ordering constraints:**
  - `bIsActive := false` is written before emptying `SMComponents` and `SMMaterialInterfaces`.
  - `StopAudio` runs before `Template := None` overwrites `old_template`.
  - `bAcceptsLights := false` and `WarmupTime := 0.0` are written after `Template := None`.

### 7.2 Off contract

Extend `Setup::set_template` to accept `Option<ObjRef>` and remove the `NotRead` at `particle_activation.rs:703`. For
`new_template == None`:

- **Preconditions:** require `component` resident (`NotPorted` if unloaded/failed/short), obtain `ParticleEngineFlags`
  (`LayerAbsent` if absent, `NotPorted` outside a game session), and validate `COMPONENT_FIELDS` (`VmError::Script` on
  schema mismatch).
- **Planned writes & refusals:**
  - If `!f.particles_allowed`: plan only `Template := None`.
  - Otherwise: plan `bIsViewRelevanceDirty := true` and `bWasCompleted := false`; compute `changed = old.is_some()`.
    When `!template_object`: refuse write-free with `LayerAbsent` (`PARTICLE_LAYER`, `INSTANCES_RESET`) if
    `EmitterInstances` is non-empty; plan `bIsActive := false`; when `changed`, plan `SMComponents := []` and
    `SMMaterialInterfaces := []` (exact no-op for pool return when `SMComponents` is empty); run
    `stop_audio(old, OLD_AUDIO, OLD_NOT_LOADED, RECORD_ACTIVATION)` (section 2.2). Then plan `Template := None`,
    `bAcceptsLights := false`, and `WarmupTime := 0.0`.
  - Apply all planned writes atomically after preflight passes, marking any error after the first write (`idx > 0`)
    with `after_writes` (`"stopped after partial writes: "`).
  - Match the reset write order (`bIsActive := false` before emptying `SMComponents`/`SMMaterialInterfaces` and before
    `StopAudio`) for both `SetTemplate(None)` and `SetTemplate(Some(t))`.

## 8. `ParticleSystemComponent.ActivateSystem` with `Template == None` (`particle_activation.rs:756`, UNVERIFIED)

### 8.1 Behavioral contract

`ActivateSystem(bFlagAsJustAttached)` with `Template == None` is **not** an early no-op; it runs the full activation
contract with template-dependent operations turned into no-ops:

- **Inputs:** receiver `ParticleSystemComponent` (`Template == None`, `Owner`, `bAttached`, `bWasDeactivated`,
  `bWasCompleted`, `bSuppressSpawning`, `bIsActive`, `bHasBeenActivated`, `bJustAttached`, `bNeedsUpdateTransform`,
  `bOverrideLODMethod`, `LODMethod`, `DetailMode`, `WarmupTime`, `EmitterInstances`, `AccumTickTime`, `LastRenderTime`,
  template-object status), `bFlagAsJustAttached`, `ParticleEngineFlags`, and world clock (`WorldInfo.TimeSeconds`).
- **Observable results:**
  - **Template object:** exact no-op (zero writes).
  - **Particles disallowed or `DetailMode > system_detail_mode`:** skips all activation/transform/LOD/warm-up work and
    only registers in the active particle list and stamps `LastRenderTime := world_time`.
  - **Normal activation with `Template == None`:**
    - Template-dependent substeps are skipped or no-ops: `EmitterDelay` and `AudioEventDelay` are untouched, no
      delay-range draw occurs, `StopAudio` does not run, `DetermineLODLevelForLocation` yields `0` without querying a
      camera/player, `SetLODLevel(0)` is a no-op because `Template` is null (leaving `LODLevel`,
      `bRecacheViewRelevance`, and `bNeedsReattach` untouched), and inner `InitParticles` performs zero writes when
      `EmitterInstances` is empty (leaving `WarmupTime`, `bSkipSpawnCountCheck`, `SMComponents`,
      `SMMaterialInterfaces`, and `bWasCompleted` untouched).
    - Component-level state writes still occur: `bJustAttached := true` (when `bFlagAsJustAttached`), `bWasCompleted :=
      false`, `bSuppressSpawning := false`, `bWasDeactivated := false`, `bIsActive := true`, `bNeedsUpdateTransform :=
      true` (when no render proxy exists, triggering `BeginDeferredUpdateTransform`'s owned/ownerless contract from
      sections 4.2–4.3), `bHasBeenActivated := true`, `AccumTickTime := 0.0`, and `LastRenderTime := world_time`.
    - `automatic` LOD selection evaluates to `bOverrideLODMethod && LODMethod != 1`. When `force_lowest` is true,
      writes `bOverrideLODMethod := true` and `LODMethod := 1` (`PARTICLESYSTEMLODMETHOD_DirectSet`), with
      `SetLODLevel(0)` remaining a no-op.
    - When `Owner` is present, runs `ConditionalUpdateComponent` (section 4.1; first setting
      `bNeedsUpdateTransform := true` if `old_bWasDeactivated` was true). When `Owner` is absent and
      `old_bWasDeactivated && bAttached`, invokes `UpdateTransform` (section 4.3, with `bIsActive == true`).
    - When the component's own `WarmupTime != 0.0`, warm-up ticks are requested (particle layer).
- **Side effects and observable ordering constraints:**
  - `old_bWasDeactivated` is captured before `bWasDeactivated := false` and `bIsActive := true` are written, so
    ownerless `UpdateTransform` sees `bIsActive == true` while still gated by the prior `bWasDeactivated` state.
  - Non-empty `EmitterInstances` still requires the particle layer (`INSTANCES_RESET`).
  - `LastRenderTime := world_time` requires the world clock (`CLOCK_LAYER`) and is stamped last.

### 8.2 Off contract

Extend `Setup::activate_with` to accept `Option<ObjRef>` and remove the `NotRead` at `particle_activation.rs:756`. When
`Template` on `component` is `None`:

- Skip template residency and `TEMPLATE_FIELDS` checks.
- Skip template timings/delay-range draw/`StopAudio`, skip `lod_for_location` / `apply_lod_level` (no-ops when
  `Template == None`), skip inner `InitParticles` writes when `EmitterInstances` is empty (planning
  `AccumTickTime := 0.0` if `attached()`), and compute `automatic = bOverrideLODMethod && c.LODMethod != 1`.
- Preserve all component-level flag writes, deferred transform update and `transform_refusals`, `bHasBeenActivated`,
  owner `conditional_update` / ownerless `UpdateTransform`, `force_lowest` override writes, component
  `WarmupTime != 0.0` check (`LayerAbsent`, `PARTICLE_LAYER`, `WARM_UP`), `AccumTickTime := 0.0`, and
  `LastRenderTime := world_time` (`LayerAbsent`, `CLOCK_LAYER`).
- Apply all planned writes atomically after preflight passes, marking any error after `idx > 0` with `after_writes`
  (`"stopped after partial writes: "`).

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
