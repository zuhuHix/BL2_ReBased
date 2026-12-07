## 2026-12-07: Host AI senses and waypoint path-follower stand-in (H-AI-HOST)

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

Lane H-NAV (`docs/decisions/2026-11/2026-11-16-78-host-path-stand-in-over-the-navigation-mesh-h-nav.md`) added a
host stand-in path query (`NavMap::find_path`), a conservative H4 collision check (`NavPath::check_collision`), and a
VM-backed `ow_ai::awareness::actions::Locomotion` adapter (`NavLocomotion`). In `ow-host`, the AI's senses seam
(`ow_ai::awareness::vm::Host` / `ow_ai::awareness::Senses`), the waypoint path-follower over `NavLocomotion`, and a
unified host AI facade for Wave-2 `PlayWorld` / `WorldLink` wiring were still missing (`docs/rust-port/SLICE_RUN_PLAN.md`,
section 4, H-AI-HOST).

### Decision

Add the host AI seam in `crates/ow-host/src/ai.rs` (exported via `pub mod ai;` in `crates/ow-host/src/lib.rs`, with
synthetic tests in `crates/ow-host/src/ai/tests.rs`) and additive bookkeeping helpers on `NavLocomotion` in
`crates/ow-host/src/nav.rs` (tested in `crates/ow-host/src/nav/tests.rs`):

1. **Host stand-in senses (`HostAiSenses`, `SharedHostAiSenses`):**
   - Implements `ow_ai::awareness::vm::Host` (`exposure`, `targetables`, `is_registered`, `can_be_targeted`) and
     adapts to `ow_ai::awareness::Senses` through `HostAiSenses::as_senses` (`ow_ai::awareness::vm::VmSenses`).
     `SharedHostAiSenses` wraps `Rc<RefCell<HostAiSenses>>` so each leaf read-only query borrows only for its own
     duration and cannot conflict with re-entrant script callbacks during brain ticks.
   - Tracks player, AI, and other targetable actors (`ActorRole`, `TargetableEntry`) in deterministic insertion order,
     with register, update-in-place, unregister, toggle, and `prune_destroyed` helpers. `can_be_targeted` checks
     registration, heap liveness (`!destroyed`), optional `bDeleteMe` / `bIsDead` flags, and the host entry flag;
     unread native `ITargetable.CanBeTargeted` overrides remain unmodelled and UNVERIFIED.
   - Evaluates line of sight (`line_of_sight`, `has_line_of_sight`) and exposure (`exposure_between_points`,
     `exposure_of`) against H4 `CollisionWorld::trace` with a zero-size cylinder ray. Eye height resolves in order:
     registered `TargetableEntry::eye_height`, else scalar finite VM `BaseEyeHeight` if declared, else
     `DEFAULT_EYE_HEIGHT` (`70.0` uu, Maya's live value, UNVERIFIED for other pawns). Two vertical target probes (eye
     and center, collapsing to one probe when the target eye offset is below `1e-3` uu) return `0.0`, `0.5`, or `1.0`
     matching the three `ow_ai::awareness::Exposure` tiers (`None`, `Half`, `Full`).
   - Exposes `target_geometry` and `in_view_cone` using `ow_ai::awareness` facing and distance math (`facing`,
     `length`, `length_2d`, `dot_unit`), matching `WillowTI_CalcDistances` and the strict `>` cone test of
     `WillowTI_CalcThreat`.
2. **Deterministic waypoint path-follower (`PathFollower`, `PawnMoveParams`, `FollowStatus`, `FollowStep`):**
   - Extends `NavLocomotion` in `crates/ow-host/src/nav.rs` with `nav_map`, `unregister`, `unregister_pawn`,
     `registered_pawns`, `set_path`, `clear_pawn_path`, `path_generation`, and crate-internal `arrived`.
   - On every new `path_generation` for a registered AI pawn, runs `NavPath::check_collision` against H4
     `CollisionWorld` before moving; unsupported floors or blocking brushes refuse the route with
     `FollowStatus::Blocked` and zero VM heap writes.
   - Advances deterministically in `f64` along the waypoint polyline at `PawnMoveParams::speed`, sweeping the pawn's
     collision cylinder against `CollisionWorld::trace` on each step, updating `Location` and `Rotation` (preserving
     `Pitch` and `Roll`, with optional `max_turn_rate` yaw clamping), and reporting `FollowStatus::Idle`, `Following`,
     `Arrived`, `Stalled`, or `Blocked`.
   - Native `FollowPath` / `FinishPath` latent waits and `SetPawnMovementSpeed` stance speed tables remain unread and
     keep their existing `NotYet` guards in `ow-ai` (rule R3).
3. **Wave-2 runtime facade (`HostAiRuntime`, `AiPawnRegistration`, `AiStepReport`):**
   - Bundles `HostAiSenses`, `NavLocomotion`, `PathFollower`, and registered mind handles behind one facade with
     `install_into_vm`, `register_player`, `register_ai_pawn`, `unregister_actor`, `request_path`, `tick_mind`,
     `tick_brain`, `step_pawn_locomotion`, `step_locomotion`, `step`, and `sync_destroyed`, without modifying
     `world.rs` or `play.rs` in this lane.
4. **Strict preflight and `ParityMode::Reference` invariance:**
   - Every VM read enforces residency (`!is_unloaded`, `!is_failed`, full slot count, defined class layout),
     non-skipped properties in `ParityMode::Off`, `array_dim == 1`, exact `PropKind`, and finite floats before any
     heap write. `PathFollower::step_pawn` validates both `Location` and `Rotation` writes via `Heap::check_write_in`
     before committing either, and `step_all` / `HostAiRuntime::step` tag post-write `NotYet` errors with
     `"stopped after partial writes: "`.
   - Every VM-facing entry point refuses `ParityMode::Reference` write-free with `NotYet { NotRead }`, matching
     `NavLocomotion`, because no C++ host AI exists in `src/`.

### Verification Status

- Automated unit tests only (synthetic fixtures, AGENTS.md rule 9): `crates/ow-host/src/ai/tests.rs` (12 unit tests
  covering clear/half-cover/occluded line of sight, eye-height precedence, `ow_ai::awareness::Senses` adapter and
  start-solid occlusion, targetable registration/unregistration/pruning, distance/facing geometry, end-to-end awareness
  acquisition vs occlusion, deterministic ring path-following to arrival, turn-rate clamping, blocked path and
  per-step sweep obstacle refusal, stall detection, `ParityMode::Reference` write-free refusal, non-finite and
  non-scalar validation, and partial-writes tagging) and `crates/ow-host/src/nav/tests.rs` (+1 test covering
  `NavLocomotion` generation and unregistration helpers).
- Visual validation: not run (no window or renderer changes).
- Runtime / gameplay validation (installed `--slice-gate`, `--walk`, `--play`, real-game bl-sdk): not run (feature
  lane without heavy-run grant).
- Every host stand-in rule in `crates/ow-host/src/ai.rs` and `crates/ow-host/src/nav.rs` remains **UNVERIFIED** in
  the running game. No new dependency, `THIRD_PARTY.md`, or `LICENSE` change.
