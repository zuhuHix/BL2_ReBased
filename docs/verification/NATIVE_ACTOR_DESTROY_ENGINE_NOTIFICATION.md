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
   chains across four manager layers in order:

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

### 1.2 Off contract (uniform across ALL actors, two-phase preflight and point-of-use re-check)

Because every layer is gated by a nullable manager pointer on `WillowGlobals` (and, for Layers 3 and 4, by an
interface check on `Actor`), the actor step's engine notification no longer needs a blanket controller refusal or a
non-controller special case (resolving `NATIVE_ACTOR_DESTROY_CONTROLLER.md` open question 6):

1. **Phase 1 — Read-only, load-free preflight before `bPendingDelete` (`destroy_preflight`, also called by
   `Dying.BeginState` at `crates/ow-world/src/actors.rs:1542`):**
   - Look up the world's `WillowGlobals` via the world's globals service without loading anything. If no globals object
     is registered in the world, the notification preflight passes as an exact no-op.
   - If a resident `WillowGlobals` (or `GearboxGlobals` / `GearboxEngineGlobals`) is present, inspect the four manager
     references (each must be resident if non-`None`, else refuse write-free with typed `NotRead`):
     - `TheEffectsCoordinator`: passes if `None` or if `Processes` is empty. If `Processes` is non-empty, passes under
       **Approved Hub Ruling R1** (§5) when `HeadlessPresentation` is enabled (**without** emitting any diagnostic log
       during preflight), or refuses write-free with typed `NotPorted`
       (`"Actor.Destroy: WillowEffectCoordinator.PopAllEffects on non-empty Processes"`) when disabled.
     - `ThePopulationMaster`: passes if `None` or if `OpportunityList` is empty (and, on `WillowPopulationMaster`, both
       `VehicleSpawnStationSlots` lists are empty); otherwise refuses write-free with typed `NotRead`
       (`"Actor.Destroy: PopulationMaster actor-destroyed tracking on non-empty OpportunityList / VehicleSpawnStationSlots"`),
       regardless of `HeadlessPresentation`.
     - `TheGFxManager`: passes if `None`, if the destroyed actor does not implement `IGFxActorMovie`, or if `MoviePools`
       is empty. Otherwise passes under **Approved Hub Ruling R1** (§5) when `HeadlessPresentation` is enabled
       (**without** emitting any diagnostic log during preflight), or refuses write-free with typed `NotPorted`
       (`"Actor.Destroy: GFxMovieManager.UnregisterTarget on non-empty MoviePools"`) when disabled.
     - `TheTargetableList`: passes if `None`, if the destroyed actor does not implement `ITargetable`, or if **both**
       `FullTargetableList` is empty **and** `TargetableAllegianceMap` holds no allegiance entry (neither the list nor
       the map tracks targetables); otherwise refuses write-free with typed `NotRead`
       (`"Actor.Destroy: TargetableList.UnRegisterTargetable on non-empty TargetableList or TargetableAllegianceMap"`),
       regardless of `HeadlessPresentation`.
   - When `destroy_preflight` runs from `Actor.Destroy` directly, any refusal returns before `bPendingDelete` with zero
     writes (no `after_partial_writes` mark). When `destroy_preflight` runs from the `Dying.BeginState` wrapper
     (`crates/ow-world/src/actors.rs:1542`), preserve the existing `after_writes` (`after_partial_writes`) marking on
     any `NotYet` because `Pawn.Died` and `PlayDying` have already mutated state.
2. **Phase 2 — Point-of-use re-check on live state (inside `world_drop` / `PostScriptDestroyed`, after `bPendingDelete`
   and script `Destroyed()`):**
   - Because script `Destroyed()` callbacks (and nested destroys) can mutate `WillowGlobals` managers,
     `GearboxMind.MyRuleEngine`, `Base`/`Attached`, `Touching`, or `GeneratedEvents` after `destroy_preflight` passed,
     re-run the live-state manager check at `PostScriptDestroyed` (and similarly re-check live state before
     `MyRuleEngine` teardown in §2.2, unbasing in §4.2, and untouching in §4.1).
   - Emit **Approved Hub Ruling R1**'s headless presentation skip diagnostic log **only when the skip actually executes**
     at `PostScriptDestroyed` (never during `destroy_preflight` or `Dying.BeginState` preflight, and never when a
     manager is absent/empty or an interface does not match).
   - If live state changed during `Destroyed()` (or a nested callback) so that a manager, `MyRuleEngine`, unbase, or
     untouch check now refuses, return that `NotYet` through `destroy`'s existing `after_writes` wrapper
     (`crates/ow-world/src/actors.rs:1373`), which marks it with `after_partial_writes` (preserving kind and record,
     with no rollback).
3. **Result for headless L3/L5 worlds today:** all four managers are absent or empty (and `WillowMind` implements
   neither `IGFxActorMovie` nor `ITargetable`), so `NOTIFICATION_NOT_READ` resolves to an **exact no-op** with zero
   stand-in and zero R1 log lines needed.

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

**Off contract (load-free preflight before `bPendingDelete`, re-checked on live state at `world_drop`):**

- Check `GearboxMind.MyRuleEngine` declaration in `destroy_preflight` (already checked in `plan_world_drop`) and
  re-check `MyRuleEngine` on live state when `world_drop` reaches the `GearboxMind` tail (in case `Destroyed()`
  mutated `MyRuleEngine`; any post-`bPendingDelete` refusal gets `after_partial_writes` via `actors.rs:1373`).
- If `MyRuleEngine` is `None`: exact no-op (no refusal, `MyRuleEngine` stays `None`).
- If `MyRuleEngine` is non-`None`:
  - Require `MyRuleEngine` to be resident (`NotRead` if unloaded).
  - Read `RunningRules`, `TheAIFactory`, `CurRuleSet`, and `RuleSetStack` on `MyRuleEngine`.
  - If `RunningRules` contains no non-`None` entries (empty or all `None`) and either `TheAIFactory` is `None` or both
    `CurRuleSet` is `None` and `RuleSetStack` is empty: at world-drop time, empty `RunningRules` and `RuleSetStack` (if
    non-empty) and clear `GearboxMind.MyRuleEngine` to `None` (exact native parity).
  - Otherwise (any non-`None` `RunningRules` entry, or `TheAIFactory` non-`None` with non-`None` `CurRuleSet` or
    non-empty `RuleSetStack`): return typed `NotRead` (`"the rule engine's active rules or AI-factory rule-set release at its mind's destroy"`).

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

- **Reciprocal touch sweep during destroy:** after unbasing `Base` and `Attached` and before `SetOwner(None)`, while
  the destroyed actor's `bDeleteMe` remains false, `UWorld::DestroyActor` examines the destroyed actor's `Touching`
  list in order for reciprocal pairs — each non-`None` neighbor whose own `Touching` list also contains the destroyed
  actor. Non-reciprocal entries (where the neighbor's `Touching` list does not contain the destroyed actor) are skipped
  without calling `EndTouch`.
- **Per-pair untouch (`AActor::EndTouch` with self notification suppressed):** for each reciprocal neighbor,
  `UWorld::DestroyActor` invokes `EndTouch` with self notification disabled (`bNoNotifySelf` true):
  1. Because self notification is disabled, the destroyed actor's own `UnTouch` event is skipped.
  2. The neighbor is removed from the destroyed actor's `Touching` list (and the destroy sweep adjusts cleanly for the
     shortened list so no following entry is skipped).
  3. When the game loop is running, both the destroyed actor's `GeneratedEvents` and the neighbor's `GeneratedEvents`
     are searched for any `Engine.SeqEvent_Touch` entries, and each matching Kismet touch event receives its untouch
     callback (an exact no-op when neither actor's `GeneratedEvents` holds a `SeqEvent_Touch`).
  4. If the neighbor's `Touching` list still contains the destroyed actor, the neighbor's `UnTouch` script event is
     dispatched with the destroyed actor as argument whenever the neighbor's `UnTouch` probe is enabled (or it has no
     state frame), and the destroyed actor is removed from the neighbor's `Touching` list.
- **Early completion:** if an untouch callback causes the destroyed actor's `bDeleteMe` to become true,
  `UWorld::DestroyActor` stops sweeping and returns `true` immediately.

**Off contract (for `DestroyActor` when `Touching` is non-empty):**

- **Preserve the existing destroyed-event guard (`crates/ow-world/src/actors.rs:1499`):** any non-`None` entry in the
  destroyed actor's `GeneratedEvents` continues to refuse write-free during `destroy_preflight` with `LayerAbsent` for
  `ow-mission kismet (lane W5-KISMET)`.
- **Reciprocal touch preflight (read-only and load-free before `bPendingDelete`, and re-checked on live state at
  untouch time after `Destroyed()` and unbasing):**
  - First require **every** non-`None` candidate in the destroyed actor's `Touching` list to be resident **before**
    reading its `Touching` list in both preflight and live phases, returning typed `NotRead` if any candidate is
    unloaded (write-free during `destroy_preflight`, or preserving `after_partial_writes` via `actors.rs:1373` at point
    of use).
  - For each resident candidate whose own `Touching` list contains the destroyed actor (a reciprocal pair), inspect
    **both** actors' `GeneratedEvents` (the destroyed actor's and the reciprocal neighbor's — in case `Destroyed()` or
    an earlier callback added a `SeqEvent_Touch` to either actor) and require every non-`None` event entry to be
    resident (`NotRead` if unloaded, preserving `after_partial_writes` at point of use). `GeneratedEvents` checks stay
    limited to reciprocal pairs.
  - If either the destroyed actor's `GeneratedEvents` or a reciprocal neighbor's `GeneratedEvents` contains an
    `Engine.SeqEvent_Touch` entry, refuse with `LayerAbsent` for `ow-mission kismet (lane W5-KISMET)` (write-free
    during `destroy_preflight`, or marked `after_partial_writes` via `actors.rs:1373` if introduced during `Destroyed()`
    or an earlier callback).
  - Non-reciprocal entries (resident neighbors whose own `Touching` list does not contain the destroyed actor) do not
    invoke `EndTouch` and are skipped without checking their `GeneratedEvents`, dispatching `UnTouch`, or mutating the
    neighbor's `Touching` list.
- **Execution order at untouch time (after unbasing, before `SetOwner(None)`):** while the destroyed actor's `bDeleteMe`
  is false, require each non-`None` candidate in the destroyed actor's live `Touching` list to be resident before
  reading its `Touching` list (`NotRead` with `after_partial_writes` if unloaded). For each live reciprocal pair, remove
  the neighbor from the destroyed actor's `Touching` list, verify neither actor's `GeneratedEvents` holds an unloaded
  entry or `Engine.SeqEvent_Touch`, and when the neighbor's `Touching` list still contains the destroyed actor, dispatch
  `UnTouch` to the neighbor using the VM's probe-aware world dispatch (`ow_vm::states::send_world_event(vm, other,
  "UnTouch", vec![Value::Object(Some(actor))])`, respecting the `UnTouch` probe bit on the neighbor's state frame), then
  remove the destroyed actor from the neighbor's `Touching` list. Never dispatch `UnTouch` to the destroyed actor
  itself, and return `true` immediately if the destroyed actor's `bDeleteMe` becomes true.

### 4.2 `Base` non-`None` and `Attached` non-empty — `SetBase(None)` (UNVERIFIED)

(`crates/ow-world/src/actors.rs:1508` and `:1512`)

**Read behavior in `UWorld::DestroyActor` (right after `PostScriptDestroyed`):**

1. When the destroyed actor's `Base` is non-`None`, unbases the destroyed actor via `SetBase(None, (0.0, 0.0, 1.0),
   None, 'None')`, then returns `true` early if the destroyed actor's `bDeleteMe` became true.
2. Snapshots the destroyed actor's `Attached` list; for each non-`None` child in the snapshot whose `Base` is still the
   destroyed actor and whose `bDeleteMe` is false, unbases the child via `SetBase(None, (0.0, 0.0, 1.0), None, 'None')`.
3. Empties the destroyed actor's `Attached` list.

**Off contract:** delegate `Base` non-`None` and `Attached` child unbasing to the shared `Actor.SetBase(None)`
preflight and commit rule in `crates/ow-world/src/world/set_base.rs` (`NATIVE_ACTOR_SETBASE.md`), gated by the exact
first-native-class allowlist in `crates/ow-world/src/world/set_base.rs:52` (`READ_CLASSES`: `Engine.Actor`,
`Engine.Inventory`, `Engine.Weapon`, `WillowGame.WillowWeapon`, `Engine.WillowInventory`, `Engine.DroppedPickup`,
`WillowGame.WillowPickup`, and `WillowGame.PawnInteractionProxy`). Preflight the destroyed receiver (when `Base` is
non-`None`) and every living attached child whose `Base` is the destroyed actor before `bPendingDelete`, and re-check
live state at unbase time after `Destroyed()`. Any receiver or attached child needing unbase whose first native class
is outside `READ_CLASSES` (such as a `Pawn`), or whose receiver/base is unloaded, refuses with `set_base`'s typed
`NotRead` (`NOT_RESOLVED` / `NOT_LOADED`) — write-free during `destroy_preflight`, or marked `after_partial_writes`
if introduced after `bPendingDelete`.

### 4.3 Re-entrant `Destroy()` while `bPendingDelete` is set (UNVERIFIED)

(`crates/ow-world/src/actors.rs`, `destroy_preflight`, `"Destroy of an actor whose destroy routine is running"`)

**Superseded by [NATIVE_ACTOR_DESTROY_REENTRANT.md](NATIVE_ACTOR_DESTROY_REENTRANT.md) (decision `2026-12-05-30`):**
The earlier four-checkpoint summary here (which omitted the post-`Attached` completion check) and the recommendation to
keep the re-entrancy `NotRead` guard are superseded by
[NATIVE_ACTOR_DESTROY_REENTRANT.md](NATIVE_ACTOR_DESTROY_REENTRANT.md) §§1–3, which documents the Link 14
`PawnInteractionProxy` `BaseChange` -> re-entrant `Destroy()` trigger and all five exact `bDeleteMe` completion
checkpoints (after `EndState`, after receiver `Base` unbasing, immediately after emptying `Attached`, after each
reciprocal `EndTouch`, and after `SetOwner(None)`).

---

## 5. Approved Hub Ruling (`2026-12-05-07`, extending `2026-12-04-05`)

- **No stand-in is needed for L3/L5 headless worlds where the four `WillowGlobals` managers are absent or empty!**
  Under §§1–2 above, `NOTIFICATION_NOT_READ` and `LOOKUPS_NOT_READ` clear cleanly on the documented `UNVERIFIED` branch,
  and `RULE_ENGINE_NOT_READ` clears cleanly whenever `MyRuleEngine` is `None` or idle.
- **Approved Ruling R1 (Headless presentation managers during `Actor.Destroy` — `ParityMode::Off` only, gated by
  `HeadlessPresentation` extending `2026-12-04-05`, logged as harness inputs, `ParityMode::Reference` unchanged,
  UNVERIFIED):**
  - If a future headless world populates `WillowGlobals.TheEffectsCoordinator` with non-empty `Processes`, or
    `GearboxGlobals.TheGFxManager` with non-empty `MoviePools` when destroying an `IGFxActorMovie` actor:
    - When `HeadlessPresentation` is enabled, `Actor.Destroy` skips those two pure visual/UI manager cleanups and logs
      a headless presentation diagnostic line **only when the skip actually executes at `PostScriptDestroyed`** (never
      during preflight).
    - When `HeadlessPresentation` is disabled, `destroy_preflight` refuses write-free with typed `NotPorted` (before
      `bPendingDelete`; marked `after_partial_writes` if reached from `Dying.BeginState`), and if a live re-check after
      `Destroyed()` finds a newly active presentation manager, `PostScriptDestroyed` refuses with typed `NotPorted`
      marked `after_partial_writes` (via `actors.rs:1373`).
  - Keep `GearboxGlobals.ThePopulationMaster` (non-empty `OpportunityList` / `VehicleSpawnStationSlots`) and
    `GearboxEngineGlobals.TheTargetableList` (non-empty `FullTargetableList` **or** any allegiance entry in
    `TargetableAllegianceMap` on an `ITargetable` actor) as typed `NotRead` (under either `HeadlessPresentation`
    setting) until those gameplay managers are ported (matching `2026-12-04-05`'s rule that gameplay-affecting managers
    are never silently skipped).

---

## 6. Synthetic test plan for the implementer (AGENTS.md rule 9)

All tests use invented classes and objects built with the existing synthetic test helpers, zero game payloads:

1. **Actor-step engine notification (uniform across controllers, pawns, and generic actors):**
   - No `WillowGlobals` registered -> `WillowMind.Destroy()`, `WillowAIPawn.Destroy()`, and generic `Actor.Destroy()`
     all succeed cleanly (`NOTIFICATION_NOT_READ` and `LOOKUPS_NOT_READ` removed, zero R1 log lines).
   - `WillowGlobals` present with all four managers `None` -> exact no-op, destroy succeeds.
   - `WillowGlobals` present with `TheEffectsCoordinator.Processes` empty, `ThePopulationMaster.OpportunityList` and
     `VehicleSpawnStationSlots` empty, `TheGFxManager.MoviePools` empty, and `TheTargetableList` having both an empty
     `FullTargetableList` and an empty `TargetableAllegianceMap` -> exact no-op, destroy succeeds.
   - **Active presentation managers under settled Approved Hub Ruling R1 (`TheEffectsCoordinator.Processes` non-empty,
     or `TheGFxManager.MoviePools` non-empty on an `IGFxActorMovie` actor such as `WillowPlayerPawn`):**
     - With `HeadlessPresentation` **disabled**: refuses write-free with typed `NotPorted` before `bPendingDelete` is
       written (and emits no R1 log line).
     - With `HeadlessPresentation` **enabled**: skips the visual/UI manager cleanup, emits the R1 diagnostic log only
       when `PostScriptDestroyed` executes, and destroys cleanly.
     - With `TheGFxManager.MoviePools` non-empty when destroying a `WillowMind` (does **not** implement
       `IGFxActorMovie`): exact no-op under either `HeadlessPresentation` setting, with zero R1 log lines.
   - **Active gameplay managers (`ThePopulationMaster` and `TheTargetableList`) — typed `NotRead` under either
     `HeadlessPresentation` setting:**
     - Non-empty `ThePopulationMaster.OpportunityList` or `VehicleSpawnStationSlots` -> typed `NotRead` before
       `bPendingDelete` (under both `HeadlessPresentation` enabled and disabled), and preserving `after_partial_writes`
       marking when hit from the `Dying.BeginState` mind preflight wrapper.
     - Non-empty `TheTargetableList.FullTargetableList` when destroying a `WillowMind` (does **not** implement
       `ITargetable`) -> exact no-op, destroy succeeds; same setup when destroying a `WillowAIPawn` or `WillowProjectile`
       (implements `ITargetable`) -> typed `NotRead` before any write under either `HeadlessPresentation` setting.
     - **Map-only `TheTargetableList` fixture:** `FullTargetableList` empty, `TargetableAllegianceMap` holding an
       allegiance entry, destroying an `ITargetable` actor (`WillowAIPawn` or `WillowProjectile`) -> typed `NotRead`
       before any write under either `HeadlessPresentation` setting.
   - **Post-`Destroyed()` mutation fixture (point-of-use re-check and `after_partial_writes`):** `destroy_preflight`
     passes on an idle/empty manager (zero R1 logs emitted during preflight), then the actor's script `Destroyed()`
     callback populates an active manager (test both an active gameplay manager such as `ThePopulationMaster` and an
     active presentation manager such as `TheEffectsCoordinator.Processes` with `HeadlessPresentation` disabled) ->
     refuses at `PostScriptDestroyed` with `after_partial_writes` set on the `NotYet` (and emits no R1 log when
     disabled); also test `Destroyed()` populating `TheEffectsCoordinator.Processes` with `HeadlessPresentation`
     enabled -> emits the R1 skip log at `PostScriptDestroyed` and completes cleanly.
2. **`GearboxMind.MyRuleEngine` teardown:**
   - `MyRuleEngine` is `None`: destroy unlinks `ControllerList`, clears `NextController`, destroys `InteractionProxy`,
     succeeds.
   - `MyRuleEngine` non-`None` with `RunningRules` empty (or containing only `None` entries) and `TheAIFactory` `None`
     (or `CurRuleSet` `None` and empty `RuleSetStack`): empties `RunningRules` and `RuleSetStack`, clears
     `MyRuleEngine` to `None`, succeeds.
   - `MyRuleEngine` non-`None` with a non-`None` `RunningRules` entry or `TheAIFactory` non-`None` with non-`None`
     `CurRuleSet` or non-empty `RuleSetStack`: typed `NotRead` before any write (and `after_partial_writes` when
     triggered at `Dying.BeginState` or introduced during `Destroyed()`).
3. **`EndTouch` during `Destroy()` (`Touching` non-empty):**
   - **Reciprocal touch:** destroy actor `A` whose `Touching` contains `B` (and `B.Touching` contains `A`), with no
     `SeqEvent_Touch` in either `GeneratedEvents`: `B.UnTouch(A)` runs via probe-aware `send_world_event`, `A.UnTouch`
     does **not** run, `A` is removed from `B.Touching`, `B` is removed from `A.Touching`, and `A` finishes destroying
     cleanly.
   - **Suppressed `UnTouch` probe on neighbor:** same reciprocal pair with `UnTouch` probe disabled on `B`'s state
     frame -> `B.UnTouch` does **not** run, while both `A.Touching` and `B.Touching` drop the pair and `A` destroys
     cleanly.
   - **One-sided touch:** `A.Touching` contains `B`, while `B.Touching` does **not** contain `A` -> `EndTouch` is not
     called, `B.UnTouch` does not run, `B.Touching` is untouched, and `A` destroys cleanly.
   - **Neighbor-side `SeqEvent_Touch`:** `B.GeneratedEvents` containing a `SeqEvent_Touch` on a reciprocal pair ->
     refuses with `LayerAbsent` (`ow-mission kismet`) before any write.
   - **Self-side `SeqEvent_Touch`:** `A.GeneratedEvents` containing a `SeqEvent_Touch` (tested both at preflight —
     preserving `actors.rs:1499`'s destroyed-event guard — and when added to `A.GeneratedEvents` during `Destroyed()`
     on a reciprocal pair -> refuses at untouch time with `LayerAbsent` marked `after_partial_writes`).
4. **`Base` / `Attached` unbasing during `Destroy()` (`set_base.rs:52` `READ_CLASSES`):**
   - **Receiver unbase:** destroy a `READ_CLASSES` actor (e.g. `Engine.Actor` or `WillowGame.WillowPickup`) whose
     `Base` is a resident, non-`bWorldGeometry` actor (`bWorldGeometry` false, since `set_base.rs:410` skips `Detach`
     and `Attached` removal for world geometry) -> detaches from the base's `Attached`, runs `Detach`/`BaseChange`,
     clears `Base`, and destroys cleanly.
   - **Attached children unbase:** destroy an actor whose `Attached` holds living `READ_CLASSES` children based on it
     -> snapshots `Attached`, unbases each child, empties `Attached`, and destroys cleanly.
   - **Unsupported or unloaded receiver/child refusal:** destroy a non-`READ_CLASSES` actor (e.g. `Pawn` with `Base`
     non-`None`), an actor with an attached non-`READ_CLASSES` child, or an actor with an unloaded receiver/base ->
     refuses write-free with `set_base`'s typed `NotRead` (`NOT_RESOLVED` / `NOT_LOADED`) before `bPendingDelete`.
5. **Full L3 `WillowMind` destroy sequence (`Dying.BeginState` -> `Controller.PawnDied` -> `WillowMind.Destroy`):**
   - With `WorldInfo.ControllerList` holding the mind, `MyRuleEngine` `None`, and empty/absent `WillowGlobals`
     managers: `Dying.BeginState` preflight passes, `WillowMind.Destroyed` clears perches, `world_drop` destroys any
     remaining authority `ResourcePoolManager`, unlinks `WillowMind` from `ControllerList`, clears `NextController`,
     and destroys `InteractionProxy` if set.
   - With `Dying.BeginState` hitting a preflight refusal on the mind (e.g. active `ThePopulationMaster` or active
     `MyRuleEngine`), preserves the existing `after_partial_writes` error marking while leaving the pawn's dying state
     and possession links unwritten.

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
