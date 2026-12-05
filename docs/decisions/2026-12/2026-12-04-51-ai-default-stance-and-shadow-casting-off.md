## 2026-12-04: Implement WillowAIPawn.SetDefaultStance and SetShadowCasting Option A in ParityMode::Off

AI-assisted (Antigravity / Gemini 4 Neon). Lane `IMPL-AI-DEFAULT-STANCE-AND-SHADOW-CASTING` (clean room: implemented
solely from tracked own-words verification notes and cooked package declarations without reading the executable,
`local/analysis/`, Ghidra, or REA output).
Specification: `docs/verification/NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` (§4 `WillowPlayerPawn.SetShadowCasting`, §5
`WillowAIPawn.SetDefaultStance`, §6.3–§6.4, and §8.1 settled Option A; PR #841 / decision `2026-12-04-19`).
Status: **UNVERIFIED** in the running game. `ParityMode::Reference` is unchanged.

## Context

Two `NotYet::NotRead` Off-mode gaps documented in `NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` remained in `ow-combat`:

1. `crates/ow-combat/src/go_down.rs` (`set_shadow_casting`) returned `NotRead` for any non-empty
   `InstanceDataState.Data`, whereas decision `2026-12-04-19` approved Option A (extending `2026-12-04-05`'s explicit
   headless presentation stand-in).
2. `crates/ow-combat/src/stance.rs` and `crates/ow-combat/src/go_down.rs` (`UNRESOLVED`) returned `NotRead` for
   `WillowAIPawn.SetDefaultStance` and for `WillowPawn.SetDefaultStance` dispatched on a `WillowAIPawn` receiver.

## Decision

1. **`WillowPlayerPawn.SetShadowCasting(bool Value)` (`crates/ow-combat/src/go_down.rs`, `ParityMode::Off` only;
   settled Option A, decision `2026-12-04-19` extending `2026-12-04-05`):**
   - Strictly load-free, write-free preflight validates receiver residency, bool argument 0, scalar (`array_dim == 1`)
     `InstanceDataState` struct and `Data` struct-array schema (`BodyCompositionIndex` scalar int and `ComponentData`,
     supporting both cooked `IInstanceData.ComponentData { Component: ComponentProperty }` and flat object
     declarations).
   - Empty `InstanceDataState.Data` (headless pawn) or lists with no `PrimitiveComponent` entry whose
     `BodyCompositionIndex != 0` return `Ok(Value::None)` with zero writes and zero log lines.
   - Matching `Engine.PrimitiveComponent` entries are checked resident and dry-run for scalar bool `CastShadow` and
     `bCastDynamicShadow` writes (**`UNVERIFIED (fitted)`** by declaration order in `NATIVE_STAGE15_ARM_AND_TECH_DEATH.md`
     §4). When `crate::bleed_natives::HeadlessPresentation` is enabled, both flags are written to `Value` and
     `SET_SHADOW_CASTING_HEADLESS_LINE` is logged (skipping `BeginDeferredReattach`); when `HeadlessPresentation` is
     off, typed `NotPorted` (`SET_SHADOW_CASTING_REATTACH`) is returned before any write.
2. **`WillowAIPawn.SetDefaultStance()` (`crates/ow-combat/src/stance.rs` & `crates/ow-combat/src/go_down.rs`,
   `ParityMode::Off` only):**
   - Bind `WillowGame.WillowAIPawn.SetDefaultStance` in `stance::register` (removing it from `go_down::UNRESOLVED` so
     there is zero key shadowing) and route `WillowPawn.SetDefaultStance` on a `WillowAIPawn` receiver to the same
     `ai_set_default_stance` handler. `ParityMode::Reference` binds nothing.
   - Strictly load-free, write-free preflight validates receiver residency, `WillowAIPawn` class, and scalar
     (`array_dim == 1`) declarations for `BodyClass`, `Mesh`, `CurrentStance`, `OverrideStance`, `Role`, `bIsCrouched`,
     and the three layout-fitted `WillowAIPawn` fields past `MapProperty` (`bIsCharging` bool, `bInjured` byte,
     `bIsPatrolling` bool — all three **`UNVERIFIED (fitted)`**).
   - Resolves `BodyClass` via `bUseParentStances` / `AnimationParentBody` (cycle- and depth-guarded), picks stance in
     §5.1's exact 5-way AI priority order (`bIsCrouched` -> `CrouchStance`, else `bIsCharging` -> `SprintStance`, else
     `bInjured != 0` -> `InjuredStance`, else `bIsPatrolling` -> `PatrolStance`, else `RunStance`), and applies
     `WillowPawn::SetStance`'s early-exit gates (`BodyClass == None`, `Mesh == None`, picked stance `None`,
     `Role != ROLE_Authority`, `CurrentStance == stance`, or non-override blocked by `OverrideStance`) as exact no-ops
     with zero writes.
   - When a `WillowAIPawn` with a non-None `Mesh` would actually transition stance, checks `Mesh` / stance residency
     and refuses with typed `NotRead` (`AI_STANCE_POST_BASE_HOOKS`) before any write because the four post-base AI
     hooks in `WillowAIPawn::SetStance` remain unread.
3. **Synthetic tests:**
   - Updated `crates/ow-combat/src/go_down/tests.rs` (`shadow_casting_does_nothing_without_instance_data`) to test
     cooked `InstanceDataUnion` / `ComponentData` schema, empty/zero-index/non-`PrimitiveComponent` skips, default
     `NotPorted` vs `HeadlessPresentation` opt-in writes + log, cold-component `NotRead`, `array_dim != 1` / bad arg
     `VmError::Script`, and `ParityMode::Reference` non-binding via `hit::Pack`.
   - Updated `crates/ow-combat/src/stance_tests.rs` (`the_willow_pawn_body_dispatches_on_the_receiver`) and added
     `willow_ai_pawn_set_default_stance_priority_early_exits_refusals_and_reference` covering the 5-way AI priority
     order, `bUseParentStances` inheritance, headless `Mesh == None` and other early-exit gates, non-None `Mesh`
     `NotRead` refusal (`AI_STANCE_POST_BASE_HOOKS`), cycle/residency/`array_dim != 1`/wrong-receiver rejections, and
     `hit::Pack` Off-only wiring.

## Verification

- **Automated tests (synthetic fixtures only; `UNVERIFIED` in the running game):**
  - `cargo build --workspace -j 8`: succeeded with 0 warnings.
  - `cargo test --workspace -j 8 --no-fail-fast`: 4,240 passed, 0 failed, 59 ignored (`ow-combat` unit tests: 489
    passed, 0 failed, 2 ignored; `ow-combat` integration tests: 602 passed, 0 failed, 0 ignored; `ow-cli`
    `pack_wiring`: 2 passed, 0 failed).
  - `python tests/crate_edges_test.py`: 19/19 OK.
  - `python tools/decisions_index.py --check --baseline origin/main`: verified cleanly with temporary number before
    restoring placeholder `NNN`.
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors, 0 warnings.
- **Visual validation:** not applicable (headless gameplay/presentation flag logic).
- **Runtime / real-game validation:** not run; every rule and fitted field (`CastShadow`, `bCastDynamicShadow`,
  `bIsCharging`, `bInjured`, `bIsPatrolling`) stays `UNVERIFIED` in the running game pending the live bl-sdk checks in
  `NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` §7.

## Open items

- Live bl-sdk confirmation of `PrimitiveComponent.CastShadow` / `bCastDynamicShadow` (`SetShadowCasting`) and
  `WillowAIPawn` `bIsCharging` / `bInjured` / `bIsPatrolling` (`SetDefaultStance`).
- Reading and porting the four post-base AI hooks in `WillowAIPawn::SetStance` when a `WillowAIPawn` with a non-None
  `Mesh` changes stance (currently refused as typed `NotRead` before any write).
