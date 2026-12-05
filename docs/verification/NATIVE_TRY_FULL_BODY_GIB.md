# Native `WillowPawn.TryFullBodyGib` and `GearboxEngineGlobals.GetGearboxEngineGlobals` (2026-12-05)

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-TRY-FULL-BODY-GIB`, decision
`2026-12-05-19`.

**How this was read.**

- Native bodies were read from `Borderlands2.exe` with headless read-only Ghidra 12.1.4
  (`tools/ghidra/run.ps1 -ReadOnly`, under the machine lock `tools/ue_lock.ps1`).
- Every class, struct, property, and script function name (`WillowPawn.TryFullBodyGib`,
  `WillowPawn.PlayHit`, `WillowPawn.CheckGoToDyingState`, `BodyClassDeathDefinition.GibTriggers`,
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
- **Clean room.** This lane edits documentation only (`ParityMode::Off` implementation awaits a
  follow-up lane; `ParityMode::Reference` remains unchanged).

**Why it matters.** On vertical-slice link 13 (`go_down`, Maya taking a fatal melee swing into
Fight For Your Life / `Injured`), `WillowPawn.PlayHit` calls `WillowPawn.TryFullBodyGib` after
Maya's health drops to `0` or below. Because `crates/ow-combat/src/bcyl_tail.rs:222` stopped at
`GIB_TEST` (`"TryFullBodyGib: the death definition's gib test"`, left unread in
[NATIVE_BOUNDING_CYLINDER_AND_AFTER.md](NATIVE_BOUNDING_CYLINDER_AND_AFTER.md) §4), this was the
last remaining `NotRead` on link 13.

## Summary

| Native | Script signature (from cooked UPKs) | Slice use | Confidence | Status |
|---|---|---|---|---|
| `WillowPawn.TryFullBodyGib` | `native final function bool TryFullBodyGib(float Damage, Controller InstigatedBy, class<DamageType> DamageType, WillowDamageTypeDefinition DamageTypeDefinition, vector HitLocation, vector Momentum)` | Link 13 (`go_down` fatal swing into FFYL) and Link 3 (`kill_enemy`) inside `WillowPawn.PlayHit` | high | UNVERIFIED |
| `GearboxEngineGlobals.GetGearboxEngineGlobals` | `native static final function GearboxEngineGlobals GetGearboxEngineGlobals()` | Globals singleton lookup shared with `GetGearboxGlobals` and `GetWillowGlobals` | high | UNVERIFIED |

---

## 1. `WillowPawn.TryFullBodyGib` (UNVERIFIED)

This completes [NATIVE_BOUNDING_CYLINDER_AND_AFTER.md](NATIVE_BOUNDING_CYLINDER_AND_AFTER.md)
§4 and closes `GIB_TEST` at `crates/ow-combat/src/bcyl_tail.rs:222`.

### 1.1 Caller and parameter mapping (`WillowGame.upk`)

`WillowPawn.PlayHit` invokes `TryFullBodyGib` with:

1. `Damage` (`float`): `Pawn.RecentDamage.HealthDamage`
2. `InstigatedBy` (`Controller`): attacker pawn's `Controller`
3. `DamageType` (`class<DamageType>`): `inDamageType`
4. `DamageTypeDefinition` (`WillowDamageTypeDefinition`): `GetPipelineDamageType(Pipeline)`
5. `HitLocation` (`vector`): `HitLocation`
6. `Momentum` (`vector`): `Momentum`

`HitLocation` and `Momentum` are not read by the eligibility test.

### 1.2 Observed native behavior (in order)

1. **Already gibbed or no death definition:** Reads `WillowPawn.bGibbed` (`bool`) and
   `WillowPawn.MyDeathDef` (`BodyClassDeathDefinition`). If `bGibbed` is `true` or `MyDeathDef`
   is `None`, returns `bGibbed` immediately with zero writes.
2. **Damage fraction:** Reads the pawn's maximum health (`GetMaxHealth()`, resolving the health
   resource pool's maximum when valid, else `HealthMax` as float):
   - If `MaxHealth <= 0.0`, the damage fraction is `1.0`.
   - Otherwise, the damage fraction is `Damage / MaxHealth`.
3. **Eligibility test (skipped when `WillowPawn.bDidServerGibPawn` is `true`):**
   - **Alive check:** Reads `GetHealth()`. If `Health > 0.0`, returns `bGibbed` (`false`)
     immediately.
   - **`MyDeathDef.GibTriggers` scan:** Reads `BodyClassDeathDefinition.GibTriggers`, an array
     of `BodyHitRegionDefinition.GoreTriggerData` structs, each declaring three fields:
     - `DamageTypeTrigger`: `ObjectProperty` (`DamageTypeDefinition`)
     - `DamageSourceTrigger`: `ClassProperty` (`class<DamageType>`)
     - `HealthPctDamageThreshold`: `FloatProperty` (`float`)

     Scans `GibTriggers` in order. An entry matches if and only if all three conditions hold:
     1. `entry.HealthPctDamageThreshold <= damage_ratio`;
     2. `entry.DamageTypeTrigger == None` or `entry.DamageTypeTrigger == DamageTypeDefinition`
        (exact object identity);
     3. `entry.DamageSourceTrigger == None` or (`DamageType != None` and `DamageType` is
        `entry.DamageSourceTrigger` or a subclass of it).

     If **no entry matches** (including when `GibTriggers` is empty), returns `bGibbed` (`false`)
     immediately with zero writes.
   - **Same-frame `DeathTime` check:** Reads `WorldInfo.TimeSeconds` and `WillowPawn.DeathTime`
     (`float`). If `|WorldInfo.TimeSeconds - Pawn.DeathTime| >= 0.0001`, returns `bGibbed`
     (`false`) immediately with zero writes.
4. **Gib execution (only when `bDidServerGibPawn` is `true`, or step 3 passed both `GibTriggers`
   and `DeathTime`):**
   - Invokes the pawn class's virtual gib routine with `InstigatedBy`:
     - **`WillowPlayerPawn` override (Maya and other Vault Hunters):** Does **not** gib the
       player pawn and does **not** set `bGibbed`. Its entire body invokes script
       `WillowPawn.CheckGoToDyingState()`, leaving `bGibbed` `false`.
     - **`WillowPawn` / `WillowAIPawn` base** (shared identically by `WillowPawn`, `WillowAIPawn`,
       `WillowAICranePawn`, and `DeployableTurretActor`; no `WillowAIPawn` override exists): Only
       while `bGibbed` is `false`:
       1. Unless gore censorship is active (`AWillowGameInfo::ShouldCensorContent()`) and
          `MyDeathDef.bCensorGibs` is `true`: sets `bGibbed = true`, dispatches
          `BodyClassDeathDefinition.OnDeathGib(ConsumerHandle, InstigatedBy)` through
          `BehaviorKernel`, calls `Actor.SetHidden(true)`, removes the pawn from
          `GearboxEngineGlobals.TheTargetableList` (`UnRegisterTargetable`), and stops
          `GearboxPawn.DyingScream` (`Engine.AkEvent.AkPlayingInfo`, audio stop — **not**
          component or actor attachment teardown).
       2. When `WorldInfo != None` and `WorldInfo.NetMode != NM_Client (3)`: sets
          `WillowPawn.bDidServerGibPawn = true`, `Actor.bNetDirty = true`, and
          `Actor.bSkipHiddenReplication = true` (even if step 1 was skipped due to censorship).
       3. When `InstigatedBy` is a `WillowPlayerController` with a non-`None` `PlayerStats`:
          increments `'STAT_PLAYER_NUM_GIB_KILLS'` by `1` via `IncrementIntStat` (even if step 1
          was skipped due to censorship).
   - Unconditionally invokes script **`WillowPawn.CheckGoToDyingState()`** (disassembled from
     `WillowGame.upk`: if `!IsInState('Dying')`, calls `SMComponent.StopAny()` and
     `GotoState('Dying')`; if already in `'Dying'`, returns immediately).
5. **Return value:** Returns `WillowPawn.bGibbed` (`bool`).

### 1.3 Why this unblocks Link 13 (`go_down`) and Link 3 (`kill_enemy`) cleanly

- **Link 13 (`go_down` — Maya entering FFYL / `Injured`):** When a fatal melee swing drops
  Maya's health to `0` or below inside `PlayHit`, Maya is entering `Injured` (not `Dying`), so
  `Pawn.DeathTime` is not set to the current `WorldInfo.TimeSeconds`, and her `MyDeathDef` does
  not match an ordinary melee hit in `GibTriggers`. Step 3 returns **`false`** with zero writes
  (and even if a synthetic test forces a match on a `WillowPlayerPawn`, the `WillowPlayerPawn`
  override never gibs a player pawn).
- **Link 3 (`kill_enemy` — overkill bullet kill `hit:0:9999::Bullet` on baby skag):** On a 9,999-damage
  overkill shot, `MyDeathDef.GibTriggers` matches and `|TimeSeconds - DeathTime| < 0.0001`, so
  execution proceeds into §1.5 (`FullBodyGib` execution) rather than stopping at `THE_GIB`.

### 1.4 `ParityMode::Off` contract (`crates/ow-combat/src/bcyl_tail.rs`)

- **Load-free, write-free preflight before any write:**
  1. Require `pawn` resident (`NotRead` if unloaded).
  2. Read `bGibbed` (`bool`) and `MyDeathDef` (`Object`). If `bGibbed` is `true` or `MyDeathDef`
     is `None`, return `Ok(bGibbed)` immediately with zero writes.
  3. Read `bDidServerGibPawn` (`bool`).
  4. Validate arguments `0..=3`: `Damage` (`float`), `InstigatedBy` (`Object`), `DamageType`
     (`Class`), `DamageTypeDefinition` (`Object`).
  5. When `bDidServerGibPawn` is `false`:
     - Read `max_health = ow_world::pools::get_max_health(&vm.space, pawn)?` and
       `health = ow_world::pools::get_health(&vm.space, pawn)?`.
     - If `health > 0.0`, return `Ok(false)` immediately (zero writes; `MyDeathDef` need not be
       resident while alive).
     - Require `MyDeathDef` resident (`NotRead` if unloaded) and read `MyDeathDef.GibTriggers`
       (`Array` of `BodyHitRegionDefinition.GoreTriggerData`, `VmError::Script` if missing or
       malformed).
     - Compute `damage_ratio = if max_health <= 0.0 { 1.0 } else { damage / max_health }`.
     - Scan `GibTriggers` in order using object/class identity only (no lazy loads of trigger
       definitions): match iff `HealthPctDamageThreshold <= damage_ratio` AND
       (`DamageTypeTrigger == None` || `DamageTypeTrigger == DamageTypeDefinition`) AND
       (`DamageSourceTrigger == None` || (`DamageType != None` &&
       `is_child_of(DamageType, DamageSourceTrigger)`)).
     - If no entry matches, return `Ok(false)` immediately (zero writes).
     - Read `WorldInfo.TimeSeconds` (`LayerAbsent` if the world has no `WorldInfo`) and
       `Pawn.DeathTime` (`float`, `VmError::Script` if missing or wrong type).
     - If `(time_seconds - death_time).abs() >= 0.0001`, return `Ok(false)` immediately (zero
       writes).
  6. **When gib execution is reached** (`bDidServerGibPawn == true`, or step 5 matched a
     `GibTriggers` entry with `|TimeSeconds - DeathTime| < 0.0001`):
     - On a `WillowPlayerPawn`: invoke script `CheckGoToDyingState()` (preflighting that
       `CheckGoToDyingState` is resolved in loaded code before calling; any `NotYet` raised
       inside `CheckGoToDyingState` carries `after_partial_writes` if state moved) and return
       `Ok(false)` (player pawns never set `bGibbed`).
     - On a non-player `WillowPawn` (`WillowPawn`, `WillowAIPawn`, `WillowAICranePawn`,
       `DeployableTurretActor`): execute the full-body gib contract in **§1.5** below (retiring
       `THE_GIB` / `GIB_RUN`), then invoke script `WillowPawn.CheckGoToDyingState()`, and return
       `Ok(WillowPawn.bGibbed)`.
- `ParityMode::Reference` remains unchanged.

### 1.5 `FullBodyGib` execution contract (`WillowPawn` / `WillowAIPawn`, retiring `THE_GIB`) (UNVERIFIED)

This addendum resolves every step inside the shared `WillowPawn::FullBodyGib(InstigatedBy)` virtual
(inherited unchanged by `WillowAIPawn`, `WillowAICranePawn`, and `DeployableTurretActor`; overridden
only by `WillowPlayerPawn`, which skips gibbing and only calls `CheckGoToDyingState()`):

1. **Class coverage:**
   - `WillowGame.WillowPlayerPawn` (and subclasses): never gibs; calls `CheckGoToDyingState()` and
     returns `false` (`bGibbed` stays `false`).
   - `WillowGame.WillowPawn`, `WillowGame.WillowAIPawn`, `WillowGame.WillowAICranePawn`,
     `WillowGame.DeployableTurretActor` (and script subclasses): run steps 2-9 below.
2. **Guard:** If `WillowPawn.bGibbed` is already `true`, the virtual does nothing (and `TryFullBodyGib`
   already returned `true` at step 1 of §1.2).
3. **Gore censorship gate (`AWillowGameInfo::ShouldCensorContent()` && `MyDeathDef.bCensorGibs`):**
   - Native `ShouldCensorContent()` reads `Default__GameInfo.GoreLevel > 0` (the cooked default in
     `Engine.upk` is `0`) and iterates local players in `Engine.GamePlayers` checking each player's
     profile censorship setting (`WPS_ShouldCensorContent`), caching the result for 10 frames.
   - In a headless slice world with `Default__GameInfo.GoreLevel == 0` (or no `GameInfo` class
     default loaded with `GoreLevel > 0`) and no local-player profile censorship, censorship is
     **off** (`false`), so steps 4-7 execute.
   - If `MyDeathDef.bCensorGibs` is `true` and `Default__GameInfo.GoreLevel > 0`, steps 4-7 are
     skipped (`bGibbed` remains `false`), while steps 8-9 still execute. (If a `GameInfo` default
     object is loaded and its `GoreLevel > 0`, use it; otherwise treat censorship as `false`.)
4. **Mark gibbed:** Write `WillowPawn.bGibbed = true`.
5. **`BodyClassDeathDefinition.OnDeathGib` (`BehaviorKernel` dispatch):**
   - Native invokes `MyDeathDef.OnDeathGib(WillowPawn.ConsumerHandle, InstigatedBy)` directly,
     resolving event name **`'OnDeathGib'`** through `MyDeathDef`'s `IBehaviorProvider`
     (`BodyClassDeathDefinition.BehaviorProviderDefinition`) with `Instigator = InstigatedBy`
     (`Controller`, may be `None`) and executing on `WillowPawn.ConsumerHandle` via `BehaviorKernel`
     (the same `BehaviorEvent` / `DEATH_EVENTS` route already wired for `OnDeathGib` in
     `crates/ow-combat/src/death.rs`).
   - When `MyDeathDef.BehaviorProviderDefinition == None`, or when it declares no `'OnDeathGib'`
     event or no output links for `'OnDeathGib'`, this step is a clean no-op.
6. **`Actor.SetHidden(true)`:**
   - Identical to `AActor::SetHidden(true)` already implemented in
     `crates/ow-combat/src/bleed_natives.rs` (decision `2026-12-04-05`):
     - If `Actor.bHidden` is already `true`, no-op.
     - Otherwise writes `Actor.bHidden = true` and `Actor.bNetDirty = true`, and skips
       `ForceUpdateComponents(false)` when `Components` is empty or under `HeadlessPresentation`
       (logging `SET_HIDDEN_HEADLESS_LINE`; refusing with typed `NotPorted` in preflight when
       `Components` is non-empty and `HeadlessPresentation` is off).
7. **`GearboxEngineGlobals.TheTargetableList` (`UnRegisterTargetable`) and `GearboxPawn.DyingScream`:**
   - **`TheTargetableList`:** Look up `GearboxEngineGlobals` (`GetGearboxEngineGlobals()`), read
     `GearboxEngineGlobals.TheTargetableList`. Following
     [NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md](NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md) §1
     (decision `2026-12-05-07`): exact no-op when globals are absent, `TheTargetableList == None`,
     or **both** `FullTargetableList` and `TargetableAllegianceMap` are empty; on a populated
     `TargetableList`, refuse with typed `NotRead` in preflight under either `HeadlessPresentation`
     setting (until `TargetableList` removal is ported).
   - **`GearboxPawn.DyingScream` (`Engine.AkEvent.AkPlayingInfo`):** There is **no** component,
     mesh, collision, particle, or actor attachment teardown inside `WillowPawn::FullBodyGib`. The
     final step inside the uncensored block stops `GearboxPawn.DyingScream` (struct fields
     `SourceComponent: AkComponent` and `AkPlayingId: int`):
     - When `DyingScream.SourceComponent == None` or `DyingScream.AkPlayingId == 0` (always true in
       a headless world with no Wwise audio): **exact native no-op**.
     - When both `SourceComponent != None` and `AkPlayingId != 0`: native checks whether the sound
       is still playing on `SourceComponent`, stops it via `AK::SoundEngine::StopPlayingID` if the
       audio device is active, and clears `SourceComponent = None` and `AkPlayingId = 0`. In `Off`,
       skip the Wwise stop and clear `(None, 0)` under `HeadlessPresentation` (same audio-stop
       policy as `WillowPawn.StopSounds` in `2026-12-04-05`), or refuse with typed `NotPorted` in
       preflight when `HeadlessPresentation` is off.
8. **Server replication flags (runs even when censored):**
   - If `WorldInfo != None` and `WorldInfo.NetMode != NM_Client (3)`: set
     `WillowPawn.bDidServerGibPawn = true`, `Actor.bNetDirty = true`, and
     `Actor.bSkipHiddenReplication = true`.
9. **Instigator stat increment (runs even when censored):**
   - Dynamically check whether `InstigatedBy` is a `WillowGame.WillowPlayerController` (or subclass).
   - If `InstigatedBy == None`, not a `WillowPlayerController`, or
     `WillowPlayerController.PlayerStats == None`: **exact native no-op**.
   - If `WillowPlayerController.PlayerStats != None`: native calls
     `PlayerStats.IncrementIntStat('STAT_PLAYER_NUM_GIB_KILLS', 1)`. Following **Approved Hub Ruling
     R2** in [NATIVE_L13_INJURED_TAIL.md](NATIVE_L13_INJURED_TAIL.md) §4.3 / §6 (decision
     `2026-12-05-06`), refuse with typed `NotRead` in preflight unconditionally regardless of
     `HeadlessPresentation`.
10. **Trailing script call and preflight/ordering rules:**
    - After `FullBodyGib` finishes, `TryFullBodyGib` unconditionally dispatches script
      `WillowPawn.CheckGoToDyingState()` via `ProcessEvent` and returns `WillowPawn.bGibbed`.
    - **Preflight before any write:** validate residency of `pawn`, `MyDeathDef`, `InstigatedBy`
      (if non-`None`), `TheTargetableList` (if non-`None`), `WorldInfo` (if non-`None`), all
      required field kinds (`bGibbed`, `bDidServerGibPawn`, `bHidden`, `bNetDirty`,
      `bSkipHiddenReplication`, `bCensorGibs`, `DyingScream`, `Components`, `PlayerStats`), the
      `HeadlessPresentation` gate when `SetHidden(true)` has non-empty `Components` or `DyingScream`
      is active, the `TheTargetableList` emptiness check, the `PlayerStats == None` check, and that
      `CheckGoToDyingState` resolves in loaded code. Any failure raised inside `OnDeathGib` or
      `CheckGoToDyingState` after `bGibbed = true` carries `after_partial_writes`.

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
- `Actor.SetHidden(true)`'s `ForceUpdateComponents` skip (and active `DyingScream` Wwise stop if
  populated; empty `DyingScream` is an exact native no-op) is already governed by existing approved
  `HeadlessPresentation` (`2026-12-04-05`, matching `Actor.SetHidden` and `WillowPawn.StopSounds` in
  `crates/ow-combat/src/bleed_natives.rs`).
- `GearboxEngineGlobals.TheTargetableList` follows `2026-12-05-07` (exact no-op when `None` or both
  `FullTargetableList` and `TargetableAllegianceMap` are empty; typed `NotRead` when populated).
- `WillowPlayerController.PlayerStats.IncrementIntStat('STAT_PLAYER_NUM_GIB_KILLS', 1)` follows
  Approved Hub Ruling R2 in `2026-12-05-06` (exact no-op when `PlayerStats == None`; strict typed
  `NotRead` unconditionally when `PlayerStats != None`).

---

## 4. Synthetic Test Plan for the Follow-Up Implementation Lane

All tests must use **synthetic fixtures only** (`AGENTS.md` rule 9):

1. `bGibbed == true` returns `true` write-free; `MyDeathDef == None` returns `false` write-free;
   `Health > 0.0` returns `false` write-free even with unloaded `MyDeathDef`.
2. `Health <= 0.0` with empty `MyDeathDef.GibTriggers` returns `false` write-free.
3. `Health <= 0.0` with a `GibTriggers` entry:
   - `Damage / MaxHealth < HealthPctDamageThreshold` -> `false` (and `MaxHealth <= 0.0` uses
     ratio `1.0`, matching threshold `<= 1.0`);
   - `DamageTypeTrigger` non-`None` and different from `DamageTypeDefinition` -> `false`;
   - `DamageSourceTrigger` non-`None` and `DamageType` neither equal nor a subclass -> `false`;
   - `DamageSourceTrigger` non-`None` and `DamageType` a subclass of `DamageSourceTrigger` ->
     matches trigger, then checks `|TimeSeconds - DeathTime| < 0.0001`:
     - `|TimeSeconds - DeathTime| >= 0.0001` (e.g., FFYL with `DeathTime = 0.0` at
       `TimeSeconds = 1.0`) -> returns `false` write-free;
     - `|TimeSeconds - DeathTime| < 0.0001` on `WillowAIPawn` (with `HeadlessPresentation` on,
       `DyingScream` empty, `TheTargetableList` absent/empty, `PlayerStats == None`, `NetMode == 0`)
       -> sets `bGibbed = true`, raises `OnDeathGib` with `InstigatedBy`, sets `bHidden = true`,
       sets `bDidServerGibPawn = true`, `bNetDirty = true`, `bSkipHiddenReplication = true`, calls
       `CheckGoToDyingState()`, and returns `true`;
     - `|TimeSeconds - DeathTime| < 0.0001` on `WillowPlayerPawn` -> invokes
       `CheckGoToDyingState` and returns `false` (`bGibbed` stays `false`).
4. **`FullBodyGib` preflight & edge cases on `WillowAIPawn` (`bDidServerGibPawn == true` or trigger
   matched):**
   - Non-empty `Components` with `bHidden == false` and `HeadlessPresentation` off -> `NotPorted`
     before any write; with `HeadlessPresentation` on -> commits `bHidden = true` and logs
     `SET_HIDDEN_HEADLESS_LINE`.
   - `WorldInfo.NetMode == NM_Client (3)` -> does NOT set `bDidServerGibPawn` or
     `bSkipHiddenReplication`.
   - `InstigatedBy` a `WillowPlayerController` with `PlayerStats != None` -> `NotRead` before any
     write regardless of `HeadlessPresentation` (R2 in `2026-12-05-06`).
   - Non-empty `TheTargetableList.FullTargetableList` or `TargetableAllegianceMap` -> `NotRead`
     before any write (`2026-12-05-07`).
   - Active `DyingScream` (`SourceComponent != None` and `AkPlayingId != 0`): `NotPorted` when
     `HeadlessPresentation` is off; cleared to `(None, 0)` when `HeadlessPresentation` is on.
   - `MyDeathDef.bCensorGibs == true` with `Default__GameInfo.GoreLevel > 0` -> skips `bGibbed`,
     `OnDeathGib`, `SetHidden`, `TheTargetableList`, and `DyingScream`, still sets server
     replication flags and calls `CheckGoToDyingState()`, and returns `false`.
5. `GearboxEngineGlobals.GetGearboxEngineGlobals()` returns the exact same object as
   `GetGearboxGlobals()` and `GetWillowGlobals()`.
6. `ParityMode::Reference` remains unchanged.

---

## 5. `bl-sdk` Live Confirmation Plan (All Rules Currently UNVERIFIED)

1. Take a lethal melee hit as Maya into FFYL in Sanctuary/Southern Shelf: confirm `TryFullBodyGib`
   returns `False`, `Maya.bGibbed` stays `False`, and `Maya.DeathTime` is not updated to
   `WorldInfo.TimeSeconds`.
2. Kill an enemy AI pawn with a non-explosive low-overkill shot vs a high-overkill shot matching
   `MyDeathDef.GibTriggers`: confirm `False` on the non-gibbing kill, and on the gibbing kill
   confirm `TryFullBodyGib` returns `True` with `bGibbed == True`, `bHidden == True`,
   `bDidServerGibPawn == True`, `bSkipHiddenReplication == True`, `DyingScream.AkPlayingId == 0`,
   `PlayerStats.GetIntStat('STAT_PLAYER_NUM_GIB_KILLS')` incremented by `1`, and the pawn in state
   `'Dying'`.
3. Set `Default__GameInfo.GoreLevel = 1` on a death definition with `bCensorGibs == True` and confirm
   `bGibbed` stays `False` while `bDidServerGibPawn` still becomes `True`.
4. Confirm `GearboxEngineGlobals.GetGearboxEngineGlobals() == WillowGlobals.GetWillowGlobals()`.
