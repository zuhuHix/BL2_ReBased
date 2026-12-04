# The controller list's join, and `NotifySkillEvent`'s trailing step (2026-12-04)

AI-assisted (Antigravity / Claude Opus 5.5, Gemini 4 Neon). Lane ANALYST-LINK3-CONTROLLER-LIST-AND-NSE (decision
2026-12-04-NNN), the analyst half of the clean room: **another lane implements this note.** Raw output stays under
ignored `local/analysis/l3cl/`. This note is in our own words: no decompiler output, pseudo-code, addresses, offsets or
listing structure. **Every rule here is UNVERIFIED in the running game.**

**Why.** NATIVE_LINKS_5_13_14_TAIL.md left two questions open (its open question 5):
1. Why the combat world's `WorldInfo.ControllerList` is empty, so the death roll's drop weights fall to `NoPoolWeight`
   (its section 3), and how the game links controllers into that list.
2. What `SkillEffectManager.NotifySkillEvent` does after it fans the event out (the "trailing bookkeeping"), and what
   event 37 does, so link 13 can pass the injured state's set-up (its section 8).

## 1. Evidence

- **bl-sdk live reads:** none. No session was granted.
- **The script** (`research/script_disasm.py`): `Controller.PostBeginPlay` and `Controller.Destroyed` (neither adds
  the controller to a list); `Actor.PreBeginPlay`; `Pawn.SpawnDefaultController`; `GameInfo.SpawnPlayerController`;
  `SkillEffectManager.ActivateSkill`; `WillowPawn.injured.BeginState`.
- **The natives:** Ghidra 12.1.4, headless and read-only, under the machine lock. Read:
  - the world's two controller-list routines: the add, and the remove that NATIVE_ACTOR_DESTROY_CONTROLLER.md read
    (the same callers: the plain controller's and the player controller's world-drop steps);
  - the one routine that calls the add, and the class tables that hold it (found by searching the executable's data
    for that routine; ten tables, each with the shared pre-begin-play step in the slot before it, and each with one of
    the world-drop steps NATIVE_ACTOR_DESTROY_CONTROLLER.md read a fixed distance before it);
  - the actor's own post-begin-play step and pre-begin-play step, with the event names they raise;
  - the world spawn routine's two begin-play calls (NATIVE_ENGINE_CORE.md, `Actor.Spawn`, steps 7 and 10);
  - `SkillEffectManager.NotifySkillEvent` (the exec, its fan-out and its trailing step), `DeferActivateSkill` (the exec
    and its append), `Skill.NotifySkillEvent`'s handler for event 37, and its handler for event 0 as the check.
- **Field places:** the local copy of `tools/ghidra/class_layout.py`. Each field named below landed where read:
  - `Controller.NextController`;
  - `Actor.bDeleteMe`;
  - `SkillEffectManager.bAllowSkillActivation`, `DeferredSkillActivationList` (and `DeferredSkillActivationData`'s
    five fields: `SkillInstigator`, `Definition`, `AdditionalSkillTarget`, `SkillGrade`, `StateChangeDelegate`) and
    `ActiveSkills`;
  - `Skill.SkillInstigator` and `Skill.Definition`.

  `WorldInfo.ControllerList` stays placed by fit, as in NATIVE_LINK6_AFTER_TAKE.md: the layout tool stops at a
  `WorldInfo` field it cannot size. The add and the remove use the same place, so the remove's reading carries over.
- **The port** (read, not changed): `ow-world` `actors.rs` (the Off spawn's list join, decision 2026-11-19-92),
  `ow-combat` `hit.rs` (`spawn_player`, `spawn_enemy` and its adopt), `ow-mission` `bridge.rs` (`MissionScript::new`),
  `ow-cli` `cmd/slice_gate.rs` (links 3 and 4 run on the mission bridge's world).
- **Kept from the earlier probe** (NATIVE_LINKS_5_13_14_TAIL.md section 3; its notes were lost with the old worktree's
  `local/`, the findings are in that note and decision 2026-11-26-76): link 3's world-controller query comes from
  `WillowPawn.DropLootOnDeath`, through the ammo and health drop-weight resolver, not from `AddKillStreakScore`. With
  the queries answered by that note's rule, the walk found the list empty.

## 2. How the game links a controller into `ControllerList`

**The step.** Every controller class shares one post-begin-play step (the step the world spawn calls after the
encroachment check, NATIVE_ENGINE_CORE.md `Actor.Spawn` step 10). In order:
1. the actor's own post-begin-play step: the `PostBeginPlay` event; then, unless `bDeleteMe`, the `SetInitialState`
   event and the startup base search. NATIVE_ENGINE_CORE.md step 10 calls `SetInitialState` unconditional; the step
   tests `bDeleteMe` first;
2. then, **unless `bDeleteMe`**, the controller is put **at the head** of the world's `ControllerList`: its
   `NextController` takes the old head, and the head becomes the controller.

The add itself has no other test: it does not look for the controller in the list first. It reads the list from the
world's own level and its world info, not from the controller's `WorldInfo` field.

**Who has it.** The routine that adds is called from this one step and from nowhere else in the executable. The step
sits in ten class tables:
- three share the plain controller's world-drop step (by fit `Controller`, `AIController` and one more controller
  class);
- five share the player controller's world-drop step (`PlayerController` and its subclasses, `WillowPlayerController`
  among them);
- two are the minds', each identified by its own world-drop step that NATIVE_ACTOR_DESTROY_CONTROLLER.md read
  (`GearboxMind`: the two engine lookups, then the controller step; `WillowMind`: that, then the interaction proxy).

So **every controller, AI mind and player alike, joins the list when it is spawned**, and no later step (`Possess`,
`Login`) joins it again. Which class each of the ten tables belongs to was not named one by one (UNVERIFIED for the
three "by fit" ones).

**Where controllers are spawned.**
- An AI mind: `Pawn.SpawnDefaultController` spawns `ControllerClass` through `SpawnForMap`, then calls `Possess`. The
  join comes inside that spawn, before `Possess`.
- The player: `GameInfo.SpawnPlayerController` spawns `PlayerControllerClass` through `Spawn` (from the login).

**The order.** Newest first, as NATIVE_ACTOR_DESTROY_CONTROLLER.md section 4 read with medium confidence; the head
insertion is now read. **The remove** (the destroy's unlink) is the routine that note read; nothing here changes it.

**Not read here:** the pawn's join to `PawnList`. The map's begin-play pass for placed actors probably reaches the same
step; that is not read either.

## 3. Why the port's combat world has an empty list

The port joins a controller in one place only: the Off spawn (`ow_world::actors::spawn`, after `PreBeginPlay`, decision
2026-11-19-92), and only once the world has begun play. **The combat world's controllers never go through it:**
- **the slice's player controller** is made by the mission bridge's set-up (`MissionScript::new`, a plain object made
  from the class defaults, its `WorldInfo` set). Links 3 and 4 run on that world (`spawn_maya`, then `spawn:` and `hit:`
  or `swing:`);
- **a run's extra players** (`player:` lines) are made by `hit::spawn_player` from the class defaults;
- **an AI mind** is made by `spawn_enemy`'s adopt, from the class defaults, then wired to its pawn by hand (the C++
  `spawnEnemy` stand-in);
- and the combat world never begins play, so even a spawn there would skip the join.

So the list stays empty, the world-controller query ends at index 0, and the drop weights fall to `NoPoolWeight`. This
is a gap in the harness, not an unread native.

**Two differences in the port's spawn join, for the same lane** (Off only):
- **the place:** the port joins after `PreBeginPlay` and the encroachment check, before `PostBeginPlay`. The game joins
  after `PostBeginPlay`, `SetInitialState` and the base search. So in the game a controller's own `PostBeginPlay` and
  `SetInitialState` scripts do not find it in the list yet;
- **the guard:** the port skips a `bPendingDelete` controller. The game skips a `bDeleteMe` one. A controller whose
  begin-play script calls `Destroy` has `bDeleteMe` set by then, and the spawn returns None as the port already does.

## 4. Proposed Off answers

### 4.1 One join rule, shared

A helper in `ow-world` beside `link_head` (`WorldList::Controllers`). For a controller `c`:
1. **The holder:** the world's world info (`Actors::world_info`, as `list_holder` finds it, not `c.WorldInfo`). No
   `Actors` service, no world info, or one whose class does not declare `ControllerList`: **nothing is linked and
   nothing is refused**, as the spawn already does ("a world that does not hold the list keeps none").
2. **The preflight** (write-free and load-free, before any write):
   - `holder` and `c` are resident (not unloaded stand-ins or failed loads), else a typed `NotRead`, never loaded;
   - `holder`'s `ControllerList` is declared as an object, and `c`'s `NextController` as an object and `bDeleteMe` as a
     bool (declared property kinds checked, not slot values alone), else `VmError::Script`;
   - walk the existing chain from `ControllerList` through `NextController`: each visited entry must be resident (else
     a typed `NotRead`, never loaded) and declare `NextController` as an object (else `VmError::Script`); a loop or a
     run longer than the heap is `VmError::Script`;
   - **`c` already in the list:** `VmError::Script` (a harness or port bug: the game has no such test, and a second add
     would make the list loop);
   - `c`'s `bDeleteMe` set: nothing is linked (the game's guard).
3. **The writes:** `c.NextController` := the old head; `ControllerList` := `c`.

### 4.2 Where it is called

- **The Off spawn** (`after_insertion`): move the join from before `PostBeginPlay` to **after** `SetInitialState` and
  the base-search check, and guard on `bDeleteMe` instead of `bPendingDelete`. Its declaration preflight keeps its
  place (before the actor is made, checking `bDeleteMe` instead of `bPendingDelete`). Because `PreBeginPlay`,
  `PostBeginPlay` or `SetInitialState` can spawn or destroy other controllers while this spawn is in flight, the join
  step re-reads the current `ControllerList` head and re-runs section 4.1's residency, declaration, cycle and duplicate
  checks right before writing; any `NotYet` after the actor's insertion inherits `after_insertion`'s partial-writes
  prefix. A refusal of the base search (`NotYet`, collision) comes before the join, so a refused controller stays out
  of the list. The pawn's join stays where it is (its step is not read here).
- **The combat world's harness makers, in `ParityMode::Off` only.** Each is the port's stand-in for a spawn the game
  makes, so each joins its controller as the game's spawn would. Each runs the rule above right after the controller is
  made and its `WorldInfo` written, before any write that stands for `Possess` (the pawn's `Controller`, the mind's
  `Pawn`):
  - `MissionScript::new` (the bridge's `WillowPlayerController`, after `place_world_info`);
  - `hit::spawn_player`;
  - `spawn_enemy`'s adopt (the `WillowMind`).

  Each join logs one harness line: "harness input: <path> joins WorldInfo.ControllerList at its harness spawn, as the
  game's controller post-begin-play step does (UNVERIFIED)". `MissionScript::adopt` (the map route) is left alone:
  the map route's local player is spawned through the map load, after play began.
- **Reference:** unchanged (the C++ keeps no list).

**What the slice then sees** (by fit, not measured):
- on link 3's world the list holds the baby's mind, then the bridge's player controller (newest first);
- the drop-weight rule (NATIVE_LINKS_5_13_14_TAIL.md section 3) skips the mind and asks Maya's controller for each
  pool. With no `ResourcePoolManager`, or no pool of that resource, it is skipped too and the weight is still
  `NoPoolWeight`. Which pools the bridge's controller holds was not checked.

A populated list also makes the body of any `AllControllers` loop on the kill path run. The earlier probe ran with the
list empty, so a stop inside such a body is not predicted here.

## 5. `SkillEffectManager.NotifySkillEvent`, in full

**Its arguments:** the event number, the instigator controller, then four optional values. In `injured.BeginState` the
script passes event 37, the pawn's `Controller` twice, and three empty values.

**What it does, in order:**
1. `bAllowSkillActivation` := false.
2. **The fan-out:** it walks `ActiveSkills` by index, the count read again on each pass. For each skill whose
   `SkillInstigator` equals the given instigator (including both being None: there is no non-None guard on the
   instigator argument) and whose `Definition` is set, it runs that skill's own handler with the event and the four
   trailing values (the third argument onward; the instigator filter uses the second). A `None` entry is not tested
   for; the game would read through it.
3. **The trailing step** (the deferred activations; the "bookkeeping" NATIVE_ACTION_SKILL.md section 8 left unread):
   - `bAllowSkillActivation` := true;
   - then, while `DeferredSkillActivationList` is not empty: take its first entry, remove it from the list, and call
     the script event `ActivateSkill` on the manager with the entry's instigator, definition, extra target and grade,
     and **an empty state-change delegate** (the entry's delegate is copied out but not passed; UNVERIFIED);
   - stop as soon as the list is empty, or when `bAllowSkillActivation` is false again after a call. A nested
     `NotifySkillEvent` inside `ActivateSkill` clears and sets it, and drains the queue itself.

**`DeferActivateSkill`** (native, called by script `ActivateSkill` while `bAllowSkillActivation` is false) appends one
entry to `DeferredSkillActivationList` in its argument order (instigator, definition, extra target, grade, delegate).
So `NotifySkillEvent` is one place where `bAllowSkillActivation` is switched on, and the place where the queue is
drained. Whether anything else switches it on (the "switch owner" NATIVE_ACTION_SKILL.md lists as not read) is still
not read.

**With no matching skill and an empty queue**, the call's only effect is `bAllowSkillActivation` ending true. It is
not a no-op when the flag was false before.

**Event 37** (the skill's own handler, reached only for a matching skill): it fires the behavior event
**`OnDownStateBegin`** on the skill's consumer, with the skill's `SkillInstigator` as the one parameter. The shape is
that of events 0 to 3 (`OnActivated` and the rest): the same sender that the script native
`SkillDefinition.OnDownStateBegin` uses, as event 0's is the one `SkillDefinition.OnActivated` uses. The skill
handler's gates stay as NATIVE_ACTION_SKILL.md section 8 reads them (a definition, not Deactivated, a Paused skill
only for events 1 and 2). With no damage-data value, as here, it writes nothing to the controller. Read on the way:
events 4 to 9, 12, 13, 15, 16, 25 and 26 have no handler at the skill (nothing beyond the damage-data write).

### 5.1 Proposed Off answer

Bind `SkillEffectManager.NotifySkillEvent` in Off (first-wins, available to the combat world; Reference unchanged).

**The preflight** (write-free and load-free, every refusal before the first write, so no refusal carries the
partial-writes prefix and `bAllowSkillActivation` stays unchanged on any refusal or error):
- the receiver (`this`) must be present (`VmError::Script` if missing) and resident (else a typed `NotRead`, never
  loaded);
- the first argument (`Event`) must be a byte and the second (`SkillInstigator`) an object or None, else
  `VmError::Script`;
- the manager declares `bAllowSkillActivation` as a bool, `ActiveSkills` as an array of objects and
  `DeferredSkillActivationList` as an array (declared property kinds checked), else `VmError::Script`;
- each `ActiveSkills` entry: `None` is `VmError::Script` (bad data the game would crash on). An entry that is not
  resident (a stand-in, failed load, or short slots) is a typed `NotRead`, "NotifySkillEvent: an active skill that is
  not loaded"; never load it. Its class declares `SkillInstigator` and `Definition` as objects, else `VmError::Script`;
- **a matching skill** (`SkillInstigator` equals the instigator argument, including both None, and `Definition` is
  set):
  - if the event's handler is not fully read (events 10, 11, 14, whose response filter is still open, 17 to 22, 27 to
    36 and 38 to 42), or a non-None damage-data argument is passed (its controller write target is unread): a typed
    `NotRead`, naming the event (or the damage-data write);
  - otherwise (read events 0 to 3, 23, 24 and 37, and no-handler events 4 to 9, 12, 13, 15, 16, 25, 26 and numbers past
    42, with no damage data): a typed `NotPorted`, "NotifySkillEvent: the skill's handler";
- **a non-empty `DeferredSkillActivationList`:** a typed `NotPorted`, "NotifySkillEvent: the deferred activations" (the
  rule is read above; running script `ActivateSkill` from the native is left to a later lane).

**The supported path** (no matching skill, an empty queue): `bAllowSkillActivation` := false, then := true. Nothing
runs in between, so a single write of true leaves the same state. Return nothing.

**On the slice** (by fit): Maya has no active skill in the combat world and nothing has been deferred, so link 13
passes `NotifySkillEvent` with `bAllowSkillActivation` set.

## 6. Link 13 after `NotifySkillEvent`

`injured.BeginState` goes on through natives the combat world already binds: `ClearSecondWindReason`, the pawn's
`SetDefaultStance`, and `WillowPlayerController.GetInjuredDefinition`. Then, when the injured definition has
`InjuredAttributeModifiers` and `bCausePlayerDeath` is false, it calls `AttributeEffect.ApplyAttributeEffects` on the
controller. Predicted stops, in order (NATIVE_LINKS_5_13_14_TAIL.md section 8):
1. `AttributeDefinitionBase.ResolveContext`, read and implemented but not bound in the combat world (bind it there);
2. when it returns a context, the unbound `AttributeDefinitionBase.AddAttributeModifier`
   (NATIVE_ADD_ATTRIBUTE_MODIFIER.md).

Past those come `BehaviorBase.RunBehaviors` on `InjuredBehaviors` and the rest of the set-up, not followed here.
**Link 14's bleed** stays behind link 13 (NATIVE_GO_DOWN_PATH.md section 4).

## 7. Tests (synthetic fixtures)

**The join** (a toy `WorldInfo` with `ControllerList`, a toy controller class with `NextController` and `bDeleteMe`):
1. two harness joins: the list is the second, then the first; the head and each `NextController` as expected;
2. Reference: nothing is linked;
3. a world info whose class has no `ControllerList`, and a world with no world info: nothing is linked, no error;
4. a controller class without `NextController`, a mistyped `ControllerList`, a looping list, and a controller already
   in the list: each `VmError::Script`, nothing written; an unloaded link in `ControllerList`: typed `NotRead`, nothing
   written;
5. `bDeleteMe` set: not linked;
6. **the spawn's place:** after play began, a toy controller whose `PostBeginPlay` and `SetInitialState` record whether
   it is in the list: both see it absent, and it is the head after the spawn. One whose `PostBeginPlay` spawns a second
   controller: both end up in `ControllerList` without losing either link (the outer controller at the head, since its
   post-begin-play finishes last). One whose `PostBeginPlay` sets `bPendingDelete` only is linked; one whose
   `PostBeginPlay` destroys it is not, and the spawn returns None;
7. **the drop weight, end to end:** a toy combat world with the bridge's player controller and one AI mind joined: the
   world-controller query answers the mind at 0, the player controller at 1 and None at 2; the controller-pool query
   skips the mind.

**`NotifySkillEvent`** (a toy manager with the three fields, toy skills with `SkillInstigator` and `Definition`):
1. no skills and an empty queue, the flag false: afterwards true, nothing else changed;
2. a skill of another instigator, and one of this instigator with no definition: as 1;
3. a matching skill with event 37: typed `NotPorted`, the flag unchanged (no partial-writes prefix); with an unread
   event number, for example 10: typed `NotRead`; with a None instigator argument matching a None-instigator skill with
   a definition: refusal, the flag unchanged;
4. one queued entry: typed `NotPorted`, the queue and the flag unchanged;
5. a `None` entry, and a mistyped `ActiveSkills`: `VmError::Script`, nothing written; an unloaded manager or active
   skill: typed `NotRead`, nothing written;
6. Reference: unchanged.

## Open questions

1. **UNVERIFIED:** every rule above.
2. **By fit:** `WorldInfo.ControllerList`'s place (shared by the add and the remove); the class of each of the ten
   tables beyond the minds' and the player controllers'.
3. **Not read:** the pawn's join to `PawnList`; the map begin-play pass's route to the join step; anything else that
   switches `bAllowSkillActivation` on; the skill handlers of events 10, 17 to 22, 27 to 36 and 38 to 42 (their
   shapes only).
4. **For the hub:** whether the harness joins (section 4.2) are accepted as harness inputs, logged. They stand for the
   game's spawn, which the combat world does not run.
5. **Not checked:** which pools the bridge's player controller holds on link 3's world, so whether the drop weights
   then leave `NoPoolWeight`.

## Live checks that would confirm the rules (bl-sdk, the RTSE way; none run, no session granted)

1. **The join's place.** Hook a controller's `PostBeginPlay` and `SetInitialState` while an AI spawns (a bullymong
   in Sanctuary's outskirts or a Southern Shelf spawn). At each hook's entry and exit, walk `WorldInfo.ControllerList`:
   the new mind should be absent in both, and at the head right after the spawn returns (for example at `Possess`'s
   entry).
2. **The order.** Spawn two AIs one after the other and walk the list: newest first.
3. **`bAllowSkillActivation`.** Read the skill manager's `bAllowSkillActivation` and `DeferredSkillActivationList`
   before and after a player's down: true afterwards, the queue empty.
4. **`OnDownStateBegin`.** With a skill whose definition answers `OnDownStateBegin` (a class mod or a skill with a
   down-state response), go down and log the behavior events the skill's provider receives.
