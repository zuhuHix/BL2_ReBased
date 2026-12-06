# `RecordRecentDamage`, `RecentDamageTracker`, and the unread natives of links 13 and 14 (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon). Lane ANALYST-RECENT-DAMAGE-AND-LINK14-BLEED (decision 2026-12-04-05), the
analyst half of the clean room: **another lane implements this note.** Raw output stays under ignored
`local/analysis/rdl14/`. This note is in our own words: no decompiler output, pseudo-code, addresses, offsets or
listing structure. **Every rule here is UNVERIFIED in the running game.**

> **Read since (2026-12-05, decision `2026-12-05-111`):** [NATIVE_COMBAT_TIMERS_AND_RECENT_DAMAGE_GAPS.md](NATIVE_COMBAT_TIMERS_AND_RECENT_DAMAGE_GAPS.md)
> section 2 analyzes the listed `recent_damage.rs` `NotRead` stops (`L254` `WillowPlayerController.NotifyRecentDamage`
> HUD ring-buffer behavior recommended for `LayerAbsent`; `L301`, `L306`, `L309`, `L314` exhaustive 10-table
> `Controller` census; implementation pending; `UNVERIFIED` in the running game).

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
    damage indicator (no gameplay stat writes seen in the start, not read to the end; decision 2026-12-04-05 approves
    a logged headless Off presentation stand-in, keeping the refusal when headless mode is not explicitly enabled).

## 3. Proposed Off answers for `RecordRecentDamage` and shield-stage tracking

### 3.1 `Engine.DamageTypeDefinition.RecordRecentDamage`

Bind in Off (first-wins; Reference keeps `hit.rs`'s existing behavior unchanged).

**Preflight** (write-free and load-free, before any write):
- argument 0 (`out RecentDamage`) must be present, declared `out`, and hold a `Value::Struct` of the exact struct type
  `Engine.DamageTypeDefinition.RecentDamageTracker` (not a fixed array: `array_dim == 1` on the destination property
  when aliased to a property), whose struct layout declares `TotalDamage`, `HealthDamage` and `ShieldDamage` each as
  `PropKind::Float` with `array_dim == 1` and stored finite `Value::Float` fields, else `VmError::Script`;
- argument 1 (`Damage`) must be a finite `Value::Float` (else `VmError::Script`);
- argument 4 (`optional bWasShieldDamage`): omitted (`!c.has(4)` or `c.arg_count() <= 4`, arriving as `Value::None`)
  counts as `false`; otherwise must be `Value::Bool`, else `VmError::Script`;
- arguments 2 and 3 are ignored (do not load them);
- compute `new_total = TotalDamage + Damage` (f32) and either `new_shield = ShieldDamage + Damage` (when
  `bWasShieldDamage`) or `new_health = HealthDamage + Damage` (when false); both computed sums must be finite, else
  `VmError::Script`;
- build the updated `Value::Struct` and dry-run the out write with `NativeCall::check_out(0, &updated)` (which uses
  `Heap::check_write_in` for aliased properties); map any malformed out storage or check failure to `VmError::Script`.

**Commit:** `c.set_out(0, updated)?`; return `Value::None`.

### 3.2 Shield-stage `RecentDamage` commit in `WillowDamagePipeline.AdjustDamage`

Supplies the evidence to replace `#822`'s conservative `TRACKER` refusal on positive non-depleting shield hits in Off:
- **Preflight** (write-free and load-free, before any shield-stage write):
  - `DamagedPawn` must be resident (not an unloaded stand-in, failed load or short-slot object), else a typed `NotRead`,
    never loaded;
  - validate that `dealt` is finite, `max_shield` is finite and strictly positive (`max_shield > 0.0`), and the
    computed `DamageSeverityPercent = dealt / max_shield` is finite (else `VmError::Script`);
  - when `WillowDamageTypeDef` is non-None and `dealt > 0`: `DamagedPawn` must declare `RecentDamage` as a scalar
    struct (`PropKind::Struct` of exact type `Engine.DamageTypeDefinition.RecentDamageTracker` with `array_dim == 1`,
    not a fixed array) whose layout declares `TotalDamage`, `HealthDamage` and `ShieldDamage` each as `PropKind::Float`
    with `array_dim == 1` and stored finite `Value::Float` fields (else `VmError::Script`); both `TotalDamage + dealt`
    and `ShieldDamage + dealt` must be finite (else `VmError::Script`); dry-run writing the updated `RecentDamage`
    struct through `Heap::check_write_in` before committing any shield-stage mutation (else `VmError::Script`);
  - **preserve the shield-penetration refusal:** wherever `#822`'s shield-penetration check remains unresolved, keep its
    typed refusal before any shield-stage write; the settled HUD approval below applies ONLY to
    `WillowPlayerController.NotifyRecentDamage` and never bypasses an unresolved shield-penetration roll;
  - for `Controller.NotifyRecentDamage` (both the resist-flag call and the post-absorption call):
    - `DamageInstigator` None: nothing to call;
    - `DamageInstigator` not resident: typed `NotRead`, never loaded;
    - `DamageInstigator` is a `WillowMind`: check its player-master field (resident / declared object, else
      `VmError::Script` or `NotRead`); when None (ordinary AI enemy swinging at Maya), no-op; when set to a
      `WillowPlayerController`, falls through to the player-controller case;
    - `DamageInstigator` is a `Controller` (not a `PlayerController` or `WillowMind`): no-op;
    - `DamageInstigator` is a `WillowPlayerController` (or subclass): under hub ruling `2026-12-04-05`, in Off when an
      explicit headless presentation setting is enabled, treat HUD feedback as a no-op and log a harness input
      (Reference unchanged, UNVERIFIED); when that headless setting is not enabled, return typed `NotRead`,
      "WillowPlayerController.NotifyRecentDamage: the HUD damage feedback".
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
- **Preflight** (strictly write-free and load-free, with no native dispatch): component resident; declares
  `ActiveEmitters`, `ActiveEffectSounds`, `ActiveStatusEffects`, `OngoingEffects` (array of structs),
  `bStatusEffectsCleared` (bool) and `LastPrimaryStatusEffect` (object), else `VmError::Script`. If any of
  `ActiveEmitters`, `ActiveEffectSounds` or `ActiveStatusEffects` is non-empty, or if `LastPrimaryStatusEffect` is
  non-None: typed `NotRead`, "StatusEffectsComponent.ClearAllStatusEffects: non-empty status effects or active
  emitters". Dry-run writing 7 zeroed `OngoingEffectInfo` structs to `OngoingEffects` and `true` to
  `bStatusEffectsCleared` via `Heap::check_write_in` (else `VmError::Script`). Inspect the manager path
  (`Owner` -> `Controller` -> `WorldInfo` -> `Game` -> `GlobalSkillManager`) without calling `GetSkillManager`:
  if `Owner`, its `Controller`, `WorldInfo` or `Game` is unloaded, return typed `NotRead`; if `Owner` is a `Pawn`
  whose `Controller` is a `WillowPlayerController` and `GlobalSkillManager` is None (so `GetSkillManager` would lazily
  spawn and store a manager), either refuse lazy creation here before any mutation with typed `NotRead`, or defer the
  `GetSkillManager` call to the commit phase below.
- **Commit:** when `GlobalSkillManager` is already resident (or no `WillowPlayerController` is attached), write 7
  zeroed `OngoingEffectInfo` structs into `OngoingEffects` and write `bStatusEffectsCleared := true`. If the
  implementation instead runs `WillowPlayerController.GetSkillManager` during commit when `GlobalSkillManager` is None,
  it runs after the write-free preflight has validated both status-effect writes, and any escaping `NotYet` after
  writes occurred preserves its typed kind, record and partial-writes evidence mark.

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
`VmError::Script`). Every non-None entry must be resident (else typed `NotRead`). If none is an `AkComponent`: no-op.
If any entry is an `AkComponent`: under hub ruling `2026-12-04-05`, in Off when an explicit headless presentation
setting is enabled, treat the Wwise audio stop as a no-op and log a harness input (Reference unchanged, UNVERIFIED);
when that headless setting is not enabled, return typed `NotPorted`, "WillowPawn.StopSounds: AkComponent audio stop".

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
  bool), arg 1 declared `out` object. Dry-run writing `Value::Object(None)` to out arg 1 via
  `NativeCall::check_out(1, &Value::Object(None))` before any write; map missing/non-out or malformed out storage to
  `VmError::Script`.
- If `Pawn` is None: commit `c.set_out(1, Value::Object(None))?` and return `false`.
- If `Pawn` is non-None: must be resident (else typed `NotRead`). If the pawn's class is `Engine.Pawn`,
  `WillowGame.WillowPawn` or `WillowGame.WillowPlayerPawn` (load-free `is_child_of` / exact-not-vehicle check: not a
  `Vehicle` subclass): its vehicle virtual is None.
  - When `bCheckDrivenVehicle` is **false**: do not read `DrivenVehicle`; commit `c.set_out(1, Value::Object(None))?`
    and return `false`.
  - When `bCheckDrivenVehicle` is **true**: check `Pawn.DrivenVehicle` declared as an object (`VmError::Script`
    otherwise); if `DrivenVehicle` is None, commit `c.set_out(1, Value::Object(None))?` and return `false`.
- If the pawn is a `Vehicle` subclass, or `bCheckDrivenVehicle` is true and `DrivenVehicle` is non-None: typed
  `NotRead`, "Controller.IsUsingVehicleEx: vehicle pawn or DrivenVehicle" (before any out write).

### 5.9 `Pawn.TermRagdoll()`

Resolved on `Pawn`, `WillowPawn` and `WillowPlayerPawn`'s virtual tables (replaces NATIVE_GO_DOWN_PATH.md section 3.2's
unresolved refusal).

**What it does:** checks five preconditions in order: the pawn is not marked `bDeleteMe`, `Mesh` is non-None, the
mesh has an active physics asset instance, `Mesh` is the pawn's `CollisionComponent`, and the mesh's `Owner` is the
pawn itself. When any of those preconditions fails, the native returns **false** immediately with no writes. When all
hold, it restores `CollisionComponent` from `PreRagdollCollisionComponent` (if attached and owned) else
`CylinderComponent`, clears `PreRagdollCollisionComponent`, tears down physics state, sets `Physics := PHYS_Falling` if
`PHYS_RigidBody`, and returns **true**.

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
  - for `Actor.SetLocation` (`bNoCheck = false`), when `bCollideWorld`, `bCollideWhenPlacing` or `!bNoEncroachCheck`
    applies: preserve its refusal (typed `NotRead`, or `LayerAbsent` when no collision world is installed,
    "Actor.SetLocation: spot search and encroachment check"); hub ruling `2026-12-04-05` does not grant a teleport
    stand-in for `Actor.SetLocation`, and Reference stays unchanged;
  - for either call: if `Base` is non-None (needs `SetBase(None)`) or `Attached` is non-empty: typed `NotRead`, naming
    the unsupported step;
  - when `bCollideActors` is true:
    - for `Actor.SetLocation`: typed `NotRead`, "Actor.SetLocation: collision touch update";
    - for `WillowPlayerController.NoFailSetPawnLocation`: under hub ruling `2026-12-04-05`, in Off ONLY when an
      explicit headless teleport setting is enabled **and** no collision geometry is installed, skip the collision touch
      update, log a harness input, and proceed to the supported write path below (Reference unchanged, UNVERIFIED);
      whenever collision geometry is held or the headless setting is off, return typed `NotRead`,
      "WillowPlayerController.NoFailSetPawnLocation: collision touch update".
- **Supported path** (`NoFailSetPawnLocation`, or `SetLocation` when collision checks do not apply, with `Base` None,
  `Attached` empty, and either `!bCollideActors` or `NoFailSetPawnLocation`'s headless no-geometry stand-in): dry-run
  writing `bJustTeleported := true` and `Location := new_loc` via `Heap::check_write_in`; commit both; return `true`.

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
- If `Attached` is non-empty, or (`bCollideActors` and (`Physics` is rigid-body or interpolating, or
  `bCollideAsEncroacher` is true)): typed `NotRead`, "Actor.SetRotation: attached actors or encroacher collision".
- When `bCollideActors` is true (with `Attached` empty and not rigid-body/interpolating/encroacher): under hub ruling
  `2026-12-04-05`, in Off ONLY when an explicit headless teleport setting is enabled **and** no collision geometry is
  installed, skip the collision touch update, log a harness input, and proceed to the supported write path below
  (Reference unchanged, UNVERIFIED); whenever collision geometry is held or the headless setting is off, return typed
  `NotRead`, "Actor.SetRotation: collision touch update" (`WillowPlayerController` has `bCollideActors = false` and
  `Attached` empty, so controller rotations take the clean supported path without any stand-in).
- **Supported path:** dry-run writing `Rotation := NewRotation` via `Heap::check_write_in`; commit; return `true`.

### 5.12 `WillowGameInfo.ResetAI()`

Resolved on `WillowGameInfo`'s virtual table (completes NATIVE_DOWN_TIMERS.md's low-confidence outline): checks the
world's AI context and its registered AI list. When there is no AI context or its registered AI list is empty, it
returns immediately with no writes. When the registered AI list is non-empty, it walks each registered AI entry and
runs per-entry reset virtuals depending on the entry's flags and definition.

**Proposed Off answer (hub ruling `2026-12-04-05`):** check the world's AI context and its registered AI list directly
(never substitute a scan of live actors in the world for AI registration). When there is no AI context or the
registered AI list is empty: return nothing (no-op). When the registered AI list is non-empty: return typed `NotRead`,
"WillowGameInfo.ResetAI: per-entry AI reset on non-empty registered AI list" (hub ruling `2026-12-04-05` declined a
slice no-op over non-empty AI lists; Reference stays unchanged).

*(Read since, 2026-12-04: [NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md](NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md) section 2
and decision `2026-12-04-07` read the full per-entry loop over `TargetableList.FullTargetableList` [`IHealable`,
`bBossesRegenHealthOnReset` / `IsBoss`, `AIDef.bHealOnReset`, `FullyReplenishLife` / `FullyReplenishShields` /
`RemoveAllStatusEffects`, `AIDefinition.OnReset`], replacing this non-empty `NotRead` once implemented, and record
hub approval for Off `Engine.TargetableList` spawn-harness registration.)*

### 5.13 `WillowPlayerPawn.MarkDLEsForUpdate()`

Resolved on `WillowPlayerPawn`'s virtual table: walks `Actor.Components`; for each non-None
`DynamicLightEnvironmentComponent`, calls its render-update virtual. Writes no gameplay fields.

**Proposed Off answer:** preflight receiver resident, `Components` declared as an array of objects (else
`VmError::Script`). Every non-None entry must be resident (else typed `NotRead`). If none is a
`DynamicLightEnvironmentComponent`: no-op. If any entry is a `DynamicLightEnvironmentComponent`: under hub ruling
`2026-12-04-05`, in Off when an explicit headless presentation setting is enabled, treat the render update as a no-op
and log a harness input (Reference unchanged, UNVERIFIED); when that headless setting is not enabled, return typed
`NotPorted`, "WillowPlayerPawn.MarkDLEsForUpdate: DynamicLightEnvironmentComponent render update".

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

**Proposed Off answer:** preflight receiver resident; arg 0 bool; declares `bHidden` and `bNetDirty` as bools and
`Components` as an array of objects (else `VmError::Script`). If `bHidden == bNewHidden`: no-op. Otherwise:
- if `Components` is empty: dry-run via `Heap::check_write_in` and commit `bHidden := bNewHidden` and
  `bNetDirty := true`;
- if `Components` is non-empty: under hub ruling `2026-12-04-05`, in Off when an explicit headless presentation setting
  is enabled, dry-run and commit both state writes (`bHidden := bNewHidden` and `bNetDirty := true`), skip the
  render-only `ForceUpdateComponents` refresh, and log a harness input (Reference unchanged, UNVERIFIED); when that
  headless setting is not enabled, return typed `NotPorted`, "Actor.SetHidden: ForceUpdateComponents" before any write.

## 6. Remaining stops for Link 13 and Link 14 to pass in Off

With this note (including the settled `2026-12-04-05` hub rulings) and PR #823 (`ControllerList` + `NotifySkillEvent`)
implemented, the remaining non-unread stops on links 13 and 14 are:
- **Link 13 (`go_down`):** binding `ResolveContext`, `AddAttributeModifier`, `Actor.DynamicActors` and
  `AIComponent.ForceRemoveTarget` (all already read) in the combat world, plus a decision on `PlayUIAkEvent` /
  `TriggerTemplateEvent` when dialog/audio globals are present.
- **Link 14 (`bleed_out_respawn`):**
  1. `Actor.Trace` in `TraceCameraLocation` (`StartInjuredDeathSequence` and `CalcInjuredDeadCamera`: needs the
     combat world's collision layer, already bound via `ow_world::world::actor_trace`);
  2. `Actor.SetLocation` when collision checks apply (no stand-in granted; `ResurrectAtLocation` falls back to
     `NoFailSetPawnLocation` only if `SetLocation` returns false, whereas Off `SetLocation` refuses);
  3. `WillowGameInfo.ResetAI` when the registered AI list is non-empty (hub ruling `2026-12-04-05` declined a slice
     no-op; requires reading and porting the per-entry AI reset virtuals);
  4. `WillowDialogGlobalsDefinition.StaticTriggerTemplateEvent` (`StartInjuredDeathSequence`, NATIVE_DIALOG.md) and
     `RemoveAttributeModifier` (`injured.EndState`, NATIVE_ATTRIBUTES.md).

## 7. Tests (synthetic fixtures)

**`RecordRecentDamage` and shield-stage tracking:**
1. `RecordRecentDamage` with `bWasShieldDamage` false (and omitted): adds `Damage` to `TotalDamage` and `HealthDamage`,
   leaving `ShieldDamage` unchanged;
2. `RecordRecentDamage` with `bWasShieldDamage` true: adds `Damage` to `TotalDamage` and `ShieldDamage`, leaving
   `HealthDamage` unchanged; `DamageInstigator` and `DamageTypeDefinition` ignored (including None);
3. malformed `RecordRecentDamage` inputs and declarations -> `VmError::Script`, out struct untouched: missing
   `ShieldDamage` field, mistyped `TotalDamage` (non-float), wrong struct type, fixed array (`array_dim > 1`) on the
   destination property or any tracker field, non-finite `Damage` or stored tracker field (`NaN` / infinity), float
   overflow (`f32::MAX` + positive `Damage` -> infinity), or malformed out storage failing `NativeCall::check_out`;
4. shield-stage `AdjustDamage` on a positive non-depleting shield hit from an AI `WillowMind` (no player master) with
   non-None `WillowDamageTypeDef`: updates `DamagedPawn.RecentDamage.TotalDamage` and `ShieldDamage` by `dealt`, sets
   `DamageSeverityPercent`, and does not refuse at `TRACKER` or `NotifyRecentDamage`;
5. shield-stage `AdjustDamage` preflight guards before any write:
   - `WillowDamageTypeDef` None: `DamagedPawn.RecentDamage` untouched;
   - unloaded `DamagedPawn` or unloaded `DamageInstigator`: typed `NotRead`;
   - `WillowPlayerController` instigator: typed `NotRead` when headless presentation setting is off; logged no-op when
     headless presentation setting is on (while an unresolved shield-penetration roll still refuses with `NotRead` even
     when headless presentation is on);
   - malformed `RecentDamage` declaration (wrong struct type, fixed array `array_dim > 1` on `RecentDamage` or any of
     the three fields, mistyped field), non-finite or overflowing float sum, or invalid shield maximum (`0.0`, negative,
     `NaN` or infinity): `VmError::Script` before any write;
6. Reference: unchanged.

**Link 13-14 natives:**
1. `ClearAllStatusEffects`: empty arrays, `LastPrimaryStatusEffect` None and resident `GlobalSkillManager` (or no
   `WillowPlayerController`) -> `OngoingEffects` becomes 7 zeroed structs and `bStatusEffectsCleared` true; non-empty
   `ActiveStatusEffects` or non-None `LastPrimaryStatusEffect` -> typed `NotRead`, nothing written; mistyped field or
   failing `Heap::check_write_in` -> `VmError::Script`, nothing written and `GetSkillManager` not dispatched;
   `WillowPlayerController` with `GlobalSkillManager` None -> lazy creation refused write-free (or run only during
   commit after preflight passes, preserving typed stop and partial-writes mark if writes occurred);
2. `NotifySkillEvent`: events 30, 34, 38, 39 with matching skill and no damage data -> typed `NotPorted` (not
   `NotRead`), flag unchanged; empty skills -> `bAllowSkillActivation` true;
3. `ClearPostProcessOverlayQueue`: `-1` clears all; `1` on 3 entries leaves only former index 1 at index 0; `0` on 3
   entries leaves only index 0; non-struct array -> `VmError::Script`;
4. `PlayCameraAnim` / `StopCameraAnim`: `CameraAnimPlayer` None -> no-op; non-None -> typed `NotRead`;
5. `IsLocalController`: `Controller` / `WillowMind` -> `true`; `WillowPlayerController` standalone -> `true`; networked
   -> delegates to `IsLocalPlayerController`;
6. `StopSounds` / `MarkDLEsForUpdate`: empty `Components` -> no-op; unloaded entry -> typed `NotRead`; `AkComponent` /
   `DynamicLightEnvironmentComponent` entry -> typed `NotPorted` with headless presentation off, logged no-op with
   headless presentation on (Reference unchanged);
7. `SetCollision`: no flag change -> no-op (no `CollisionChanged`, no `bNetDirty`); `bBlockActors` toggled with
   `bCollideActors` unchanged -> writes `bBlockActors`, raises `CollisionChanged`, sets `bNetDirty` true;
   `bCollideActors` changed -> typed `NotRead`, nothing written;
8. `IsUsingVehicleEx`: `WillowPlayerPawn` with `bCheckDrivenVehicle` false -> sets out `Vehicle` to None and returns
   `false` without reading `DrivenVehicle`; `WillowPlayerPawn` with `bCheckDrivenVehicle` true and `DrivenVehicle` None
   -> sets out `Vehicle` to None and returns `false`; `DrivenVehicle` non-None -> typed `NotRead`; malformed out
   storage failing `NativeCall::check_out` -> `VmError::Script`, nothing written;
9. `TermRagdoll`: `Mesh` None or `Mesh != CollisionComponent` -> `false`, nothing written; `Mesh == CollisionComponent`
   -> typed `NotRead`;
10. `SetLocation` / `NoFailSetPawnLocation` / `SetRotation`: static/immovable after play began -> `false`, nothing
    written; `SetRotation` with identical rotation -> `true` no-op; `SetRotation` on `!bCollideActors` controller ->
    writes `Rotation`, returns `true`; `NoFailSetPawnLocation` on `!bCollideActors` empty-`Attached` unbased actor ->
    sets `bJustTeleported` and `Location`, returns `true`; `bCollideActors` true on `NoFailSetPawnLocation` or
    `SetRotation` -> logged teleport write ONLY when explicit headless teleport setting is on and no collision geometry
    is held, otherwise typed `NotRead` (including when collision geometry is held); `Actor.SetLocation` when collision
    checks apply -> refusal preserved even with headless teleport on (Reference unchanged);
11. `ResetAI`: no AI context or empty registered AI list -> no-op; non-empty registered AI list -> typed `NotRead`
    (never substituting a live-actor scan);
12. `RefreshPawnGearLikenessComponents`: empty inventory/mesh/slots -> zeroes the two byte counters; active slot or
    mesh -> typed `NotRead`;
13. `SetHidden`: unchanged -> no-op; changed with empty `Components` -> sets `bHidden` and `bNetDirty`; changed with
    non-empty `Components` -> typed `NotPorted` before any write when headless presentation is off, and commits both
    `bHidden` and `bNetDirty` with a logged harness input when headless presentation is on (Reference unchanged).

## Open questions

1. **UNVERIFIED:** every rule above.
2. **By fit:** `WillowPlayerController.CameraAnimPlayer` (section 5.4; `class_layout.py` stops on `DynamicFlagDefLookup`
   before that offset).
3. **Not read in full:** `WillowPlayerController.NotifyRecentDamage` HUD feedback; `ClearAllStatusEffects` non-empty
   per-effect removal; `ResetAI` per-entry AI reset virtuals; `TermRagdoll` active physics teardown; `Actor.SetLocation`
   / `SetRotation` touch updates when `bCollideActors` is true.
4. **Hub rulings settled (2026-12-04, decision `2026-12-04-05`):** approved explicit headless Off presentation stand-ins
   (logged as harness inputs, Reference unchanged, UNVERIFIED) for `WillowPlayerController.NotifyRecentDamage`,
   `WillowPawn.StopSounds`, `WillowPlayerPawn.MarkDLEsForUpdate`, and `Actor.SetHidden`'s component refresh (retaining
   state writes); approved headless no-geometry teleport stand-ins for `NoFailSetPawnLocation` and `Actor.SetRotation`
   ONLY when no collision geometry is installed (preserving `Actor.SetLocation`'s refusal); declined a slice no-op for
   `WillowGameInfo.ResetAI` over non-empty registered AI lists (keep typed `NotRead`).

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
