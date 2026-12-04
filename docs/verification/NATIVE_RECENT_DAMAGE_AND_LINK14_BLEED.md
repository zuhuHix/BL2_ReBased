# `RecordRecentDamage`, `RecentDamageTracker`, and the unread natives of links 13 and 14 (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon). Lane ANALYST-RECENT-DAMAGE-AND-LINK14-BLEED (decision 2026-12-04-NNN), the
analyst half of the clean room: **another lane implements this note.** Raw output stays under ignored
`local/analysis/rdl14/`. This note is in our own words: no decompiler output, pseudo-code, addresses, offsets or
listing structure. **Every rule here is UNVERIFIED in the running game.**

**Why.** Two bounded blockers on the combat slice:
1. NATIVE_DAMAGE_DEATH.md section 6 left `RecentDamageTracker`'s shield-side fields unnamed, so shield absorption in Off
   conservatively refuses every positive non-depleting shield hit at the tracker step (`#822`), while `hit.rs` only
   updates fields when present and logs.
2. Link 13 (`go_down`, past `AddAttributeModifier` in `injured.BeginState`) and link 14 (`bleed_out_respawn`:
   `bleed:50` -> death sequence -> ragdoll -> death camera -> respawn -> fee dialog) still meet natives left unread or
   unresolved in NATIVE_GO_DOWN_PATH.md, NATIVE_RESPAWN_STATIONS.md and NATIVE_DOWN_TIMERS.md.

## 1. Evidence

- **bl-sdk live reads:** none. No session was granted.
- **The script** (`research/script_disasm.py` and cooked package export tables): `Pawn.TakeDamage`,
  `WillowPawn.TakeDamage`, `Engine.DamageTypeDefinition.RecordRecentDamage` (exact parameter list; no subclass
  override in `WillowGame.upk`), `StatusEffectsComponent.SetEnabled`, `WillowPlayerController.ForceKillSkillsOff`,
  `WillowPlayerController.WillowClientPlayCameraAnim` and `WillowClientStopCameraAnim`, and the full injured, bleed,
  death-camera, resurrection and respawn-dialog script chain across `WillowPawn`, `WillowPlayerPawn`,
  `WillowPlayerController` and `WillowGameInfo`.
- **The natives:** Ghidra 12.1.4, headless and read-only, under `tools/ue_lock.ps1`. Read:
  - `Engine.DamageTypeDefinition.RecordRecentDamage` (exec and body), the shield-absorption stage of
    `WillowDamagePipeline.AdjustDamage` that calls it directly, and `Controller.NotifyRecentDamage` across
    `Controller`, `WillowMind` and `WillowPlayerController`;
  - `StatusEffectsComponent.ClearAllStatusEffects` (exec, body, `ClearDenStats` call, array-clearing helpers),
    `WillowPlayerController.ClearPostProcessOverlayQueue` (exec, body, array-removal helper), `Actor.SetCollision`,
    `Actor.SetLocation`, `WillowPlayerController.NoFailSetPawnLocation`, `Actor.SetRotation` (and the shared far-move
    and move routines they call), `Controller.IsUsingVehicleEx`, and the four `Skill.NotifySkillEvent` handlers for
    events 30, 34, 38 and 39;
  - class virtual tables resolved through the registration-to-constructor chain (docs/NATIVE_ANALYSIS.md) for
    `Controller`, `WillowMind`, `WillowPlayerController`, `Pawn`, `WillowPawn`, `WillowPlayerPawn`, `WillowGameInfo`
    and `StatusEffectsComponent`: `Pawn.GetAVehicle` (the slot `IsUsingVehicleEx` calls), `Pawn.TermRagdoll`,
    `WillowPawn.StopSounds`, `WillowPlayerController.PlayCameraAnim` and `StopCameraAnim`,
    `Controller.IsLocalController` and `PlayerController.IsLocalController`, `WillowGameInfo.ResetAI`,
    `WillowPlayerPawn.MarkDLEsForUpdate`, `WillowPawn.RefreshPawnGearLikenessComponents` (all three virtuals), and
    `Actor.SetHidden`.
- **Field places:** `tools/ghidra/class_layout.py` confirmed:
  - `Engine.DamageTypeDefinition.RecentDamageTracker` (`TotalDamage`, `HealthDamage`, `ShieldDamage`),
    `Pawn.RecentDamage`;
  - `Engine.DamagePipeline.DamageEventSummary` (`ShieldReduction`, `DamageSeverityPercent`, `DamageDealtToShields`,
    `FinalDamage`) and `WillowDamagePipeline` (`WillowDamageTypeDef`, `DamageInstigator`, `HitLocation`, `DamageSource`,
    `DamagedActor`, `DamagedPawn`, `DamageableInt`, `ResistDamageReductionThreshold`);
  - `WillowGame.StatusEffectsComponent` (`ActiveStatusEffects`, `LastPrimaryStatusEffect`, `bStatusEffectsCleared`,
    `ActiveEmitters`, `ActiveEffectSounds`, `OngoingEffects`);
  - `WillowPlayerController.PostProcessOverlayInfo` (exact element size matching `ClearPostProcessOverlayQueue`'s array
    removal on `PostProcessOverlayList`);
  - `Engine.Pawn` (`Mesh`, `CylinderComponent`, `PreRagdollCollisionComponent`), `Engine.Actor` (`bStatic`, `bHidden`,
    `bDeleteMe`, `bIgnoreEncroachers`, `bNetDirty`, `bMovable`, `bCollideWhenPlacing`, `bCollideActors`,
    `bCollideWorld`, `bCollideComplex`, `bBlockActors`, `bNoEncroachCheck`, `bCollideAsEncroacher`, `bJustTeleported`,
    `bAlwaysEncroachCheck`, `Attached`, `RelativeLocation`), and `WillowPawn` (`HolsteredWeaponSlotUsed`,
    `CurrentNumOfHolsteredWeaponSlots`, `HolsteredWeaponDisplaySlots[3]`, `HolsteredWeaponSlots[3]`).
  - `WillowPlayerController`'s camera-animation player pointer (used by `PlayCameraAnim` and `StopCameraAnim`) stays
    placed by fit as `CameraAnimPlayer` (`class_layout.py` stops on `WillowPlayerController`'s `DynamicFlagDefLookup`
    map property).

## 2. `DamageTypeDefinition.RecordRecentDamage` and `RecentDamageTracker`

### 2.1 Exact struct layout and signature

- **Struct `Engine.DamageTypeDefinition.RecentDamageTracker`** (three float fields, in order; no other fields):
  1. `TotalDamage` (`FloatProperty`);
  2. `HealthDamage` (`FloatProperty`);
  3. `ShieldDamage` (`FloatProperty`).
- **On `Engine.Pawn`:** `RecentDamage` (`StructProperty` of `Engine.DamageTypeDefinition.RecentDamageTracker`).
- **One native declaration:** `Engine.DamageTypeDefinition.RecordRecentDamage` (no subclass override exists in
  `WillowGame.upk`). Five parameters, in order:
  0. `out RecentDamage` (`StructProperty`, `RecentDamageTracker`);
  1. `Damage` (`FloatProperty`);
  2. `DamageInstigator` (`ObjectProperty`, `Controller`);
  3. `DamageTypeDefinition` (`ObjectProperty`, `DamageTypeDefinition`);
  4. `optional bWasShieldDamage` (`BoolProperty`, defaults to false when omitted).

### 2.2 What the native does

1. `RecentDamage.TotalDamage` := `RecentDamage.TotalDamage + Damage` (single-precision float addition).
2. If `bWasShieldDamage` is true: `RecentDamage.ShieldDamage` := `RecentDamage.ShieldDamage + Damage`.
3. Otherwise: `RecentDamage.HealthDamage` := `RecentDamage.HealthDamage + Damage`.
4. `DamageInstigator` and `DamageTypeDefinition` are never read, dereferenced or written by `RecordRecentDamage`.
5. Returns nothing.

### 2.3 How `WillowDamagePipeline.AdjustDamage`'s shield stage calls it

Inside `WillowDamagePipeline`'s shield-absorption stage (NATIVE_DAMAGE_DEATH.md section 1, stage 10):
- When the victim has a valid `DamagedPawn` and `DamageableInt`, positive shield strength `S_before`, shields are not
  penetrated, and the clamped absorbed damage `dealt = S_before - S_after` is strictly positive (`S_after < S_before`):
  1. `DamageSummary.DamageSeverityPercent` := `dealt / max_shield` (where `max_shield` comes from `DamageableInt`'s
     maximum-shield virtual);
  2. **when `WillowDamageTypeDef` is non-None:** calls `RecordRecentDamage`'s body directly on
     `DamagedPawn.RecentDamage` with `(dealt, DamageInstigator, WillowDamageTypeDef, bWasShieldDamage = true)`, adding
     `dealt` to `DamagedPawn.RecentDamage.TotalDamage` and `DamagedPawn.RecentDamage.ShieldDamage` (when
     `WillowDamageTypeDef` is None, `DamagedPawn.RecentDamage` is not touched);
  3. **when `DamageInstigator` is non-None:** calls `Controller.NotifyRecentDamage(dealt, DamagedActor,
     WillowDamageTypeDef, HitLocation, Flags = 0)` on `DamageInstigator`. Earlier in the same stage, when
     `WillowDamageTypeDef` and `DamageInstigator` are both non-None and the combined shield surface-and-pawn multiplier
     is strictly below `ResistDamageReductionThreshold`, it also calls `NotifyRecentDamage(0, DamagedActor,
     WillowDamageTypeDef, HitLocation, Flags = 4)` (the resist feedback flag).
- **`Controller.NotifyRecentDamage` across controller classes:**
  - `Controller` (base): empty no-op;
  - `WillowMind`: checks the mind's player-master link; if a master controller is set, forwards `NotifyRecentDamage` to
    it, otherwise does nothing (for an ordinary AI enemy attacking Maya with no player master, this is a no-op);
  - `WillowPlayerController` (outlined): looks up the local HUD / floating damage-number feedback and submits a visual
    damage indicator (no gameplay stat writes seen in the start, not read to the end; stays `NotRead` unless the hub
    approves a presentation stand-in).

## 3. Proposed Off answers for `RecordRecentDamage` and shield-stage tracking

### 3.1 `Engine.DamageTypeDefinition.RecordRecentDamage`

Bind in Off (first-wins; Reference keeps `hit.rs`'s existing behavior unchanged).

**Preflight** (write-free and load-free, before any write):
- argument 0 (`out RecentDamage`) must be present, declared `out`, and hold a `Value::Struct` whose struct layout
  declares `TotalDamage`, `HealthDamage` and `ShieldDamage` as `PropKind::Float` with stored `Value::Float` fields,
  else `VmError::Script`;
- argument 1 (`Damage`) must be a `Value::Float` (else `VmError::Script`);
- argument 4 (`optional bWasShieldDamage`): omitted (`!c.has(4)` or `c.arg_count() <= 4`, arriving as `Value::None`)
  counts as `false`; otherwise must be `Value::Bool`, else `VmError::Script`;
- arguments 2 and 3 are ignored (do not load them);
- build the updated `Value::Struct` with `TotalDamage += Damage` (f32) and either `ShieldDamage += Damage` (when
  `bWasShieldDamage`) or `HealthDamage += Damage` (when false), and dry-run the out write with
  `NativeCall::check_set_out(0, &updated)` (which uses `Heap::check_write_in` for aliased properties); any failure is
  `VmError::Script`.

**Commit:** `c.set_out(0, updated)?`; return `Value::None`.

### 3.2 Shield-stage `RecentDamage` commit in `WillowDamagePipeline.AdjustDamage`

Replaces `#822`'s conservative `TRACKER` refusal on positive non-depleting shield hits in Off:
- **Preflight** (write-free and load-free, before any shield-stage write):
  - `DamagedPawn` must be resident (not an unloaded stand-in, failed load or short-slot object), else a typed `NotRead`,
    never loaded;
  - when `WillowDamageTypeDef` is non-None and `dealt > 0`: `DamagedPawn` declares `RecentDamage` as a struct
    (`PropKind::Struct`) whose layout declares `TotalDamage`, `HealthDamage` and `ShieldDamage` as `PropKind::Float`
    with stored `Value::Float` fields (else `VmError::Script`); dry-run writing the updated `RecentDamage` struct
    through `Heap::check_write_in` before committing any shield-stage mutation (else `VmError::Script`);
  - for `Controller.NotifyRecentDamage` (both the resist-flag call and the post-absorption call):
    - `DamageInstigator` None: nothing to call;
    - `DamageInstigator` not resident: typed `NotRead`, never loaded;
    - `DamageInstigator` is a `WillowMind`: check its player-master field (resident / declared object, else
      `VmError::Script` or `NotRead`); when None (ordinary AI enemy swinging at Maya), no-op; when set to a
      `WillowPlayerController`, falls through to the player-controller case;
    - `DamageInstigator` is a `Controller` (not a `PlayerController` or `WillowMind`): no-op;
    - `DamageInstigator` is a `WillowPlayerController` (or subclass): typed `NotRead`, "WillowPlayerController
      NotifyRecentDamage: the HUD damage feedback" (unless a hub ruling grants a presentation stand-in).
- **Commit:** update `DamagedPawn.RecentDamage` (`TotalDamage += dealt`, `ShieldDamage += dealt`) alongside
  `DamageSummary.DamageSeverityPercent`, `DamageDealtToShields`, `ShieldReduction`, `FinalDamage` and the shield pool
  write. Any escaping `NotYet` after the first committed write carries the partial-writes prefix with kind and record
  preserved.

## 4. Link 13 past `AddAttributeModifier` and Link 14 (`bleed_out_respawn`): full path map

Already read elsewhere and not re-read here: `AttributeDefinitionBase.ResolveContext` (NATIVE_RESOLVE_CONTEXT.md),
`AddAttributeModifier` (NATIVE_ADD_ATTRIBUTE_MODIFIER.md), `RemoveAttributeModifier` (NATIVE_ATTRIBUTES.md),
`AIComponent.ForceRemoveTarget` (NATIVE_AI_MELEE.md), `Actor.DynamicActors` (NATIVE_ENGINE_CORE.md),
`WillowPlayerController.PlayUIAkEvent` (NATIVE_CONTROLLER_HELPERS.md), `Actor.PlayAkEvent`
(NATIVE_LINK6_AFTER_TAKE.md), `SpecialMoveComponent.Play` / `GetAnimLength` / `Pawn.SetAnchor` /
`EnableProtectionTimer` (NATIVE_DOWN_TIMERS.md), `WillowDialogGlobalsDefinition.TriggerTemplateEvent` /
`StaticTriggerTemplateEvent` (NATIVE_DIALOG.md), `WillowEffectCoordinator.HasEffect` / `PopEffect`
(NATIVE_RESPAWN_STATIONS.md), and `Actor.Trace` (NATIVE_ACTOR_TRACE.md).

**Link 13 tail** (in `WillowPawn.injured.BeginState` past `ApplyAttributeEffects`, then
`WillowPlayerPawn.injured.BeginState`):
1. `BehaviorBase.RunBehaviors` on `InjuredBehaviors` (bound);
2. `SpecialMoveComponent.Play` (on `SMComponent`, skipped when `SMComponent` is None; read in NATIVE_DOWN_TIMERS.md);
3. `Pawn.IsLocallyControlled` (bound);
4. `WillowPawn.ClearEnemyTargetQueues`: runs `Actor.DynamicActors(class'WillowMind', Mind)` (read in
   NATIVE_ENGINE_CORE.md) and calls `Mind.AIComponent.ForceRemoveTarget(Self)` (read in NATIVE_AI_MELEE.md, unbound in
   combat world);
5. `WillowPlayerPawn.SetupPlayerInjuredState` -> `SetupInjuredState` -> `WillowPlayerController.PlayUIAkEvent` (audio);
6. `UpdateInputContext` (bound), `Actor.SetTimer` (bound), `ForceKillSkillsOff` (script -> `UpdateKillSkills(false)`);
7. when `Role == ROLE_Authority` and `StatusEffectComp` is non-None: `StatusEffectsComponent.SetEnabled(false)` (script:
   sets `bEnabled := false`), then **`StatusEffectsComponent.ClearAllStatusEffects(true)`** (section 5.1);
8. when `GetDialogGlobals()` is non-None: `GearboxDialogComponent.TriggerEvent` (when `DialogComponent` non-None) and
   `WillowDialogGlobalsDefinition.TriggerTemplateEvent` (NATIVE_DIALOG.md);
9. `HasActiveDuel` (bound).

**Link 14** (`bleed:50` in `crates/ow-combat/src/run.rs` `bleed_frame`, in order):
1. `SwitchToSidearm`: `SetupInjuredInteraction` (`Actor.Spawn` of `PawnInteractionProxy`), then
   `WillowClientPlayCameraAnim` -> **`WillowPlayerController.PlayCameraAnim`** (section 5.4);
2. `injured.Tick` until bleed-out completes: `SpecialMoveComponent.IsPlaying` / `Play`,
   `WillowLeviathanService.RecordCharacterKilledEventForPlayer` (bound to no-op under hub ruling R3), then
   `StartInjuredDeathSequence`:
   - `MissionTracker.NotifyPawnDied` (bound), `SkillEffectManager.NotifySkillEvent` (**event 39**, section 5.2);
   - `GetInjuredDeadCameraView` (`SkeletalMeshComponent.GetBoneLocation` when `Mesh` non-None), `TraceCameraLocation`
     (`Actor.Trace`, needs collision layer or hub stand-in for camera traces in the headless combat world);
   - `SetCanTarget(false)` (bound), `GearboxDialogComponent.StopTalking` (bound), **`WillowPawn.StopSounds`** (section
     5.6), `Actor.PlayAkEvent` (audio);
   - `WillowClientStopCameraAnim` -> **`WillowPlayerController.StopCameraAnim`** (section 5.4), `UpdateInputContext`
     (bound), **`WillowPlayerController.ClearPostProcessOverlayQueue(-1)`** (section 5.3), `ClearInjuredState(true)`
     (**`Actor.SetRotation`** section 5.11, `ClearPostProcessOverlayQueue(-1)`, `PlayUIAkEvent`), and
     `WillowDialogGlobalsDefinition.StaticTriggerTemplateEvent` (NATIVE_DIALOG.md);
3. `InjuredDeathAnimDone` -> `InjuredDeadInitRagdoll`: when `Mesh` is non-None sets RB channels;
   `WillowPlayerPawn.InitRagdoll` (bound), then **`Actor.SetCollision(bCollideActors, false, bIgnoreEncroachers)`**
   (section 5.7);
4. `CalcInjuredDeadCamera`: `GetInjuredDeadCameraValues`, `TraceCameraLocation` (`Actor.Trace`),
   `WillowEffectCoordinator.PushEffect` (skipped when `TheEffectsCoordinator` is None), `SetShadowCasting(false)`
   (bound), then `EndInjuredDeadCamera` -> `InjuredRespawn` (`BehaviorBase.RunBehaviors`,
   `SkillEffectManager.NotifySkillEvent` **event 34**, section 5.2, then `HandlePlayerDeathResurrection`);
5. `HandlePlayerDeathResurrection`: **`WillowGameInfo.ResetAI`** (section 5.12), then `ResurrectPlayer`:
   - `WorldInfo.AllControllers` (bound), **`Controller.IsUsingVehicleEx(true, Vehicle)`** (section 5.8),
     `Actor.AllActors` (bound), `HasEffect`/`PopEffect` (skipped when `TheEffectsCoordinator` is None);
   - `ResurrectAtLocation`: `Pawn.IsInjured`/`IsDead` (bound), `RecordCharacterRevivedEventForPlayer` (bound no-op),
     `GoFromInjuredToHealthy` (restores health/shield, `ClearPlayerInjuredState` -> `ClearInjuredState` +
     `StatusEffectComp.SetEnabled(true)`, `GotoState('')` -> `injured.EndState` -> `RemoveAttributeEffects` +
     `NotifySkillEvent` **event 38**, section 5.2);
   - **`Actor.SetLocation`** (section 5.10), fallback **`WillowPlayerController.NoFailSetPawnLocation`** (section 5.10),
     `Actor.SetPhysics` (bound), **`Actor.SetRotation`** on controller and pawn (section 5.11), `Pawn.SetAnchor` (when
     spot is a `NavigationPoint`, NATIVE_DOWN_TIMERS.md);
   - `NotifyTeleported`: `RezGear`/`AwaitingRespawnSetFirstPerson` (**`Actor.SetHidden`**, section 5.15),
     `InjuredDeadTermRagdoll` (**`Pawn.TermRagdoll`**, section 5.9, and **`Actor.SetCollision`** back to
     `bBlockActors = true`, section 5.7), `Actor.SetTimer(2.0, false, 'ShowRespawnDialog')`,
     **`WillowPlayerPawn.MarkDLEsForUpdate`** (section 5.13), **`WillowPawn.RefreshPawnGearLikenessComponents`**
     (section 5.14), and `ClearEnemyTargetQueues`;
6. `ShowRespawnDialog`: `GetCurrencyOnHand`, `EvaluateInitializationData`, `AddCurrencyOnHand` (all bound), then
   `ClientShowRespawnDialog` (skipped when `myHUD` is None).

## 5. Newly read natives on links 13 and 14, with Off answers

Every Off answer below keeps `ParityMode::Reference` unchanged, checks receiver/argument residency without loading
(unloaded object -> typed `NotRead`), checks declared property kinds and stored value kinds (`VmError::Script` on
mismatch), and dry-runs all struct/property writes via `Heap::check_write_in` before the first write so a preflight
refusal never mutates state or adds the partial-writes prefix.

### 5.1 `StatusEffectsComponent.ClearAllStatusEffects(optional bool bInstant)`

Replaces NATIVE_GO_DOWN_PATH.md section 3.3's outline for the empty-component path.

**What it does, in order:**
1. Walks `ActiveEmitters`: for each entry, either raises a stop event or destroys each non-None emitter depending on
   `bInstant` and emitter class.
2. Copies `ActiveEffectSounds` and calls the component's per-type sound-removal virtual for each entry.
3. If the component's `Owner` is a `Pawn` whose `Controller` is a `WillowPlayerController`, calls `GetSkillManager()`
   on that controller (only used inside the next loop, though the call itself runs first).
4. Walks `ActiveStatusEffects` (removing active effects and notifying the skill manager).
5. Calls `ClearDenStats()` (NATIVE_LINKS_5_13_14_TAIL.md section 4: no-op when `ActiveStatusEffects` is empty).
6. Clears `OngoingEffects` and refills it with **7 zeroed `OngoingEffectInfo` structs**.
7. Empties `ActiveStatusEffects`, `ActiveEmitters` and `ActiveEffectSounds`.
8. Sets `bStatusEffectsCleared` := true.
9. Computes the new primary status effect from the last entry of `ActiveStatusEffects` (None when empty). Only if that
   differs from `LastPrimaryStatusEffect`: updates `LastPrimaryStatusEffect` and notifies `OwnerTarget`.

**Proposed Off answer:**
- **Preflight:** component resident; declares `ActiveEmitters`, `ActiveEffectSounds`, `ActiveStatusEffects`,
  `OngoingEffects` (array of structs), `bStatusEffectsCleared` (bool) and `LastPrimaryStatusEffect` (object), else
  `VmError::Script`. If any of `ActiveEmitters`, `ActiveEffectSounds` or `ActiveStatusEffects` is non-empty, or if
  `LastPrimaryStatusEffect` is non-None: typed `NotRead`, "StatusEffectsComponent.ClearAllStatusEffects: non-empty
  status effects or active emitters". Check `Owner`: if it is a resident `Pawn` with a resident `WillowPlayerController`
  whose world already has a resident `GlobalSkillManager` (or no `WillowPlayerController`), proceed; if `Owner` or its
  controller is unloaded, typed `NotRead`; if `GetSkillManager()` would lazily create a manager, delegate to the bound
  `WillowPlayerController.GetSkillManager` (if `GetSkillManager` stops with `NotYet`, nothing has been written yet).
  Dry-run writing 7 zeroed `OngoingEffectInfo` structs to `OngoingEffects` and `true` to `bStatusEffectsCleared` via
  `Heap::check_write_in`.
- **Commit:** call `WillowPlayerController.GetSkillManager` if applicable (discarding result), write 7 zeroed
  `OngoingEffectInfo` structs into `OngoingEffects`, and write `bStatusEffectsCleared := true`.

### 5.2 `Skill.NotifySkillEvent` events 30, 34, 38 and 39

Read from `Skill.NotifySkillEvent`'s switch table (completing NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md section 5 for
every `NotifySkillEvent` call on links 13 and 14). Each has the exact same shape as event 37 (`OnDownStateBegin`): fires
one behavior event on the skill's consumer with `SkillInstigator` as the single parameter:
- **30:** `OnPlayerRecoveredFromDownState` (`injured.Tick` second wind);
- **34:** `OnPlayerResurrected` (`InjuredRespawn`);
- **38:** `OnDownStateEnd` (`injured.EndState`);
- **39:** `OnBledOut` (`StartInjuredDeathSequence`).

**Proposed Off answer:** add events 30, 34, 38 and 39 to the read-handler set in `SkillEffectManager.NotifySkillEvent`'s
Off binding (so a matching active skill with no damage data answers typed `NotPorted` rather than `NotRead`; with no
matching active skill and empty `DeferredSkillActivationList`, as on links 13 and 14, all four pass by setting
`bAllowSkillActivation := true`).

### 5.3 `WillowPlayerController.ClearPostProcessOverlayQueue(int IndexToKeep)`

**What it does:** edits `WillowPlayerController.PostProcessOverlayList` (array of `PostProcessOverlayInfo` structs):
- if `IndexToKeep < 0`: removes every element (leaves the array empty);
- if `IndexToKeep >= 0`: first, if `0 < IndexToKeep` and `IndexToKeep < len`, removes elements `0..IndexToKeep`
  (shifting the kept element to index 0); then, if `len > 1`, removes elements `1..len` (leaving only index 0).

**Proposed Off answer:** preflight receiver resident, arg 0 an int, `PostProcessOverlayList` declared as an array of
structs (`PropKind::Array` of `PropKind::Struct`) with a stored `Value::Array` (else `VmError::Script`); compute the
resulting array and dry-run `Heap::check_write_in`; commit the write.

### 5.4 `WillowPlayerController.PlayCameraAnim(...)` and `StopCameraAnim(optional bool bImmediate)`

Resolved on `WillowPlayerController`'s virtual table (replaces NATIVE_GO_DOWN_PATH.md section 3.2's unresolved refusal).
Both check one object pointer on the controller (by fit `CameraAnimPlayer`; UNVERIFIED offset provenance because
`class_layout.py` stops on `WillowPlayerController`'s map property). When that pointer is None, both return immediately
with no writes and no calls. When it is non-None, they delegate to the camera-animation player.

**Proposed Off answer:** preflight receiver resident; check `CameraAnimPlayer` declared as an object (else
`VmError::Script`). When `CameraAnimPlayer` is None: return nothing (no-op). When non-None: typed `NotRead`,
"WillowPlayerController.PlayCameraAnim / StopCameraAnim: active CameraAnimPlayer".

### 5.5 `Controller.IsLocalController()` and `PlayerController.IsLocalController()`

Resolved on `Controller`, `WillowMind` and `WillowPlayerController`'s virtual tables (replaces NATIVE_GO_DOWN_PATH.md
section 3.2's unresolved refusal):
- **`Controller` / `AIController` / `WillowMind`:** always returns **true**.
- **`PlayerController` / `WillowPlayerController`:** if `WorldInfo.NetMode == NM_Standalone`, returns **true**;
  otherwise returns the controller's `IsLocalPlayerController()` result.

**Proposed Off answer:** bind both `Engine.Controller.IsLocalController` and `Engine.PlayerController.IsLocalController`
(same rule, load-free and write-free): non-`PlayerController` -> `true`; `PlayerController` -> reuse `go_down.rs`'s
`NM_Standalone` check (standalone -> `true`; networked -> delegate to `IsLocalPlayerController()`). Also allow-list
`Engine.PlayerController.IsLocalController` beside `Engine.Controller.IsLocalController` in the behavior kernel's
read-only queries if preflight calls it.

### 5.6 `WillowPawn.StopSounds()`

Resolved on `WillowPawn` and `WillowPlayerPawn`'s virtual tables: walks `Actor.Components`; for each non-None
`AkComponent`, stops its audio in the Wwise audio engine. Writes no gameplay fields.

**Proposed Off answer:** preflight receiver resident, `Components` declared as an array of objects (else
`VmError::Script`). If every non-None entry is resident and none is an `AkComponent` (or in headless Off without audio,
if a hub ruling permits audio-only no-op; without a ruling, any `AkComponent` entry answers typed `NotPorted`,
"WillowPawn.StopSounds: AkComponent audio stop"): no-op. Any unloaded component entry answers typed `NotRead`.

### 5.7 `Actor.SetCollision(optional bNewColActors, optional bNewBlockActors, optional bNewIgnoreEncroachers)`

Replaces NATIVE_GO_DOWN_PATH.md section 4.1's outline. Each omitted optional argument defaults to the actor's current
value of `bCollideActors`, `bBlockActors` or `bIgnoreEncroachers`.

**What it does, in order:**
1. If none of the three flags changed: returns immediately (no event, no `bNetDirty`).
2. Only if `bCollideActors` changes from true to false: un-touches every non-None entry in `Touching`.
3. Only if `bCollideActors` changes: walks `Components` and updates each `PrimitiveComponent` that collides with actors.
4. Writes `bCollideActors`, `bBlockActors` and `bIgnoreEncroachers`.
5. Only if `bCollideActors` changed (and the actor is not `bDeleteMe` or being destroyed): calls the component-update
   virtual.
6. Only if `bCollideActors` changed from false to true: runs the world overlap/touch check.
7. Raises script event `CollisionChanged`.
8. Sets `bNetDirty` := true.

**Proposed Off answer:**
- **Preflight:** receiver resident; declares `bCollideActors`, `bBlockActors`, `bIgnoreEncroachers` and `bNetDirty` as
  bools (else `VmError::Script`). Read the optional bool arguments (omitted `Value::None` / `!c.has(i)` -> current
  flag; wrong kind -> `VmError::Script`). If none changed: return nothing (no writes, no event).
- If `bCollideActors` changes: typed `NotRead`, "Actor.SetCollision: the collision hash and touch updates" (before any
  write).
- **Supported path** (`bCollideActors` unchanged, as in `InjuredDeadInitRagdoll` and `InjuredDeadTermRagdoll` on link
  14): dry-run writing `bBlockActors`, `bIgnoreEncroachers` and `bNetDirty` via `Heap::check_write_in`; commit
  `bBlockActors` and `bIgnoreEncroachers`; raise `CollisionChanged` (if the script event fails with `NotYet`, the caller
  marks partial writes); set `bNetDirty := true`.

### 5.8 `Controller.IsUsingVehicleEx(bool bCheckDrivenVehicle, out Vehicle)`

Closes NATIVE_RESPAWN_STATIONS.md section 3.1's unresolved pawn virtual: on `Pawn`, `WillowPawn` and
`WillowPlayerPawn`, the pawn's vehicle virtual (`GetAVehicle`) returns **None**.

**Proposed Off answer:**
- **Preflight:** receiver resident; declares `Pawn` as an object (else `VmError::Script`); arg 0 bool (or truthy byte/
  bool), arg 1 declared `out` object.
- If `Pawn` is None: dry-run `set_out(1, None)`, commit, return `false`.
- If `Pawn` is non-None: must be resident (else typed `NotRead`). If the pawn's class is `Engine.Pawn`,
  `WillowGame.WillowPawn` or `WillowGame.WillowPlayerPawn` (load-free `is_child_of` / exact-not-vehicle check: not a
  `Vehicle` subclass): its vehicle virtual is None. Then if `bCheckDrivenVehicle` is true: check `Pawn.DrivenVehicle`
  declared as an object (`VmError::Script` otherwise); if `DrivenVehicle` is None, dry-run `set_out(1, None)`, commit,
  return `false`. If the pawn is a `Vehicle` subclass or `DrivenVehicle` is non-None: typed `NotRead`,
  "Controller.IsUsingVehicleEx: vehicle pawn or DrivenVehicle".

### 5.9 `Pawn.TermRagdoll()`

Resolved on `Pawn`, `WillowPawn` and `WillowPlayerPawn`'s virtual tables (replaces NATIVE_GO_DOWN_PATH.md section 3.2's
unresolved refusal).

**What it does:** checks `!bDeleteMe && Mesh != None && Mesh->PhysicsAssetInstance != None && Mesh == CollisionComponent
&& Mesh->Owner == this`. When any check fails, returns **false** with no writes. When all hold, restores
`CollisionComponent` from `PreRagdollCollisionComponent` (if attached and owned) else `CylinderComponent`, clears
`PreRagdollCollisionComponent`, tears down physics state, sets `Physics := PHYS_Falling` if `PHYS_RigidBody`, and
returns **true**.

**Proposed Off answer:** preflight receiver resident; declares `bDeleteMe` (bool), `Mesh` (object) and
`CollisionComponent` (object), else `VmError::Script`. If `bDeleteMe` is true, `Mesh` is None, or
`Mesh != CollisionComponent`: return `false` with no writes (covers the headless combat pawn on link 14). Otherwise
(active ragdoll mesh): typed `NotRead`, "Pawn.TermRagdoll: active PhysicsAssetInstance teardown".

### 5.10 `Actor.SetLocation(Vector NewLocation)` and `WillowPlayerController.NoFailSetPawnLocation(Pawn P, Vector Loc)`

Both call the engine's far-move routine (`bNoCheck = false` for `SetLocation`, `bNoCheck = true` for
`NoFailSetPawnLocation`).

**What the far-move routine does, in order:**
1. If `(bStatic || !bMovable)` and the world has begun play: returns **false** (no writes).
2. When `bNoCheck == false` (`SetLocation` only):
   - if `bCollideWorld`, or (`bCollideWhenPlacing` and `NetMode != NM_Client`): runs `FindSpot`; failure sets success
     false;
   - if still succeeding and `!bNoEncroachCheck`: runs `CheckEncroachment`; encroachment sets success false.
   (`NoFailSetPawnLocation` passes `bNoCheck = true`, skipping both collision checks.)
3. On success:
   - sets `bJustTeleported` := true;
   - unbases (`SetBase(None)`) for a non-attached top-level move;
   - moves every non-None actor in `Attached` recursively by `(new_loc - old_loc)` with the same `bNoCheck`;
   - writes `Location` := `new_loc`.
4. Updates components, refreshes `RelativeLocation` if attached, runs touch/overlap checks if `bCollideActors`, and
   updates the actor's zone (`SetZone`) on success. Returns the success bool.

**Proposed Off answer:**
- **Preflight:** target actor resident (`this` for `SetLocation`; arg 0 for `NoFailSetPawnLocation`, returning `false`
  if arg 0 is None); declares `bStatic`, `bMovable`, `bCollideWorld`, `bCollideWhenPlacing`, `bNoEncroachCheck`,
  `bCollideActors`, `bJustTeleported` (bools), `Location` (Vector struct), `Base` (object) and `Attached` (array of
  objects), else `VmError::Script`.
- If `(bStatic || !bMovable)` and the world has begun play: return `false`, no writes.
- Refusal boundaries before any write:
  - for `SetLocation` (`bNoCheck = false`), when `bCollideWorld || bCollideWhenPlacing || !bNoEncroachCheck` (needs
    spot search / encroachment): typed `NotRead` (or `LayerAbsent` when no collision world is installed), "Actor.
    SetLocation: spot search and encroachment check";
  - for either call: if `Base` is non-None (needs `SetBase(None)`), `Attached` is non-empty, or `bCollideActors` is
    true (needs touch/overlap update): typed `NotRead`, naming the unsupported step (note: on link 14, Maya's pawn has
    `bCollideActors` true when `ResurrectAtLocation` runs, so `SetLocation` / `NoFailSetPawnLocation` needs either the
    world's collision/touch layer or an explicit hub ruling for headless teleport without collision!).
- **Supported path** (`NoFailSetPawnLocation`, or `SetLocation` when collision checks do not apply, with `Base` None,
  `Attached` empty and `!bCollideActors`): dry-run writing `bJustTeleported := true` and `Location := new_loc` via
  `Heap::check_write_in`; commit both; return `true`.

### 5.11 `Actor.SetRotation(Rotator NewRotation)`

Calls the engine's `MoveActor` with zero translation delta (`(0, 0, 0)`).

**What it does:**
1. If `bDeleteMe`, or `(bStatic || !bMovable)` after play began: returns **false**, no writes.
2. If `NewRotation == Rotation` and `!bAlwaysEncroachCheck`: returns **true** immediately (no writes, no touch checks).
3. Because the translation delta is zero, the swept collision trace is skipped completely.
4. For any actor that is not colliding as `PHYS_RigidBody`, `PHYS_Interpolating` or `bCollideAsEncroacher` (which
   includes `WillowPlayerController` and standing/walking `WillowPlayerPawn`): skips `CheckEncroachment`, writes
   `Rotation` := `NewRotation`, updates components, moves any `Attached` actors, and runs touch checks only if
   `bCollideActors` is set. Returns **true**.

**Proposed Off answer:**
- **Preflight:** receiver resident; arg 0 a `Rotator` struct (`Pitch`, `Yaw`, `Roll` ints), else `VmError::Script`;
  declares `bDeleteMe`, `bStatic`, `bMovable`, `bAlwaysEncroachCheck`, `bCollideActors`, `bCollideAsEncroacher`
  (bools), `Physics` (byte), `Rotation` (Rotator struct) and `Attached` (array of objects), else `VmError::Script`.
- If `bDeleteMe`, or `(bStatic || !bMovable)` after play began: return `false`, no writes.
- If `NewRotation == Rotation` and `!bAlwaysEncroachCheck`: return `true`, no writes.
- If `Attached` is non-empty, or (`bCollideActors` and (`Physics` is rigid-body/interpolating or `bCollideAsEncroacher`
  or touch updates are required)): typed `NotRead`, "Actor.SetRotation: attached actors or collision touch update"
  (note: `WillowPlayerController` has `bCollideActors = false` and `Attached` empty, so `ClearInjuredState` and
  `ResurrectAtLocation`'s controller rotation both take the clean supported path; the pawn's `SetRotation` in
  `ResurrectAtLocation` hits `bCollideActors` unless the rotation already equals the destination rotation!).
- **Supported path:** dry-run writing `Rotation := NewRotation` via `Heap::check_write_in`; commit; return `true`.

### 5.12 `WillowGameInfo.ResetAI()`

Resolved on `WillowGameInfo`'s virtual table (completes NATIVE_DOWN_TIMERS.md's low-confidence outline): checks the
world's AI context and its registered AI pawn list. When there is no AI context or its registered AI list is empty, it
returns immediately with no writes. When the list is non-empty, it walks each registered AI pawn and runs per-entry
reset virtuals (health/threat/behavior reset) depending on the pawn's flags and allegiance.

**Proposed Off answer:** the VM combat world has no AI context service (`NotYet` layer absent? No: the native itself
checks for a null AI context and returns immediately without error). Still, to stay honest about the live AI pawns in
`ow-combat`'s world: if the world has no live `WillowMind` / `WillowAIPawn` actors, return nothing (no-op); if any live
AI pawn exists (link 14 has the adult bullymong from link 4!), return typed `NotRead`, "WillowGameInfo.ResetAI:
per-entry AI reset on live AI pawns" unless a hub ruling adopts NATIVE_DOWN_TIMERS.md's "no-op acceptable for the
slice" stand-in for link 14.

### 5.13 `WillowPlayerPawn.MarkDLEsForUpdate()`

Resolved on `WillowPlayerPawn`'s virtual table: walks `Actor.Components`; for each non-None
`DynamicLightEnvironmentComponent`, calls its render-update virtual. Writes no gameplay fields.

**Proposed Off answer:** preflight receiver resident, `Components` declared as an array of objects (else
`VmError::Script`). Every non-None entry must be resident (else typed `NotRead`). If none is a
`DynamicLightEnvironmentComponent`: no-op. If one is (rendering only): typed `NotPorted` (or no-op under a hub
presentation ruling).

### 5.14 `WillowPawn.RefreshPawnGearLikenessComponents()`

Resolved all three virtuals on `WillowPawn` and `WillowPlayerPawn`:
1. On authority, walks the pawn's inventory list (via its inventory-manager interface) to compute holstered-gear slot
   bitmasks;
2. Resets `HolsteredWeaponSlotUsed` and `CurrentNumOfHolsteredWeaponSlots` to 0, refreshes likeness meshes when `Mesh`
   is non-None (and on `WillowPlayerPawn`, first-person arms likeness when its arms list is non-empty), and clears
   unused `HolsteredWeaponSlots[3]` visuals;
3. Walks `HolsteredWeaponDisplaySlots[3]` and updates any active slot (state byte 1 -> 2).

**Proposed Off answer:** preflight receiver resident; declares `InvManager` (object), `Mesh` (object),
`HolsteredWeaponSlotUsed` (byte), `CurrentNumOfHolsteredWeaponSlots` (byte), `HolsteredWeaponSlots` and
`HolsteredWeaponDisplaySlots` (else `VmError::Script`). When `InvManager` is None, `Mesh` is None, and all three
`HolsteredWeaponSlots` / `HolsteredWeaponDisplaySlots` entries are empty (the headless combat pawn on link 14): dry-run
and commit `HolsteredWeaponSlotUsed := 0` and `CurrentNumOfHolsteredWeaponSlots := 0`. Otherwise: typed `NotRead`,
"WillowPawn.RefreshPawnGearLikenessComponents: active inventory or likeness meshes".

### 5.15 `Actor.SetHidden(bool bNewHidden)`

Resolved on `WillowPawn` and `WillowPlayerPawn`'s virtual tables (shared `Actor` body):
- if `bHidden == bNewHidden`: returns immediately (no writes, no `bNetDirty`, no component update);
- otherwise: sets `bHidden := bNewHidden`, sets `bNetDirty := true`, and calls `ForceUpdateComponents(false)` (render
  proxy refresh).

**Proposed Off answer:** preflight receiver resident; arg 0 bool; declares `bHidden` and `bNetDirty` as bools (else
`VmError::Script`). If `bHidden == bNewHidden`: no-op. Otherwise, if `Components` is empty (no render proxies to
update): dry-run and commit `bHidden := bNewHidden` and `bNetDirty := true`; with non-empty `Components`, typed
`NotPorted`, "Actor.SetHidden: ForceUpdateComponents" (unless a hub ruling treats render-only refresh as a no-op).

## 6. Remaining stops for Link 13 and Link 14 to pass in Off

With this note and PR #823 (`ControllerList` + `NotifySkillEvent`) implemented, the remaining non-unread stops on
links 13 and 14 are:
- **Link 13 (`go_down`):** binding `ResolveContext`, `AddAttributeModifier`, `Actor.DynamicActors` and
  `AIComponent.ForceRemoveTarget` (all already read) in the combat world, plus a decision on `PlayUIAkEvent` /
  `TriggerTemplateEvent` when dialog/audio globals are present.
- **Link 14 (`bleed_out_respawn`):**
  1. `Actor.Trace` in `TraceCameraLocation` (`StartInjuredDeathSequence` and `CalcInjuredDeadCamera`: needs the
     combat world's collision layer, already bound via `ow_world::world::actor_trace`);
  2. `Actor.SetLocation` / `NoFailSetPawnLocation` and pawn `Actor.SetRotation` when `bCollideActors` is true (needs
     collision/touch updates or a hub ruling for headless teleport);
  3. `WillowGameInfo.ResetAI` with a live AI pawn in the world (needs a hub ruling on NATIVE_DOWN_TIMERS.md's slice
     no-op, or reading the per-entry AI reset virtuals);
  4. `WillowDialogGlobalsDefinition.StaticTriggerTemplateEvent` (`StartInjuredDeathSequence`, NATIVE_DIALOG.md) and
     `RemoveAttributeModifier` (`injured.EndState`, NATIVE_ATTRIBUTES.md).

## 7. Tests (synthetic fixtures)

**`RecordRecentDamage` and shield-stage tracking:**
1. `RecordRecentDamage` with `bWasShieldDamage` false (and omitted): adds `Damage` to `TotalDamage` and `HealthDamage`,
   leaving `ShieldDamage` unchanged;
2. `RecordRecentDamage` with `bWasShieldDamage` true: adds `Damage` to `TotalDamage` and `ShieldDamage`, leaving
   `HealthDamage` unchanged; `DamageInstigator` and `DamageTypeDefinition` ignored (including None);
3. missing `ShieldDamage` field or mistyped `TotalDamage` (non-float): `VmError::Script`, out struct untouched;
4. shield-stage `AdjustDamage` on a positive non-depleting shield hit from an AI `WillowMind` (no player master) with
   non-None `WillowDamageTypeDef`: updates `DamagedPawn.RecentDamage.TotalDamage` and `ShieldDamage` by `dealt`, sets
   `DamageSeverityPercent`, and does not refuse at `TRACKER` or `NotifyRecentDamage`;
5. shield-stage `AdjustDamage` with `WillowDamageTypeDef` None: `DamagedPawn.RecentDamage` untouched; with an unloaded
   `DamagedPawn` or `WillowPlayerController` instigator: typed `NotRead` before any write; with malformed `RecentDamage`
   declaration: `VmError::Script` before any write;
6. Reference: unchanged.

**Link 13-14 natives:**
1. `ClearAllStatusEffects`: empty arrays and `LastPrimaryStatusEffect` None -> `OngoingEffects` becomes 7 zeroed structs
   and `bStatusEffectsCleared` true; non-empty `ActiveStatusEffects` or non-None `LastPrimaryStatusEffect` -> typed
   `NotRead`, nothing written; mistyped field -> `VmError::Script`;
2. `NotifySkillEvent`: events 30, 34, 38, 39 with matching skill and no damage data -> typed `NotPorted` (not
   `NotRead`), flag unchanged; empty skills -> `bAllowSkillActivation` true;
3. `ClearPostProcessOverlayQueue`: `-1` clears all; `1` on 3 entries leaves only former index 1 at index 0; `0` on 3
   entries leaves only index 0; non-struct array -> `VmError::Script`;
4. `PlayCameraAnim` / `StopCameraAnim`: `CameraAnimPlayer` None -> no-op; non-None -> typed `NotRead`;
5. `IsLocalController`: `Controller` / `WillowMind` -> `true`; `WillowPlayerController` standalone -> `true`; networked
   -> delegates to `IsLocalPlayerController`;
6. `StopSounds` / `MarkDLEsForUpdate`: empty `Components` -> no-op; unloaded entry -> typed `NotRead`;
7. `SetCollision`: no flag change -> no-op (no `CollisionChanged`, no `bNetDirty`); `bBlockActors` toggled with
   `bCollideActors` unchanged -> writes `bBlockActors`, raises `CollisionChanged`, sets `bNetDirty` true;
   `bCollideActors` changed -> typed `NotRead`, nothing written;
8. `IsUsingVehicleEx`: `WillowPlayerPawn` with `DrivenVehicle` None -> `false` and out `Vehicle` None; `DrivenVehicle`
   non-None -> typed `NotRead`;
9. `TermRagdoll`: `Mesh` None or `Mesh != CollisionComponent` -> `false`, nothing written; `Mesh == CollisionComponent`
   -> typed `NotRead`;
10. `SetLocation` / `NoFailSetPawnLocation` / `SetRotation`: static/immovable after play began -> `false`, nothing
    written; `SetRotation` with identical rotation -> `true` no-op; `SetRotation` on `!bCollideActors` controller ->
    writes `Rotation`, returns `true`; `NoFailSetPawnLocation` on `!bCollideActors` empty-`Attached` unbased actor ->
    sets `bJustTeleported` and `Location`, returns `true`; `bCollideActors` true -> typed `NotRead`;
11. `ResetAI`: no live AI pawns -> no-op; live AI pawn -> typed `NotRead`;
12. `RefreshPawnGearLikenessComponents`: empty inventory/mesh/slots -> zeroes the two byte counters; active slot or
    mesh -> typed `NotRead`;
13. `SetHidden`: unchanged -> no-op; changed with empty `Components` -> sets `bHidden` and `bNetDirty`; non-empty
    `Components` -> typed `NotPorted`.

## Open questions

1. **UNVERIFIED:** every rule above.
2. **By fit:** `WillowPlayerController.CameraAnimPlayer` (section 5.4; `class_layout.py` stops on `DynamicFlagDefLookup`
   before that offset).
3. **Not read in full:** `WillowPlayerController.NotifyRecentDamage` HUD feedback; `ClearAllStatusEffects` non-empty
   per-effect removal; `ResetAI` per-entry AI reset virtuals; `TermRagdoll` active physics teardown; `Actor.SetLocation`
   / `SetRotation` touch updates when `bCollideActors` is true.
4. **For the hub:** whether headless link 14 may use (a) a presentation no-op for `WillowPlayerController.
   NotifyRecentDamage`, `WillowPawn.StopSounds`, `MarkDLEsForUpdate`, and `SetHidden`'s component refresh, (b) a slice
   no-op for `WillowGameInfo.ResetAI`, and (c) collision-free teleport for `NoFailSetPawnLocation` / `SetRotation` on
   respawn when no collision world is installed.

## Live checks that would confirm the rules (bl-sdk, the RTSE way; none run, no session granted)

1. **Shield `RecentDamage`.** Equip a shield on Maya, take one non-depleting bullymong swing, and read
   `Pawn.RecentDamage` (`TotalDamage`, `HealthDamage`, `ShieldDamage`) before and after: `TotalDamage` and
   `ShieldDamage` should both rise by the absorbed shield damage while `HealthDamage` stays unchanged.
2. **`ClearAllStatusEffects` empty path.** Go down with no active status effects and read `StatusEffectComp.
   bStatusEffectsCleared` and `OngoingEffects` length before and after `injured.BeginState`: true and 7.
3. **`SetCollision` on ragdoll.** Hook `InjuredDeadInitRagdoll` and `InjuredDeadTermRagdoll` and read `bCollideActors`,
   `bBlockActors` and `bNetDirty` around `SetCollision`: `bCollideActors` unchanged, `bBlockActors` toggled, `bNetDirty`
   set.
4. **`ClearPostProcessOverlayQueue`.** Read `WillowPlayerController.PostProcessOverlayList` length before and after
   `ClearPostProcessOverlayQueue(-1)` during `StartInjuredDeathSequence`: empty afterwards.
