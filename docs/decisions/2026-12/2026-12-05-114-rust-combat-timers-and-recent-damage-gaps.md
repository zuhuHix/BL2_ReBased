## 2026-12-05: Close remaining `NotRead` stops in `protection_timer`, `recent_damage`, and `timers` (`ParityMode::Off`)

AI-assisted (Antigravity).

### Context

Analyst lane `ANALYST-COMBAT-TIMERS-AND-RECENT-DAMAGE-GAPS` (decision `2026-12-05-111`,
`docs/verification/NATIVE_COMBAT_TIMERS_AND_RECENT_DAMAGE_GAPS.md`) audited all 14 remaining `NotYet::not_read` stops
across three source files:

1. `crates/ow-combat/src/protection_timer.rs` (`L133`, `L144`, `L156`, `L201`, `L279`)
2. `crates/ow-combat/src/recent_damage.rs` (`L254`, `L301`, `L306`, `L309`, `L314`)
3. `crates/ow-world/src/timers.rs` (`L212`, `L224`, `L258`, `L265`)

Every rule below is implemented clean-room from that analyst record alone, keeping `ParityMode::Reference` unchanged
and adding zero `native_shadows()`.

### Decision

1. **Protection timer natives (`crates/ow-combat/src/protection_timer.rs`) — UNVERIFIED in the running game:**
   - Replace the four class-mismatch `NotRead` stops (`L133`, `L144`, `L156` outside `WillowPlayerPawn`, and `L279`
     outside `WillowPawn`) with `VmError::Script` (exhaustive 6-package UPK + binary census confirms `IProtectionTimer`
     and `ProtectionTimerElapsed` exist only on `WillowPlayerPawn`, while `EnableProtectionTimer` is a no-op on
     non-player `WillowPawn` subclasses and declared nowhere outside `WillowPawn`).
   - Remove the `duration <= 0.0` `NotRead` guard (`L201`) in `preflight_enable_with_health` while keeping finiteness
     validation (`duration`, `pct`, `health`, `max_health`): any finite `ProtectionTimerDurationInSeconds` passes
     unmodified into `Timers::set(...)` (`0.0` is removed without firing on the next update pass leaving
     `bIsProtectionTimerActive = true`; negative rates fire `ProtectionTimerElapsed` once on the next pass).
   - Add write dry-run (`check_write_in`) in `protection_timer_elapsed`.
2. **`Controller.NotifyRecentDamage` (`crates/ow-combat/src/recent_damage.rs`) — UNVERIFIED in the running game:**
   - Reclassify `WillowPlayerController.NotifyRecentDamage` with `HeadlessRecentDamageHudNoOp` off (`L254`) from
     `NotRead` to `NotYet::layer_absent(HUD_FEEDBACK, HUD_LAYER, RECORD_GAPS)` (`"HUD / floating damage-number presentation"`),
     keeping `HeadlessRecentDamageHudNoOp` as the explicit Off headless no-op.
   - Unify controller dispatch (`L301`, `L306`, `L309`, `L314`) into a cycle-guarded loop (`DetSet` -> `VmError::Script`
     on cycle): `WillowMind` reads `MyWillowPawn` directly (no fallback to `Controller.Pawn`), casts to `WillowAIPawn`,
     and forwards to `PlayerMaster`; all other `Engine.Controller` subclasses (including non-Willow `PlayerController`)
     return `Ok(NotifyAction::None)`; any non-`Engine.Controller` object returns `VmError::Script`.
3. **Actor timer update pass (`crates/ow-world/src/timers.rs`) — UNVERIFIED in the running game:**
   - Remove all four `NotRead` stops (`L212`, `L224`, `L258`, `L265`) for negative timer rates and `>= 2^31` loop
     overflows.
   - `Actor.UpdateTimers` now mirrors native x86 `DIVSS` + `CVTTSS2SI` (`ow_core::num::trunc_i32`) + signed
     `CallCount > 0`: non-loop negative rates fire once when `Count > Rate` (and stay in `Timers` if `Count == 0.0`
     afterwards); looping negative rates and `>= 2^31` loop overflows adjust `Count -= (CallCount as f32) * Rate` when
     the callback exists and run `0` callbacks (`for _ in 0..firings`), leaving the looping entry in `Timers`.

### Verification

- Automated synthetic tests: `cargo build --workspace -j 8` (0 warnings), `cargo test --workspace -j 8` (0 failures),
  `python tests/crate_edges_test.py` (19/19 OK), `python tools/decisions_index.py --check --baseline origin/main`,
  `python tools/leak_gate.py --range origin/main..HEAD` (0 errors), `git diff --check`, LF-only (`CR=0`/`BOM=False`),
  and clean `git merge-tree --write-tree origin/main HEAD`.
- Real-game validation: **UNVERIFIED** — no live bl-sdk session was run; live confirmation steps remain in
  `docs/verification/NATIVE_COMBAT_TIMERS_AND_RECENT_DAMAGE_GAPS.md` section 5.
