## 2026-12-05: Combat protection-timer, recent-damage dispatch, and actor-timer gaps analysis

AI-assisted (Antigravity). Docs-only clean-room analyst lane `ANALYST-COMBAT-TIMERS-AND-RECENT-DAMAGE-GAPS` analyzing
the 14 listed literal `NotYet::not_read(...)` stops across three files on `origin/main` (`67c36a1af`; Rust
implementation and reclassification remain pending in follow-up implementer lanes):
`crates/ow-combat/src/protection_timer.rs` (`L133`, `L144`, `L156`, `L201`, `L279`),
`crates/ow-combat/src/recent_damage.rs` (`L254`, `L301`, `L306`, `L309`, `L314`), and
`crates/ow-world/src/timers.rs` (`L212`, `L224`, `L258`, `L265`).

### Decision

Record the own-words native and UPK findings in
[NATIVE_COMBAT_TIMERS_AND_RECENT_DAMAGE_GAPS.md](../../verification/NATIVE_COMBAT_TIMERS_AND_RECENT_DAMAGE_GAPS.md),
index them in [NATIVE_INDEX.md](../../verification/NATIVE_INDEX.md), cross-link the three cited `NATIVE_*.md`
verification records, and hand implementation to separate clean-room implementer lanes:

1. **`protection_timer.rs` (`L133`, `L144`, `L156`, `L201`, `L279`):** Exhaustive UPK and binary class-table census
   confirms only `WillowGame.WillowPlayerPawn` implements `IProtectionTimer`, `IsProtectionTimerActive`,
   `GetMinimumHealthMaintainedByProtectionTimer`, and `ProtectionTimerElapsed`, and only `WillowGame.WillowPawn`
   declares `EnableProtectionTimer` (no-op on `WillowPawn` and its three AI/turret subclasses, overridden only on
   `WillowPlayerPawn`). Check class ancestry before residency and reclassify `L133`, `L144`, `L156`, and `L279` from
   `NotRead` to `VmError::Script`. Direct inspection of `WillowPlayerPawn.EnableProtectionTimer` confirms zero check on
   `ProtectionTimerDurationInSeconds <= 0.0` (passes duration straight to `Actor.SetTimer`); remove the `L201`
   `NotRead` guard.
2. **`recent_damage.rs` (`L254`, `L301`, `L306`, `L309`, `L314`):** Full read of
   `WillowPlayerController.NotifyRecentDamage` confirms strictly HUD / replicated floating damage-number and resist-icon
   presentation (`RecentlyResistedAttacks` 16-slot circular dedup, `RecentDamageEvents` 6-slot ring buffer with `0.2` s
   coalescing, `bNetDirty = true`, zero gameplay mutations); reclassify `L254` (when `HeadlessRecentDamageHudNoOp` is
   off) from `NotRead` to `NotYet::layer_absent` (`"HUD / floating damage-number presentation"`). Exhaustive 10-table
   census of all native `Controller` subclasses (covering all 12 UPK classes) shows only 3 bodies exist (empty no-op on
   8 native tables plus script-only `Admin`; `WillowMind` forwarding via `MyWillowPawn.PlayerMaster`;
   `WillowPlayerController` plus script-only `WillowPendingLevelPlayerController`): check class ancestry before
   residency, return `Ok(NotifyAction::None)` at `L309`, dispatch `PlayerMaster` through the same cycle-guarded
   controller loop at `L301`, and return `VmError::Script` for non-`Controller` objects at `L306` and `L314`.
3. **`timers.rs` (`L212`, `L224`, `L258`, `L265`):** Inspection of `Engine.Actor` timer updates confirms there is no
   `Rate < 0.0` guard (the due test is strictly `Count > Rate`) and the looping firing count uses signed 32-bit
   truncation toward zero `trunc_i32(Count / Rate)`. For due looping entries whose truncated count is non-positive
   (either from `Rate < 0.0` or from `Count / Rate >= 2147483648.0` producing `i32::MIN`), missing callbacks remove the
   entry silently, while found callbacks still execute `Count -= (firings as f32) * Rate`, fire `0` callbacks, and keep
   the entry. Due non-loop timers with `Rate < 0.0` fire once and remove unless destroyed or `Count == 0.0` afterwards.
   Preserve the base preflight and `NotRead` refusals in `ParityMode::Reference`; in `ParityMode::Off`, remove the four
   `NotRead` guards while keeping read-only initial target validation and tracking timer-table mutations for
   `after_partial_writes`.

### Verification status

- **Verified against packages:** Exhaustive class hierarchy and property/function declarations across `Core.upk`,
  `Engine.upk`, `GameFramework.upk`, `GearboxFramework.upk`, `IpDrv.upk`, and `WillowGame.upk` (including
  `WillowPlayerPawn`'s `IProtectionTimer` implementation, `WillowPlayerController.RecentDamageEvents`, and
  `WillowPlayerController.RecentlyResistedAttacks`).
- **UNVERIFIED in the running game:** Every binary-derived rule above (from local read-only Ghidra 12.1.4 analysis of
  `Borderlands2.exe`; raw output stays under ignored `local/analysis/combat_timers_recent_damage/`). No bl-sdk session
  was granted; section 5 of the verification record lists the live confirmation checks.
