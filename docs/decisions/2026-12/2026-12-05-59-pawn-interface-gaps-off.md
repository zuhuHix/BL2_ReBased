## 2026-12-05: Close all remaining `pawn_interface` and `pawn_interface::read_only` `NotRead` stops (`ParityMode::Off`)

AI-assisted (Antigravity). Implementation lane `IMPL-PAWN-INTERFACE-GAPS` (branch `fix/rust-pawn-interface-gaps`).
**Clean room:** implemented solely from the analyst specification in `docs/verification/NATIVE_PAWN_INTERFACE_GAPS.md`
(PR `#930`, decision `2026-12-05-57`), together with `docs/verification/NATIVE_PAWN_AI_INTERFACE.md`,
`docs/verification/NATIVE_GEARBOXMIND_QUERYINTERFACE.md`, and `docs/verification/NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md`,
plus cooked package property-layout cross-checks (`tools/ghidra/class_layout.py` against installed `Engine.upk` and
`WillowGame.upk`). This lane did not read `Borderlands2.exe`, `local/analysis/`, Ghidra databases, or disassembly
output. **Every behavioral rule remains UNVERIFIED in the running game.**

### Decision

Close all 16 remaining `Missing::NotRead` stops across `crates/ow-combat/src/pawn_interface.rs` (8) and
`crates/ow-combat/src/pawn_interface/read_only.rs` (8) in `ParityMode::Off` while leaving `ParityMode::Reference`
unchanged (`register` registers nothing in `Reference`) and introducing zero native shadows:

1. **`Engine.ActorComponent` subtree (`component_answer` and `read_only::component_read_only`):**
   - Register a single ordinary + read-only rule on `Engine.ActorComponent` inherited by all 160 component subclasses,
     retiring `COMPONENT_RULE_CLASSES`, `ATTACH_CHECKED_CLASSES`, and the missing read-only form for components.
   - Preserve strict `Owner` schema validation (scalar `Engine.Actor`-derived object reference on the receiver's class,
     else `VmError::Script`), load-free ancestry lookup on the read-only path, and the Hub's unattached-AI-component
     guard (`bAttached == false` with absent `Owner`), extended to all `GearboxFramework.AIComponent` descendants and
     reclassified from `NotRead` to `NotPorted`.
2. **`Engine.Controller` subtree and `WillowGame.WillowPlayerController` (`read_only.rs`):**
   - Retire `Engine.PlayerController`'s `NotRead` rule, `OPEN_ANSWERS`, `open_answer`, `open_read_only`,
     `player_controller_rule`, and `ClassPolicy` (`READ_INTERFACE_ANSWER`, `READ_PAWN_ACCESSOR`,
     `first_unread_native`).
   - Register `Engine.Controller` (`Pawn`), `WillowGame.WillowMind` (`MyWillowPawn`), and
     `WillowGame.WillowPlayerController` (`willow_player_controller_rule`) as read-only rules so both ordinary and
     read-only dispatch execute the same strictly read-only code.
   - Implement `WillowPlayerController`'s `WillowGame.IWeatherBehavior` fallback (only when `Controller`'s rule with
     `MyWillowPawn` declines): read base `Controller.Pawn` and delegate directly when non-vehicle, or read
     `Vehicle.Driver` and delegate when `Controller.Pawn` derives from `Engine.Vehicle`, guarded by a distinct
     per-controller repeat mark (`GUARD_WILLOW_PC`).
3. **`Engine.Pawn` subtree overrides (`WillowAIPawn`, `WillowVehicle`, `WillowWeaponPawn`):**
   - `WillowGame.WillowAIPawn` (inherited by `WillowAICranePawn` and `DeployableTurretActor`): run `Pawn`'s rule, then
     for exact `WillowGame.IPlayerMaster` delegate to `PlayerMaster` when set (ordinary + read-only).
   - `WillowGame.WillowVehicle` (inherited by all 5 subclasses): for leaf name `IAnimBehavior` try `Mesh` first (falling
     through to `Pawn`'s rule on decline/absence); else for leaf name `IAIInterface` when `IsAIControlled`
     (`!bIsHumanPlayer` on effective controller) and own `Controller` is set try `Controller` first (falling through on
     decline); then run `Pawn`'s rule (ordinary + read-only).
   - `WillowGame.WillowWeaponPawn`: for exact `Engine.IBalancedActor` when `MyVehicle` is set, delegate directly to
     `MyVehicle` and return its answer (none included, without falling through to `Pawn`'s rule); otherwise run `Pawn`'s
     rule (ordinary + read-only).
4. **Residency / set-up boundaries (`NotPorted`), skipped-decode / undefined-stub guards (`NotRead`), and harness set-up:**
   - Reclassify unloaded definition-handle and undefined/unresolved interface-layout refusals in `pawn_interface.rs` and
     `read_only.rs` from `NotRead` to `NotPorted` (`ow-vm`'s `interface_read_only.rs` is untouched).
   - Guard all semantic property reads (`field`, `bool_field`, `read_component_owner`, `unowned_ai_component`) in
     `pawn_interface.rs` and `read_only.rs` with `DefStore::is_skipped_or_inherited` -> write-free `NotYet { NotRead }`,
     and refuse undefined receiver/target class stubs (`!layout.is_defined()`) write-free with `NotYet { NotRead }`.
   - Update `read_only::SETUP_CLASSES` (14 classes), `read_only::SETUP_FIELDS` (11 fields), and
     `crates/ow-cli/src/cmd/slice_gate.rs::phaselock_setup_classes` (replacing retired `OPEN_ANSWERS` with
     `WILLOW_WEAPON_PAWN` and `WILLOW_PLAYER_CONTROLLER`).

### Verification

- **Automated tests:** `cargo build --workspace -j 8` (0 warnings in touched crates),
  `cargo test --workspace -j 8 --no-fail-fast` (0 failures, including 42 synthetic `pawn_interface` unit tests
  covering `NATIVE_PAWN_INTERFACE_GAPS.md` §6, `ParityMode::Reference` invariance, and `0 native_shadows()`),
  `python tests/crate_edges_test.py`, `python tools/decisions_index.py --check --baseline origin/main`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check origin/main...HEAD`.
- **Visual validation:** not applicable (headless interface-dispatch rules).
- **Runtime / real-game validation:** not run; every behavioral rule remains **UNVERIFIED** in the running game until
  confirmed via a maintainer-approved `bl-sdk` session (`NATIVE_PAWN_INTERFACE_GAPS.md` §7).
