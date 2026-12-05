## 2026-12-05: Implement `WillowAIPawn.AddHitLocation` and `WillowAIPawn.PlayHardFlinch` early-exit gates in Off

AI-assisted (Antigravity). Lane `IMPL-ADD-HIT-LOCATION` (`fix/rust-add-hit-location`), clean-room implementation from
`docs/verification/NATIVE_ADD_HIT_LOCATION.md` (`origin/docs/native-add-hit-location`; zero new Hub rulings). No
executable, `local/analysis/`, Ghidra, or REA output was read. No new dependency and no loosened bounds check.
**Merge dependency:** docs PR for `docs/native-add-hit-location`.

- **Why:** Unblock the final remaining unbound native (`WillowGame.WillowAIPawn.AddHitLocation(vector)`) and post-kill
  flinch gate (`WillowGame.WillowAIPawn.PlayHardFlinch`) near the end of `WillowAIPawn.TakeDamage` on vertical-slice
  link 3 (`kill_enemy`) into link 5 (`loot_drop_on_kill`).
- **Cooked UPK export check (`WillowGame.upk`, `GearboxFramework.upk`, `Engine.upk`):**
  - Verified `WillowAIPawn.AddHitLocation`, `WillowAIPawn.PlayHardFlinch`, `WillowAIPawn.DamageLocationInfo`
    (`WillowAIPawn.DamageLocationData`: `Time: FloatProperty`, `Location: StructProperty` of `Core.Object.Vector`),
    `WillowAIPawn.MyWillowMind`, `WillowPawn.BodyClass`, `BodyClassDefinition.{AnimationParentBody,
    bShowDamageLocations, DamageLocationTime}`, `Actor.{Location, WorldInfo, bNetDirty, bDeleteMe}`,
    `WorldInfo.TimeSeconds`, `Pawn.{Controller, bIsDead}`, and **`GearboxPawn.SMComponent`** (`ComponentProperty`).
  - Note: in cooked `GearboxFramework.upk` / `WillowGame.upk`, `GearboxMind` and `WillowMind` declare no
    `SpecialMoveComponent` property; the pawn's special-move component is `GearboxPawn.SMComponent` on the receiver.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged; every rule UNVERIFIED in game):**
  - `crates/ow-combat/src/l3_death_tail.rs` (already registered via `go_down::register`, zero merge conflicts):
    - Bound `WillowGame.WillowAIPawn.AddHitLocation`: validates resident receiver and finite `HitLocation` vector;
      walks `BodyClass` through `AnimationParentBody` unconditionally to root with a `BTreeSet` + `BODY_CHAIN_LIMIT`
      cycle guard (refusing unloaded bodies with typed `NotRead`); exits write-free when `BodyClass == None`,
      `rootBody.bShowDamageLocations == false`, `WorldInfo == None`, or
      `WorldInfo.TimeSeconds - DamageLocationInfo.Time < rootBody.DamageLocationTime`; otherwise dry-runs and writes
      `DamageLocationInfo.Location = HitLocation - Location`, `DamageLocationInfo.Time = TimeSeconds`, and
      `bNetDirty = true`.
    - Bound `WillowGame.WillowAIPawn.PlayHardFlinch`: validates resident receiver, exits immediately with zero writes
      when `BodyClass == None || Controller == None || MyWillowMind == None || SMComponent == None || bDeleteMe ||
      bIsDead`; otherwise checks `MyWillowMind` residency and refuses write-free with typed `NotRead`
      (`"WillowAIPawn.PlayHardFlinch: live hard-flinch animation selection and special move"`).
  - `crates/ow-combat/src/death.rs` (`prepare_for_death`, **`ParityMode::Off` only**): right after loading
    `pawn.BodyClass`, walks `AnimationParentBody` up to the root (bounded at 64 with a cycle guard), preloading any
    unloaded ancestor via `loaded()` and logging `harness input: set-up preload: AnimationParentBody <path>
    (UNVERIFIED: streamed with the character)`. `AddHitLocation` itself stays strictly load-free, and
    `ParityMode::Reference` is unchanged.
  - `crates/ow-combat/src/l3_death_tail_tests.rs` and `crates/ow-combat/src/death/tests.rs`: added synthetic unit tests
    covering root-body walk, cycle guard, unloaded body/world `NotRead`, `bShowDamageLocations == false`, throttle
    window, `DamageLocationInfo` + `bNetDirty` writes, all `PlayHardFlinch` early-exit gates vs live `NotRead`,
    Off-only `prepare_for_death` `AnimationParentBody` chain preload vs `Reference` invariance, and zero
    `native_shadows()`.
- **Verification status:** every rule remains **UNVERIFIED** in the running game; verified by synthetic unit tests,
  full workspace build/test suite, `tests/crate_edges_test.py`, and `tools/leak_gate.py`.
