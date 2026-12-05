## 2026-12-05: Implement `WillowAIPawn.AddHitLocation`, `PlayHardFlinch`, and `AIComponent`/`WillowAIComponent.ClearState` in Off

AI-assisted (Antigravity). Lane `IMPL-ADD-HIT-LOCATION` (`fix/rust-add-hit-location`), clean-room implementation from
`docs/verification/NATIVE_ADD_HIT_LOCATION.md` (PR `#905` @ `f62e48bba`) and
`docs/verification/NATIVE_AI_CLEAR_STATE.md` §1 (PR `#913` @ `43a6d1d0f`, decision `2026-12-05-40`; zero new Hub
rulings).
No executable, `local/analysis/`, Ghidra, or REA output was read. No new dependency and no loosened bounds check.
**Merge dependencies:** docs PR `#905` (`docs/native-add-hit-location`) and docs PR `#913` (`docs/native-ai-clear-state`,
decision `2026-12-05-40`).

- **Why:** Unblock `WillowGame.WillowAIPawn.AddHitLocation(vector)`, `WillowGame.WillowAIPawn.PlayHardFlinch`, and
  `GearboxFramework.AIComponent.ClearState` / `WillowGame.WillowAIComponent.ClearState` on vertical-slice link 3
  (`kill_enemy`) into link 5 (`loot_drop_on_kill`).
- **Cooked UPK export check (`WillowGame.upk`, `GearboxFramework.upk`, `Engine.upk`):**
  - Verified `WillowAIPawn.{AddHitLocation, PlayHardFlinch, DamageLocationInfo, MyWillowMind}`,
    `WillowAIPawn.DamageLocationData.{Time, Location}`, `WillowPawn.BodyClass`,
    `BodyClassDefinition.{AnimationParentBody, bShowDamageLocations, DamageLocationTime}`,
    `Actor.{Location, WorldInfo, bNetDirty, bDeleteMe, bPendingDelete}`, `WorldInfo.TimeSeconds`, `Pawn.bIsDead`,
    `GearboxPawn.SMComponent`, `GearboxMind.AIComponent`, `AIComponent.{AI, bInitialized, AIDef, CurrentState,
    ResourceData}`, `AIDefinition.NodeList`, `AIComponent.AITreeData.{AI, Resource, NextTimedRun, NextTimedFail, Action}`,
    and `WillowAIComponent.{TargetLeader, FormationLeader}`.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged; every rule UNVERIFIED in game):**
  - `crates/ow-combat/src/l3_death_tail.rs` (already registered via `go_down::register`, zero merge conflicts):
    - Bound `WillowGame.WillowAIPawn.AddHitLocation`: validates resident receiver and finite `HitLocation` vector;
      walks `BodyClass` through `AnimationParentBody` unconditionally to root with a `BTreeSet` + `BODY_CHAIN_LIMIT`
      cycle guard (refusing unloaded bodies with typed `NotRead`, labeling `"BodyClass"` vs
      `"BodyClass.AnimationParentBody"`); exits write-free when `BodyClass == None`,
      `rootBody.bShowDamageLocations == false`, `WorldInfo == None`, or
      `WorldInfo.TimeSeconds - DamageLocationInfo.Time < rootBody.DamageLocationTime`; otherwise dry-runs all three
      writes and commits them atomically in native order: `DamageLocationInfo.Location = HitLocation - Location`, then
      `bNetDirty = true`, then `DamageLocationInfo.Time = TimeSeconds`.
    - Bound `WillowGame.WillowAIPawn.PlayHardFlinch`: validates resident receiver, exits immediately with zero writes in
      exact `#905` (`f62e48bba`) 5-gate order (`BodyClass == None`, `SMComponent == None`, `MyWillowMind == None`,
      `MyWillowMind.AIComponent == None`, `bDeleteMe || bIsDead`); otherwise refuses write-free with typed `NotRead`
      (`"WillowAIPawn.PlayHardFlinch: live hard-flinch animation selection and special move"`).
    - Updated `GearboxFramework.AIComponent.ClearState` and `WillowGame.WillowAIComponent.ClearState` strictly per
      `NATIVE_AI_CLEAR_STATE.md` §1 (`#913` @ `43a6d1d0f`):
      - Evaluates all Step 1–3 refusal checks (including parent detection, `AIDef.NodeList`, and root leader reads /
        liveness) before performing any write.
      - Removes the `CurrentTarget` and `Targets` refusals (`ClearState` never reads or modifies them).
      - Refuses write-free with `NotPorted` when `CurrentState` is active with bound `AI` and non-null `AIDef`, when
        `AIDef.NodeList` holds non-null `Resource` with bound `AI` and non-empty `ResourceData` or a parent AI
        component, when any `AIDef.NodeList` entry has a non-null `Action` (unported `TheAIFactory` action pool
        return), or when a shared or unverified-ownership resident `AIDef` carries non-default `AI`/`NextTimedRun`/
        `NextTimedFail` fields.
      - Clears `AIDef = None` without touching `NodeList` when all nodes are already default, and resets `AI`,
        `NextTimedRun`, and `NextTimedFail` only on proven-private (`Origin::Runtime`, `outer == Some(me)`) resident
        `AIDef` instances. For unloaded `AIDef` handles, clears without loading only when `bInitialized == false`,
        `CurrentState == None`, `ResourceData` is empty, and no parent AI component exists; otherwise refuses
        write-free with `NotRead` (including unbound `AI` with non-null `CurrentState`).
      - For `WillowAIComponent` (and subclasses): refuses `NotRead` write-free on parent traversal, missing/unreadable
        root `TargetLeader`/`FormationLeader` properties, or unloaded `FormationLeader`; passes the shutdown-state gate
        on live script calls, compares `TargetLeader` and `FormationLeader` against `this.AI` (not `this`), and commits
        in exact order (`TargetLeader = None` on target match, `FormationLeader = None` on dead prune,
        `TargetLeader = None` on live formation-leader match reproducing the native `SetTargetLeader` quirk).
  - `crates/ow-combat/src/death.rs` (`prepare_for_death`, **`ParityMode::Off` only**): right after loading
    `pawn.BodyClass`, walks `AnimationParentBody` up to the root (bounded at 64 with a cycle guard), preloading any
    unloaded ancestor via `loaded()` and logging `harness input: set-up preload: AnimationParentBody <path>
    (UNVERIFIED: streamed with the character)`. `AddHitLocation` itself stays strictly load-free, and
    `ParityMode::Reference` is unchanged.
  - `crates/ow-combat/src/l3_death_tail_tests.rs` and `crates/ow-combat/src/death/tests.rs`: synthetic unit tests
    covering `AddHitLocation` (3-write native order), `PlayHardFlinch`, `ClearState` (`CurrentTarget`/`Targets`
    preservation, default `NodeList` shared template, non-null `Action` `NotPorted`, shared/unverified-ownership
    `NotPorted`, proven-private runtime `NodeList` reset, unloaded `AIDef` totality including unbound `AI` + non-null
    `CurrentState`, active `CurrentState`/`ResourceData` `NotPorted`, standalone Step 3 leader-read/liveness/parent
    preflight zero-write atomicity regression, and `WillowAIComponent` leader checks & quirk), Off-only
    `prepare_for_death` `AnimationParentBody` chain preload vs `Reference` invariance, and zero `native_shadows()`.
- **Verification status:** every rule remains **UNVERIFIED** in the running game; verified by synthetic unit tests,
  full workspace build, `ow-combat` test suite, `tests/crate_edges_test.py`, and `tools/leak_gate.py`.
