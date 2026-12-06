## 2026-12-05: Close all 14 remaining NotRead stops in particle_activation.rs in ParityMode::Off

AI-assisted (Antigravity). Clean-room implementation lane (`IMPL-PARTICLE-ACTIVATION-GAPS`, branch
`fix/rust-particle-activation-gaps`, implementing `docs/verification/NATIVE_PARTICLE_ACTIVATION_GAPS.md` from PR `#941`
/ decision `2026-12-05-68` without reading `local/analysis/`, Ghidra, or disassembly output). Every behavioral rule
implemented here remains **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Close all 14 remaining rule-gap `Missing::NotRead` stops in
`crates/ow-inventory/src/attach_mesh/particle_activation.rs` in `ParityMode::Off` (keeping only write-free
`Missing::NotRead` guards via `DefStore::is_skipped_or_inherited` when a decoded tag or inherited archetype/CDO tag
was skipped on decode), leaving **`ParityMode::Reference` unchanged**, and zero new native shadows:

1. **`StopAudio` and `LoopingAkPlayingInfo` (§2):**
   - Check `Template` residency and audio-event declarations only when `!destroyed` (destroyed components skip reading
     `Template` while still clearing `bStartEventPlayed` and zeroing `LoopingAkPlayingInfo`).
   - Retire `LOOPING_UNREAD`: a looping sound is active only when both `LoopingAkPlayingInfo.SourceComponent` is present
     and `AkPlayingId != 0`.
   - Post `StopAudioEvent` (`AUDIO_LAYER`) only when `!destroyed`, `Template.StopAudioEvent` is non-null, and
     `Owner.is_some() || !is_game`.
2. **Single-hop `PhysxParticleSystemRef` template swap (§3):**
   - Implement `resolve_physx_template` against the world's `ow_world::world::online::EngineObject` service and its
     scalar `int` `PhysXLevel` (`0..=2`), refusing with `LayerAbsent(ow_world::world::physx_level::ENGINE_LAYER)` when
     needed and absent, and skipping the lookup when `PhysxParticleSystemRef` is `None` or all three
     `bLoadIfPhysXLevel{0,1,2}` flags are false.
3. **`ConditionalUpdateComponent`, `BeginDeferredReattach`, and `BeginDeferredUpdateTransform` (§4):**
   - Collapse `conditional_update`'s `bAttached && bNeedsReattach` branches into a single `NotPorted` refusal
     (`CONDITIONAL_REATTACH`).
   - Refine `static_owner` to require a resident owner and exclude destroyed and self-template (`Default__*` /
     `Origin::Default`) owners, and reclassify the owned immediate-update refusals (`REATTACH_OWNER`, `C2`) to
     `NotPorted`.
   - Make ownerless `BeginDeferredReattach` a no-op (planning `bNeedsReattach := true`) when `!bAttached && !destroyed`
     even if `Scene` is non-zero, and `NotPorted` (`REATTACH_SCENE`) only when `(bAttached || destroyed) && Scene != 0`.
   - Make ownerless `BeginDeferredUpdateTransform` an exact no-op when `bAttached && !bIsActive`, and `NotPorted` (`D`)
     when `bAttached && bIsActive` (and in `ActivateSystem` step 10 when `Owner == None && w && bAttached`).
4. **Residency guards (§5) and `ParticleEngineFlags` (§6):**
   - Reclassify `require_resident_particle` (covering component, template, `StopAudio`, `static_owner`, and swapped
     `PhysxParticleSystemRef` residency guards) from `NotRead` to `NotPorted`.
   - Reclassify missing `ParticleEngineFlags` service in `engine_flags` from `NotRead` to `LayerAbsent(FLAGS_LAYER)`.
5. **`SetTemplate(None)` (§7) and `ActivateSystem` with `Template == None` (§8):**
   - Extend `Setup::set_template` and `run_set_template` to accept `Option<ObjRef>`: on `None`, handle
     `!particles_allowed`, `ResetParticles(changed)` (writing `bIsActive := false` before clearing `SMComponents` and
     `SMMaterialInterfaces`, matching native write order for both `None` and `Some`), `StopAudio`, `Template := None`,
     `bAcceptsLights := false`, and `WarmupTime := 0.0`.
   - Extend `Setup::activate_with`, `Setup::initialise`, and `run_activate_system` to run full component-level
     activation when `Template` is `None` (skipping template-only step 4, LOD queries/changes, and inner
     `InitParticles` writes while preserving steps 0, 1, 3, 5, 6, 7 outer `AccumTickTime`, 8, 9, 10, 11 `force_lowest`
     flags, 12 component `WarmupTime`, 13, and 15).
   - Enforce `array_dim == 1` on scalar component/template/engine/struct-field declarations in `particle_activation.rs`.
   - Guard all semantic reads in `Setup::get`, `Setup::resolve_physx_template` (`Engine.PhysXLevel`), and
     `run_activate_system` (`Template`) with `DefStore::is_skipped_or_inherited`, refusing write-free with
     `NotYet { NotRead }` when a direct, nested-struct, or inherited archetype/CDO tag was skipped on decode.

### Verification

- **Automated tests (synthetic fixtures):**
  - `cargo build --workspace -j 8`: exit `0`, 0 warnings.
  - `cargo test --workspace -j 8 --no-fail-fast`: `4,335 passed / 0 failed / 59 ignored` (`ow-inventory` 609/0/0,
    including 5 new unit tests in `pickup_particles_tests.rs`; `ow-combat` 530/0/0 with 3 updated refusal-kind
    assertions in `l13_injured_tail_tests.rs`).
  - `python tests/crate_edges_test.py`: 19/19 OK.
  - `python tools/decisions_index.py --check --baseline origin/main`: OK.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors (local run without private names list;
    desktop gate runs before PR publish).
  - `git diff --check`: clean; CR=0 and BOM=False on all touched files.
- **Visual / runtime / real-game parity:** not run in this lane; every native rule remains **UNVERIFIED** in the
  running game until confirmed with `bl-sdk`.
