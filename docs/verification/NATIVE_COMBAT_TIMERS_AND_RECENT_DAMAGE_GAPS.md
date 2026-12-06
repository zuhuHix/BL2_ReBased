# Combat protection-timer, recent-damage dispatch, and actor-timer gaps (2026-12-05)

AI-assisted (Antigravity). Lane `ANALYST-COMBAT-TIMERS-AND-RECENT-DAMAGE-GAPS` (decision `2026-12-05-111`), docs-only
clean-room analyst lane: **a separate implementer lane edits Rust code.** Raw Ghidra and script outputs stay under
ignored `local/analysis/combat_timers_recent_damage/`. This note is in our own words: zero addresses, hex offsets,
class-table indices, decompiler/disassembler listings, or game-derived payloads. **Every binary-derived rule here is
UNVERIFIED in the running game.** Section 5 gives the live bl-sdk confirmation plan.

## 0. Scope and summary matrix (on `origin/main` `67c36a1af`)

This note analyzes the 14 listed literal `NotYet::not_read(...)` stops across three source files on
`origin/main` (`67c36a1af`): `crates/ow-combat/src/protection_timer.rs` (5 sites),
`crates/ow-combat/src/recent_damage.rs` (5 sites), and `crates/ow-world/src/timers.rs` (4 sites). Implementation and
reclassification in Rust remain pending in follow-up implementer lanes.

| # | Site (`67c36a1af`) | Current `NotRead` stop | Native / UPK finding (all binary-derived rules `UNVERIFIED` in game) | Recommended Off replacement | Confidence |
|---|---|---|---|---|---|
| 1 | `crates/ow-combat/src/protection_timer.rs:133` | `NotYet::not_read(OTHER_CLASS)` (`IsProtectionTimerActive` outside `WillowPlayerPawn`) | Exhaustive census of all six core packages (`Core`, `Engine`, `GameFramework`, `GearboxFramework`, `IpDrv`, `WillowGame`) and `Borderlands2.exe` confirms `IProtectionTimer` and `IsProtectionTimerActive` are implemented **only** on `WillowGame.WillowPlayerPawn`; `WillowPawn` and its AI/turret subclasses do not implement `IProtectionTimer` (section 1.1). | Check class ancestry from the handle before residency and replace `NotRead` with `VmError::Script` (invalid receiver class for `WillowPlayerPawn.IsProtectionTimerActive` / `IProtectionTimer`). | high (exhaustive UPK + binary census) |
| 2 | `crates/ow-combat/src/protection_timer.rs:144` | `NotYet::not_read(OTHER_CLASS)` (`GetMinimumHealthMaintainedByProtectionTimer` outside `WillowPlayerPawn`) | Same exhaustive census: `GetMinimumHealthMaintainedByProtectionTimer` and `MinimumHealthMaintainedByProtectionTimer` exist **only** on `WillowGame.WillowPlayerPawn` (section 1.1). | Check class ancestry before residency and replace `NotRead` with `VmError::Script` (invalid receiver class). | high (exhaustive UPK + binary census) |
| 3 | `crates/ow-combat/src/protection_timer.rs:156` | `NotYet::not_read(OTHER_CLASS)` (`ProtectionTimerElapsed` outside `WillowPlayerPawn`) | Same exhaustive census and binary inspection: `ProtectionTimerElapsed` is declared **only** on `WillowGame.WillowPlayerPawn`, clears `bIsProtectionTimerActive`, and returns (section 1.1). | Check class ancestry before residency and replace `NotRead` with `VmError::Script` (invalid receiver class). | high (exhaustive UPK + binary census) |
| 4 | `crates/ow-combat/src/protection_timer.rs:201` | `NotYet::not_read(NON_POSITIVE_DURATION)` (`ProtectionTimerDurationInSeconds <= 0.0`) | `WillowPlayerPawn.EnableProtectionTimer` performs **no** check on non-positive `ProtectionTimerDurationInSeconds`: it marks the protection timer active, arms a non-looping `ProtectionTimerElapsed` timer with the unmodified duration (storing `0.0` or negative rates as given), draws one C-runtime `rand()` (`scale = 1 / 32767`), and writes `MinimumHealthMaintainedByProtectionTimer` clamped to current health (section 1.2). | Remove the `duration <= 0.0` `NotRead` guard completely and pass any finite `duration` straight through to `Timers::set(pawn, duration, false, callback, pawn)`. | high (native analysis) |
| 5 | `crates/ow-combat/src/protection_timer.rs:279` | `NotYet::not_read(ENABLE_OTHER_CLASS)` (`EnableProtectionTimer` outside `WillowPawn`) | Exhaustive census of all six core packages and all five `WillowPawn`-family class tables (`WillowPawn`, `WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor`, `WillowPlayerPawn`): `EnableProtectionTimer` is an empty no-op on `WillowPawn` and its three AI/turret subclasses, overridden **only** on `WillowPlayerPawn`, and declared on no class outside `WillowPawn` (section 1.1). | Check class ancestry before residency (no-op for non-player `WillowPawn`, including cold handles; `VmError::Script` for classes outside `WillowPawn`). | high (exhaustive UPK + binary census) |
| 6 | `crates/ow-combat/src/recent_damage.rs:254` | `NotYet::not_read(HUD_FEEDBACK)` (`WillowPlayerController.NotifyRecentDamage` with headless presentation off) | Full read of `WillowPlayerController.NotifyRecentDamage` and `WillowGame.upk` property match: checks hostility/force-display, deduplicates resist flag `4` in the 16-entry circular buffer `RecentlyResistedAttacks`, coalesces `(DamageTypeDef, DamagedActor)` within `0.2` s in the 6-slot `RecentDamageEvents` ring buffer (otherwise writes the slot at `CurrentPlayerRecentDamageEventIndex` if inactive, dropping with a warning when full; scanning past an active indexed slot when another slot is free remains unresolved/`UNVERIFIED`), and sets `bNetDirty = true`. Zero gameplay state mutations (strictly HUD / replicated floating damage-number and resist-icon presentation) (section 2.1). | Keep `HeadlessRecentDamageHudNoOp` (hub ruling `2026-12-04-05`), and when it is not enabled reclassify `L254` from `NotRead` to `NotYet::layer_absent` (`"HUD / floating damage-number presentation"`). | high (native analysis + `WillowGame.upk`) |
| 7 | `crates/ow-combat/src/recent_damage.rs:301` | `NotYet::not_read(NOTIFY_OTHER_CONTROLLER)` (`WillowMind` forwarding to `Engine.PlayerController` or another `WillowMind`) | Exhaustive 10-table census of all native `Controller` subclasses (covering all 12 `Engine.Controller` UPK classes) shows **only 3** distinct `NotifyRecentDamage` bodies exist: empty no-op on 8 native tables (`Controller`, `PlayerController`, `DebugCameraController`, `GamePlayerController`, `GearboxPlayerController`, `AIController`, `GearboxAIController`, `GearboxMind`) plus script-only `Admin`; `WillowMind` forwarding through `MyWillowPawn` (cast to `WillowAIPawn`) and its `PlayerMaster`; and `WillowPlayerController` (inherited by `WillowPendingLevelPlayerController`) (section 2.2). | Remove `NotRead` at `L301`: check class ancestry before residency and dispatch `PlayerMaster` through the same controller loop (with a visited-set cycle guard for `WillowMind` chains): non-`WillowPlayerController` `PlayerController` subclasses return `Ok(NotifyAction::None)` (exact native no-op), and a `WillowMind` `PlayerMaster` continues through its `MyWillowPawn.PlayerMaster`. | high (exhaustive 10-table + 12-class census) |
| 8 | `crates/ow-combat/src/recent_damage.rs:306` | `NotYet::not_read(NOTIFY_OTHER_CONTROLLER)` (`WillowMind`'s `PlayerMaster` is not an `Engine.Controller`) | `WillowAIPawn.PlayerMaster` is a typed `Controller` `ObjectProperty`; in the game a non-`Controller` cannot inhabit `PlayerMaster` (section 2.2). | Check class ancestry before residency and replace `NotRead` with `VmError::Script` (malformed non-`Controller` object in `PlayerMaster`). | high (UPK + native analysis) |
| 9 | `crates/ow-combat/src/recent_damage.rs:309` | `NotYet::not_read(NOTIFY_OTHER_CONTROLLER)` (direct `Engine.PlayerController` outside `WillowPlayerController`) | Same exhaustive 10-table census: `PlayerController`, `Admin`, `DebugCameraController`, `GamePlayerController`, and `GearboxPlayerController` all share `Controller`'s empty no-op `NotifyRecentDamage` (section 2.2). | Remove `NotRead` at `L309` and return `Ok(NotifyAction::None)` (checking class before residency). | high (exhaustive 10-table + 12-class census) |
| 10 | `crates/ow-combat/src/recent_damage.rs:314` | `NotYet::not_read(NOTIFY_OTHER_CONTROLLER)` (direct instigator is not an `Engine.Controller`) | `DamageInstigator` is a typed `Controller` reference; calling `Controller.NotifyRecentDamage` on a non-`Controller` is unreachable in the game (section 2.2). | Check class ancestry before residency and replace `NotRead` with `VmError::Script` (invalid non-`Controller` instigator). | high (UPK + native analysis) |
| 11 | `crates/ow-world/src/timers.rs:212` | `NotYet::not_read` (preflight: negative timer rate `e.rate < 0.0`) | `Engine.Actor` timer update has no guard on `Rate < 0.0` (only `Rate == 0.0` is culled; `Count > Rate` is strict IEEE-754 greater-than comparison). Due non-loop with `Rate < 0.0`: fires `1` time and removes unless destroyed or `Count == 0.0` after callback. Due loop with `Rate < 0.0`: computes signed 32-bit truncated `CallCount = trunc_i32(Count / Rate)` (`<= 0`, or `i32::MIN` on negative overflow); if callback missing, removes entry silently; if callback found, executes `Count -= (CallCount as f32) * Rate`, then skips the callback loop (`0` firings under signed `CallCount > 0`) and keeps the entry (section 3.1). | In `ParityMode::Off`, replace the negative-rate preflight `NotRead` at `L212` with read-only target validation (preserving `L212` in `ParityMode::Reference`). | high (native analysis) |
| 12 | `crates/ow-world/src/timers.rs:224` | `NotYet::not_read` (preflight: loop timer due > `i32::MAX` times in one pass) | `Engine.Actor` timer update computes `CallCount = trunc_i32(Count / Rate)` via signed 32-bit float-to-int truncation toward zero, yielding `i32::MIN` (`-2147483648`) when `Count / Rate >= 2147483648.0` or `+Inf`. If callback missing, removes silently; if callback found, executes `Count -= (-2147483648.0_f32) * Rate` (adding `2147483648.0 * Rate`), then skips the callback loop (`0` firings under signed `CallCount > 0`) and keeps the looping entry (section 3.2). | In `ParityMode::Off`, remove the overflow preflight `NotRead` at `L224` while keeping read-only target validation and preserving `L224` in `ParityMode::Reference`. | high (native analysis) |
| 13 | `crates/ow-world/src/timers.rs:258` | `NotYet::not_read` (update loop: due timer with negative rate) | Same exact `Engine.Actor` timer update semantics as `L212` (section 3.1). | In `ParityMode::Off`, remove the `NotRead` guard at `L258` (preserving it in `ParityMode::Reference`) and track timer-table mutations for `after_partial_writes`. | high (native analysis) |
| 14 | `crates/ow-world/src/timers.rs:265` | `NotYet::not_read` (update loop: loop timer `trunc_i32(e.count / e.rate) < 1`) | Same exact `Engine.Actor` timer update semantics as `L224` (covers both negative-rate `CallCount <= 0` and overflow `i32::MIN`, section 3.2). | In `ParityMode::Off`, remove the `NotRead` guard at `L265` (preserving it in `ParityMode::Reference`), compute `trunc_i32(e.count / e.rate)`, adjust `Count -= (firings as f32) * e.rate` when `e.looping` and `f` is found, and run `0..firings` (`0` iterations when `firings <= 0`). | high (native analysis) |

## 1. Protection timer natives (`crates/ow-combat/src/protection_timer.rs`)

**Evidence.** Exhaustive UPK class/property/function census across `Core.upk`, `Engine.upk`, `GameFramework.upk`,
`GearboxFramework.upk`, `IpDrv.upk`, and `WillowGame.upk`, plus local read-only Ghidra 12.1.4 inspection of all four
protection-timer script wrappers, all five `WillowPawn`-family class tables, `WillowPlayerPawn.EnableProtectionTimer`,
`WillowPlayerPawn.ProtectionTimerElapsed`, and `Actor.SetTimer`. Cross-references
[NATIVE_DOWN_TIMERS.md](NATIVE_DOWN_TIMERS.md) ("The protection timer"). **UNVERIFIED in the running game.**

### 1.1 Class hierarchy and `IProtectionTimer` census (`L133`, `L144`, `L156`, `L279`)

1. Across all six core packages, **only five classes** inherit from `WillowGame.WillowPawn`: `WillowPawn`,
   `WillowPlayerPawn`, `WillowAIPawn`, `WillowAICranePawn`, and `DeployableTurretActor`.
2. **Only `WillowGame.WillowPlayerPawn`** implements `IProtectionTimer` and declares `bIsProtectionTimerActive`,
   `MinimumHealthMaintainedByProtectionTimer`, `IsProtectionTimerActive`,
   `GetMinimumHealthMaintainedByProtectionTimer`, and `ProtectionTimerElapsed`.
   - `WillowPlayerPawn.ProtectionTimerElapsed` clears only `bIsProtectionTimerActive` and returns immediately (leaving
     `MinimumHealthMaintainedByProtectionTimer` untouched).
3. `WillowGame.WillowPawn` declares `EnableProtectionTimer` (not `IProtectionTimer`). Across all five
   `WillowPawn`-family class tables in `Borderlands2.exe`, `WillowPawn`, `WillowAIPawn`, `WillowAICranePawn`, and
   `DeployableTurretActor` all bind the same empty no-op body for `EnableProtectionTimer`; **only** `WillowPlayerPawn`
   overrides it.
4. No class outside `WillowPawn` declares `EnableProtectionTimer` or implements `IProtectionTimer`.

**Off replacement (`L133`, `L144`, `L156`, `L279`).** Check class ancestry from the handle first (retaining residency
checks only right before property reads/writes on matching classes). Every receiver class outside `WillowPlayerPawn`
(for `IsProtectionTimerActive`, `GetMinimumHealthMaintainedByProtectionTimer`, `ProtectionTimerElapsed`) or outside
`WillowPawn` (for `EnableProtectionTimer`) is an invalid receiver class rather than an unread game subclass; replace
all four `NotYet::not_read` stops with `VmError::Script` (and keep `EnableProtectionTimer` a no-op on non-player
`WillowPawn` subclasses, even on cold handles).

### 1.2 Non-positive `ProtectionTimerDurationInSeconds` (`L201`)

Behavioral rules for `WillowPlayerPawn.EnableProtectionTimer` (UNVERIFIED in game):

- **Preconditions and inputs:** Reads the globals singleton, its `GlobalsDefinition`, and `IsProtectionTimerActive`. If
  the globals singleton or `GlobalsDefinition` is absent, or the protection timer is already active, the call is a
  no-op with zero writes and no RNG draw.
- **Observable effects:**
  - Marks `bIsProtectionTimerActive` true.
  - Arms a non-looping `Actor.SetTimer` entry on the pawn for `ProtectionTimerElapsed` using
    `GlobalsDefinition.ProtectionTimerDurationInSeconds` unmodified.
  - Computes the health-floor ceiling `max(max_health * ProtectionTimerMaintainedMaxHealthPct, 1.0)`, draws one
    C-runtime `rand()` scaled by `1 / 32767` (`3.051851e-5` in float), computes `1.0 + rand01 * (ceiling - 1.0)`,
    stores it in `MinimumHealthMaintainedByProtectionTimer`, and clamps that floor down to the pawn's current health
    when current health is lower.
- **Non-positive duration edge cases:** There is **no** clamp, guard, or early exit when
  `ProtectionTimerDurationInSeconds <= 0.0`.
  - A duration of `0.0` leaves the timer rate at `0.0` (either zeroing an existing entry or adding a zero-rate entry),
    so the next timer update pass removes the entry without invoking `ProtectionTimerElapsed` and
    `bIsProtectionTimerActive` remains true until cleared elsewhere.
  - A negative duration is stored as a negative timer rate, so on the next update pass where `Count > Rate` it fires
    `ProtectionTimerElapsed` once under section 3.1.

**Off replacement (`L201`).** Delete the `duration <= 0.0` `NotRead` refusal in `preflight_enable_with_health`
(retaining only non-finite duration refusal as `VmError::Script`) and pass `duration` straight into `Timers::set(...)`.

## 2. `Engine.Controller.NotifyRecentDamage` (`crates/ow-combat/src/recent_damage.rs`)

**Evidence.** Exhaustive UPK class census of all 12 `Engine.Controller` classes across the six core packages,
`WillowPlayerController` property inspection in `WillowGame.upk`, and local read-only Ghidra 12.1.4 inspection of
`Controller.NotifyRecentDamage`'s script wrapper, all 10 native `Controller` class tables in `Borderlands2.exe`, and
all three distinct `NotifyRecentDamage` bodies (including full callees of `WillowPlayerController.NotifyRecentDamage`).
Cross-references [NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md](NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md) sections 2.3 and
3.2. **UNVERIFIED in the running game.**

### 2.1 Behavior of `WillowGame.WillowPlayerController.NotifyRecentDamage` (`L254`)

`WillowPlayerController.NotifyRecentDamage` handles only HUD / replicated floating damage-number and resist-icon
presentation (UNVERIFIED in game):

- **Inputs and eligibility:** Takes the damage amount, damaged actor, damage-type definition (checked as
  `WillowDamageTypeDefinition`), hit location, and bit flags, reading `WorldInfo.TimeSeconds` as the event timestamp.
  When the supplied hit location is the zero vector and a damaged actor is present, the damaged actor's location is used
  instead. If the damaged actor is not hostile to the controller and the damage-type definition's force-display check is
  false, the call exits with zero writes.
- **Resist-feedback deduplication:** When resist flag `4` is set, the controller checks the 16-entry circular buffer
  `RecentlyResistedAttacks` between `OldestResistedAttackEventIndex` and `NextResistedAttackEventIndex` (modulo `16`).
  A matching `(damaged actor, element type)` entry suppresses resist flag `4` on the incoming event; otherwise a new
  `(damaged actor, element type, timestamp)` record is stored at `NextResistedAttackEventIndex` and that index advances
  modulo `16`.
- **Coalescing and 6-slot ring-buffer allocation:**
  - All `6` slots of `RecentDamageEvents` are checked first for an active entry with the same damage-type definition and
    damaged actor whose timestamp is within **`0.2` seconds** (`TimeSeconds - Entry.Time <= 0.2`). On a match, resist
    flag `4` is stripped from the incoming flags, the damage amount is added, the remaining flags are ORed in, and
    `Actor.bNetDirty` is marked true.
  - When no existing entry coalesces, the controller inspects the slot at `CurrentPlayerRecentDamageEventIndex`:
    - If that slot is inactive, it records the event (damage type, hit location, damage, flags, timestamp, damaged
      actor), marks the slot active, sets `Actor.bNetDirty`, and advances `CurrentPlayerRecentDamageEventIndex` modulo
      `6` (`0` through `5`).
    - When all `6` slots are active, the controller logs a dropped-event warning and drops the event.
    - *Unresolved edge case (`UNVERIFIED`):* if the slot at `CurrentPlayerRecentDamageEventIndex` is active while
      another slot among the `6` is inactive, whether the native scans forward for a free slot or drops the event
      immediately remains unresolved and `UNVERIFIED`.
- **Gameplay isolation:** No stats, skills, health, shield, mission, or inventory state is modified; only presentation
  ring buffers and `bNetDirty` change.

**Off replacement (`L254`).** `WillowPlayerController.NotifyRecentDamage` is no longer unread. Keep
`HeadlessRecentDamageHudNoOp` as the explicit Off headless no-op (hub ruling `2026-12-04-05`), and when it is not
enabled reclassify `L254` from `NotYet::not_read(HUD_FEEDBACK, RECORD)` to
`NotYet::layer_absent(HUD_FEEDBACK, "HUD / floating damage-number presentation", RECORD_GAPS)`.

### 2.2 Exhaustive `Engine.Controller` class-table census (`L301`, `L306`, `L309`, `L314`)

All 12 `Engine.Controller` classes across the six core packages are:
- `Engine.Controller`
- `Engine.AIController`, `GearboxFramework.GearboxAIController`, `GearboxFramework.GearboxMind`, `WillowGame.WillowMind`
- `Engine.PlayerController`, `Engine.Admin`, `Engine.DebugCameraController`, `GameFramework.GamePlayerController`,
  `GearboxFramework.GearboxPlayerController`, `WillowGame.WillowPlayerController`,
  `WillowGame.WillowPendingLevelPlayerController`

Auditing `NotifyRecentDamage` across **all 10** native `Controller` class tables in `Borderlands2.exe` (covering all 12
UPK classes) finds **only three** distinct bodies:
1. **Empty no-op** (8 native class tables plus script-only `Engine.Admin`, 9 classes total): `Controller`,
   `PlayerController`, `Admin`, `DebugCameraController`, `GamePlayerController`, `GearboxPlayerController`,
   `AIController`, `GearboxAIController`, `GearboxMind`.
2. **`WillowGame.WillowMind`** (1 native class table): reads `MyWillowPawn` directly (rather than falling back to
   `Controller.Pawn`), casts it to `WillowGame.WillowAIPawn`, and when non-null with `WillowAIPawn.PlayerMaster`
   non-`None`, forwards `NotifyRecentDamage` directly to `PlayerMaster` (passing all arguments unchanged); otherwise
   no-op.
3. **`WillowGame.WillowPlayerController`** (1 native class table plus script-only `WillowPendingLevelPlayerController`,
   2 classes total): section 2.1 above.

**Off replacement (`L301`, `L306`, `L309`, `L314`).** Check class ancestry from each handle before checking residency
(requiring residency only right before reading `WillowMind.MyWillowPawn` and `WillowAIPawn.PlayerMaster`):
- **`L309`** (`Engine.PlayerController` outside `WillowPlayerController`): return `Ok(NotifyAction::None)` (exact
  native no-op, even on cold handles).
- **`L301`** (`WillowMind`'s `PlayerMaster` is `Engine.PlayerController` or `WillowMind`): unify controller dispatch
  into a loop with a visited-`ObjRef` cycle guard (returning `VmError::Script` on a cycle): a non-`WillowPlayerController`
  `PlayerController` returns `Ok(NotifyAction::None)`, a `MyWillowPawn` outside `WillowAIPawn` returns
  `Ok(NotifyAction::None)` before any residency check, and a `WillowMind` `PlayerMaster` continues through its own
  `MyWillowPawn.PlayerMaster`.
- **`L306` and `L314`** (an object that is not an `Engine.Controller` stored in `PlayerMaster` or passed as
  `DamageInstigator`): replace `NotRead` with `VmError::Script` (type mismatch against the native `Controller` type),
  checked before residency so cold wrong-class handles return `VmError::Script` rather than `NotRead`.

## 3. Actor timer update pass edge cases (`crates/ow-world/src/timers.rs`)

**Evidence.** Local read-only Ghidra 12.1.4 inspection of `Engine.Actor` timer updates (invoked from actor ticking) and
`Actor.SetTimer`. Cross-references [NATIVE_ENGINE_CORE.md](NATIVE_ENGINE_CORE.md) ("Actor timers"). **UNVERIFIED in
the running game.**

### 3.1 Negative timer rates (`timers.rs:212` and `timers.rs:258`)

Behavioral rules for `Engine.Actor` timer updates when `Rate < 0.0` (UNVERIFIED in game):

- **Advancement, culling, and due test:**
  - Unpaused entries advance by `TimerTimeDilation * DeltaTime` regardless of the sign of `Rate`.
  - Entries are removed before firing if `Rate == 0.0` (IEEE-754 equality: `-0.0` is removed; `NaN` is not removed) or
    if the target object is absent or pending kill.
  - There is **no** guard rejecting negative rates. An entry is due strictly when `Count > Rate` under IEEE-754
    comparison (so `Count <= Rate` or any `NaN` is not due).
- **Due non-looping timer with `Rate < 0.0`:**
  - Resolves the callback name on the target object (state-aware, non-global). If no matching function exists, the entry
    is removed silently with zero calls.
  - If found, the callback runs **once** with zeroed parameters while leaving `Count` unchanged.
  - After the callback: actor destruction stops the pass; a zeroed `Rate` removes the entry; if `Count` equals `0.0`
    after the callback (for example, a paused or zero-delta entry whose `Count` started at `0.0`, or a callback that
    re-armed the timer), the entry is retained; otherwise the entry is removed.
- **Due looping timer with `Rate < 0.0`:**
  - Computes the signed 32-bit firing count by truncating `Count / Rate` toward zero (`trunc_i32(Count / Rate)`): for
    `Count > 0.0` the quotient is negative (yielding `<= 0`, or `i32::MIN` = `-2147483648` on negative overflow); for
    `Count == 0.0` or `Rate < Count < 0.0` the truncated count is `0`.
  - If no matching callback exists on the target object, `Count` is left unchanged and the entry is removed silently.
  - If the callback exists, `Count` is adjusted by subtracting `(firings as f32) * Rate` (for example, `Count = 5.0` and
    `Rate = -2.0` yields `firings = -2` and updates `Count` to `5.0 - (-2.0) * (-2.0) = 1.0`). Because the signed
    firing count is non-positive (`<= 0`), **zero** callbacks are invoked and the looping entry remains active in
    `Timers`.

### 3.2 Looping timer due more than `i32::MAX` times in one pass (`timers.rs:224` and `timers.rs:265`)

Behavioral rules when a due looping timer has `Rate > 0.0` and `Count / Rate >= 2147483648.0` (`2^31`, including
`+Inf`) (UNVERIFIED in game):

- **Overflow truncation:** Signed 32-bit float-to-integer truncation toward zero yields the integer indefinite value
  **`i32::MIN` (`-2147483648`)**, matching `ow_core::num::trunc_i32`.
- **Missing callback:** Leaves `Count` unchanged and removes the entry silently.
- **Found callback:**
  - Updates `Count` via `Count - (i32::MIN as f32) * Rate` = `Count + 2147483648.0_f32 * Rate` (increasing `Count`, or
    saturating to `+Inf` on float overflow; for example `Count = 1.0` and `Rate = 2^-31` yields `Count = 2.0`).
  - Because the signed firing count is non-positive (`i32::MIN <= 0`), **zero** callbacks are invoked (avoiding a
    two-billion-iteration hang) and the looping entry remains in `Timers` with its updated `Count`.

**Off replacement (`timers.rs:212, 224, 258, 265`).** Preserve the base preflight and per-entry `NotRead` refusals
unchanged in `ParityMode::Reference`. In `ParityMode::Off`, remove the four `NotRead` guards (`L212`, `L224`, `L258`,
`L265`), retain a read-only initial target validation pass (`is_destroyed` on `actor` and non-zero-rate initial entries)
before advancing counts or firing callbacks, track committed timer-table mutations alongside VM counters so any
post-mutation callback `NotYet` is marked `after_partial_writes`, and execute `trunc_i32(e.count / e.rate)`,
`Count -= (firings as f32) * e.rate`, and `0` callback invocations whenever the signed firing count is `<= 0`.

## 4. Non-goals and clean-room boundaries

- No Rust files, `ROADMAP.md`, `THIRD_PARTY.md`, or `LICENSE` were modified by this analyst lane.
- The existing open question in `NATIVE_ENGINE_CORE.md` about where world `TimeDilation` and actor `CustomTimeDilation`
  multiply the tick delta passed into actor timers is outside these 14 sites and remains tracked there.

## 5. Live bl-sdk confirmation plan (not yet run; no session granted)

When a live bl-sdk session is authorized (backups first, read-only hooks, restore saves/config byte-identical after):
1. **`protection_timer`:** In two independent runs on a test save, temporarily set
   `GlobalsDefinition.ProtectionTimerDurationInSeconds` to `0.0` and **`-2.0`** (distinct from `-1.0`, which
   `GetTimerRate` returns for an absent entry), call `WillowPlayerPawn.EnableProtectionTimer()`, and **before the next
   timer update pass** verify `bIsProtectionTimerActive == true`, `GetTimerRate('ProtectionTimerElapsed')` equals the
   configured duration (`0.0` vs `-2.0`), and `MinimumHealthMaintainedByProtectionTimer` is written without error;
   confirm `ProtectionTimerElapsed` clears only `bIsProtectionTimerActive`.
2. **`recent_damage`:** Hook `Controller.NotifyRecentDamage` while hitting an enemy with a shield-resisted and normal
   weapon hit; inspect `WillowPlayerController.RecentDamageEvents[0..5]`, `CurrentPlayerRecentDamageEventIndex`, and
   `RecentlyResistedAttacks` to confirm `0.2` s coalescing, `bNetDirty`, and zero gameplay stat mutations. Confirm a
   minion/turret (`WillowMind`) forwards to its `WillowAIPawn.PlayerMaster`.
3. **`timers`:** Run three independent cases using distinct callback names (or separate test actors) so entries do not
   overwrite one another, sampling `GetTimerCount` before and after a single tick:
   - Non-looping negative rate: arm `'TestNegOnce'` with `Rate = -2.0` (`bLoop = false`), advance one tick, and confirm
     it fires once and is removed (unless `Count == 0.0` after callback).
   - Looping negative rate: arm `'TestNegLoop'` with `Rate = -2.0` (`bLoop = true`), either seed `Count = 5.0` and
     pause the timer before advancing one pass (`count_at_due = 5.0`) or advance unpaused by one tick (`count_at_due =
     initial_count + TimerTimeDilation * delta`), and confirm it fires `0` times, stays registered, and updates
     `GetTimerCount('TestNegLoop')` to `count_at_due - trunc(count_at_due / Rate) * Rate` (`1.0` when
     `count_at_due = 5.0`).
   - Positive truncation overflow: arm `'TestOverflowLoop'` with a tiny positive rate (`2^-31`, `bLoop = true`) and
     seed `Count = 1.0`, either pausing the timer before one pass (`count_at_due = 1.0`, expected updated `Count = 2.0`)
     or leaving it unpaused and computing `count_at_due = 1.0 + TimerTimeDilation * delta` (expected updated
     `Count = count_at_due + 1.0`, since `(-2^31) * 2^-31 = -1.0`), and confirm it fires `0` times without hanging.
