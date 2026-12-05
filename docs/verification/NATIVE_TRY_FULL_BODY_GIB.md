# Native `WillowPawn.TryFullBodyGib` and `GearboxEngineGlobals.GetGearboxEngineGlobals` (2026-12-05)

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-TRY-FULL-BODY-GIB`, decision
`2026-12-05-19`.

**How this was read.**

- Native bodies were read from `Borderlands2.exe` with headless read-only Ghidra 12.1.4
  (`tools/ghidra/run.ps1 -ReadOnly`, under the machine lock `tools/ue_lock.ps1`).
- Every class, struct, property, and script function name (`WillowPawn.TryFullBodyGib`,
  `WillowPawn.PlayHit`, `WillowPawn.CheckGoToDyingState`,
  `WillowPlayerPawn.injured.CheckGoToDyingState`, `BodyClassDeathDefinition.GibTriggers`,
  `BodyClassDeathDefinition.OnDeathGib`, `BodyClassDeathDefinition.bCensorGibs`,
  `BodyHitRegionDefinition.GoreTriggerData`, `GameInfo.GoreLevel`, `GearboxPawn.DyingScream`,
  `Engine.AkEvent.AkPlayingInfo`, `Actor.bHidden`, `Actor.bNetDirty`, `Actor.bSkipHiddenReplication`,
  `WillowPlayerController.PlayerStats`, `WillowPlayerStats.IncrementIntStat`,
  `GearboxEngineGlobals.TheTargetableList`, `GearboxEngineGlobals.GetGearboxEngineGlobals`) was
  verified against the installed `WillowGame.upk`, `GearboxFramework.upk`, and `Engine.upk` via
  `research/script_disasm.py` and `tools/ghidra/class_layout.py`.
- Raw decompiler output stays under ignored `local/analysis/try_full_body_gib/`. This note is
  written in plain own-words behavioral prose: it reproduces no decompiler output, pseudo-code,
  quoted script statements, hex addresses, struct offsets, storage widths, or table indices.
- **Every rule recorded here is UNVERIFIED in the running game.** Section 5 lists the `bl-sdk`
  live checks that would confirm them.
- **Clean room.** This lane edits documentation only. On `origin/main`, `crates/ow-combat/src/bcyl_tail.rs`
  retains its existing partial binding (early exits for `bGibbed`, missing `MyDeathDef`, and positive
  health) and still refuses at `GIB_TEST` and `THE_GIB` pending a follow-up `ParityMode::Off`
  implementation lane (`ParityMode::Reference` remains unchanged).

**Why it matters.** On vertical-slice link 13 (`go_down`, Maya taking a fatal melee swing into
Fight For Your Life / `Injured`), `WillowPawn.PlayHit` calls `WillowPawn.TryFullBodyGib` after
Maya's health drops to zero or below. Because `crates/ow-combat/src/bcyl_tail.rs` stops at
`GIB_TEST` (`"TryFullBodyGib: the death definition's gib test"`, left unread in
[NATIVE_BOUNDING_CYLINDER_AND_AFTER.md](NATIVE_BOUNDING_CYLINDER_AND_AFTER.md) §4), closing
`GIB_TEST` and `THE_GIB` documents the remaining native behavior on that path and on enemy overkill
deaths.

## Summary

| Native | Script signature (from cooked UPKs) | Slice use | Confidence | Status |
|---|---|---|---|---|
| `WillowPawn.TryFullBodyGib` | `native final function bool TryFullBodyGib(float Damage, Controller InstigatedBy, class<DamageType> DamageType, WillowDamageTypeDefinition DamageTypeDefinition, vector HitLocation, vector Momentum)` | Link 13 (`go_down` fatal swing into FFYL) and Link 3 (`kill_enemy`) inside `WillowPawn.PlayHit` | high | UNVERIFIED |
| `GearboxEngineGlobals.GetGearboxEngineGlobals` | `native static final function GearboxEngineGlobals GetGearboxEngineGlobals()` | Globals singleton lookup shared with `GetGearboxGlobals` and `GetWillowGlobals` | high | UNVERIFIED |

---

## 1. `WillowPawn.TryFullBodyGib` (UNVERIFIED)

This completes [NATIVE_BOUNDING_CYLINDER_AND_AFTER.md](NATIVE_BOUNDING_CYLINDER_AND_AFTER.md)
§4 and provides the behavioral specification to replace `GIB_TEST` and `THE_GIB` in
`crates/ow-combat/src/bcyl_tail.rs` in a follow-up implementation lane.

### 1.1 Caller and parameter mapping (`WillowGame.upk`)

`WillowPawn.PlayHit` invokes `TryFullBodyGib` with six arguments:

- `Damage` (float): `Pawn.RecentDamage.HealthDamage`
- `InstigatedBy` (Controller): attacker pawn's `Controller`
- `DamageType` (class of `DamageType`): incoming damage type class
- `DamageTypeDefinition` (`WillowDamageTypeDefinition`): pipeline damage type definition
- `HitLocation` (vector) and `Momentum` (vector): passed through by script but not read by either
  the eligibility test or `FullBodyGib`

### 1.2 Native eligibility and return contract (UNVERIFIED)

- **Early exits (zero writes):** When `WillowPawn.bGibbed` is already true or `WillowPawn.MyDeathDef`
  is absent, `TryFullBodyGib` returns the current `WillowPawn.bGibbed` value immediately without
  mutating any state.
- **Damage fraction formula:** The pawn's maximum health is obtained through `GetMaxHealth()`
  (resolving the health resource pool's maximum when valid, otherwise `HealthMax`). When maximum
  health is zero or negative, the damage fraction is `1.0`; otherwise it is `Damage / MaxHealth`.
- **Eligibility test (bypassed when `WillowPawn.bDidServerGibPawn` is already true):**
  - **Liveness gate:** When `GetHealth()` is strictly greater than `0.0`, the call returns `false`
    without inspecting `MyDeathDef` or modifying state.
  - **`GibTriggers` match:** The pawn's `MyDeathDef.GibTriggers` array holds
    `BodyHitRegionDefinition.GoreTriggerData` records with three fields: `DamageTypeTrigger`
    (`DamageTypeDefinition` reference), `DamageSourceTrigger` (`DamageType` class reference), and
    `HealthPctDamageThreshold` (float). A record matches when all three criteria hold:
    - `HealthPctDamageThreshold` is less than or equal to the damage fraction;
    - `DamageTypeTrigger` is absent or identical to `DamageTypeDefinition`;
    - `DamageSourceTrigger` is absent, or `DamageType` is present and equals or subclasses
      `DamageSourceTrigger`.
    When `GibTriggers` is empty or no record matches, the call returns `false` with zero writes.
  - **Same-frame death-time gate:** The absolute difference between `WorldInfo.TimeSeconds` and
    `WillowPawn.DeathTime` must be strictly less than `0.0001`. Otherwise the call returns `false`
    with zero writes.
- **Execution when triggered (either `bDidServerGibPawn` is true, or all eligibility gates pass):**
  - Dispatches the pawn class's virtual gib routine (`FullBodyGib`) with `InstigatedBy`, and then
    dispatches the UnrealScript function `CheckGoToDyingState()` on the pawn.
  - **Player-pawn path (`WillowPlayerPawn` and subclasses):** `WillowPlayerPawn`'s `FullBodyGib`
    override never gibs the player and does not set `bGibbed`; its body dispatches
    `CheckGoToDyingState()` once. Immediately afterward, `TryFullBodyGib` dispatches
    `CheckGoToDyingState()` a second time, so a triggered `WillowPlayerPawn` performs **two**
    sequential `CheckGoToDyingState()` dispatches in order and returns `bGibbed` (`false`).
  - **Non-player path (`WillowPawn`, `WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor`):**
    These classes share the base `WillowPawn::FullBodyGib` body (there is no `WillowAIPawn`
    override), which performs the gib effects described in §1.5 without calling
    `CheckGoToDyingState()`. Immediately afterward, `TryFullBodyGib` dispatches
    `CheckGoToDyingState()` **once** and returns `WillowPawn.bGibbed`.
- **State-dependent `CheckGoToDyingState()` behavior (`WillowGame.upk`, UNVERIFIED):**
  - Outside state `injured`, `WillowPawn.CheckGoToDyingState()` checks whether the pawn is already
    in state `'Dying'`; if not, it stops active special moves via `SMComponent.StopAny()` and
    transitions into state `'Dying'`. If already in `'Dying'`, it returns immediately.
  - On `WillowPlayerPawn` while in state `injured`, `WillowPlayerPawn.injured.CheckGoToDyingState()`
    overrides the base function: it calls `SetHidden(false)`, clears `bGibbed` to `false`, calls
    `DeRezGear()`, and when `InjuredDeadState` is zero (`IDS_None`), invokes
    `WillowGameInfo.HandlePlayerDeathResurrection` on the pawn with the `Gibbed` death reason
    (byte `5`). On a triggered `WillowPlayerPawn`, the second `CheckGoToDyingState()` dispatch sees
    whatever state change the first dispatch performed; any unresolved behavior inside `DeRezGear`
    or `HandlePlayerDeathResurrection` remains `UNVERIFIED`.

### 1.3 Predicted vertical-slice outcomes (UNVERIFIED predictions)

Because this docs-only lane did not run a live `bl-sdk` session or capture runtime `DeathTime` and
`GibTriggers` values during slice execution, the following slice outcomes are **predictions** to be
verified by the follow-up implementation lane and live `bl-sdk` checks:

- **Link 13 (`go_down` — Maya entering FFYL / `Injured`):** Predicted to fail the eligibility test
  and return `false` with zero writes, because entering `Injured` is not expected to set
  `Pawn.DeathTime` to the current `WorldInfo.TimeSeconds` and Maya's `MyDeathDef.GibTriggers` is
  not expected to match an ordinary melee swing. Even if a player pawn ever did pass eligibility,
  `WillowPlayerPawn`'s override never gibs a player pawn and leaves `bGibbed` false.
- **Link 3 (`kill_enemy` — overkill bullet kill on an enemy AI pawn):** Predicted to pass both the
  `GibTriggers` ratio threshold and the same-frame `DeathTime` window when a lethal overkill shot
  exceeds the death definition's gib threshold on the death frame, entering §1.5 (`FullBodyGib`)
  instead of refusing at `THE_GIB`.

### 1.4 `ParityMode::Off` contract for `TryFullBodyGib` (`crates/ow-combat/src/bcyl_tail.rs`)

- **Residency and input validation:** Require the pawn receiver to be resident (`NotRead` if
  unloaded), validate its declared `bGibbed`, `MyDeathDef`, and `bDidServerGibPawn` properties, and
  validate the first four arguments (`Damage` as float, `InstigatedBy` as object or `None`,
  `DamageType` as class or `None`, `DamageTypeDefinition` as object or `None`). Return `bGibbed`
  with zero writes when `bGibbed` is already true or `MyDeathDef` is absent.
- **Eligibility evaluation (write-free, load-free):** When `bDidServerGibPawn` is false, read
  maximum health and current health via the world resource-pool helpers. When current health is
  strictly positive, return `false` immediately without requiring `MyDeathDef` to be resident.
  Otherwise require `MyDeathDef` to be resident (`NotRead` if unloaded), validate `GibTriggers` as
  an array of `GoreTriggerData`, evaluate the damage fraction (`1.0` when maximum health is zero or
  negative, else `Damage / MaxHealth`), and test trigger records in order using object and class
  identity without triggering lazy loads. If no trigger matches, return `false` write-free. If a
  trigger matches, require `WorldInfo` (typed `LayerAbsent` if missing) and `Pawn.DeathTime`, and
  return `false` write-free whenever the absolute difference between `WorldInfo.TimeSeconds` and
  `Pawn.DeathTime` is at least `0.0001`.
- **Triggered execution:**
  - On `WillowPlayerPawn` (and subclasses): verify that `CheckGoToDyingState` resolves in loaded
    script code before running, dispatch `CheckGoToDyingState()` twice in sequence (respecting
    state-based dispatch such as `injured.CheckGoToDyingState`), and return `WillowPawn.bGibbed`
    (`false`). Any error raised after any state mutation carries `after_partial_writes`.
  - On non-player `WillowPawn` classes (`WillowPawn`, `WillowAIPawn`, `WillowAICranePawn`,
    `DeployableTurretActor` and script subclasses): execute the §1.5 `FullBodyGib` contract, then
    dispatch `CheckGoToDyingState()` once, and return `WillowPawn.bGibbed`.
- `ParityMode::Reference` remains unchanged.

### 1.5 `FullBodyGib` execution contract (`WillowPawn` / `WillowAIPawn`) (UNVERIFIED)

This section describes the observable effects, ordering, and branch-scoped preflight rules of the
shared `WillowPawn::FullBodyGib` routine (inherited unchanged by `WillowAIPawn`,
`WillowAICranePawn`, and `DeployableTurretActor`; overridden only by `WillowPlayerPawn` as
described in §1.2):

- **Re-entry guard:** Performs no effects if `WillowPawn.bGibbed` is already true.
- **Gore censorship gate:** Censorship suppresses the gib body effects only when both gore
  censorship is active (`AWillowGameInfo::ShouldCensorContent()`) and `MyDeathDef.bCensorGibs` is
  true. Natively, `ShouldCensorContent()` checks whether `Default__GameInfo.GoreLevel` is strictly
  positive (the cooked default in `Engine.upk` is `0`) and inspects local player profile censorship
  settings (`WPS_ShouldCensorContent`), caching the outcome for 10 frames. In a headless Off world
  without local player profiles, treat censorship as active when a loaded `GameInfo` default object
  has `GoreLevel > 0`, and inactive otherwise.
- **Uncensored gib effects (skipped completely when censored, run in this order when uncensored):**
  1. **Mark gibbed:** Set `WillowPawn.bGibbed` to `true`.
  2. **Death-gib behavior event:** Dispatch `BodyClassDeathDefinition.OnDeathGib` through
     `BehaviorKernel` on `WillowPawn.ConsumerHandle`, resolving event `'OnDeathGib'` on
     `MyDeathDef.BehaviorProviderDefinition` with `InstigatedBy` as instigator (a clean no-op when
     no behavior provider, no `'OnDeathGib'` event, or no outgoing links exist).
  3. **Hide pawn:** Perform `Actor.SetHidden(true)` following the existing Off contract in
     `crates/ow-combat/src/bleed_natives.rs` (decision `2026-12-04-05`): no-op if `Actor.bHidden`
     is already true; otherwise set `Actor.bHidden = true` and `Actor.bNetDirty = true`, skipping
     `ForceUpdateComponents(false)` when `Components` is empty or when `HeadlessPresentation` is
     enabled (logging `SET_HIDDEN_HEADLESS_LINE`), and refusing with typed `NotPorted` in preflight
     when `Components` is non-empty and `HeadlessPresentation` is disabled.
  4. **Targetable-list removal:** Query `GearboxEngineGlobals.TheTargetableList`. Following
     [NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md](NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md) §1
     (decision `2026-12-05-07`), this is an exact no-op when globals are absent, `TheTargetableList`
     is `None`, or both `FullTargetableList` and `TargetableAllegianceMap` are empty; when either
     container is populated, refuse with typed `NotRead` in preflight regardless of
     `HeadlessPresentation` until `TargetableList` removal is ported.
  5. **Dying-scream audio stop (`GearboxPawn.DyingScream`):** `FullBodyGib` performs **no**
     component, mesh, collision, particle, or actor-attachment teardown; its final uncensored action
     stops `GearboxPawn.DyingScream` (`Engine.AkEvent.AkPlayingInfo` fields `SourceComponent` and
     `AkPlayingId`).
     - When `SourceComponent` is `None` or `AkPlayingId` is `0` (always true in headless worlds
       without Wwise playback), this is an **exact native no-op**.
     - When both `SourceComponent` is non-`None` and `AkPlayingId` is non-zero, native stops the
       Wwise playing ID on the audio device and clears both fields. In `ParityMode::Off`, do **not**
       extend `2026-12-04-05` to clear an active record — refuse with typed `LayerAbsent` (Wwise
       audio device) or `NotPorted` in preflight under either `HeadlessPresentation` setting.
- **Always-run tail effects (run after the uncensored block, even when censored):**
  1. **Server replication flags:** Whenever `WorldInfo` is present and `WorldInfo.NetMode` is not
     `NM_Client` (`3`), set `WillowPawn.bDidServerGibPawn = true`, `Actor.bNetDirty = true`, and
     `Actor.bSkipHiddenReplication = true` (correcting an earlier note that named `bForceNetUpdate`).
  2. **Gib-kill stat increment:** When `InstigatedBy` is a `WillowPlayerController` (or subclass)
     with a non-`None` `PlayerStats`, native invokes
     `PlayerStats.IncrementIntStat('STAT_PLAYER_NUM_GIB_KILLS', 1)`. When `InstigatedBy` is `None`,
     not a `WillowPlayerController`, or has `PlayerStats == None`, this is an exact native no-op.
     When `PlayerStats` is non-`None`, follow Approved Hub Ruling R2 in
     [NATIVE_L13_INJURED_TAIL.md](NATIVE_L13_INJURED_TAIL.md) §4.3 / §6 (decision `2026-12-05-06`)
     and refuse with typed `NotRead` in preflight regardless of `HeadlessPresentation`.
- **Branch-scoped preflight and partial-write tracking:**
  - Preflight before the first write must validate **only** the objects, fields, and gates used by
    the scheduled branch. On the **censored** branch (`ShouldCensorContent()` true and
    `MyDeathDef.bCensorGibs` true), the uncensored block is skipped, so preflight must **not**
    reject the call for non-empty `Components` with `HeadlessPresentation` off, a populated
    `TheTargetableList`, or an active `DyingScream`. Conversely, `WorldInfo` (for off-client
    replication flags), `InstigatedBy` and its `PlayerStats` (when `InstigatedBy` is a
    `WillowPlayerController`), and script resolution of `CheckGoToDyingState` are needed on both
    branches and are preflighted before any write.
  - Once **any** mutation has been committed — including `bGibbed` / `bHidden` on the uncensored
    branch or off-client replication flags (`bDidServerGibPawn`, `bNetDirty`,
    `bSkipHiddenReplication`) on the censored branch — any subsequent error raised inside
    `OnDeathGib` or `CheckGoToDyingState()` must be marked `after_partial_writes`.

---

## 2. `GearboxEngineGlobals.GetGearboxEngineGlobals()` (UNVERIFIED)

- `GearboxEngineGlobals.GetGearboxEngineGlobals()`, `GearboxGlobals.GetGearboxGlobals()`, and
  `WillowGlobals.GetWillowGlobals()` all read and return the **exact same engine globals
  singleton** (`None` when the engine singleton is absent).
- In `ParityMode::Off`, `GearboxEngineGlobals.GetGearboxEngineGlobals()` can share the exact
  same world-globals lookup already used by `GetGearboxGlobals()` and `GetWillowGlobals()`.

---

## 3. Hub Rulings Check

**Zero new Hub rulings are needed:**

- `Actor.SetHidden(true)`'s `ForceUpdateComponents` skip is already governed by existing approved
  `HeadlessPresentation` (`2026-12-04-05`, matching `Actor.SetHidden` in
  `crates/ow-combat/src/bleed_natives.rs`).
- `GearboxPawn.DyingScream` is an exact native no-op whenever `SourceComponent` is `None` or
  `AkPlayingId` is `0` (always true on headless slice runs); an active non-empty `DyingScream`
  stays a typed `LayerAbsent` / `NotPorted` refusal in Off without extending `2026-12-04-05`.
- `GearboxEngineGlobals.TheTargetableList` follows `2026-12-05-07` (exact no-op when `None` or both
  `FullTargetableList` and `TargetableAllegianceMap` are empty; typed `NotRead` when populated).
- `WillowPlayerController.PlayerStats.IncrementIntStat('STAT_PLAYER_NUM_GIB_KILLS', 1)` follows
  Approved Hub Ruling R2 in `2026-12-05-06` (exact no-op when `PlayerStats` is `None`; strict typed
  `NotRead` unconditionally when `PlayerStats` is non-`None`).

---

## 4. Synthetic Test Plan for the Follow-Up Implementation Lane

All tests must use **synthetic fixtures only** (`AGENTS.md` rule 9):

1. **Early exits and liveness:** `bGibbed` true returns `true` write-free; `MyDeathDef` absent
   returns `false` write-free; positive `Health` returns `false` write-free even with an unloaded
   `MyDeathDef`.
2. **Empty triggers:** Non-positive `Health` with empty `MyDeathDef.GibTriggers` returns `false`
   write-free.
3. **`GibTriggers` and `DeathTime` eligibility:**
   - Damage ratio below `HealthPctDamageThreshold` returns `false`; zero or negative `MaxHealth`
     uses ratio `1.0` and matches threshold at or below `1.0`.
   - Mismatched non-`None` `DamageTypeTrigger` returns `false`.
   - Non-matching `DamageSourceTrigger` returns `false`; subclass of `DamageSourceTrigger` matches.
   - Matching trigger with absolute `TimeSeconds - DeathTime` at least `0.0001` returns `false`
     write-free.
   - Matching trigger with absolute `TimeSeconds - DeathTime` strictly less than `0.0001` on
     `WillowAIPawn` (uncensored, `HeadlessPresentation` enabled, empty `DyingScream`, absent/empty
     `TheTargetableList`, `PlayerStats` absent, `NetMode` standalone) sets `bGibbed`, dispatches
     `OnDeathGib` with `InstigatedBy`, sets `bHidden`, sets `bDidServerGibPawn`, `bNetDirty`, and
     `bSkipHiddenReplication`, dispatches `CheckGoToDyingState()` **once**, and returns `true`.
   - Matching trigger with absolute `TimeSeconds - DeathTime` strictly less than `0.0001` on
     `WillowPlayerPawn` dispatches `CheckGoToDyingState()` **twice** in sequence (testing both the
     base `CheckGoToDyingState` transition and the `injured`-state override calling
     `HandlePlayerDeathResurrection` with reason `Gibbed`), leaves `bGibbed` false, and returns
     `false`.
4. **`FullBodyGib` preflight, censorship, and partial-write boundaries on `WillowAIPawn`:**
   - Uncensored with non-empty `Components`, `bHidden` false, and `HeadlessPresentation` disabled:
     refuses `NotPorted` before any write; with `HeadlessPresentation` enabled: commits `bHidden`
     and logs `SET_HIDDEN_HEADLESS_LINE`.
   - Client world (`NetMode` equal to `NM_Client`): does not set `bDidServerGibPawn` or
     `bSkipHiddenReplication`.
   - `InstigatedBy` a `WillowPlayerController` with non-`None` `PlayerStats`: refuses `NotRead`
     before any write regardless of `HeadlessPresentation` (R2 in `2026-12-05-06`).
   - Uncensored with populated `TheTargetableList.FullTargetableList` or `TargetableAllegianceMap`:
     refuses `NotRead` before any write (`2026-12-05-07`).
   - Uncensored with active `DyingScream` (non-`None` `SourceComponent` and non-zero `AkPlayingId`):
     refuses `LayerAbsent` / `NotPorted` before any write under **either** `HeadlessPresentation`
     setting.
   - **Censored boundary (`MyDeathDef.bCensorGibs` true and `Default__GameInfo.GoreLevel > 0`):**
     - Even when `Components` is non-empty with `HeadlessPresentation` disabled, `TheTargetableList`
       is populated, and `DyingScream` is active, the call does **not** refuse in preflight: it
       skips `bGibbed`, `OnDeathGib`, `SetHidden`, `TheTargetableList`, and `DyingScream`, commits
       off-client replication flags (`bDidServerGibPawn`, `bNetDirty`, `bSkipHiddenReplication`),
       dispatches `CheckGoToDyingState()` once, and returns `false`.
     - When `CheckGoToDyingState()` fails on that censored path after the off-client replication
       flags were committed, the returned error carries `after_partial_writes`.
5. **Globals singleton:** `GearboxEngineGlobals.GetGearboxEngineGlobals()` returns the exact same
   object as `GetGearboxGlobals()` and `GetWillowGlobals()`.
6. **Mode split:** `ParityMode::Reference` remains unchanged.

---

## 5. `bl-sdk` Live Confirmation Plan (All Rules Currently UNVERIFIED)

1. Take a lethal melee hit as Maya into FFYL in Sanctuary/Southern Shelf: confirm `TryFullBodyGib`
   returns `False`, `Maya.bGibbed` stays `False`, and `Maya.DeathTime` is not updated to
   `WorldInfo.TimeSeconds`.
2. Trigger `TryFullBodyGib` on a `WillowPlayerPawn` in state `injured` with a forced match and
   confirm `CheckGoToDyingState` runs twice and routes through `HandlePlayerDeathResurrection` with
   the `Gibbed` death reason while leaving `bGibbed` false.
3. Kill an enemy AI pawn with a non-explosive low-overkill shot versus a high-overkill shot
   matching `MyDeathDef.GibTriggers`: confirm `False` on the non-gibbing kill, and on the gibbing
   kill confirm `TryFullBodyGib` returns `True` with `bGibbed`, `bHidden`, `bDidServerGibPawn`, and
   `bSkipHiddenReplication` all true, `DyingScream.AkPlayingId` zero,
   `PlayerStats.GetIntStat('STAT_PLAYER_NUM_GIB_KILLS')` incremented by `1`, and the pawn in state
   `'Dying'`.
4. Set `Default__GameInfo.GoreLevel = 1` on a death definition with `bCensorGibs` true and confirm
   `bGibbed` stays `False` while `bDidServerGibPawn` still becomes `True`.
5. Confirm `GearboxEngineGlobals.GetGearboxEngineGlobals()` returns the same object as
   `WillowGlobals.GetWillowGlobals()`.
