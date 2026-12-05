# Native `WillowPawn.TryFullBodyGib` and `GearboxEngineGlobals.GetGearboxEngineGlobals` (2026-12-05)

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-TRY-FULL-BODY-GIB`, decision
`2026-12-05-NNN`.

**How this was read.**

- Native bodies were read from `Borderlands2.exe` with headless read-only Ghidra 12.1.4
  (`tools/ghidra/run.ps1 -ReadOnly`, under the machine lock `tools/ue_lock.ps1`).
- Every class, struct, property, and script function name (`WillowPawn.TryFullBodyGib`,
  `WillowPawn.PlayHit`, `WillowPawn.CheckGoToDyingState`, `BodyClassDeathDefinition.GibTriggers`,
  `BodyHitRegionDefinition.GoreTriggerData`, `GearboxEngineGlobals.GetGearboxEngineGlobals`) was
  verified against the installed `WillowGame.upk` and `Engine.upk` via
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
     - **`WillowPawn` / `WillowAIPawn` base:** Only while `bGibbed` is `false`:
       1. Unless gore censorship is active and `MyDeathDef.bCensorGibs` is `true`: sets
          `bGibbed = true`, dispatches `BodyClassDeathDefinition.OnDeathGib(ConsumerHandle,
          InstigatedBy)` through `BehaviorKernel`, calls `SetHidden(true)`, removes the pawn
          from `TheTargetableList` (`UnRegisterTargetable`), and runs attachment teardown.
       2. When `WorldInfo.NetMode != NM_Client`: sets `bDidServerGibPawn = true`,
          `bNetDirty = true`, and `bForceNetUpdate = true`.
       3. When `InstigatedBy` is a `WillowPlayerController` with a non-`None` `PlayerStats`:
          increments the controller's gib integer stat by `1` via `IncrementIntStat`.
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
- **Link 3 (`kill_enemy` — bandit killed by a normal non-gibbing shot):** `MyDeathDef.GibTriggers`
  does not match a normal bullet kill (or `DeathTime` is not on the current frame), so step 3
  returns **`false`** with zero writes.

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
     - On a non-player `WillowPawn` (`WillowAIPawn` / base `WillowPawn`): keep typed
       **`NotYet { NotRead }`** (`THE_GIB`, `"TryFullBodyGib: full-body gib execution (censor
       check, OnDeathGib, SetHidden, TargetableList, attachments, PlayerStats)"`) so `Off` never
       silently skips AI gibbing or `PlayerStats.IncrementIntStat` (matching Approved Hub Ruling
       R2 in `2026-12-05-06`).
- `ParityMode::Reference` remains unchanged.

---

## 2. `GearboxEngineGlobals.GetGearboxEngineGlobals()` (UNVERIFIED)

- `GearboxEngineGlobals.GetGearboxEngineGlobals()`, `GearboxGlobals.GetGearboxGlobals()`, and
  `WillowGlobals.GetWillowGlobals()` all read and return the **exact same engine globals
  singleton** (`None` when the engine singleton is absent).
- In `ParityMode::Off`, `GearboxEngineGlobals.GetGearboxEngineGlobals()` can share the exact
  same world-globals lookup already used by `GetGearboxGlobals()` and `GetWillowGlobals()`.

---

## 3. Hub Rulings Check

**Zero new Hub rulings are needed.** Both Link 13 (`go_down`) and Link 3 (`kill_enemy`) take the
non-gibbing `false` return path; AI gib execution stays typed `NotRead` (consistent with
`2026-12-05-06` R2 for `PlayerStats`).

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
     - `|TimeSeconds - DeathTime| < 0.0001` on `WillowAIPawn` -> returns `NotYet { NotRead }`
       (`THE_GIB`);
     - `|TimeSeconds - DeathTime| < 0.0001` on `WillowPlayerPawn` -> invokes
       `CheckGoToDyingState` and returns `false` (`bGibbed` stays `false`).
4. `bDidServerGibPawn == true` on `WillowAIPawn` -> `NotYet { NotRead }` (`THE_GIB`).
5. `GearboxEngineGlobals.GetGearboxEngineGlobals()` returns the exact same object as
   `GetGearboxGlobals()` and `GetWillowGlobals()`.
6. `ParityMode::Reference` remains unchanged.

---

## 5. `bl-sdk` Live Confirmation Plan (All Rules Currently UNVERIFIED)

1. Take a lethal melee hit as Maya into FFYL in Sanctuary/Southern Shelf: confirm `TryFullBodyGib`
   returns `False`, `Maya.bGibbed` stays `False`, and `Maya.DeathTime` is not updated to
   `WorldInfo.TimeSeconds`.
2. Kill an enemy AI pawn with a non-explosive low-overkill shot vs a high-overkill explosive
   shot matching `MyDeathDef.GibTriggers`: confirm `False` on the non-gibbing kill and `True`
   with `bGibbed == True` on the gibbing kill.
3. Confirm `GearboxEngineGlobals.GetGearboxEngineGlobals() == WillowGlobals.GetWillowGlobals()`.
