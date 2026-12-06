## 2026-12-05: Clean-room analysis of remaining `pawn_interface` and `pawn_interface::read_only` `QueryInterface` gaps

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-PAWN-INTERFACE-GAPS`, branch
`docs/native-pawn-interface-gaps`); no runtime code is edited here, and a separate clean-room implementer lane codes
these contracts from [NATIVE_PAWN_INTERFACE_GAPS.md](../../verification/NATIVE_PAWN_INTERFACE_GAPS.md) alone. Every
behavioral rule is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Record complete clean-room native `QueryInterface` behavioral contracts across the entire `Engine.ActorComponent` (160 classes),
`Engine.Controller` (12 classes), and `Engine.Pawn` (21 classes) subtrees in the nine cooked script packages, analyzing
all 16 listed `NotRead` stops in `crates/ow-combat/src/pawn_interface.rs` (8) and
`crates/ow-combat/src/pawn_interface/read_only.rs` (8) (docs-only; runtime refusals remain on `main` awaiting an
implementer PR), adding a read-only form for `ActorComponent`, and covering one previously undiscovered native override
(`WillowGame.WillowWeaponPawn`):

1. **`Engine.ActorComponent` subtree (all 160 classes: 156 native, 4 script-only):**
   - Every `ActorComponent` subclass shares the single `ActorComponent` `QueryInterface` body (per-component repeat
     guard keyed by component alone, plain `Object` answer, then `Owner` delegation when `Owner` is set, else none;
     zero heap writes, zero loads, zero random draws, and `bAttached` is never read natively).
   - Register once on `Engine.ActorComponent` with both ordinary and read-only (`component_read_only`) forms, retiring
     `COMPONENT_RULE_CLASSES` and its `NotRead` refusal and closing the read-only `NotPorted` gap on `Controller` to
     `Pawn` to `Mesh` chains.
   - Retain the Hub's unattached-AI-component port guard (absent `Owner` when `bAttached` is false) across the
     `GearboxFramework.AIComponent` subtree, reclassified from `NotRead` to `NotPorted` until component attachment is
     ported.
2. **`Engine.Controller` subtree (all 12 classes: 10 native, 2 script-only) and `WillowPlayerController`:**
   - Nine native classes (`Controller`, `AIController`, `PlayerController`, `DebugCameraController`,
     `GamePlayerController`, `GearboxAIController`, `GearboxMind`, `GearboxPlayerController`, `WillowMind`) plus
     script-only `Engine.Admin` share `Controller`'s rule. Only `WillowGame.WillowPlayerController` (and script-only
     `WillowPendingLevelPlayerController`) adds an override.
   - Across all 12 classes, the virtual pawn accessor reads `MyWillowPawn` on `WillowMind` and `WillowPlayerController`
     (and descendants) and `Pawn` on the remaining 8 native classes (and descendants).
   - `WillowPlayerController`'s rule runs its own per-controller repeat guard, then `Controller`'s rule (using
     `MyWillowPawn`); only when that declines and the asked interface is exact `WillowGame.IWeatherBehavior` and
     `Controller.Pawn` is set, delegates directly to `Controller.Pawn` when it is not an `Engine.Vehicle`, or to
     `Vehicle.Driver` when `Controller.Pawn` is an `Engine.Vehicle` and has a `Driver` (else none).
   - Retire `Engine.PlayerController`'s `NotRead` rule, `OPEN_ANSWERS`, and `ClassPolicy` (`READ_INTERFACE_ANSWER`,
     `READ_PAWN_ACCESSOR`, `first_unread_native`).
3. **`Engine.Pawn` subtree (all 21 classes: 20 native, 1 script-only):**
   - Eleven native classes share `Pawn`'s rule; three (`WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor`)
     share `WillowAIPawn`'s rule; five native plus script-only `WillowVehicle_Turret` share `WillowVehicle`'s rule; and
     `WillowWeaponPawn` has its own override.
   - **`WillowAIPawn`:** per-pawn repeat guard, then `Pawn`'s rule; only when that declines and the asked interface is
     exact `WillowGame.IPlayerMaster` and `PlayerMaster` is set, delegates to `PlayerMaster`. Retires the
     `IPlayerMaster` `NotRead`.
   - **`WillowVehicle`:** per-vehicle repeat guard; for leaf name `IAnimBehavior` tries `Mesh` first (falling through
     to `Pawn`'s rule if absent or declining); else for leaf name `IAIInterface` when `IsAIControlled` is true
     (effective controller `Controller` or `DrivenVehicle.Controller` is set with `bIsHumanPlayer` false) and
     `Controller` is set tries `Controller` first (falling through if it declines); then runs `Pawn`'s rule (correcting
     the old comment that human-controlled vehicles skip `Pawn`'s rule). Retires `WillowVehicle`'s `NotRead`.
   - **`WillowWeaponPawn`:** per-weapon-pawn repeat guard; when the asked interface is exact `Engine.IBalancedActor`
     and `MyVehicle` is set, delegates to `MyVehicle` and returns its answer directly (none included, without falling
     through to `Pawn`'s rule); otherwise runs `Pawn`'s rule.
4. **Residency reclassifications and `ParityMode::Reference`:**
   - Reclassify unloaded `DefStore` definition-handle refusals (`pawn_interface::field`,
     `pawn_interface::component_answer`, `read_only::field`) and undefined/unresolved interface-layout refusals
     (`read_only::defined_interface`, `read_only::interface_name`) from `NotRead` to `NotPorted` because native
     `QueryInterface` is strictly read-only and load-free. Once implemented, zero `NotRead` stops remain in either file.
   - Update `read_only::prepare`'s `SETUP_CLASSES` and `SETUP_FIELDS` for the newly covered classes and properties.
   - Keep `ParityMode::Reference` completely unchanged.

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check origin/main...HEAD`.
- Every behavioral rule remains **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
