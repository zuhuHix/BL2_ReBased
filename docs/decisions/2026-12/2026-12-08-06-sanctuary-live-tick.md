## 2026-12-08: Unblock continuous Sanctuary `GameplayWorld` ticking in `ParityMode::Off` (P1-SANCTUARY-LIVE-TICK)

AI-assisted (Antigravity / Gemini 4 Neon).

### Context

Following Track U's Sanctuary `GameplayWorld` bring-up (`2026-12-08-04-sanctuary-vm-bringup.md`), `Sanctuary_P` brought up live Maya (`WillowPlayerController_0`, `WillowPlayerPawn_0`, `HealthPool = 90.4 / 90.4`, `ShieldPool = None`, `ExpLevel = 1`) and 11 placed NPC pawns, but continuous `GameplayWorld` ticking still stopped immediately on tick 1 and on multi-second actor timers:

1. **`DownController::observe` (`crates/ow-host/src/down.rs`):** `read_int_or_byte_opt` rejected `WillowGame.WillowPlayerPawn.NumSuccessiveInjuries` because the cooked property is declared as a float/attribute rather than an `Int` or `Byte`, logging a `[down]` stop on every step and preventing live `HealthPool` / `ShieldPool` observation from flowing into `HudSnapshot` and the real BL2 Scaleform HUD (`UI_HUD.HUD`).
2. **Matinee `Actor.Attached` refresh (`crates/ow-host/src/world/matinee.rs`):** `check_no_attached_actors` halted Sanctuary tick 1 with `NotYet::not_read("refreshing actors attached to a Matinee-moved actor (Actor.Attached)")` when an `AtLoad` `InterpTrackMove` updated a base actor with attached children.
3. **Live multi-second Sanctuary actor timers (`crates/ow-host/src/play/world_sync.rs`):** once tick 1 passed, live Sanctuary pawn timers reached two unbound presentation / offline-telemetry natives:
   - Tick 42–43 (~0.7 s): `WillowPawn.TryBlink` (disassembled from `WillowGame.upk`) called `Engine.SkeletalMeshComponent.Blink(float,float)` for facial eyelid blink animation.
   - Tick 300 (5.0 s): periodic telemetry timer called `WillowGame.WillowLeviathanService.IsLeviathanEnabled()`.

No real-game `bl-sdk` session was run. No dependency, `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `src/`, `crates/ow-container/`, `crates/ow-package/`, `crates/ow-assets/`, or unowned renderer/sim/HUD module was touched. **Every behavioral rule implemented here remains `UNVERIFIED` in the running game.**

### Decision

1. **`DownController` numeric count support (`crates/ow-host/src/down.rs`, `crates/ow-host/src/down/tests.rs`):**
   - Generalized `read_int_or_byte_opt` into `read_numeric_count_opt`, accepting scalar `Int`, `IntAttribute`, `Byte`, `ByteAttribute`, `Float`, and `FloatAttribute` declarations while preserving strict `array_dim == 1`, decode-skip taint, finite-float, and `i32` bounds checks (rounding finite floats via `f64::round()` after range-checking against `i32::MIN..=i32::MAX`).
   - Updated `preflight_station_respawn` so resetting `NumSuccessiveInjuries` writes the declared zero value (`Value::Float(0.0)` for `Float`/`FloatAttribute`, `Value::Byte(0)` for `Byte`/`ByteAttribute`, `Value::Int(0)` for `Int`/`IntAttribute`).
   - `ParityMode::Reference` remains strictly refused write-free with `NotYet::not_read`.

2. **Matinee `Actor.Attached` rigid transform propagation (`crates/ow-host/src/world/matinee.rs`, `crates/ow-host/src/world/matinee/track/tests.rs`):**
   - Kept `ParityMode::Reference` strictly refusing live `Actor.Attached` entries write-free with `NotYet::not_read` (unchanged).
   - In `ParityMode::Off`, added write-free, load-free `plan_attached_updates` / `apply_attached_updates` (clean-room rigid base-relative transform composition from `NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` §2–§3 and `NATIVE_KISMET_MATINEE.md`, **UNVERIFIED** in game):
     - Walks `Actor.Attached` in deterministic array index order with a cycle-safe `DetSet<ObjRef>` (no `HashMap`/`HashSet`), recursing through multi-level attachment hierarchies.
     - Safely skips destroyed, `bDeleteMe`, unloaded/failed/short-slot handles, and skeletal bone/socket attachments (`BaseSkelComponent != None`).
     - Reads `RelativeLocation` (`Vector`) and `RelativeRotation` (`Rotator`), composes `rel_tf.then(&parent_tf)` (honoring `bIgnoreBaseRotation`), dry-runs every parent and child `Location`/`Rotation` write via `Heap::check_write_in` before mutating any slot, and refuses write-free with `NotYet::not_read` when a live resident attached actor lacks `RelativeLocation` or `RelativeRotation`.

3. **Live Sanctuary timer natives and frame-0 HUD vitals (`crates/ow-host/src/play/world_sync.rs`, `crates/ow-host/src/play/sync_tests.rs`):**
   - In `GameplayWorld::new` (`ParityMode::Off` only, keep-existing so pre-existing handlers are never shadowed), bound:
     - `Engine.SkeletalMeshComponent.Blink(float,float)`: presentation-only facial eye-blink no-op validating non-destroyed receiver and finite float arguments (**UNVERIFIED**).
     - `WillowGame.WillowLeviathanService.IsLeviathanEnabled()`: offline single-player telemetry gate returning `false`, matching `WillowLeviathanService.NewPlaySession(object)` in `crates/ow-host/src/world.rs` (**UNVERIFIED**).
   - Updated `GameplayWorld::build_hud_snapshot` to fall back to read-only `DownController::observe` when `DownController::state().health` is not yet populated so frame-0 `initial_hud()` already surfaces live `HealthPool` / `ShieldPool`.
   - Open item (unowned files): `HudSnapshot` (`crates/ow-host/src/sim.rs`) does not yet carry an `exp_level` field and `Bl2HudState::from_play_snapshots` (`crates/ow-host/src/hud_movie.rs`) currently retains `PLAY_FALLBACK_LEVEL` (`8`, displaying `LV 08`), so streaming Maya's live VM `ExpLevel = 1` into `UI_HUD.HUD` (`LV 01`) awaits a small follow-up in those two unowned files.

### Verification

- **Automated unit & workspace checks (synthetic fixtures, Rust 1.96.0, Temurin JDK 21.0.13+9):**
  - `cargo build --workspace --locked -j 8`: exit 0, 0 warnings.
  - `cargo test --workspace --locked -j 8 --no-fail-fast -q`: 5,514 passed, 0 failed, 69 ignored across 48 suites (+3 new synthetic tests covering `NumSuccessiveInjuries` float/attribute/byte kinds, `Actor.Attached` propagation in `Off` + strict refusal in `Reference`, and `Blink`/`IsLeviathanEnabled` + frame-0 `initial_hud()`).
  - `python tests/crate_edges_test.py`: 20/20 OK.
- **Installed-game host runs (`C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2`, release `ow-host.exe`):**
  - `ow-host --game <install> --walk`: exit 0, `PASS (fell through: false, stuck: false); travelled 3562.2 uu ... ticks 1050, digest fd6551c9598c8ec7`.
  - Headless `ow-host --slice-gate --game <install>`: exit 0, `links ok 14/14 (notyet 0, error 0)`, `step share X = 14.000/14 = 100.0%`.
  - Headless `ow-host --game <install> --map Sanctuary --play-script <temp wait 6.0>`: exit 0, `play world: 360 ticks asked, 360 completed, TimeSeconds 6.000023, DeltaSeconds 0.016667, 12 pawns, world digest a60662f97cc40e77`, `play world halted: no`, `stops 0`.
  - Windowed `ow-host --game <install> --map Sanctuary --play --play-script <temp wait 1.2> --size 1280x720`: exit 0, `play world: 72 ticks asked, 72 completed, TimeSeconds 1.200000`, `play world halted: no`, `stops 0`, `frames presented: 54, skipped: 0`, `hud: loaded native BL2 UI_HUD.HUD`, screenshot visually confirmed live VM `HealthPool = 90.4 / 90.4` rendering as red health bar `90` with hidden shield bar (`ShieldPool = None`) and zero `wgpu` validation errors.
- **Real-game parity:** `UNVERIFIED` (no `bl-sdk` real-game session was run).

### Consequences

- `GameplayWorld` on `Sanctuary_P` in `ParityMode::Off` now ticks continuously for 360+ frames (6.0 s) with zero `world_tick` or `down` stops, propagating Matinee `Actor.Attached` transforms and streaming live VM health/shield into `HudSnapshot` and `UI_HUD.HUD`.
- `ParityMode::Reference` remains strictly untouched across `DownController`, `MatineeRuntime`, and `GameplayWorld`.
- Follow-up outside this lane's owned files: wire `WillowPlayerReplicationInfo.ExpLevel` (`1`) through `HudSnapshot` (`crates/ow-host/src/sim.rs`) into `Bl2HudState::from_play_snapshots` (`crates/ow-host/src/hud_movie.rs`) so `UI_HUD.HUD` displays `LV 01` instead of fallback `LV 08`.
