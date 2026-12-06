## 2026-12-05: Close all remaining `Object.GetFuncName` and `holds` `NotRead` stops (`ParityMode::Off`)

AI-assisted (Antigravity). Implementation lane `IMPL-HOLDS-AND-FUNC-NAME-GAPS` (branch `fix/rust-holds-and-func-name-gaps`).
**Clean room:** implemented solely from the analyst specification in `docs/verification/NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md`
(PR `#932`, decision `2026-12-05-60`), together with `docs/verification/NATIVE_AI_HOLDS.md`,
`docs/verification/NATIVE_GEARBOXMIND_GETAICOMPONENT.md`, and `docs/verification/NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md`,
plus cooked package property-layout cross-checks (`tools/ghidra/class_layout.py` against installed `Engine.upk` and
`WillowGame.upk`). This lane did not read `Borderlands2.exe`, `local/analysis/`, Ghidra databases, or disassembly
output. **Every behavioral rule remains UNVERIFIED in the running game.**

### Decision

Close all 15 previously-tracked `Missing::NotRead` stops across `crates/ow-vm/src/func_name.rs` (3) and
`crates/ow-combat/src/holds.rs` (12) in `ParityMode::Off`, while adding Off `DefStore::is_skipped_or_inherited`
`NotRead` guards on semantic property reads (`AIComponent`, `Owner`, `Controller.Pawn`, hold list arrays, and
`ActionSkill.MyWillowPawn`) and checking `Engine.Controller` ancestry before `Owner` residency in `HoldMovement`,
leaving `ParityMode::Reference` unchanged (zero bindings registered under `Reference`) and introducing zero native
shadows:

1. **`Core.Object.GetFuncName()` (`crates/ow-vm/src/func_name.rs`, 3 of 3 closed):**
   - Empty script call stack (`vm.code.stack` empty): returns `'None'` (`NameId::NONE`) with zero heap or name-table
     mutations (retires `NO_FRAME`).
   - State-code frame (`is_state_code` true): strips the `.<state code>` suffix from the declared path and returns the
     state's own leaf name; malformed state-code paths without a non-empty parent state segment fail with
     `VmError::Script` and zero mutations (retires `STATE_CODE`). Ordinary functions spelled `<state code>` keep
     returning `'<state code>'`.
   - Undeclared synthetic `FuncId` on `vm.code.stack`: returns `VmError::Script` with zero mutations (retires `UNKNOWN`).
2. **Hold release order and `HoldMovement` motion side effect (`crates/ow-combat/src/holds.rs`, 3 sites closed):**
   - `ReleaseMovement`, `ReleaseDemigod`, `ReleaseGod`, `ReleaseDialog`, and `ReleasePhaseLock`: remove every entry
     matching `(HoldName, Tag)` while preserving the exact relative order of all remaining entries; absent pair or
     `None` tag is an exact no-op (zero writes).
   - `AIComponent.HoldMovement`: on a newly appended `(HoldName, Tag)` pair (never on duplicates or `None` tags), checks
     `Owner`, tests `Engine.Controller` derivation (`GetAController`), reads base `Controller.Pawn` (never
     `MyWillowPawn`), and writes `(0.0, 0.0, 0.0)` to `Pawn.Velocity` and then `Pawn.Acceleration`. All schema,
     residency (`NotPorted` on unloaded `Owner` or `Controller.Pawn`), and write-permission checks complete in a
     write-free preflight before mutating `MovementHolds` (zero partial writes).
3. **Full `AIComponent` / `WillowAIComponent` hierarchy admission (`holds.rs`, 3 sites closed):**
   - Replace exact-class allowlist `NotRead` refusals in `hold`/`release`, `typed_hold_query_off`, and
     `PhaseLock`/`HeadLook` natives with class-hierarchy derivation (`GearboxFramework.AIComponent` for base hold kinds
     and `typed_hold_query_off`; `WillowGame.WillowAIComponent` for `PhaseLock`/`HeadLook`). Non-descendant receivers
     fail with `VmError::Script`.
4. **`WillowGame.ActionSkill.QueryInterface` and `judge_context` (`pawn_interface.rs`, `read_only.rs`, `holds.rs`, 1 site closed):**
   - Register `WillowGame.ActionSkill`'s `QueryInterface` rule (ordinary + read-only with distinct `GUARD_ACTION_SKILL`
     repeat mark) in `ParityMode::Off`, adding `WillowGame.ActionSkill` and `Engine.IWorldBody` to
     `read_only::SETUP_CLASSES`: returns plain `Object` answer unless the asked interface derives from
     `Engine.IWorldBody` or the plain answer is none, in which case reads `MyWillowPawn` and delegates to it when set
     (overriding own answer, none included; unloaded handles refuse `NotPorted`).
   - Retire the non-`Pawn` `Controller` / `MyWillowMind` `NotRead` loop in `holds::judge_context` under `ParityMode::Off`.
5. **Residency, template-component, and `Reference`-mode reclassifications (`holds.rs`, 5 sites closed):**
   - Reclassify `mind_ai_component` (unloaded mind and class-default template component), `typed_hold_query_off` and
     `hold_list_prop` (unloaded/failed/short-slot handles), and direct `apply_hold_behavior` / `judge_context` calls on
     pawns or linked non-pawns under `ParityMode::Reference` from `NotRead` to `NotPorted`. Zero `NotRead` stops
     remain in `crates/ow-vm/src/func_name.rs` or `crates/ow-combat/src/holds.rs`.

### Verification

- **Automated tests:** `cargo build --workspace -j 8` (0 warnings in touched crates),
  `cargo test --workspace -j 8 --no-fail-fast` (0 failures), `python tests/crate_edges_test.py`,
  `python tools/decisions_index.py --check --baseline origin/main`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check origin/main...HEAD`.
- **Visual validation:** not applicable (headless VM and AI-hold native rules).
- **Runtime / real-game validation:** not run; every behavioral rule remains **UNVERIFIED** in the running game until
  confirmed via a maintainer-approved `bl-sdk` session (`NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` §6).
