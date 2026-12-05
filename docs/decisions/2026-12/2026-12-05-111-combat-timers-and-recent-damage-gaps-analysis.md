## 2026-12-05: Combat protection-timer, recent-damage dispatch, and actor-timer gaps analysis

AI-assisted (Antigravity). Docs-only clean-room analyst lane `ANALYST-COMBAT-TIMERS-AND-RECENT-DAMAGE-GAPS` closing all
14 remaining literal `NotYet.not_read(...)` stops across three files on `origin/main` (`67c36a1af`):
`crates/ow-combat/src/protection_timer.rs` (`L133`, `L144`, `L156`, `L201`, `L279`),
`crates/ow-combat/src/recent_damage.rs` (`L254`, `L301`, `L306`, `L309`, `L314`), and
`crates/ow-world/src/timers.rs` (`L212`, `L224`, `L258`, `L265`).

### Decision

Record the own-words native and UPK findings in
[NATIVE_COMBAT_TIMERS_AND_RECENT_DAMAGE_GAPS.md](../../verification/NATIVE_COMBAT_TIMERS_AND_RECENT_DAMAGE_GAPS.md),
index them in [NATIVE_INDEX.md](../../verification/NATIVE_INDEX.md), cross-link the three cited `NATIVE_*.md`
verification records, and hand implementation to separate clean-room implementer lanes:

1. **`protection_timer.rs` (`L133`, `L144`, `L156`, `L201`, `L279`):** Exhaustive UPK + binary class-table census
   confirms only `WillowGame.WillowPlayerPawn` implements `IProtectionTimer` / `IsProtectionTimerActive` /
   `GetMinimumHealthMaintainedByProtectionTimer` / `ProtectionTimerElapsed`, and only `WillowGame.WillowPawn` declares
   `EnableProtectionTimer` (no-op on `WillowPawn` and its three AI/turret subclasses, overridden only on
   `WillowPlayerPawn`). Reclassify `L133`, `L144`, `L156`, and `L279` from `NotRead` to `VmError.Script`. Direct
   inspection of `WillowPlayerPawn.EnableProtectionTimer` confirms zero check on `ProtectionTimerDurationInSeconds <= 0.0`
   (passes duration straight to `Actor.SetTimer`); remove the `L201` `NotRead` guard.
2. **`recent_damage.rs` (`L254`, `L301`, `L306`, `L309`, `L314`):** Full read of
   `WillowPlayerController.NotifyRecentDamage` confirms strictly HUD / replicated floating damage-number and resist-icon
   presentation (`RecentlyResistedAttacks` 16-slot circular dedup, `RecentDamageEvents` 6-slot ring buffer with `0.2` s
   coalescing, `bNetDirty = true`, zero gameplay mutations); reclassify `L254` (when `HeadlessRecentDamageHudNoOp` is
   off) from `NotRead` to `NotYet.layer_absent` (`"HUD / floating damage-number presentation"`). Exhaustive 10-table
   census of all native `Controller` subclasses proves only 3 bodies exist (empty no-op on `Controller`,
   `PlayerController`, `Admin`, `DebugCameraController`, `GamePlayerController`, `GearboxPlayerController`,
   `AIController`, `GearboxAIController`, `GearboxMind`; `WillowMind` forwarding via `MyWillowPawn.PlayerMaster`;
   `WillowPlayerController`): `L309` becomes `Ok(NotifyAction.None)`, `L301` dispatches `PlayerMaster` through the same
   controller loop with a cycle guard, and non-`Controller` objects at `L306` and `L314` become `VmError.Script`.
3. **`timers.rs` (`L212`, `L224`, `L258`, `L265`):** Full decompile and x86 instruction disassembly of
   `Actor.UpdateTimers` proves there is no `Rate < 0.0` guard and `CallCount = trunc_i32(Count / Rate)` uses signed
   32-bit `CVTTSS2SI` with signed loop check `CallCount > 0`. When `bLoop` is true and `CallCount <= 0` (either from
   `Rate < 0.0` or from `Count / Rate >= 2147483648.0` producing `i32.MIN`), missing callbacks remove the entry silently,
   while found callbacks still execute `Count -= (CallCount as f32) * Rate`, fire `0` callbacks, and keep the entry.
   Due non-loop timers with `Rate < 0.0` fire once and remove unless destroyed or `Count == 0.0` afterwards. Remove all
   four `NotRead` guards (`L212`, `L224`, `L258`, `L265`); the remaining `timers.rs` loop already matches native.

### Verification status

- **Verified against packages:** Exhaustive class hierarchy and property/function declarations across `Core.upk`,
  `Engine.upk`, `GameFramework.upk`, `GearboxFramework.upk`, `IpDrv.upk`, and `WillowGame.upk` (including
  `WillowPlayerPawn.VfTable_IIProtectionTimer`, `WillowPlayerController.RecentDamageEvents`, and
  `WillowPlayerController.RecentlyResistedAttacks`).
- **UNVERIFIED in the running game:** Every binary-derived rule above (from local read-only Ghidra 12.1.4 analysis of
  `Borderlands2.exe`; raw output stays under ignored `local/analysis/combat_timers_recent_damage/`). No bl-sdk session
  was granted; section 5 of the verification record lists the live confirmation checks.
