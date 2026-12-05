# Actor.Destroy engine notification, GearboxMind destroy tail, and EndTouch (2026-12-05)

AI-assisted (Antigravity / Gemini 4 Neon). Lane `ANALYST-ACTOR-DESTROY-ENGINE-NOTIFICATION`, analyst only (decision
`2026-12-05-07`).

- **Scope.** Link 3 (`kill_enemy`) cleared `GearboxDialogComponent.TriggerEvent` into `WillowMind.Destroy()` and
  stopped at `crates/ow-world/src/actors.rs` (`NOTIFICATION_NOT_READ`: `"the actor step's engine notification at
  destroy"`), with `LOOKUPS_NOT_READ` (`"the mind's two engine lookups at destroy"`) and `RULE_ENGINE_NOT_READ`
  (`"the rule engine's call at its mind's destroy"`) queued immediately behind it. This note settles all three
  controller-destroy refusals from `NATIVE_ACTOR_DESTROY_CONTROLLER.md` §5.2, inventories the world-drop step across
  every link 3 and link 5 actor class (`WillowAIPawn`, `WillowPawn`, `WillowWeapon`, `WillowInventory`,
  `WillowPickup`, `WillowProjectile`, `InteractionProxy`, `PawnInteractionProxy`, `ResourcePoolManager`,
  `WillowMind`, `GearboxMind`, `Controller`, `PlayerController`), and reads the remaining `Touching` untouch
  (`EndTouch`) and `Base`/`Attached` unbase paths in `UWorld::DestroyActor` so link 3 and link 5 clear `Actor.Destroy`
  in one pass.
- **Method.** Local read-only headless Ghidra 12.1.4 queries against `Borderlands2.exe` under `tools/ue_lock.ps1`,
  paired with cooked package class layouts (`tools/ghidra/class_layout.py`) and interface metadata from `Engine.upk`,
  `GearboxFramework.upk`, and `WillowGame.upk`. All raw analysis files stay under ignored
  `local/analysis/destroy_notif/`.
- **Clean room.** Docs only; zero production code edits. Own-words behavioral descriptions only: no decompiler
  output, pseudocode, addresses, offsets, storage widths, alignment, or listing structure appear here.
- **Verification status.** No real-game session was run. **Every rule in this note is UNVERIFIED in the running
  game.** Any helper or guard identified by layout fit rather than named registration is additionally marked
  `identified by layout fit, UNVERIFIED (fitted)`.

---

## 1. The actor step's engine notification at destroy (`AActor::PostScriptDestroyed`)

**Closes `NOTIFICATION_NOT_READ` (`crates/ow-world/src/actors.rs`) and Open Questions 2 & 6 of
`NATIVE_ACTOR_DESTROY_CONTROLLER.md`.**

### 1.1 Exact read behavior (UNVERIFIED)

Right after script `Destroyed()` returns (and before unbasing, untouching, and `SetOwner(None)`),
`UWorld::DestroyActor` invokes the actor's overridable post-script destroy step (`PostScriptDestroyed`). The base
`Actor` implementation:

1. Checks three engine-runtime globals: the engine singleton is present, the game loop is running, and application
   exit is not requested (`identified by layout fit, UNVERIFIED (fitted)`). If any check fails, it returns
   immediately with no writes.
2. Fetches the `GearboxEngineGlobals` singleton (`WillowGlobals` at runtime). If it is `None`, returns immediately
   with no writes.
3. Invokes the globals object's overridable actor-destroyed notification (`NotifyActorDestroyed(Actor)`), which
   chains through three class layers in order:

   - **Layer 1 — `WillowGlobals.TheEffectsCoordinator` (`WillowEffectCoordinator`):**
     - If `TheEffectsCoordinator != None`, invokes `WillowEffectCoordinator.PopAllEffects(Actor)`.
     - `PopAllEffects(Actor)` searches `TheEffectsCoordinator.Processes` (`ArrayProperty` of
       `CoordinatedEffectProcess`) for `Actor`; if found, tears down each active coordinated particle/audio effect on
       that entry and removes the entry from `Processes`.
     - Then, if `Actor` is an `Engine.Actor` and `TheEffectsCoordinator.Processes` is still non-empty, loops
       `Actor.Components` and performs the same lookup and teardown for each component.
     - **Exact no-op condition:** `TheEffectsCoordinator == None`, OR `TheEffectsCoordinator.Processes` is empty.

   - **Layer 2 — `GearboxGlobals.ThePopulationMaster` (`PopulationMaster` / `WillowPopulationMaster`):**
     - If `ThePopulationMaster != None`, invokes `ThePopulationMaster`'s overridable actor-destroyed handler with
       `(Actor, bKeepEntry = false, bNotifyOpportunity = false)`:
       - On `WillowPopulationMaster`, first scans both `VehicleSpawnStationSlots` entries (`VehicleSpawnStationSlots[0]`
         and `[1]`); if `Actor` appears in a slot's list, removes it, adjusts the slot's active index (`-1` if equal,
         decremented if greater), and invokes a notification hook on `WillowPopulationMaster`.
       - Then `PopulationMaster` scans `OpportunityList` (`ArrayProperty` of `PopulationOpportunityTracker`) and each
         tracker's spawned-actor list for `Actor`. On a match: if not already marked removed, subtracts the entry's
         actor cost from `ActiveActorCost` and calls a population-master notification hook; marks the entry for
         compaction; and on outermost exit (tracked by a re-entrancy counter) compacts all marked entries from
         `OpportunityList`.
     - **Exact no-op condition:** `ThePopulationMaster == None`, OR (`OpportunityList` is empty AND, for
       `WillowPopulationMaster`, both `VehicleSpawnStationSlots` lists are empty). Even when non-empty, if `Actor`
       does not match any record in those lists, zero writes occur.

   - **Layer 3 — `GearboxGlobals.TheGFxManager` (`GFxMovieManager`):**
     - If `TheGFxManager != None`, tests whether `Actor` implements `GearboxFramework.IGFxActorMovie`.
     - If so, calls `GFxMovieManager.UnregisterTarget(Actor)`, which iterates `TheGFxManager.MoviePools`
       (`ArrayProperty` of `GFxActorMoviePool`), removes `Actor` from each pool, and removes pools that become empty.
     - *Cooked-package census (`Engine.upk`, `GearboxFramework.upk`, `WillowGame.upk`):* only
       `WillowInteractiveObject` and `WillowPlayerPawn` declare `IGFxActorMovie`. `Controller`, `GearboxMind`,
       `WillowMind`, `WillowAIPawn`, `WillowWeapon`, `WillowInventory`, `WillowPickup`, `WillowProjectile`,
       `InteractionProxy`, `PawnInteractionProxy`, and `ResourcePoolManager` do **not** implement `IGFxActorMovie`.
     - **Exact no-op condition:** `TheGFxManager == None`, OR `TheGFxManager.MoviePools` is empty, OR `Actor` does
       not implement `IGFxActorMovie`.

   - **Layer 4 — `GearboxEngineGlobals.TheTargetableList` (`TargetableList`):**
     - If `TheTargetableList != None`, queries `Actor` for `Engine.ITargetable`.
     - If `Actor` implements `ITargetable`, calls `TargetableList.UnRegisterTargetable(Actor)`, which checks an
       `ITargetable` guard virtual (`identified by layout fit, UNVERIFIED (fitted)`); when clear, removes `Actor`
       from `FullTargetableList` and removes its allegiance entry from `TargetableAllegianceMap`.
     - *Cooked-package census (`Engine.upk`, `GearboxFramework.upk`, `WillowGame.upk`):* `Pawn` (and subclasses
       `WillowPawn`, `WillowAIPawn`, `WillowPlayerPawn`), `WillowInteractiveObject`, and `WillowProjectile` declare
       `ITargetable`. `Controller`, `AIController`, `GearboxMind`, `WillowMind`, `WillowWeapon`, `WillowInventory`,
       `WillowPickup`, `InteractionProxy`, `PawnInteractionProxy`, and `ResourcePoolManager` do **not** implement
       `ITargetable`.
     - **Exact no-op condition:** `TheTargetableList == None`, OR `Actor` does not implement `ITargetable`, OR
       (`FullTargetableList` is empty and no allegiance entry exists for `Actor`).

### 1.2 Off contract (uniform across ALL actors, load-free preflight before any write)

Because every layer is gated by a nullable manager pointer on `WillowGlobals` (and, for Layers 3 and 4, by an
interface check on `Actor`), the actor step's engine notification no longer needs a blanket controller refusal or a
non-controller special case (resolving `NATIVE_ACTOR_DESTROY_CONTROLLER.md` open question 6):

1. Look up the world's `WillowGlobals` (via the world's globals service, without loading anything). If no globals
   object is registered in the world, the notification is an exact no-op (zero writes).
2. If a resident `WillowGlobals` (or `GearboxGlobals` / `GearboxEngineGlobals`) is present, inspect the four manager
   references (each must be resident if non-None, else typed `NotRead`):
   - `TheEffectsCoordinator`: if `None`, ok; if non-None and `Processes` is empty, ok; if `Processes` is non-empty,
     emit a headless presentation diagnostic log and skip under **Approved Hub Ruling R1** (§5, `HeadlessPresentation`
     enabled), or refuse write-free with typed `NotPorted` (`"Actor.Destroy: WillowEffectCoordinator.PopAllEffects on non-empty Processes"`) when disabled.
   - `ThePopulationMaster`: if `None`, ok; if non-None and `OpportunityList` is empty (and, on
     `WillowPopulationMaster`, both `VehicleSpawnStationSlots` lists are empty), ok; otherwise return typed `NotRead`
     (`"Actor.Destroy: PopulationMaster actor-destroyed tracking on non-empty OpportunityList / VehicleSpawnStationSlots"`).
   - `TheGFxManager`: if `None`, or `Actor` does not implement `IGFxActorMovie`, or `MoviePools` is empty, ok;
     otherwise emit a headless presentation diagnostic log and skip under **Approved Hub Ruling R1** (§5,
     `HeadlessPresentation` enabled), or refuse write-free with typed `NotPorted`
     (`"Actor.Destroy: GFxMovieManager.UnregisterTarget on non-empty MoviePools"`) when disabled.
   - `TheTargetableList`: if `None`, or `Actor` does not implement `ITargetable`, ok; if non-None on an `ITargetable`
     actor and `FullTargetableList` is empty (with no tracked targetables), ok; otherwise return typed `NotRead`
     (`"Actor.Destroy: TargetableList.UnRegisterTargetable on non-empty TargetableList"`).
3. **Result for headless L3/L5 worlds today:** all four managers are absent or empty (and `WillowMind` implements
   neither `IGFxActorMovie` nor `ITargetable`), so `NOTIFICATION_NOT_READ` resolves to an **exact no-op** with zero
   stand-in needed!

---

## 2. `GearboxMind`'s two engine lookups and `MyRuleEngine` teardown (`AGearboxMind::PostScriptDestroyed`)

**Closes `LOOKUPS_NOT_READ` and `RULE_ENGINE_NOT_READ` (`crates/ow-world/src/actors.rs`) and Open Questions 1 & 2 of
`NATIVE_ACTOR_DESTROY_CONTROLLER.md`.**

### 2.1 The two engine lookups (`LOOKUPS_NOT_READ`) — exact dead-code no-op (UNVERIFIED)

At the start of `AGearboxMind::PostScriptDestroyed`, before calling `AController::PostScriptDestroyed`:

1. Calls `GearboxEngineGlobals::GetGearboxEngineGlobals()` (the same globals getter as §1.1 step 2).
2. Reads `GearboxGlobals.TheAIFactory` from that globals object.
3. **Discards the returned `TheAIFactory` pointer without making any call or write.**

No game state is read beyond that getter, and no state is written (consistent with a compiled-out debug/non-shipping
notification macro whose argument evaluation remained).

**Off answer:** exact no-op, zero writes! Remove `LOOKUPS_NOT_READ` unconditionally.

### 2.2 The `MyRuleEngine` teardown (`RULE_ENGINE_NOT_READ`) (UNVERIFIED)

Immediately after `AController::PostScriptDestroyed` returns, `AGearboxMind::PostScriptDestroyed`:

1. Checks `GearboxMind.MyRuleEngine != None`.
2. If non-None, invokes `RuleEngine`'s teardown method on `MyRuleEngine`:
   - Iterates `RuleEngine.RunningRules` (`ArrayProperty`), calls each non-None rule's overridable stop/cleanup
     routine, and empties `RunningRules`.
   - If `RuleEngine.TheAIFactory != None` and `RuleEngine.CurRuleSet != None`, marks the matching entry inactive in
     `TheAIFactory`'s rule-set pool, returns `CurRuleSet` to the pool, and clears `RuleEngine.CurRuleSet = None`.
   - If `RuleEngine.TheAIFactory != None`, returns each entry in `RuleEngine.RuleSetStack` to `TheAIFactory`, then
     empties `RuleEngine.RuleSetStack` (emptying `RuleSetStack` unconditionally even when `TheAIFactory == None`).
3. Unconditionally writes `GearboxMind.MyRuleEngine = None`.

**Off contract (load-free preflight before any write):**

- Check `GearboxMind.MyRuleEngine` declaration (already checked in `plan_world_drop`).
- If `MyRuleEngine == None`: exact no-op (no refusal, `MyRuleEngine` stays `None`).
- If `MyRuleEngine != None`:
  - Require `MyRuleEngine` to be resident (`NotRead` if unloaded).
  - Read `RunningRules`, `TheAIFactory`, `CurRuleSet`, and `RuleSetStack` on `MyRuleEngine`.
  - If `RunningRules` contains no non-None entries AND (`TheAIFactory == None` OR (`CurRuleSet == None` AND
    `RuleSetStack` is empty)): at world-drop time, empty `RunningRules` and `RuleSetStack` (if non-empty) and write
    `GearboxMind.MyRuleEngine = None` (exact native parity!).
  - Otherwise (active `RunningRules` entry, or `TheAIFactory != None` with non-None `CurRuleSet` or non-empty
    `RuleSetStack`): return typed `NotRead` (`"the rule engine's active rules or AI-factory rule-set release at its mind's destroy"`).

---

## 3. World-drop step (`PostScriptDestroyed`) across all L3 and L5 actor classes (UNVERIFIED)

Every class below was resolved directly through its class registration and primary class dispatch table in
`Borderlands2.exe`:

| Class(es) | `PostScriptDestroyed` implementation | Extra behavior beyond `Actor` (§1) |
|---|---|---|
| `Actor`, `WillowWeapon`, `WillowInventory`, `WillowPickup`, `WillowProjectile`, `InteractionProxy`, `PawnInteractionProxy`, `ResourcePoolManager` | `Actor` | None (only §1's `NotifyActorDestroyed`) |
| `Controller`, `AIController` | `Controller` | Authority `ResourcePoolManager` destroy + clear (`None`); unlink from `WorldInfo.ControllerList` + clear `NextController = None` |
| `PlayerController`, `WillowPlayerController` | `PlayerController` | Clear `CheatManager = None`, `PlayerInput = None`, `NavigationHandle = None` **before** §1; then same as `Controller` |
| `GearboxMind` | `GearboxMind` | Dead `TheAIFactory` lookup (§2.1, no-op); `Controller` step; `MyRuleEngine` teardown + `MyRuleEngine = None` (§2.2) |
| `WillowMind` | `WillowMind` | `GearboxMind` step; if `InteractionProxy != None`, destroy `InteractionProxy` (field not cleared) |
| `Pawn`, `WillowPawn`, `WillowAIPawn`, `WillowPlayerPawn` | `Pawn` | Unlink from `WorldInfo.PawnList` (`NextPawn` left as is) |

**Key L3/L5 takeaway:** `WillowAIPawn`, `WillowWeapon`, `WillowInventory`, `WillowPickup`, `WillowProjectile`,
`InteractionProxy`, `PawnInteractionProxy`, and `ResourcePoolManager` add **zero** custom native destroy hooks beyond
their parent (`Pawn` or `Actor`)!

---

## 4. Remaining `destroy_preflight` `NotRead` sites in `crates/ow-world/src/actors.rs`

To ensure L3 `kill_enemy` and L5 `loot_drop_on_kill` do not hit a second `NotRead` inside `destroy_preflight` right
after `NOTIFICATION_NOT_READ` is cleared, we also inspected the remaining four `NotRead` guards in
`crates/ow-world/src/actors.rs`:

### 4.1 `Touching` non-empty — `AActor::EndTouch(Actor Other, bool bNoNotifySelf)` (UNVERIFIED)

(`crates/ow-world/src/actors.rs:1517`, `"the untouch routine for a destroyed actor's neighbours"`)

**Read behavior in `UWorld::DestroyActor` and `AActor::EndTouch`:**

1. In `UWorld::DestroyActor` (after unbasing `Base` and `Attached`, before `SetOwner(None)`):
   - While `!this.bDeleteMe`, iterates `i` from `0` while `i < this.Touching.len()`:
     - Let `other = this.Touching[i]`.
     - If `other != None` and `other.Touching` contains `this`:
       - Calls `this.EndTouch(other, bNoNotifySelf = true)`.
       - Decrements `i` by `1` (because `EndTouch` removes `other` from `this.Touching`).
       - If `this.bDeleteMe` became true during `EndTouch`, returns `true` immediately.
2. Inside `AActor::EndTouch(other, bNoNotifySelf)`:
   - **Self `UnTouch` notification:** only when `bNoNotifySelf == false` (so **skipped** during `DestroyActor`, which
     passes `bNoNotifySelf = true`).
   - **Remove from self:** removes `other` from `this.Touching`.
   - **Kismet `SeqEvent_Touch` notification:** when the game loop is running (`GIsRunning != 0`), scans
     `this.GeneratedEvents` and `other.GeneratedEvents` for any `Engine.SeqEvent_Touch` event and calls its untouch
     callback. (Exact no-op when neither actor's `GeneratedEvents` contains a `SeqEvent_Touch`.)
   - **Other `UnTouch` notification and remove:** if `other.Touching` contains `this`:
     - If `other` has the `UnTouch` probe enabled (or no state frame), dispatches script event `other.UnTouch(this)`.
     - Removes `this` from `other.Touching`.

**Off contract (for `DestroyActor` when `Touching` is non-empty):**

- Preflight every non-None entry `other` in `this.Touching`: require `other` resident and `other.GeneratedEvents`
  free of `Engine.SeqEvent_Touch` (if any `SeqEvent_Touch` is present, return `LayerAbsent` for `ow-mission kismet`,
  matching line 1500 of `actors.rs`).
- At destroy time (after unbasing, before `SetOwner(None)`): run the exact loop above (`this.Touching` removal,
  `other.UnTouch(this)` script event dispatch, `other.Touching` removal, stopping early if `this.bDeleteMe` becomes
  true). Notice that `bNoNotifySelf = true` guarantees `this.UnTouch` is never called during destroy!

### 4.2 `Base != None` and `Attached` non-empty — `SetBase(None)` (UNVERIFIED)

(`crates/ow-world/src/actors.rs:1508` and `:1512`)

**Read behavior in `UWorld::DestroyActor` (right after `PostScriptDestroyed`):**

1. If `this.Base != None`: calls `this.SetBase(None, (0.0, 0.0, 1.0), None, 'None')`, then checks `this.bDeleteMe`
   and returns `true` early if set.
2. Copies `this.Attached` into a local snapshot; for each non-None `child` in the snapshot where
   `child.Base == this && !child.bDeleteMe`, calls `child.SetBase(None, (0.0, 0.0, 1.0), None, 'None')`.
3. Empties `this.Attached`.

**Off contract:** `Actor.SetBase` is already read and implemented in `NATIVE_ACTOR_SETBASE.md`
(`crates/ow-world/src/world/set_base.rs`) for `Actor`, `WillowInventory`, `WillowWeapon`, `WillowItem`,
`WillowPickup`, `Trigger`, `InteractionProxy`, and `PawnInteractionProxy`. `destroy` can delegate `Base != None` /
`Attached` unbasing to that shared `SetBase(None)` preflight and write rule for those read classes, keeping typed
`NotRead` only when an unread class (such as a `Pawn` with `Base != None`) needs unbasing.

### 4.3 Re-entrant `Destroy()` while `bPendingDelete` is set (UNVERIFIED)

(`crates/ow-world/src/actors.rs:1459`, `"Destroy of an actor whose destroy routine is running"`)

**Read behavior:** `UWorld::DestroyActor` checks `bStatic || bNoDelete` (returning `false`) and `bDeleteMe`
(returning `true`) at entry, and does **not** test `bPendingDelete` at entry (it only re-checks `bDeleteMe` after
`EndState`, `SetBase`, `EndTouch`, and `SetOwner`). Keeping `actors.rs:1459`'s typed `NotRead` guard for re-entrant
`Destroy()` on an actor whose own destroy is still on the call stack remains safe and is not hit by L3/L5 normal
nested destroys (`WillowMind` destroying its `ResourcePoolManager` or `InteractionProxy` targets distinct actors).

---

## 5. Approved Hub Ruling (`2026-12-05-07`, extending `2026-12-04-05`)

- **No stand-in is needed for L3/L5 headless worlds where the four `WillowGlobals` managers are absent or empty!**
  Under §§1–2 above, `NOTIFICATION_NOT_READ` and `LOOKUPS_NOT_READ` clear cleanly on the documented `UNVERIFIED` branch,
  and `RULE_ENGINE_NOT_READ` clears cleanly whenever `MyRuleEngine` is `None` or idle.
- **Approved Ruling R1 (Headless presentation managers during `Actor.Destroy` — `ParityMode::Off` only, gated by
  `HeadlessPresentation` extending `2026-12-04-05`, logged as harness inputs, `ParityMode::Reference` unchanged,
  UNVERIFIED):**
  - If a future headless world populates `WillowGlobals.TheEffectsCoordinator` with non-empty `Processes`, or
    `GearboxGlobals.TheGFxManager` with non-empty `MoviePools` when destroying an `IGFxActorMovie` actor, `Actor.Destroy`
    logs a headless presentation diagnostic line and skips those two pure visual/UI manager cleanups when
    `HeadlessPresentation` is enabled, or refuses write-free with typed `NotPorted` when disabled.
  - Keep `GearboxGlobals.ThePopulationMaster` (non-empty `OpportunityList` / `VehicleSpawnStationSlots`) and
    `GearboxEngineGlobals.TheTargetableList` (non-empty `FullTargetableList` on an `ITargetable` actor) as typed
    `NotRead` (under either setting) until those gameplay managers are ported (matching `2026-12-04-05`'s rule that
    gameplay-affecting managers are never silently skipped).

---

## 6. Synthetic test plan for the implementer (AGENTS.md rule 9)

All tests use invented classes and objects built with the existing synthetic test helpers, zero game payloads:

1. **Actor-step engine notification (uniform across controllers, pawns, and generic actors):**
   - No `WillowGlobals` registered -> `WillowMind.Destroy()`, `WillowAIPawn.Destroy()`, and generic `Actor.Destroy()`
     all succeed cleanly (`NOTIFICATION_NOT_READ` and `LOOKUPS_NOT_READ` removed).
   - `WillowGlobals` present with all four managers `None` -> exact no-op, destroy succeeds.
   - `WillowGlobals` present with `TheEffectsCoordinator.Processes` empty, `ThePopulationMaster.OpportunityList` and
     `VehicleSpawnStationSlots` empty, `TheGFxManager.MoviePools` empty, `TheTargetableList.FullTargetableList` empty
     -> exact no-op, destroy succeeds.
   - Non-empty `TheGFxManager.MoviePools` when destroying a `WillowMind` (does **not** implement `IGFxActorMovie`) ->
     exact no-op, destroy succeeds; same setup when destroying a `WillowPlayerPawn` (implements `IGFxActorMovie`) ->
     typed `NotRead` before any write (or logged no-op under R1 if approved).
   - Non-empty `TheTargetableList.FullTargetableList` when destroying a `WillowMind` (does **not** implement
     `ITargetable`) -> exact no-op, destroy succeeds; same setup when destroying a `WillowAIPawn` or `WillowProjectile`
     (implements `ITargetable`) -> typed `NotRead` before any write.
   - Non-empty `TheEffectsCoordinator.Processes` or `ThePopulationMaster.OpportunityList` -> typed `NotRead` before
     `bPendingDelete` is written (and at the `Dying.BeginState` earliest-certain-point boundary for a mind destroy).
2. **`GearboxMind.MyRuleEngine` teardown:**
   - `MyRuleEngine == None`: destroy unlinks `ControllerList`, clears `NextController`, destroys `InteractionProxy`,
     succeeds.
   - `MyRuleEngine != None` with empty `RunningRules` and `TheAIFactory == None` (or `CurRuleSet == None` and empty
     `RuleSetStack`): empties `RuleSetStack`, writes `MyRuleEngine = None`, succeeds.
   - `MyRuleEngine != None` with a non-None `RunningRules` entry or `TheAIFactory != None` + non-None `CurRuleSet`:
     typed `NotRead` before any write.
3. **`EndTouch` during `Destroy()` (`Touching` non-empty):**
   - Destroy actor `A` whose `Touching` contains `B` (and `B.Touching` contains `A`), with no `SeqEvent_Touch` in
     either `GeneratedEvents`: `B.UnTouch(A)` runs, `A.UnTouch` does **not** run, `A` is removed from `B.Touching`,
     `B` is removed from `A.Touching`, and `A` finishes destroying cleanly.
   - `B.GeneratedEvents` containing a `SeqEvent_Touch`: refuses with `LayerAbsent` (`ow-mission kismet`) before any
     write.
4. **Full L3 `WillowMind` destroy sequence (`Dying.BeginState` -> `Controller.PawnDied` -> `WillowMind.Destroy`):**
   - With `WorldInfo.ControllerList` holding the mind, `MyRuleEngine == None`, and empty/absent `WillowGlobals`
     managers: `Dying.BeginState` preflight passes, `WillowMind.Destroyed` clears perches, `world_drop` destroys any
     remaining authority `ResourcePoolManager`, unlinks `WillowMind` from `ControllerList`, clears `NextController`,
     and destroys `InteractionProxy` if set.

---

## 7. Real-game bl-sdk live-check plan (not run yet)

Follow `docs/verification/REALGAME_GROUND_TRUTH.md` (back up saves first, restore byte-identical saves/config/SDK
settings afterwards, run only in an explicit maintainer-approved real-game session):

1. **Kill a bullymong (`WillowAIPawn` + `WillowMind`) in combat and snapshot `WillowGlobals` managers:**
   - Before and immediately after `WillowMind.Destroy()`: inspect `WorldInfo.ControllerList` (mind unlinked,
     `NextController == None`), `WillowMind.MyRuleEngine` (`None`), `WillowMind.InteractionProxy` (`bDeleteMe == true`),
     `WillowGlobals.TheTargetableList.FullTargetableList` (pawn still present until corpse destroy; mind never in it),
     and `WillowGlobals.ThePopulationMaster.OpportunityList` (check whether the pawn rather than the mind is the
     tracked actor).
2. **Wait for corpse dissolution (`WillowAIPawn.Destroy()`):**
   - Check that `WillowGlobals.TheTargetableList.FullTargetableList` drops the destroyed `WillowAIPawn`,
     `WillowGlobals.TheEffectsCoordinator.Processes` drops any active effects on the pawn/components, and
     `WorldInfo.PawnList` unlinks the pawn.
3. **Destroy an actor with a live `Touching` neighbour (e.g., player standing on a `WillowPickup` when picked up):**
   - Hook `UnTouch` on both the player pawn and the pickup and observe that the player pawn receives `UnTouch(pickup)`
     while the destroyed pickup does **not** receive `UnTouch(player)`, and both `Touching` arrays drop the pair.
