## 2026-12-05: Wire `SpecialMoveComponent` and `GearboxPawn.GetSMComponent` into Off combat world (`ow-skills`, `ow-cli`)

AI-assisted (Antigravity). Lane IMPL-COMBAT-SPECIAL-MOVE-WIRING, branched from `origin/main` (`ef0b55b3e3`). Clean
room: wires already-implemented natives (`NATIVE_SPECIAL_MOVE_PLAY.md`, `NATIVE_SPECIAL_MOVE_COMPONENT.md`,
`NATIVE_SPECIAL_MOVE_QUEUE.md`, decisions `2026-11-19-33`, `2026-11-19-52`, `2026-11-25-*`), with function declarations
re-verified in cooked `GearboxFramework.upk`. No real-game session was run. **Every rule remains UNVERIFIED in the
running game.** `ParityMode::Reference` is unchanged.

- **Problem:** In `ParityMode::Off`, `ow-cli`'s `--combat-run` world (`crates/ow-cli/src/cmd/combat.rs`) did not bind
  `GearboxFramework.SpecialMoveComponent.{Play, PlayLocal, Queue, GetSMNode, IsPlayingClass}`,
  `GearboxFramework.SpecialMoveDefinition.{GetSMDToPlay, IsLocalAuthority}`, or `GearboxPawn.GetSMComponent()`, so
  L13 (`go_down`) stopped at an unbound `SpecialMoveComponent.Play(object,float,float,name,object,object)` even though
  `crates/ow-skills` already implements those natives.
- **What changed (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
  - **`crates/ow-skills/src/action_skill/special_move.rs`:** added private `SpecialMoveBound` marker service so
    `special_move::register(vm)` is idempotent across repeat calls (e.g., `combat.rs` and `ow_skills::action_skill::Pack`
    in either order) without adding duplicate `native_shadows()` records, while external pre-bindings before the first
    call still surface in the shadow audit.
  - **`crates/ow-skills/src/action_skill.rs`:** exposed `pub fn register_get_sm_component(vm: &mut Vm)` guarded by a
    private `GetSmComponentBound` marker service and called it from `action_skill::Pack::register` (single owner,
    idempotent in both orders, external duplicate still returns `VmError::DuplicateNative`, unbound in `Reference`).
  - **`crates/ow-cli/src/cmd/combat.rs`:** called `ow_skills::action_skill::special_move::register(&mut world.vm)?` and
    `ow_skills::action_skill::register_get_sm_component(&mut world.vm)?` inside the `if mode == ParityMode::Off` block.
- **Tests (synthetic fixtures):**
  - `crates/ow-skills/src/action_skill/sm_component_tests.rs`: verifies `register_get_sm_component` + `Pack` idempotence
    in both orders, external duplicate rejection, and `Reference` staying unbound.
  - `crates/ow-skills/src/action_skill/special_move_tests.rs`: verifies `special_move::register` + `Pack` idempotence
    in both orders with zero shadows, external pre-binding surfacing in `native_shadows()`, and `Reference` binding
    nothing.
  - `crates/ow-cli/src/cmd/combat/pack_wiring_tests.rs` & `crates/ow-cli/src/cmd/combat/tests.rs`: declares
    `GearboxFramework.upk` special-move / `GetSMComponent` natives, verifying combat Off setup binds them with zero
    unexpected shadows alongside `ow_inventory::manager::Pack` and `ow_skills::action_skill::Pack`, and verifying
    `ParityMode::Reference` leaves `GetSMComponent` and non-stand-in special-move natives unbound.
- **Verification:** automated synthetic Rust unit tests only (`cargo build --workspace`, `cargo test --workspace`,
  `crate_edges_test.py`, `leak_gate.py`). Not verified in the running game (UNVERIFIED).
