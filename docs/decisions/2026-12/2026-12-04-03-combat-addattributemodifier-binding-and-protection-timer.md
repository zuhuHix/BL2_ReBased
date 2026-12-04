## 2026-12-04: Combat AddAttributeModifier binding and protection timer natives

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-COMBAT-ADD-MODIFIER-AND-PROT-TIMER, branched from
`origin/fix/rust-links-5-13-14-tail` (`4fc773ac`). Clean room: implemented from
`docs/verification/NATIVE_ADD_ATTRIBUTE_MODIFIER.md` and `docs/verification/NATIVE_DOWN_TIMERS.md` (section "The
protection timer") alone; this lane did not read the executable, `local/analysis/`, Ghidra or REA output. No session
was run. Every rule is UNVERIFIED in the running game. Off only; Reference unchanged. `crates/ow-combat/src/shield_stage.rs`
is not edited here (owned by lane D in #822 r1); stage 15's call into `enable_protection_timer` awaits that merge.

- **What was decided**, in `ow-combat` (`protection_timer.rs`):
  - **`AttributeDefinitionBase.AddAttributeModifier(Context, Modifier, bSuppressNotify)` in the combat world**
    (`bind_add_modifier`, wired in `ow-cli` `cmd/combat.rs`): binds the shared Off wrapper
    (`ow_inventory::equip::natives::add_modifier_native`, over `ow-attr`'s `add_modifier_native`) keep-existing,
    passing any refusal through `links5_13_14::counted_prefix` so the partial-writes prefix appears once only when one
    of #518's three write counters (`committed_writes`, `draws`, `load_transitions`) moved since entry, keeping the
    refusal's `Missing` kind and record. The pack-wiring shadow allowance in `ow-cli` `combat::shared_wrapper_shadow`
    adds `ADD_MODIFIER` between `protection_timer.rs` and the two packs (`ow-inventory`, `ow-skills`) that give it up
    in combined-pack worlds.
  - **`WillowPlayerPawn`'s four protection-timer natives** (`register`, wired in `go_down.rs`), dispatched on the
    receiver's resident class (`by_path` / `is_child_of`, load-free) across `IProtectionTimer`, `WillowPawn`, and
    `WillowPlayerPawn`, enforcing scalar (`array_dim == 1`) property declarations (`VmError::Script` otherwise):
    - `IsProtectionTimerActive()` and `GetMinimumHealthMaintainedByProtectionTimer()`: read-only getters of
      `bIsProtectionTimerActive` and `MinimumHealthMaintainedByProtectionTimer` on `WillowPlayerPawn`; `NotRead`
      outside `WillowPlayerPawn`.
    - `ProtectionTimerElapsed()`: clears `bIsProtectionTimerActive` on `WillowPlayerPawn` without resetting
      `MinimumHealthMaintainedByProtectionTimer`; `NotRead` outside `WillowPlayerPawn`.
    - `EnableProtectionTimer()`: does nothing on non-player `WillowPawn`s (including `WillowAIPawn`) and `NotRead`
      outside `WillowPawn`. On `WillowPlayerPawn`, returns without change when `bIsProtectionTimerActive` is already
      true or when the world globals object or `TheGlobalsDefinition` is absent. Otherwise, after a write-free,
      load-free, RNG-free preflight (scalar declarations, residency of pawn/globals/definition and any `HealthPool`
      manager/slot via `victim_health_off`, `Timers` service availability, finite non-negative duration, finite
      `pct`/`health`/`max_health`, finite `max_health * pct` and floor range), sets `bIsProtectionTimerActive = true`,
      schedules a one-shot timer calling `ProtectionTimerElapsed` on the pawn for
      `ProtectionTimerDurationInSeconds` (skipped if `bStatic`), draws one MSVC C-runtime `rand()` via
      `frand_f32(vm.rng.crt(PROTECTION_STREAM))`, computes `floor = min(current_health, 1 + rand01 * (max(max_health *
      pct, 1) - 1))`, and writes `MinimumHealthMaintainedByProtectionTimer = floor`.
- **Open hub question:** `NATIVE_DOWN_TIMERS.md` notes the game calls C runtime `rand()` (separate from Unreal's
  generator). This module draws from the existing world-seeded `CrtRand` stream `CrtStream::StatusEffect` (unused
  elsewhere) using `frand_f32` (`rand15 / 32767`), which is deterministic, tracked by #518's draw counter, and avoids
  inventing a fixed stand-in or adding a new `ow-core` stream variant before a hub ruling.
- **Tests** (`protection_timer_tests.rs`, 7 tests on invented classes; plus `pack_wiring_tests.rs` in `ow-cli`):
  read-only getters, elapsed callback preserving the floor, end-to-end arming and `ow_world::timers::update_pass` tick
  firing `ProtectionTimerElapsed`, exact `frand_f32` draw prediction, no re-arm while active, small max-health clamp to
  1.0, cap at lower current health, `HealthPool` resolution, `bStatic` skipping `SetTimer`, AI/missing-globals no-ops,
  write-free/RNG-free preflight refusals (unloaded definition, missing `Timers`, negative duration, NaN pct,
  overflowing `max_health * pct`, unloaded pool manager), `bind_add_modifier` in Off (None modifier, empty chain,
  first-wins, unregistered resolver refusal without partial-writes prefix, non-object context), and Reference binding
  nothing.
- **Verified:** synthetic unit tests and workspace gates. **Not verified:** everything in the running game.
- **Sensitive files:** none.
- **Hub ruling (2026-12-04):** approved drawing `EnableProtectionTimer`'s C-runtime `rand()` from `CrtStream::StatusEffect` (deterministic, counted by #518's draw counter, avoids `ow-core` churn; UNVERIFIED in game).
- **Review r1 (#825):**
  1. `ow-combat/src/run.rs` (`tick` and `bleed`): run `ow_world::timers::update_pass` for the bridge pawn in Off whenever `TimeSeconds` advances (`seconds > 0`), so armed protection timers expire through the combat driver (Reference unchanged; driver-step expiry test added in `run/tests.rs`).
  2. `ow-cli/src/cmd/combat.rs` (`MissionBridge::new`) and `slice_gate.rs`: extracted shared logged `preload_globals_definition` so Off `--combat-run` preloads `TheGlobalsDefinition` identically to `--slice-gate` and second wind does not silently skip protection.
  3. `protection_timer.rs` (`TheGlobalsDefinition`) and `links5_13_14.rs` (`victim_health_off` `HealthPool`): enforce `array_dim == 1` so fixed-array declarations return `VmError::Script` without mutating flag, timer list, or counters (tests added for both).
  4. `protection_timer.rs`: refuse `duration <= 0.0` (including `0.0`) with `NotRead` (`NON_POSITIVE_DURATION`) in preflight before writing or drawing RNG (tests for `0.0` and `-1.0`).
  5. `protection_timer.rs`: acquire and hold the mutable `Timers` borrow only when `!bStatic` so a static pawn cannot fail with `ServiceBorrowed("Timers")` (tested with `Timers` already borrowed).
  6. `protection_timer_tests.rs`: added a bound combat `AddAttributeModifier` test with a mutating resolver before a `NotPorted` resolver verifying mutation persistence, single `PARTIAL_WRITES_PREFIX`, and preserved refusal kind and record.
- **Review r2 (#825):**
  1. `ow-combat/src/run.rs` (`tick`): check `ParityMode::Off` before calling `self.bridge_pawn(&*b)` so Reference `tick` does not touch the pawn before `update_experience_pool`.
  2. `ow-combat/src/run.rs` (`bleed_frame`): run the bridge pawn's timer pass after the injured-state `SwitchToSidearm` / `Tick` / `InjuredDeathAnimDone` / `CalcInjuredDeadCamera` work (matching world tick order), with a test confirming `Tick` precedes a due timer callback.
  3. `ow-combat/src/run.rs` (`bleed_frame` / `update_bridge_timers`): when script arms a callable `ShowRespawnDialog` timer on the pawn in Off, the timer pass owns `ShowRespawnDialog`, records the single `Fee` row, and clears `self.respawn_at` while the 11.8 s fallback yields whenever such a timer is active (tested for delays both shorter and longer than 11.8 s).
  4. `ow-combat/src/run.rs` (`update_bridge_timers`): snapshot #518's `Counters` before `Timers::update_pass` and wrap any `VmError::NotYet` returned after counters moved with `after_partial_writes` (preserving kind and record) so `Run::apply` latches its sticky stop (tested).
