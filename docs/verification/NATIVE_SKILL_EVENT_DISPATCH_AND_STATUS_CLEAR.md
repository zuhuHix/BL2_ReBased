# Native skill-event dispatch, status-effect clear, dialog TriggerGroupEvent, and ActionSkill completion (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon), analyst lane ANALYST-SKILL-EVENT-DISPATCH-AND-STATUS-CLEAR, decision
2026-12-04-13. Read from the game executable with Ghidra (`tools/ghidra/run.ps1 -ReadOnly`, under the machine lock),
cooked package scripts (`research/script_disasm.py`), and `tools/ghidra/class_layout.py`, written in our own words. No
decompiler output, pseudo-code, addresses, offsets or listing structure is reproduced here, and raw output stays under
ignored `local/analysis/sedsc/`. **Every rule is UNVERIFIED in the running game.** No live bl-sdk session was taken.

**Clean room.** This pass writes documentation only; no production code is changed. An implementer codes the Off
rules from this note alone (including the settled hub ruling in section 6, decision `2026-12-04-13`), keeping
`ParityMode::Reference` unchanged.

## Summary

| Native / path | Script / internal shape | Slice relevance | Confidence | Status |
|---|---|---|---|---|
| `SkillEffectManager.NotifySkillEvent`, `NotifySkillDamagedEvent`, `Skill.NotifySkillEvent`, and `DeferredSkillActivationList` drain | `native function NotifySkillEvent(ESkillEventType, Controller, Object, optional class<DamageType>, optional DamagePipeline, optional Object)` and internal FIFO drainer | Maya Motion / Harmony / Cataclysm reactive and kill skills; closes `#828`'s `NotPorted` boundary | high (loop, re-entrancy, FIFO drain, KillEvents/DamageEvents filters), medium (WPC overkill field past `MapProperty`) | UNVERIFIED |
| `StatusEffectsComponent.ClearAllStatusEffects` (non-empty path) and `ClearDenStats` | `native function ClearAllStatusEffects(optional bool bFadeOut)` | Link 13 / 14 elemental combat and down teardown; closes non-empty `NotRead` boundary | high | UNVERIFIED |
| `WillowDialogManager.TriggerGroupEvent` (inherited `GearboxDialogManager.TriggerGroupEvent`) | `native function GearboxDialogEventData TriggerGroupEvent(GearboxDialogGroup, GearboxDialogEventTag, Object, Object, Object, optional GearboxDialogEventData)` | Closes `#833`'s live-manager `NotRead` boundary for template and mission dialog | high | UNVERIFIED |
| `ActionSkillArchetype` completion handshake (`Skill.Refresh`), `StartActiveSkillCooldown`, and `ActionSkillCooldownComplete` | Internal `Skill.Refresh`, script `Skill.Activate` / `Deactivate` / `ActionSkillCallback`, and `WillowHUDGFxMovie.UpdateActionSkill` | Maya Phaselock completion, interruption, and cooldown trigger (`NATIVE_SKILLS.md:329`, `NATIVE_ACTION_SKILL.md` open items) | high | UNVERIFIED |

## 1. `SkillEffectManager.NotifySkillEvent` matching-skill dispatch and `DeferredSkillActivationList` drain

Extends [NATIVE_ACTION_SKILL.md](NATIVE_ACTION_SKILL.md) section 8 and
[NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md](NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md) section 5.

### 1.1 Re-entrancy, `bAllowSkillActivation`, and deferred queueing

- **`SkillEffectManager.NotifySkillEvent`** clears `bAllowSkillActivation` (`false`) on entry, then iterates
  `ActiveSkills` by index from `0` while `index < ActiveSkills.Num()` (re-reading the live array length each step).
- **`SkillEffectManager.NotifySkillDamagedEvent`** uses the identical pattern: clear `bAllowSkillActivation`, loop
  `ActiveSkills` calling `Skill.NotifySkillDamagedEvent` on matching entries, then run the exact same trailing
  drainer.
- **How `DeferredSkillActivationList` gets populated (script `SkillEffectManager.ActivateSkill`):**
  1. Checks `bAllowSkillActivation`.
  2. When `true`: requires `Definition != None`, `SkillInstigator != None`, and
     `Definition.DoesSkillPassMinGradeTest(SkillGrade)`. Constructs a fresh `Skill` (`New(Self, ...,
     Definition.SkillClass)`), calls `Skill.Initialize(Definition, SkillInstigator, AdditionalSkillTarget,
     SkillGrade, StateChangeDelegate)`, appends it to `ActiveSkills`, refreshes skills for `SkillInstigator` if
     `Definition.SkillType == 3`, and calls `Skill.Activate()`.
  3. When `false`: skips construction and calls native `DeferActivateSkill(SkillInstigator, Definition,
     AdditionalSkillTarget, SkillGrade, StateChangeDelegate)`, which appends a `DeferredSkillActivationData` struct to
     `DeferredSkillActivationList` and returns `None`.
- **Why the guard exists:** reactive and kill skills activated by a skill event's behavior graph cannot append to
  `ActiveSkills` while `NotifySkillEvent` is iterating it; instead they queue onto `DeferredSkillActivationList`.

### 1.2 Matching-skill dispatch (`ActiveSkills` loop and `Skill.NotifySkillEvent`)

- For each `skill = ActiveSkills[i]` in the loop: native does not null-check `skill`. When
  `skill.SkillInstigator == EventInstigator` and `skill.Definition != None`, it invokes
  `skill.NotifySkillEvent(EventType, EventRecipient, DamageSource, Pipeline, ContextObject)`.
- **`Skill.NotifySkillEvent` exact steps:**
  1. **State gate:** returns immediately if `Definition == None`, `SkillState == Deactivated (0)`, or
     (`SkillState == Paused (2)` and `EventType` is neither `SkillDeactivated (1)` nor `SkillPaused (2)`).
  2. **Damage summary extraction (when `Pipeline != None`):**
     - Reads from `Pipeline.DamageSummary`: `FinalDamage`, `DamageDealtToShields`, `PreviousHealth`, and `bWasCrit`.
     - Computes `overkill = max(0.0, FinalDamage - PreviousHealth)`.
     - If `SkillInstigator` is a `WillowPlayerController`, stores `overkill` into a float field on that controller
       (unnamed in `class_layout.py` because a `MapProperty` precedes it on `WillowPlayerController`; kept `NotRead`
       in Off when `Pipeline != None` and `SkillInstigator` is a `WillowPlayerController` until confirmed).
  3. **Dispatch by `EventType`:**
     - Values `4..9`, `12`, `13`, `15`, `16`, `25`, `26`: no-op in `NotifySkillEvent` (damage-dealt/taken events are
       delivered through `NotifySkillDamagedEvent` instead).
     - Values `11` (`KilledEnemy`) and `14` (`KilledByEnemy`): walks `Definition.KillEvents` (array of
       `SkillKillEventData`; correction to `NATIVE_ACTION_SKILL.md` section 8, which named `EventResponses`).
       Matches entries whose `EventType` is `0` (for `KilledEnemy`) or `1` (for `KilledByEnemy`) and whose
       `EventConstraints` (`SkillDamagedEventConstraintData[]`) pass:
       - An empty `EventConstraints` array passes unconditionally.
       - A non-empty array passes if **any** constraint entry matches (logical OR across entries, logical AND within
         an entry): `DamageTypeConstraint` is None or equals `Pipeline`'s damage type definition;
         `DamageSourceConstraint` is None or `DamageSource` is that class or a subclass; `bMustBeCriticalDamage`
         requires `Pipeline != None` and `DamageSummary.bWasCrit`; `bMustBeOneShotKill` requires `Pipeline != None`
         and `DamageSummary.bWasOneShotKill`.
       - Each passing `KillEvents` entry fires its specialized behavior event on `skill.ConsumerHandle` with six
         payload values: `(SkillInstigator, EventRecipient, bWasCrit, FinalDamage, DamageDealtToShields, overkill)`.
     - Value `23` (`ActionSkillCooldownAbilityActivated`) and `24` (`ActionSkillActiveAbilityActivated`): require
       `SkillInstigator` to be a `WillowPlayerController`; pass `(SkillInstigator, CurrentActionSkillTarget)`.
     - Value `40` (`StatusEffectTypeBegin`): casts `ContextObject` to `StatusEffectDefinition` and passes
       `(SkillInstigator, StatusEffectType)`.
     - Value `41` (`StatusEffectTypeEnd`): casts `ContextObject` to `StatusEffectDefinition`, looks up
       `EventRecipient`'s `IStatusEffectTarget` component, reads the three fields of `OngoingEffects[StatusEffectType]`
       (or zeroes if out of range), and fires the event with `(SkillInstigator, StatusEffectType, field0, field1,
       field2)`.
     - All other handled values (`0..3`, `10`, `17..22`, `27..39`, `42`): fire their corresponding
       `SkillDefinition.On*` behavior event on `skill.ConsumerHandle` (with `SkillInstigator`, plus `ContextObject`
       for weapon events `20`, `21`, `29`, `33`, `35`, and `(SkillInstigator, EventRecipient, ContextObject)` for `36`
       `AppliedStatusEffectToEnemy`).
- **`Skill.NotifySkillDamagedEvent` (counterpart for `NotifySkillDamagedEvent`):** ignores `Deactivated (0)` and
  `Paused (2)` skills; walks `Definition.DamageEvents`, matching `EventType` (`4` maps to `0` or `8`, `5` to `1`, `7`
  to `2`, `8` to `3`, `25` to `6`, `26` to `7`) and the same `EventConstraints` helper, then raises the entry's
  specialized behavior event on `skill.ConsumerHandle`.

### 1.3 `DeferredSkillActivationList` FIFO drain

After the `ActiveSkills` loop finishes, the trailing drainer runs:

1. Sets `bAllowSkillActivation := true`.
2. Repeats while `bAllowSkillActivation` stays `true`:
   - If `DeferredSkillActivationList` is empty, returns immediately.
   - Takes element `0` (`DeferredSkillActivationData`) and removes index `0` (**strict FIFO**), shifting remaining
     elements down **before** invoking script `ActivateSkill`.
   - Calls script `SkillEffectManager.ActivateSkill` via `ProcessEvent` with `(SkillInstigator, Definition,
     AdditionalSkillTarget, SkillGrade, StateChangeDelegate = empty/None)`.
     - **Important finding:** `DeferActivateSkill` stores the caller's `StateChangeDelegate` in
       `DeferredSkillActivationData`, **yet the native drainer zeroes the delegate slot** when invoking
       `ActivateSkill`, so deferred activations receive no state-change delegate callback.
   - Re-checks `bAllowSkillActivation`. If still `true`, continues draining the next element; if a nested call left
     `bAllowSkillActivation == false`, stops draining early. (Note: a nested `NotifySkillEvent` clears
     `bAllowSkillActivation`, runs its own loop, and runs its own drainer which sets `bAllowSkillActivation` back to
     `true` and drains the queue before returning.)

### 1.4 Off preflight and commit contract

`ParityMode::Reference` is unchanged.

- **Preflight (strictly write-free, load-free, dispatch-free) for `SkillEffectManager.NotifySkillEvent`:**
  1. Receiver resident (else `NotRead`) and a `SkillEffectManager` (else `VmError::Script`).
  2. `bAllowSkillActivation` declared scalar bool (`array_dim == 1`), `ActiveSkills` declared array of objects, and
     `DeferredSkillActivationList` declared array of `DeferredSkillActivationData` structs (else `VmError::Script`).
  3. Dry-run `Heap::check_write_in` for `bAllowSkillActivation` (both `false` and `true`).
  4. Walk `ActiveSkills`: every element must be non-None (`VmError::Script` on None, matching native dereference) and
     resident (else `NotRead`), with `SkillInstigator` (object), `Definition` (object), `SkillState` (byte), and
     `ConsumerHandle` (struct) declared scalar (`array_dim == 1`, else `VmError::Script`).
  5. For every matching entry (`SkillInstigator == EventInstigator` and `Definition != None`):
     - Require `Definition` resident (else `NotRead`).
     - If `SkillState == Deactivated (0)` or (`SkillState == Paused (2)` and `EventType` is neither `1` nor `2`): skip.
     - If `Pipeline != None`: require `Pipeline` resident (else `NotRead`), validate `DamageSummary` scalar fields
       (`FinalDamage`, `DamageDealtToShields`, `PreviousHealth` finite floats, `bWasCrit` bool); if `SkillInstigator`
       is a resident `WillowPlayerController`, return `NotRead` ("Skill.NotifySkillEvent: WPC overkill field write")
       until that controller field is confirmed past `MapProperty` (see also
       [NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md](NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md) section 4, which
       identifies `LastKillExcessDamageDealt` by layout fit, UNVERIFIED (fitted), preserves this exact `NotRead`
       refusal even on no-handler / unmatched events so pending overkill writes are never dropped, and documents the
       complete switch table `0..=42`).
     - For `EventType` in `11` or `14`: validate `Definition.KillEvents` array and constraint fields; require
       `DamageTypeConstraint` / `DamageSourceConstraint` resident if checked.
     - Validate event-specific data before dispatch (reconciled with
       [NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md](NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md) section 4.4 and
       superseding the older blanket rules in
       [NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md](NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md) section 5.1): when no
       pending controller write applies, no-handler events (`4..=9, 12, 13, 15, 16, 25, 26, >= 43`) and unmatched
       `11`/`14`/`40`/`41` calls complete as no-ops; if required event-specific fields are unmapped or unreadable (such
       as event `41` with unmapped `OngoingEffects` fields), return typed `NotRead` before any write; otherwise, only
       after event-data preflight passes, verify every behavior event that will fire is routable through the behavior
       kernel (or return typed `NotPorted`, `"NotifySkillEvent: the skill's handler"`, for any unwired handled event
       before any write).
  6. For `DeferredSkillActivationList`: validate each queued struct's declared fields (`SkillInstigator`, `Definition`,
     `AdditionalSkillTarget`, `SkillGrade`, `StateChangeDelegate`). Note that once `ActivateSkill` script dispatch
     runs, mutations occur in FIFO order after `ActiveSkills` finishes; if the script VM cannot re-enter
     `ActivateSkill` cleanly from the native host hook, return `NotPorted` before modifying `bAllowSkillActivation`.
- **Commit (once preflight passes):**
  1. Write `bAllowSkillActivation := false`.
  2. Loop `i = 0` while `i < ActiveSkills.Num()`: dispatch matching skills via `Skill.NotifySkillEvent` (which
     triggers behavior events on `skill.ConsumerHandle`; any script `ActivateSkill` called during those behaviors sees
     `bAllowSkillActivation == false` and appends via `DeferActivateSkill`).
  3. Write `bAllowSkillActivation := true`.
  4. While `DeferredSkillActivationList` is non-empty and `bAllowSkillActivation` is `true`: pop index `0` (FIFO)
     and call script `SkillEffectManager.ActivateSkill(SkillInstigator, Definition, AdditionalSkillTarget, SkillGrade,
     empty delegate)`.

**Synthetic tests to write:**
- Matching skill fires behavior event on `ConsumerHandle`; non-matching `SkillInstigator`, `Definition == None`,
  `Deactivated` skill, and `Paused` skill (on event other than 1 or 2) are skipped.
- `Paused` skill reacts to `SkillDeactivated (1)` and `SkillPaused (2)` only.
- `EventType == 11` (`KilledEnemy`) with `KillEvents` constraints: empty passes, OR across entries, AND within one
  entry (`DamageTypeConstraint`, `DamageSourceConstraint` subclass, `bMustBeCriticalDamage`, `bMustBeOneShotKill`).
- Re-entrancy: a skill behavior calling `ActivateSkill` during `NotifySkillEvent` sees `bAllowSkillActivation == false`,
  appends to `DeferredSkillActivationList`, and returns `None`; after the loop finishes, `bAllowSkillActivation` flips
  to `true` and entries drain in strict FIFO order with an empty delegate.
- `DeferActivateSkill` preserves all five struct fields, and the drainer passes an empty delegate on `ActivateSkill`.
- Non-resident skill or `Definition` or malformed `ActiveSkills` element (None) refuses before flipping
  `bAllowSkillActivation`.

## 2. `StatusEffectsComponent.ClearAllStatusEffects` non-empty path and `ClearDenStats`

Replaces the outline in [NATIVE_GO_DOWN_PATH.md](NATIVE_GO_DOWN_PATH.md) section 3.3 and resolves the per-type virtual
in [NATIVE_LINKS_5_13_14_TAIL.md](NATIVE_LINKS_5_13_14_TAIL.md) section 4 (`ClearDenStats`).

### 2.1 Exact C++ teardown order (`ClearAllStatusEffects(optional bool bFadeOut)`)

1. **`ActiveEmitters` teardown (presentation / emitter actors):**
   - Walks `ActiveEmitters` (`HitRegionEmitters[]`), and for each entry walks its inner emitter array.
   - For each non-None emitter actor:
     - If `bFadeOut` is true and the emitter is a `StatusEffectReplicatedEmitter`: calls script `TearOff()` on it.
     - Otherwise: destroys the actor.
2. **`ActiveEffectSounds` teardown (audio presentation):**
   - Snapshots `ActiveEffectSounds` (`EffectSoundData[]`), then for each entry calls
     `StopEffectSound(entry.StatusEffectType, bFadeOut)`:
     - Finds the matching entry in `ActiveEffectSounds` by `StatusEffectType` byte.
     - If `bFadeOut` is true and the sound definition has a fade/end `AkEvent`, posts that `AkEvent` and removes the
       entry.
     - Otherwise stops the playing Wwise sound ID directly and removes the entry.
3. **Resolve owning player's `SkillEffectManager`:**
   - Casts component `Owner` to `Pawn`, reads `Pawn.Controller`, casts to `WillowPlayerController`, and calls
     `GetSkillManager()` (`WorldInfo.Game` as `WillowGameInfo`, then `GetSkillManager()`).
4. **`ActiveStatusEffects` gameplay teardown loop:**
   - Walks `ActiveStatusEffects` (`ActiveStatusEffect[]`) in order:
     - Calls `BehaviorBase.RunBehaviors` on `entry.StatusEffectDefinition.OnDurationEnd` with context `Owner` (no
       instigator, no other, empty temporary array).
     - If step 3 resolved a `SkillEffectManager`: remembers which `StatusEffectType` values it has already reported;
       the first time each `StatusEffectType` is seen, calls `SkillEffectManager.NotifySkillEvent(41 =
       StatusEffectTypeEnd, EventInstigator = None, EventRecipient = WPC, DamageSource = None, Pipeline = None,
       ContextObject = entry.StatusEffectDefinition)`.
       - Note: `EventInstigator` is `None` and `EventRecipient` is the owning `WillowPlayerController`. With
         `EventInstigator = None`, the manager's instigator match skips every skill whose `SkillInstigator` is set, so
         no `StatusEffectTypeEnd` behavior fires from this call (UNVERIFIED; re-check the argument order in the next
         native pass).
5. **AI den-stat cleanup (`ClearDenStats`):**
   - Loops `StatusEffectType` from `0` through `6`. If any `ActiveStatusEffects` entry has that `StatusEffectType`,
     calls `RemoveDenStatForStatusEffect(type)`:
     - Casts `Owner` to `WillowAIPawn`. If non-None, translates `StatusEffectType` (`1..6` map to den stat `2..7`; `0`
       and others map to `0`). If the translated stat is non-zero and the AI pawn's den/population object is set,
       removes that den stat from the den.
6. **Reset `OngoingEffects`:**
   - Empties `OngoingEffects` and resizes it to **7 zeroed `OngoingEffectInfo` structs** (indices `0..6`).
7. **Clear arrays and set cleared flag:**
   - Empties `ActiveStatusEffects` (clearing each entry's `TravelledRegions` and `TravelledTargets`), empties
     `ActiveEmitters`, empties `ActiveEffectSounds`, and sets `bStatusEffectsCleared := true`.
8. **Update `LastPrimaryStatusEffect` and notify `OwnerTarget`:**
   - Computes `new_primary`: `None` when `ActiveStatusEffects` is empty (always true right after step 7; native still
     guards on `ActiveStatusEffects.Num() != 0`).
   - If `new_primary != LastPrimaryStatusEffect` (i.e., `LastPrimaryStatusEffect` was non-None): writes
     `LastPrimaryStatusEffect := None`, and if `OwnerTarget` (`IStatusEffectTarget`) is non-None, invokes
     `OwnerTarget.ReactToPrimaryStatusEffect(None)` (on `WillowPawn`, `WillowInteractiveObject`, `WillowVehicle`,
     `WillowPlayerController`, or `StatusEffectProxyActor`).

### 2.2 Presentation vs gameplay writes

- **Always gameplay state:** `OnDurationEnd` behaviors (step 4), `NotifySkillEvent(41)` (step 4), `ClearDenStats`
  (step 5), `OngoingEffects` reset to 7 zeroed entries (step 6), emptying `ActiveStatusEffects` / `ActiveEmitters` /
  `ActiveEffectSounds` and setting `bStatusEffectsCleared := true` (step 7), and clearing `LastPrimaryStatusEffect`
  plus calling `OwnerTarget.ReactToPrimaryStatusEffect(None)` (step 8).
- **Presentation:** Wwise AkEvent fade/stop in step 2 (`ActiveEffectSounds`) has no gameplay effect beyond removing
  the entries from `ActiveEffectSounds`. In step 1, `ActiveEmitters` holds emitter actors (`DestroyActor` / `TearOff`):
  in a headless combat world where no status-effect emitters are spawned, `ActiveEmitters` is empty.

### 2.3 Off preflight and commit contract

`ParityMode::Reference` is unchanged.

- **Preflight (write-free, load-free, dispatch-free):**
  1. Receiver resident (else `NotRead`) and a `StatusEffectsComponent` (else `VmError::Script`).
  2. Declared property kinds (`array_dim == 1` for scalars, else `VmError::Script`): `ActiveEmitters` (struct array),
     `ActiveEffectSounds` (struct array), `ActiveStatusEffects` (struct array), `OngoingEffects` (struct array),
     `LastPrimaryStatusEffect` (object), `bStatusEffectsCleared` (bool), `OwnerTarget` (interface).
  3. Dry-run `Heap::check_write_in` for `OngoingEffects`, `ActiveStatusEffects`, `ActiveEmitters`,
     `ActiveEffectSounds`, `bStatusEffectsCleared`, and `LastPrimaryStatusEffect`.
  4. **Emitters (`ActiveEmitters`):** if any `HitRegionEmitters` entry holds a non-None emitter actor, return typed
     `NotRead` ("StatusEffectsComponent.ClearAllStatusEffects: non-empty ActiveEmitters actor destroy/TearOff"), with
     no stand-in (hub ruling, decision `2026-12-04-13`; see section 6).
  5. **Audio (`ActiveEffectSounds`):** check eligibility only (write-free, zero logging in preflight). Under settled
     hub ruling `2026-12-04-13` (extending `2026-12-04-05`'s explicit Off headless presentation stand-in; see section
     6), when `ActiveEffectSounds` is non-empty and the headless presentation stand-in is off, return typed `NotRead`
     ("StatusEffectsComponent.ClearAllStatusEffects: ActiveEffectSounds audio stop"); when the stand-in is enabled,
     preflight passes without logging or clearing `ActiveEffectSounds` (both wait for commit step 1, after all later
     preflight checks succeed).
  6. **Status effects (`ActiveStatusEffects`):** for each entry:
     - Require `StatusEffectDefinition` non-None (`VmError::Script`) and resident (else `NotRead`), with
       `OnDurationEnd` (object array) and `StatusEffectType` (byte) declared.
     - If `OnDurationEnd` has any non-None behavior: require each behavior resident (else `NotRead`); run via
       `BehaviorBase.RunBehaviors` (or refuse `NotRead` if an element's behavior is unsupported).
     - Check `Owner` as `Pawn`, its `Controller` as `WillowPlayerController`, and `GetSkillManager()` (all resident if
       present, else `NotRead`); if a `SkillEffectManager` exists and `ActiveStatusEffects` is non-empty, preflight
       `NotifySkillEvent(41)` (section 1.4).
     - Check `Owner` for `WillowAIPawn`: if `Owner` is a `WillowAIPawn` and any entry has `StatusEffectType` in `1..6`
       and the pawn's den is non-None, return `NotRead` ("StatusEffectsComponent.ClearDenStats: AI den removal") until
       den stats are ported (den None is an exact no-op).
  7. **`LastPrimaryStatusEffect` and `OwnerTarget`:** if `LastPrimaryStatusEffect != None` and `OwnerTarget` is
     non-None, require `OwnerTarget` resident (else `NotRead`); `ReactToPrimaryStatusEffect(None)` body was not read
     in this pass, so return `NotRead` ("IStatusEffectTarget.ReactToPrimaryStatusEffect") when `LastPrimaryStatusEffect`
     is non-None and `OwnerTarget` is non-None (when `OwnerTarget` is None, clearing `LastPrimaryStatusEffect := None`
     succeeds cleanly).
- **Commit (once preflight passes):**
  1. **Audio teardown first (matching section 2.1 step 2, before `OnDurationEnd`):** if `ActiveEffectSounds` is
     non-empty (headless presentation stand-in enabled), skip Wwise AkEvent stop/fade, log the skip as a harness input
     under `2026-12-04-13`, and clear `ActiveEffectSounds`.
  2. Run `OnDurationEnd` behaviors and deduplicated `NotifySkillEvent(41)` per `ActiveStatusEffects` entry.
  3. Reset `OngoingEffects` to 7 zeroed `OngoingEffectInfo` entries.
  4. Empty `ActiveStatusEffects`, `ActiveEmitters`, and `ActiveEffectSounds`, and write `bStatusEffectsCleared := true`.
  5. If `LastPrimaryStatusEffect != None`, write `LastPrimaryStatusEffect := None`.

**Synthetic tests to write:**
- Empty component (`ActiveStatusEffects`, `ActiveEmitters`, `ActiveEffectSounds` empty, `LastPrimaryStatusEffect`
  None): resets `OngoingEffects` to length 7 (all zeroed) and sets `bStatusEffectsCleared := true`.
- Non-empty `ActiveStatusEffects` (no `OnDurationEnd` behaviors, no `SkillEffectManager`, no AI den, `OwnerTarget`
  None): clears `ActiveStatusEffects`, resets `OngoingEffects` to 7 zeroed structs, sets `bStatusEffectsCleared` true,
  and clears `LastPrimaryStatusEffect` to None.
- Non-empty `ActiveStatusEffects` with two entries of the same `StatusEffectType` and one of another on a player pawn
  with a `SkillEffectManager`: calls `NotifySkillEvent(41)` exactly once per unique `StatusEffectType` with
  `EventInstigator = None` and `EventRecipient = WPC`.
- Non-empty `ActiveStatusEffects` with `OnDurationEnd` behaviors: runs `BehaviorBase.RunBehaviors` with context
  `Owner` before emptying `ActiveStatusEffects`.
- Non-empty `ActiveEffectSounds` with the Off presentation stand-in enabled: follows the logged stand-in (skips Wwise
  stop/fade) and clears `ActiveEffectSounds` (and returns typed `NotRead` before writes when the stand-in is disabled).
- Non-empty `ActiveEmitters` (no stand-in) or non-None `LastPrimaryStatusEffect` with non-None `OwnerTarget`: returns
  typed `NotRead` before writing `bStatusEffectsCleared` or clearing arrays.

## 3. `WillowDialogManager.TriggerGroupEvent`

Extends [NATIVE_DIALOG.md](NATIVE_DIALOG.md) and resolves the live-manager boundary noted in
[NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md](NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md) section 1.

### 3.1 Exact C++ lookup, eligibility, state writes, and dispatch

`WillowDialogManager` does not override `TriggerGroupEvent` (it inherits `GearboxDialogManager.TriggerGroupEvent`
directly) and also inherits `GetEventData` (the pool allocator). Willow behavior enters through virtual overrides on
`WillowDialogEventTag`, `WillowDialogAct_*`, and `WillowDialogManager` talk hooks.

Exact sequence for `TriggerGroupEvent(Group, Tag, Instigator, Other, ObjectParameter, optional Reuse)`:

1. **Null and tag-validity gate (read-only, zero writes on refusal):**
   - If `self == None`, `Group == None`, `Tag == None`, or `Tag.IsValid()` returns `false`: returns `None`.
   - `GearboxDialogEventTag.IsValid()` always returns `true`.
   - `WillowDialogEventTag.IsValid()` (when `GEngine` and `GWorld` exist):
     - If `bOncePerSession` is set: fetches `WorldInfo.Game` as `WillowGameInfo` and searches its session played-tag
       string list for `Tag`'s full path name; if already present, returns `false`.
     - If `bMultiplayerOnly` is set: checks `WorldInfo.Game` player count; if `< 2`, returns `false`.
     - Otherwise returns `true`.
2. **Network-client gate (read-only):**
   - If `Tag.bSoundEffect` is `false` and `WorldInfo.NetMode == NM_Client (3)`: returns `None`. Standalone, listen
     server, and dedicated server pass.
3. **Group event lookup (`Group.FindEvent(Tag, bAllowDisabled = false, ...)`):**
   - Walks `Group.DialogEvents` from `0` to `DialogEvents.Num() - 1`.
   - For each entry with non-None `Tag`, enabled (`bEnabled` set), and `entry.Tag.Matches(Tag)` returning non-zero:
     - Binds `Group.SharedDialogEvent` to `1-based index = i + 1` (writing `SharedDialogEvent`'s `NodeID`, `Tag`,
       `bDisabled`, and output link).
     - **Important nuance:** if `Matches(Tag)` returns `2` (exact match), returns `Group.SharedDialogEvent`
       immediately; if it returns `1` (ancestor/parent match), keeps scanning so later matches overwrite (first
       eligible exact match wins; otherwise last eligible ancestor match wins; `TriggerGroupEvent` passes
       `bAllowDisabled = false`, whereas `src/dialog.cpp` selects the last enabled exact-path match with no ancestor
       fallback).
   - If no entry matches, returns `None` immediately (no pool or manager state written).
4. **Event-data allocation or reuse (`GetEventData`):**
   - If `Reuse != None`: writes `Reuse.EventInfo = (event_node, event_node.NodeID)`.
   - Otherwise (`Reuse == None`): scans `EventDataPool` in order for the first entry where `IsActive()` is `false`:
     - If found: calls `Reset()`, writes `EventInfo = (event_node, event_node.NodeID)`, and increments `UseCount`
       modulo 2^20 (`(UseCount + 1) & 1048575`).
     - If all pooled entries are active (or pool is empty): constructs a new instance of `self.EventDataClass`
       (`GearboxDialogEventData`), calls `Reset()`, writes `EventInfo`, and appends it to `EventDataPool`
       (`UseCount == 0`).
5. **Context binding (`SetAsCurrentEventContext` and fields):**
   - Writes `TheDialogManager.CurrentEventContext := event_data` (and if `event_data.LiveTalkAction` is the group's
     `SharedTalkAct`, rebinds `SharedTalkAct` to `LiveTalkActionDataID`).
   - Writes `event_data.Instigator := Instigator`, `event_data.Other := Other`,
     `event_data.ObjectParameter := ObjectParameter`, and `event_data.LastTalker := None`.
6. **Synchronous graph execution (`event_node.ActivateOutput(0)`):**
   - Walks the dialog node graph synchronously inside `TriggerGroupEvent` ([NATIVE_DIALOG.md](NATIVE_DIALOG.md)):
     - `Act_Chance` / `WillowDialogAct_RandomBranch` check `WorldInfo.TimeSeconds >= NextFireTime`, draw RNG, and
       write `NextFireTime` (and `RandomBranch` history).
     - `Act_Compare`, `Act_ObjectParameterSwitch`, `WillowDialogAct_MissionSwitch`, `Act_Trigger` route outputs.
     - `Act_Talk` selects a talker and calls `GearboxDialogComponent.Talk(act)`:
       - First checks engine audio device availability. **With no audio device, `Talk` returns immediately**: no
         `LiveTalkAction` is set, `event_data.IsActive()` stays `false`, no Wwise event is posted, `TalkStarted` does
         not run, and `bOncePerSession` is not recorded.
       - With an audio device, arbitrates priority against group and talker, sets `LiveTalkAction` /
         `LiveTalkActionDataID`, posts the Wwise `AkEvent`, runs the manager talk-started hook (recording
         `bOncePerSession` and `EchoActor`), and calls script `TalkStarted`.
7. **Return value:** returns `event_data` (whether active or inactive).

### 3.2 Off preflight and commit contract

`ParityMode::Reference` is unchanged.

- **Preflight (write-free, load-free, dispatch-free):**
  1. Receiver resident (else `NotRead`) and a `GearboxDialogManager` (else `VmError::Script`).
  2. If `Group == None` or `Tag == None`: return `None` immediately (exact no-op).
  3. Require `Group` and `Tag` resident (else `NotRead`), with `Group.DialogEvents` (struct array),
     `Group.SharedDialogEvent` (object), `Tag.bSoundEffect` (bool) declared (`array_dim == 1` for scalars, else
     `VmError::Script`). If `is_a(Tag, WillowDialogEventTag)`: validate `bOncePerSession` and `bMultiplayerOnly`
     (scalar bools).
  4. Evaluate `Tag.IsValid()` read-only:
     - If `bMultiplayerOnly` and `WorldInfo.Game` player count `< 2`: return `None` (exact no-op).
     - If `bOncePerSession`: check session played-tag list (if not wired in Off yet, return `NotRead`
       ("WillowDialogEventTag.IsValid: bOncePerSession session list") before any write).
  5. Check `WorldInfo.NetMode` if `bSoundEffect == false`: if `NM_Client (3)`, return `None` (exact no-op).
  6. Scan `Group.DialogEvents` read-only (requiring each non-None `entry.Tag` resident, else `NotRead`). If no
     enabled entry matches `Tag`: return `None` immediately (exact no-op, zero writes).
  7. When an enabled entry **does** match: executing step 3 through 6 mutates `SharedDialogEvent`, `EventDataPool`,
     `CurrentEventContext`, and dialog node cooldown/history state (`Act_Chance` / `RandomBranch` / `Talk`). Unless
     the full dialog graph runner (`ow-dialog` / port of `GearboxDialogNode.ActivateOutput`) is wired, return
     `NotPorted` ("WillowDialogManager.TriggerGroupEvent: dialog graph dispatch for matching event") **before**
     mutating `SharedDialogEvent` or `EventDataPool`!
     - **Important note for headless combat worlds:** links 3 and 14 already exit before reaching `TriggerGroupEvent`
       because `TheDialogManager == None` (decision `2026-12-04-11`), and even with a live manager, invalid tags or
       groups with no matching enabled event exit cleanly with `None` and zero writes under steps 1 to 6.

**Synthetic tests to write:**
- `Group == None` or `Tag == None`: returns `None`, zero writes.
- `WillowDialogEventTag` with `bMultiplayerOnly == true` and `NumPlayers == 1`: returns `None`, zero writes.
- Non-sound-effect tag with `WorldInfo.NetMode == NM_Client`: returns `None`, zero writes.
- Group with disabled matching entry or no matching entry: returns `None`, `SharedDialogEvent` and `EventDataPool`
  untouched.
- Group with an enabled matching entry: returns `NotPorted` before modifying `SharedDialogEvent`, `EventDataPool`, or
  `CurrentEventContext` (until dialog graph runner is ported); once ported, verify exact-match early exit vs last
  ancestor match, `EventDataPool` reuse + 20-bit `UseCount` wrap, and `CurrentEventContext` binding.

## 4. `WillowActionSkill` / `ActionSkillArchetype` completion and cooldown trigger

Resolves `NATIVE_SKILLS.md:329` ("waits for that action skill object to report the ability finished") and three open
items in [NATIVE_ACTION_SKILL.md](NATIVE_ACTION_SKILL.md) (section 5 open caller of `ActionSkillCooldownComplete`,
section 12a `CachedActionSkill == None` behavior, and section 12a reset of `bWantsToDeactivate`).

### 4.1 Complete native and script handoff (activation, completion, interruption, cooldown)

1. **Cooldown start (`StartActiveSkillCooldown`, script):**
   - `Skill.Activate` runs: (1) constraints check (if `Deactivated`, stops without calling delegate or starting
     cooldown); (2) `RegisterBehaviorConsumer` + `IntializeBehaviorProviderForConsumer` +
     `BeginNondeterministicProviderRegistration`; (3) `BuildSkillEffects` + `AdjustModifiers(0)` + `StartTime := now`
     (for Timed); (4) if `Definition.ActionSkillArchetype != None`, calls `WillowPawn.ActionSkillStarted(Definition)`
     (spawns `MyActionSkill` and runs `OnActionSkillStarted`; for Phaselock this runs `PhaseLockTarget` and
     `OnSelectedTarget`, activating `Skill_Phaselock_CooldownManager` to pause drain); (5)
     `Skill.NotifySkillEvent(0 = SkillActivated)`; (6) `SkillActivationActions`; (7) calls
     `OnSkillStateChanged(Self, true)`, which invokes `WillowPlayerController.ActionSkillCallback(skill, true)`.
   - `ActionSkillCallback(skill, true)` calls **`StartActiveSkillCooldown()`**, which checks
     `IsResourcePoolValid(SkillCooldownPool)` and calls `SkillCooldownPool.Data.RefillPercentage(1.0)` (refilling
     current value to max, e.g. 13 s for Maya), increments `STAT_PLAYER_ACTION_SKILL_USES`, and activates all
     `ActionAugment` tree skills.
   - **Drain start timing:**
     - Normal Phaselock lock: `Skill_Phaselock_CooldownManager` (PreAdd `-1` consumption) holds the refilled pool at
       max until `ReleaseTarget` fires `OnReleasedTarget` (deactivating the manager so drain runs at 1/s).
     - Early target kill (`InterruptPhaseLock`): releases target immediately (`OnReleasedTarget` starts drain now) and
       re-arms `EndSkill` to 1 s.
     - Fizzle (no target): `OnSelectedTarget` never ran; `Fizzled` timer (1 s) calls `ResetSkillCooldown` (pool
       current `:= 0`) and `ServerDeactivateSkill`.
     - Blocked target (`CanLiftTargetIf` false): `OnSelectedTarget` never ran; pool drains immediately at 1/s from
       cast.
2. **Normal completion and early interruption (`Skill.Deactivate`, script):**
   - Triggered by `LiftActionSkill.EndSkill` (`ServerDeactivateSkill`), `Fizzled`, `Behavior_DeactivateSkill`, or
     `Skill.Refresh` constraint failure (e.g., Maya downed or entering a vehicle).
   - `Skill.Deactivate` (when `SkillState != Deactivated`): fires `NotifySkillEvent(1 = SkillDeactivated)`, runs
     `SkillDeactivationActions`, removes modifiers (`AdjustModifiers(2)`), clears `SkillEffects`, sets
     `SkillState := Deactivated (0)`, calls `OnSkillStateChanged(Self, false)` (`ActionSkillCallback(skill, false)`
     deactivates `ActionAugment` skills and **does NOT touch `SkillCooldownPool`**), calls
     `WillowPawn.ActionSkillEnded()` (`EndActionSkill` calls `ActionSkill.TearOff()`, which runs `OnActionSkillEnded`,
     clears `MyActionSkill`, and sets `LifeSpan := 1.0`), removes vision mode, and calls
     `ForceUnregisterBehaviorConsumer(ConsumerHandle)`.
3. **Timed backstop expiry with `ActionSkillArchetype` (exact native `Skill.Refresh`):**
   - Called from `SkillEffectManager` per-frame refresh (`RefreshSkillsForInstigator` / manager tick) and
     `Skill.ForceRefresh`.
   - Early exits: returns immediately if `SkillState == Deactivated (0)` or `Definition == None`.
   - Evaluates `new_state = CalculateStateBasedOnConstraints(false)`.
   - If `Definition.DurationType != 0` (Timed):
     - If `now < StartTime` and `Definition.bDoNotShiftPastCurrentTime`: pulls `StartTime := now`.
     - Computes `effective_duration = max(Duration, 0.0)`.
     - If `StartTime + effective_duration <= now`:
       - **Without `ActionSkillArchetype`:** sets `new_state := Deactivated (0)`.
       - **With `ActionSkillArchetype != None`:**
         1. If `Skill.CachedActionSkill == None`: casts `SkillInstigator` to `WillowPlayerController` (logging a cast
            failure if not), reads `Controller.Pawn`, casts to `WillowPawn`, and caches `WillowPawn.MyActionSkill` in
            `Skill.CachedActionSkill`.
         2. **Correction to `NATIVE_ACTION_SKILL.md` section 12a:** if `Skill.CachedActionSkill` is **still `None`**,
            `Skill.Refresh` **skips expiry** (`new_state` stays at the constraint-computed state; it does **not**
            expire to `Deactivated`!).
         3. Otherwise (`Skill.CachedActionSkill != None`):
            - If `Skill.bWantsToDeactivate` is `false`: calls script
              `CachedActionSkill.OnActionSkillWantsToDeactivate()` (sets `ActionSkill.bWantsDeactivate := true` and
              calls `ClientActionSkillWantsToDeactivate()`), and sets `Skill.bWantsToDeactivate := true`.
            - Calls script `CachedActionSkill.IsDeactivateBlocked()` (returns `ActionSkill.bBlockDeactivate`, default
              `false`).
            - If `true` (blocked): skips expiry (keeps `new_state`, retries next tick;
              `OnActionSkillWantsToDeactivate` is not called again).
            - If `false` (not blocked): clears `Skill.CachedActionSkill := None` and sets `new_state := Deactivated`.
   - If `new_state != SkillState`: dispatches script `Skill.Deactivate` (`0`), `Skill.Resume` (`1`), or `Skill.Pause`
     (`2`).
   - **Why `Skill.bWantsToDeactivate` is never reset (`NATIVE_ACTION_SKILL.md` section 12a, Open):** `Skill.Refresh`
     never clears `bWantsToDeactivate` because `SkillEffectManager.ActivateSkill` constructs a brand-new `Skill`
     instance via `New(...)` on every cast, initialized with `bWantsToDeactivate = false` and
     `CachedActionSkill = None`.
4. **Native caller of `WillowPlayerController.ActionSkillCooldownComplete` (resolved open item):**
   - Called from **`WillowHUDGFxMovie.UpdateActionSkill`** (HUD tick), NOT from the resource pool itself!
   - Trigger condition: `SkillCooldownPool` is valid, HUD cooldown display is active, pool current or max changed by
     `> 1e-8` since the last HUD sample, the previous HUD sample was non-negative (`>= 0.0`), the new current value
     satisfies `abs(current) < 1e-8`, and the HUD pawn's `Controller` is a `WillowPlayerController`.
   - Actions: calls script `WillowPlayerController.ActionSkillCooldownComplete()` (plays
     `PlayerClass.ActionSkillAvailableAkEvent` when the action skill's tree grade `> 0`) and raises the rate-limited
     `ActiveAbilityReady` cue.
   - **Headless Off consequence:** `ActionSkillCooldownComplete` is strictly a HUD audio cue with zero gameplay writes;
     readiness is purely `SkillCooldownPool.CurrentValue <= 0.0`.

### 4.2 Off preflight and commit contract for `Skill.Refresh` / `Skill.ForceRefresh`

`ParityMode::Reference` is unchanged.

- **Preflight (write-free, load-free, dispatch-free):**
  1. Receiver resident (else `NotRead`) and a `Skill` (else `VmError::Script`).
  2. Scalar declarations (`array_dim == 1`, else `VmError::Script`): `SkillState` (byte), `Definition` (object),
     `StartTime` (float, finite), `Duration` (float attribute, finite), `NextContextUpdateTime` (float, finite),
     `bForceRefreshModifiersNextTick` (bool), `bWantsToDeactivate` (bool), `SkillInstigator` (object),
     `CachedActionSkill` (object).
  3. If `SkillState == Deactivated (0)` or `Definition == None`: return immediately (exact no-op).
  4. Require `Definition` and `WorldInfo` resident (else `NotRead`), `WorldInfo.TimeSeconds` finite float, and
     `Definition` scalar fields `DurationType` (byte), `bDoNotShiftPastCurrentTime` (bool), `bAutoUpdateContexts`
     (bool), `SkillEffectUpdateIterval` (float, finite), `ActionSkillArchetype` (object) declared.
  5. When timed expiry is reached with `ActionSkillArchetype != None`:
     - If `CachedActionSkill == None`: require `SkillInstigator` (if non-None) resident, `Pawn` (if non-None)
       resident, and `MyActionSkill` declared scalar object (`array_dim == 1`).
     - If `CachedActionSkill` resolves non-None: require it resident (else `NotRead`) and dry-run
       `Heap::check_write_in` on `CachedActionSkill` and `bWantsToDeactivate` before dispatching script
       `OnActionSkillWantsToDeactivate` / `IsDeactivateBlocked`.
  6. Dry-run `Heap::check_write_in` for `StartTime`, `bForceRefreshModifiersNextTick`, and `NextContextUpdateTime`
     before mutating the skill.
- **Commit:** follow section 4.1 step 3 exactly, including the `CachedActionSkill == None` skip (no timer-driven
  expiration when no action skill actor exists).

**Synthetic tests to write:**
- Timed skill without `ActionSkillArchetype`: expires to `Deactivated` when `StartTime + max(Duration, 0) <= now`,
  invoking `Skill.Deactivate`.
- Timed skill with `ActionSkillArchetype != None` and `MyActionSkill == None`: does NOT expire to `Deactivated` on
  the timer alone (stays in constraint state).
- Timed skill with `ActionSkillArchetype != None` and `MyActionSkill` with `bBlockDeactivate == true`: first expired
  tick caches `CachedActionSkill`, calls `OnActionSkillWantsToDeactivate` once, sets `bWantsToDeactivate := true`,
  and stays active; second expired tick does NOT re-call `OnActionSkillWantsToDeactivate` and remains active while
  blocked; once `bBlockDeactivate` clears to `false`, clears `CachedActionSkill := None` and calls `Skill.Deactivate`.
- `bDoNotShiftPastCurrentTime == true` when `now < StartTime`: pulls `StartTime` back to `now`.
- `ActionSkillCallback(skill, true)` refills `SkillCooldownPool` via `RefillPercentage(1.0)`;
  `ActionSkillCallback(skill, false)` deactivates `ActionAugment` skills without touching `SkillCooldownPool`.

## 5. Live bl-sdk confirmation checks (for a future real-game session)

No real-game session was run. To move these rules from `UNVERIFIED` to confirmed in a future session:

1. **Deferred skill activation:** trigger a kill skill via `NotifySkillEvent(11)` while hooking `DeferActivateSkill`
   and `ActivateSkill`; confirm `bAllowSkillActivation` is `false` during the loop, FIFO drain order, and empty
   delegate on the drained `ActivateSkill` call.
2. **Non-empty `ClearAllStatusEffects`:** ignite and shock a pawn, then call `ClearAllStatusEffects(false)` and
   `(true)`; confirm `OnDurationEnd` runs, `NotifySkillEvent(41)` fires once per unique type (and specifically check
   whether `EventInstigator` is `None` or the owning `WillowPlayerController` and whether any `StatusEffectTypeEnd`
   behavior fires), `OngoingEffects` resets to 7 zeroed entries, `bStatusEffectsCleared` becomes `true`, and
   `LastPrimaryStatusEffect` becomes `None`.
3. **`TriggerGroupEvent`:** call `WillowDialogManager.TriggerGroupEvent` with an invalid `bOncePerSession` /
   `bMultiplayerOnly` tag and with an unmatched tag; confirm `None` return and zero `EventDataPool` changes; then call
   with a matched tag and verify `SharedDialogEvent`, `CurrentEventContext`, and `UseCount` increment.
4. **`ActionSkillArchetype` expiry and `ActionSkillCooldownComplete`:** temporarily set `ActionSkill.bBlockDeactivate`
   true past `Duration` on a test timed action skill; confirm `OnActionSkillWantsToDeactivate` runs once and
   deactivation waits until `bBlockDeactivate` clears; confirm `ActionSkillCooldownComplete` fires on the HUD frame
   when `SkillCooldownPool` hits 0.

## 6. Hub ruling and open items

- **Hub ruling (2026-12-04, decision `2026-12-04-13`):** approved (`ParityMode::Off` only, `ParityMode::Reference`
  unchanged, UNVERIFIED in game): for `StatusEffectsComponent.ClearAllStatusEffects`, skip Wwise AkEvent stop/fade for
  non-empty `ActiveEffectSounds`, log the skip as a harness input under decision `2026-12-04-05`, and still empty
  `ActiveEffectSounds`; keep non-empty `ActiveEmitters` as typed `NotRead` with no stand-in until emitter actor
  teardown is ported.
- **Remaining unread items (kept `NotRead` in Off):**
  - The float field on `WillowPlayerController` written with `overkill = max(0.0, FinalDamage - PreviousHealth)`
    inside `Skill.NotifySkillEvent` when `Pipeline != None` (located past `DynamicFlagDefLookup` `MapProperty`).
  - `IStatusEffectTarget.ReactToPrimaryStatusEffect(None)` body when `LastPrimaryStatusEffect` transitions from
    non-None to None with a non-None `OwnerTarget`.
  - `WillowAIPawn` den-stat removal (`RemoveDenStat` when an AI pawn has a live den object).
  - `WillowDialogEventTag.IsValid` session played-tag list lookup when `bOncePerSession` is set, and the full dialog
    graph node runner inside `TriggerGroupEvent` when an enabled event matches.
