# Shield penetration, `Actor.SetLocation`, remaining `Skill.NotifySkillEvent` cases, and `PlayUIAkEvent` (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon). Lane ANALYST-SHIELD-PENETRATION-AND-SETLOCATION (decision 2026-12-04-09),
the analyst half of the clean room: **another lane implements this note.** Raw output stays under ignored
`local/analysis/spsl/`. This note is in our own words: no decompiler output, pseudo-code, addresses, offsets or
listing structure. **Every rule here is UNVERIFIED in the running game.**

**Why.** Four bounded remaining unread slices across combat links 3 to 5 and 13 to 14:
1. **Shield-penetration roll in `WillowDamagePipeline.AdjustDamage`:** clears `#822`'s remaining unresolved
   shield-penetration refusal by documenting the exact attribute, threshold, RNG formula and stage 10 bypass writes of
   `WillowDamageSource.ShouldDamageSourcePenetrateShields`.
2. **`Actor.SetLocation` (`FarMoveActor` / `FindSpot` / `CheckEncroachment` / `FindTouchingActors`):** settles link
   14's `ResurrectAtLocation` (`SetLocation` -> `NoFailSetPawnLocation` fallback), showing when `SetLocation` returns
   `false` vs `true`, what fields it reads and writes, and how no-geometry vs held-geometry worlds behave.
3. **Remaining unread switch cases in `Skill.NotifySkillEvent`:** closes the unread event table in
   NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md section 5 (events `11, 14, 17..=22, 27..=29, 32, 33, 35, 36, 40..=42`, plus
   the `Pipeline != None` controller write target), so every `ESkillEventType` (`0..=42`) is now read.
4. **`WillowPlayerController.PlayUIAkEvent` (and `WillowPlayerPawn.PlayUIAkEvent`):** confirms directly from the C++
   and script chain that it is pure Wwise audio presentation with zero gameplay writes, plus its null guards.

## 1. Evidence

- **bl-sdk live reads:** none. No session was granted.
- **The script** (`research/script_disasm.py` and cooked package export tables in `Engine.upk` and `WillowGame.upk`):
  `Engine.PlayerController.ClientPlayAkEvent`; `SkillDefinition.ESkillKillEvents` (`SKE_KilledEnemy`,
  `SKE_KilledByEnemy`); `SkillDefinition` native event function exports; `WillowPlayerController` attribute exports
  (`PercentChanceInstigatedBulletDmgIgnoresShields`, `LastKillExcessDamageDealt`); `Engine.DamagePipeline.
  DamageEventSummary` field list.
- **The natives:** Ghidra 12.1.4, headless and read-only, under `tools/ue_lock.ps1`. Read:
  - `WillowDamageSource.ShouldDamageSourcePenetrateShields` and `CanDamageSourceBeAbsorbedByShields` (execs, bodies,
    class helpers for `WillowDmgSource_Bullet`, `WillowDmgSource_Rocket`, `WillowPlayerController`), and the stage 10
    bypass branch of `WillowDamagePipeline.AdjustDamage`;
  - `Actor.SetLocation` (exec, helper), `UWorld.FarMoveActor`, `UWorld.FindSpot` (confirmed identical to
    NATIVE_SPAWN_PLACEMENT.md), `UWorld.CheckEncroachment` (confirmed identical to NATIVE_ENCROACHMENT_CHECK.md,
    called with `bTouch = false`), `Actor.FindTouchingActors`, `Actor.GetCylinderExtent`, and `Actor.IsEncroacher`;
  - `Skill.NotifySkillEvent` (full switch table `0..=42`), the `SkillKillEventData` / `SkillDamagedEventConstraintData`
    constraint filter, `DamagePipeline.GetDamageTypeDef`, `StatusEffectDefinition` cast helper, `IStatusEffectTarget`
    query helper, and every event-firing helper for events `11, 14, 17..=22, 27..=29, 32, 33, 35, 36, 40..=42`;
  - `WillowPlayerController.PlayUIAkEvent` (exec and body), `WillowPlayerPawn.PlayUIAkEvent` (exec and virtual override),
    `WillowVehicle.PlayUIAkEvent` (exec), and `PlayerController.WwiseClientHearSound` (exec and `WillowPlayerController`
    virtual override).
- **Field places:** `tools/ghidra/class_layout.py` confirmed:
  - `Engine.Actor` (`bStatic`, `bMovable`, `bCollideWorld`, `bCollideWhenPlacing`, `bCollideComplex`, `bCollideActors`,
    `bNoEncroachCheck`, `bCollideAsEncroacher`, `bJustTeleported`, `bHardAttach`, `bWorldGeometry`,
    `bPushedByEncroachers`, `Location`, `Rotation`, `Physics`, `Base`, `Attached`, `RelativeLocation`, `Touching`,
    `CollisionComponent`);
  - `WillowGame.SkillDefinition` (`KillEvents`), `SkillKillEventData` (extends `SpecializedBehaviorEvent`: `EventType`,
    `EventConstraints`), `SkillDamagedEventConstraintData` (`DamageTypeConstraint`, `DamageSourceConstraint`,
    `bMustBeCriticalDamage`, `bMustBeOneShotKill`), `StatusEffectsComponent.OngoingEffectInfo`
    (`TotalDamageDealtToHealth`, `TotalDamageDealtToShields`, `Duration`).
  - **Identified by layout fit, UNVERIFIED (fitted):**
    `WillowPlayerController.PercentChanceInstigatedBulletDmgIgnoresShields` and
    `WillowPlayerController.LastKillExcessDamageDealt` (both confirmed as `FloatAttributeProperty` exports on
    `WillowPlayerController` in `WillowGame.upk`; roles match NATIVE_DAMAGE_DEATH.md section 7 and the overkill excess
    formula `max(0, FinalDamage - PreviousHealth)`).

## 2. Shield-penetration roll in `WillowDamagePipeline.AdjustDamage`

Refines NATIVE_DAMAGE_DEATH.md section 7 and closes `#822`'s unresolved shield-penetration refusal in stage 10.

### 2.1 What `WillowDamageSource.ShouldDamageSourcePenetrateShields` does

Signature: `static native function bool ShouldDamageSourcePenetrateShields(class<DamageType> DamageSource,
Controller DamageInstigator)`. Stage 10 calls its C++ body with `(Pipeline.DamageSource, Pipeline.DamageInstigator)`
whenever `S_before > 0.0`.

1. Casts `DamageInstigator` to `WillowGame.WillowPlayerController`. If None or not a `WillowPlayerController` (for
   example an AI `WillowMind` or a plain `Controller`): returns **`false`** immediately (no attribute read, no RNG
   call).
2. Checks `DamageSource`: if None, or not `WillowGame.WillowDmgSource_Bullet` (or a subclass of it, walking the class
   super chain): returns **`false`** immediately (no attribute read, no RNG call).
3. Reads `chance = DamageInstigator.PercentChanceInstigatedBulletDmgIgnoresShields` (single-precision float, identified
   by layout fit, UNVERIFIED (fitted)).
4. **Threshold guard:** if `chance <= 0.001` (which covers Maya's default `0.0` and any controller without a
   shield-bypass bonus): returns **`false`** immediately **without calling `rand()`**.
5. **Random roll (only when `chance > 0.001`):** calls the C runtime `rand()` (integers `0..=32767`), computes
   `roll = (rand() as f32) * (1.0 / 32767.0) * 100.0` (single-precision percentage in `[0.0, 100.0]`), and returns
   **`true` iff `roll <= chance`**.

**Stage 10 bypass behavior when `ShouldDamageSourcePenetrateShields` returns `true`:**
- Skips shield surface/pawn modifier evaluation, `CanDamageSourceBeAbsorbedByShields` / `ShieldAbsorbedAmmo`, shield
  absorption, `DamageSeverityPercent`, `RecordRecentDamage`, `Controller.NotifyRecentDamage`, `OnShieldDepleted`, and
  writing `DamageDealtToShields` (leaving `DamageDealtToShields` and `ShieldReduction` at `0.0` and working
  `IncomingDamage` unchanged).
- **Still calls `DamageableInt.SetShieldStrength(S_before)`** with the unchanged `S_before`, which writes `S_before`
  back to `ShieldArmor` and runs `ShieldResourcePool`'s value-change hook. (Stage 10 also calls
  `SetShieldStrength(S_before)` when `S_before <= 0.0`.)

*(Companion read on `CanDamageSourceBeAbsorbedByShields(DamageSource)`: the binary walks the super chain for
`WillowDmgSource_Bullet` only when `DamageSource != WillowDmgSource_Bullet` itself, i.e. strict subclasses of
`WillowDmgSource_Bullet`, and also returns `true` for exact `WillowDmgSource_Rocket`. Inside stage 10, a `true` result
calls `DamageableInt.ShieldAbsorbedAmmo()` and multiplies working damage by `1.0`; any ammo-theft side effect lives
inside `ShieldAbsorbedAmmo`, not read here.)*

### 2.2 Off contract (Stage 10 penetration check and standalone static native)

Keep `ParityMode::Reference` unchanged. Preflight is strictly write-free and load-free (run BEFORE any stage 10 write):
- `DamageInstigator` None: returns `false` (no attribute read, no RNG).
- `DamageInstigator` non-None: must be resident (else typed `NotRead`, never loaded). If not a
  `WillowPlayerController` (load-free `is_child_of`): returns `false`.
- `DamageSource` None: returns `false`. Otherwise `DamageSource` must be resident (else typed `NotRead`) and a class;
  if not equal to or a subclass of `WillowGame.WillowDmgSource_Bullet` (load-free `is_child_of`): returns `false`.
- On a `WillowPlayerController` with a bullet `DamageSource`: validate
  `PercentChanceInstigatedBulletDmgIgnoresShields` declared as scalar `PropKind::Float` or `PropKind::FloatAttribute`
  (`array_dim == 1`, cooked `WillowGame.upk` uses `FloatAttributeProperty`) with a stored finite `Value::Float`, else
  `VmError::Script`.
- Decision from `chance`:
  - `chance <= 0.001`: returns **`false`** cleanly (zero RNG, zero `NotRead`, clearing `#822`'s shield-penetration
    refusal for ordinary player bullet hits where `chance` is 0);
  - `chance >= 100.0`: returns **`true`** deterministically (`roll <= 100.0` always holds for `rand()` in `0..=32767`);
    in stage 10, preflight `SetShieldStrength(S_before)` (and its `ShieldResourcePool` primed-state check) and commit
    `SetShieldStrength(S_before)`, `DamageDealtToShields := 0.0`, `ShieldReduction := 0.0`, `IncomingDamage` unchanged;
  - `0.001 < chance < 100.0`: requires the C runtime `rand()` roll; return typed `NotPorted`,
    "ShouldDamageSourcePenetrateShields: random roll for 0.001 < chance < 100" before any write (unless wired to the
    VM's RNG service).

## 3. `Actor.SetLocation` (`FarMoveActor` / `FindSpot` / `CheckEncroachment` / `FindTouchingActors`)

Closes the unread internals of `Actor.SetLocation` for link 14's `ResurrectAtLocation`, where script calls
`SetLocation` first and falls back to `NoFailSetPawnLocation` only if `SetLocation` returns false.

### 3.1 Exact `UWorld.FarMoveActor` order for `Actor.SetLocation(Vector NewLocation)`

`Actor.SetLocation(NewLocation)` calls `UWorld.FarMoveActor(Actor = Self, DestLocation = NewLocation, bTest = false,
bNoCheck = false, bAttachedMove = false)`. (`WillowPlayerController.NoFailSetPawnLocation(P, Loc)` calls the same
routine with `bNoCheck = true`.)

1. **Static / immovable gate:** if `bStatic` is true or `bMovable` is false after the world has begun play: returns
   **`false`** immediately, with zero writes and zero component, touch or zone calls.
2. **`FindSpot` (when `!bNoCheck` AND (`bCollideWorld` OR (`bCollideWhenPlacing` AND `NetMode != NM_Client`))):**
   - Computes extent via `Actor.GetCylinderExtent()`: if `CollisionComponent` is attached and is a `CylinderComponent`,
     uses `(CollisionRadius, CollisionRadius, CollisionHeight)`; otherwise calls `Actor.GetBoundingCylinder`
     (NATIVE_SPAWN_EXTENT.md).
   - Calls the **exact same `UWorld.FindSpot`** documented in NATIVE_SPAWN_PLACEMENT.md section 3 (box test at
     `DestLocation` using `bCollideComplex`, with slice/corner/sweep nudges if blocked, updating `DestLocation` in
     place). `FindSpot` tests only world geometry (BSP and `bWorldGeometry` actors, plus movers in sweeps); pawns and
     ordinary actors are never tested.
   - If `FindSpot` returns `false`: sets `success = false` and **skips `CheckEncroachment`**.
   - **When no world collision geometry exists (`NoLevel`):** `FindSpot`'s first box test is immediately clear, so
     `FindSpot` succeeds at the exact requested `DestLocation` without moving it.
3. **`CheckEncroachment` (when `success` is still `true`, `!bTest`, `!bNoCheck`, and `!bNoEncroachCheck`):**
   - Calls the **exact same `UWorld.CheckEncroachment`** documented in NATIVE_ENCROACHMENT_CHECK.md section 2, EXCEPT
     `FarMoveActor` passes **`bTouch = false`** (whereas spawn passes `bTouch = true`), so `CheckEncroachment` here
     checks only blocking overlaps and sends **no touches** of its own.
   - Inside `CheckEncroachment`: if **`!Actor.bCollideActors`**, returns `0` (not encroached) immediately with no
     writes.
   - Otherwise: if `Actor` is an encroacher (`PHYS_RigidBody`, `PHYS_Interpolating` or `bCollideAsEncroacher`),
     temporarily writes `DestLocation`/`Rotation` and updates components; queries the world's actor collision hash
     (returns empty if the world has no hash); checks non-self, non-world-geometry, non-based-on-self blocking overlaps
     (`BlockZeroExtent` / `BlockNonZeroExtent`, `IsBlockedBy`, optional push of `bPushedByEncroachers` movers, and
     `IsEncroachedBy`). If encroached: restores `Location`/`Rotation`, updates components, and sets `success = false`.
4. **External location-change guard:** if `Actor.Location` changed during step 2 or 3, `!bTest`, and `!IsEncroacher()`
   (`bCollideActors` with `PHYS_RigidBody`, `PHYS_Interpolating` or `bCollideAsEncroacher`): returns `success`
   immediately without writing `Location`.
5. **Commit (only when `success == true`):**
   - Sets `bJustTeleported := true`;
   - When `!bAttachedMove`: calls `Actor.SetBase(None, (0, 0, 1), bNotifyActor = true, None)`;
   - Moves every non-None entry of `Attached` recursively by `(DestLocation - OldLocation)` with `bAttachedMove = true`
     and the same `bNoCheck`;
   - Writes `Actor.Location := DestLocation`.
6. **Post-move update (runs whenever `!bTest`, EVEN WHEN `success == false`):**
   - Calls `Actor.UpdateComponents(false, true)`;
   - If `bAttachedMove`, `Base != None`, `!bHardAttach`, `Physics != PHYS_Interpolating` and `BaseSkelComponent` is
     None, recomputes `RelativeLocation := Location - Base.Location`;
   - **Touch update (only when `bCollideActors` is set):** calls `Actor.FindTouchingActors()`:
     - queries the world's actor collision hash at `Actor.Location` / `Actor.Rotation` (returns empty if the world has
       no collision hash);
     - for each non-self, non-based-on-self, non-`WorldInfo`, non-blocking overlapping primitive whose collision flags
       match zero/non-zero extent, marks the actor overlapping and calls `BeginTouch` on both actors;
     - walks `Actor.Touching`: for each non-None actor no longer in the overlapping set, calls `EndTouch(other, false)`.
     - **With an empty collision hash (no overlaps) and empty `Touching`:** makes zero writes and sends zero events.
7. **Zone update (only when `success == true`):** calls `Actor.SetZone(bTest = false, bForceRefresh = false)`.
8. Returns `success` (`true` or `false`).

### 3.2 Geometry vs no-geometry behavior and Off contract for `Actor.SetLocation`

Keep `ParityMode::Reference` unchanged.

- **Preflight** (write-free, load-free, before any write):
  - receiver resident; arg 0 is a `Vector` struct (`X`, `Y`, `Z` finite `Value::Float`, `array_dim == 1`), else
    `VmError::Script`;
  - declares scalar (`array_dim == 1`) `bStatic`, `bMovable`, `bCollideWorld`, `bCollideWhenPlacing`,
    `bCollideComplex`, `bCollideActors`, `bNoEncroachCheck`, `bCollideAsEncroacher`, `bJustTeleported` (bools),
    `Physics` (byte), `Location` (Vector struct), `Base` (object), `Attached` (array of objects) and `Touching` (array
    of objects), else `VmError::Script`.
- **Static / immovable after play began:** returns `false` with zero writes (no collision service needed).
- **Non-None `Base` or non-empty `Attached` or non-empty `Touching`:** typed `NotRead` (naming `SetBase`, `Attached`
  or `FindTouchingActors` un-touch), before any write.
- **When collision checks do NOT apply** (`!bCollideWorld`, `!bCollideWhenPlacing` or `NetMode == NM_Client`, and
  either `bNoEncroachCheck` or `!bCollideActors`, plus `!bCollideActors` so `FindTouchingActors` does not run):
  dry-run `bJustTeleported := true` and `Location := NewLocation` via `Heap::check_write_in`; commit both; return
  `true` (note: `SetZone` is unread; keep `NotRead` if zone tracking is required, or log alongside teleport).
- **When collision checks DO apply (`bCollideWorld`, `bCollideWhenPlacing` off-client, or `!bNoEncroachCheck` with
  `bCollideActors`), two cases:**
  1. **A `SpawnCollision` service is installed (`ow_world::placement::collision_model` is `Some`):**
     - Run the shared `FindSpot` (`ow_world::placement`) when `bCollideWorld` is true, or when `bCollideWhenPlacing` is
       true and `NetMode` is not `NM_Client`. If `FindSpot` returns `false` (blocked spot): `SetLocation` returns
       **`false`** cleanly without writing `Location` or `bJustTeleported` (letting `ResurrectAtLocation` fall through
       to `NoFailSetPawnLocation`). If `FindSpot` returns `true` with an adjusted location `L`: keep `L` as the
       destination.
     - Run `CheckEncroachment` (`bTouch = false`) when `bNoEncroachCheck` is false and `bCollideActors` is true,
       reusing NATIVE_ENCROACHMENT_CHECK.md section 3's Off boundaries (clear -> proceed; colliding primitive attach
       step or blocking overlap -> typed `NotRead` before any write).
     - On `bCollideActors` true: `FindTouchingActors` overlap query (with `Touching` empty) and `SetZone` are not yet
       ported -> typed `NotRead` when geometry is held (unless `NoLevel` / explicit headless no-geometry ruling below
       applies).
  2. **No collision geometry is installed (`collision_model` is `None`, or `NoLevel` with no geometry) — settled hub
     ruling (2026-12-04, decision `2026-12-04-09`, extending decision `2026-12-04-05`, Off only, `Reference` unchanged,
     UNVERIFIED):**
     - **When the explicit headless no-geometry teleport setting is enabled:** ONLY when no collision geometry /
       `SpawnCollision` service is installed AND `Base` is None, `Attached` is empty, and `Touching` is empty, dry-run
       and commit `bJustTeleported := true` and `Location := NewLocation`, log a harness input, and return `true`.
     - **When collision geometry IS held, or when the headless teleport setting is off:** keep the real
       `FindSpot`/`CheckEncroachment` check or return `LayerAbsent` ("collision (the world's collision service, a
       SpawnCollision)") / typed `NotRead` before any write.

## 4. Remaining switch cases in `Skill.NotifySkillEvent`

Closes every remaining unread event in NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md section 5 (events `11, 14, 17..=22,
27..=29, 32, 33, 35, 36, 40..=42`) plus the `Pipeline != None` controller write target. Combined with earlier notes,
all 43 `ESkillEventType` values (`0..=42`, plus `>= 43` no-op) are now read.

### 4.1 Entry prelude when `Pipeline` is non-None

Inside `Skill.NotifySkillEvent(EventType, EventRecipient, DamageSource, Pipeline, ContextObject)` (after confirming
`Definition != None`, `State != Deactivated`, and when `State == Paused` only allowing events `1` and `2`):
- If `Pipeline` is non-None:
  - reads `FinalDamage = Pipeline.DamageSummary.FinalDamage`, `ShieldDamage = Pipeline.DamageSummary.
    DamageDealtToShields`, `bWasCrit = Pipeline.DamageSummary.bWasCrit`, and `PreviousHealth = Pipeline.DamageSummary.
    PreviousHealth`;
  - computes `ExcessDamage = max(0.0, FinalDamage - PreviousHealth)` (clamped below at `0.0`);
  - if `SkillInstigator` is non-None and casts to `WillowPlayerController`: writes
    **`WillowPlayerController.LastKillExcessDamageDealt := ExcessDamage`** (identified by layout fit, UNVERIFIED
    (fitted)).
- If `Pipeline` is None: `FinalDamage = 0.0`, `ShieldDamage = 0.0`, `bWasCrit = false`, `ExcessDamage = 0.0`, and
  nothing is written to the controller.

### 4.2 Complete table of remaining switch cases

| Event | Enum name | Behavior event fired on `Skill.ConsumerHandle` | Parameters passed (in order) | Extra conditions / notes |
|---|---|---|---|---|
| 11 | `SEVT_KilledEnemy` | Each matching `Definition.KillEvents` entry's custom `FName` | `(SkillInstigator, EventRecipient, bWasCrit, FinalDamage, ShieldDamage, ExcessDamage)` | Matches `KillEvents` entries with `EventType == 0` (`SKE_KilledEnemy`) whose `EventConstraints` pass (section 4.3) |
| 14 | `SEVT_KilledByEnemy` | Each matching `Definition.KillEvents` entry's custom `FName` | `(SkillInstigator, EventRecipient, bWasCrit, FinalDamage, ShieldDamage, ExcessDamage)` | Matches `KillEvents` entries with `EventType == 1` (`SKE_KilledByEnemy`) whose `EventConstraints` pass (section 4.3) |
| 17 | `SEVT_WeaponZoomed` | `OnWeaponZoomed` | `(SkillInstigator)` | Always fires on active skill |
| 18 | `SEVT_WeaponUnzoomed` | `OnWeaponUnzoomed` | `(SkillInstigator)` | Always fires on active skill |
| 19 | `SEVT_WeaponShotMissed` | `OnMissedWeaponShot` | *(none)* | Passes zero event parameters (consumer handle only) |
| 20 | `SEVT_WeaponFired` | `OnWeaponFired` | `(SkillInstigator, ContextObject)` | Always fires on active skill |
| 21 | `SEVT_WeaponReloaded` | `OnWeaponReloaded` | `(SkillInstigator, ContextObject)` | Always fires on active skill |
| 22 | `SEVT_PlayerDeathAverted` | `OnPlayerDeathAverted` | `(SkillInstigator)` | Always fires on active skill |
| 27 | `SEVT_MeleeOverrideSkillActivated` | `OnMeleeOverrideSkillActivated` | `(SkillInstigator)` | Always fires on active skill |
| 28 | `SEVT_ThrowGrenadeOverrideSkillActivated` | `OnThrowGrenadeOverrideSkillActivated` | `(SkillInstigator)` | Always fires on active skill |
| 29 | `SEVT_WeaponSwapped` | `OnWeaponSwapped` | `(SkillInstigator, ContextObject)` | Always fires on active skill |
| 32 | `SEVT_ShieldFull` | `OnShieldFull` | `(SkillInstigator)` | Always fires on active skill |
| 33 | `SEVT_WeaponStartReload` | `OnWeaponStartReload` | `(SkillInstigator, ContextObject)` | Always fires on active skill |
| 35 | `SEVT_WeaponManuallyReloaded` | `OnWeaponManuallyReloaded` | `(SkillInstigator, ContextObject)` | Always fires on active skill |
| 36 | `SEVT_AppliedStatusEffectToEnemy` | `OnAppliedStatusEffectToEnemy` | `(SkillInstigator, EventRecipient, ContextObject)` | Always fires on active skill |
| 40 | `SEVT_OnStatusEffectTypeBegin` | `OnStatusEffectTypeBegin` | `(SkillInstigator, StatusEffectDef.StatusEffectType [byte])` | Only fires when `ContextObject` casts to `StatusEffectDefinition` |
| 41 | `SEVT_OnStatusEffectTypeEnd` | `OnStatusEffectTypeEnd` | `(SkillInstigator, StatusEffectDef.StatusEffectType [byte], TotalDamageDealtToHealth, TotalDamageDealtToShields, Duration)` | Only fires when `ContextObject` casts to `StatusEffectDefinition` and `EventRecipient` implements `IStatusEffectTarget`; reads the three floats from `GetStatusEffectsComponent().OngoingEffects[StatusEffectType]` (or `0.0, 0.0, 0.0` if component is None or index out of bounds) |
| 42 | `SEVT_MeleeAttack` | `OnMeleeAttack` | `(SkillInstigator)` | Always fires on active skill |

### 4.3 `SkillDamagedEventConstraintData` filter (events 11 and 14)

Used by `KillEvents` (events 11 and 14) and `DamageEvents`:
- If `EventConstraints` is empty: returns **`true`** (matches unconditionally).
- If `EventConstraints` is non-empty: returns **`true`** if **any** entry satisfies all four constraints:
  1. `DamageTypeConstraint` is None, OR `Pipeline` is non-None and `Pipeline.GetDamageTypeDef()` equals
     `DamageTypeConstraint`;
  2. `DamageSourceConstraint` is None, OR `DamageSource` is non-None and `is_child_of(DamageSourceConstraint)`;
  3. `bMustBeCriticalDamage` is false, OR (`Pipeline != None` and `Pipeline.DamageSummary.bWasCrit` is true);
  4. `bMustBeOneShotKill` is false, OR (`Pipeline != None` and `Pipeline.DamageSummary.bWasOneShotKill` is true).

### 4.4 Off update to `SkillEffectManager.NotifySkillEvent`

Updates NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md section 5.1:
- **Every event `0..=42` (plus `>= 43` no-op) is now read.** On a matching active skill (with `State != Deactivated`,
  and when `Paused` only events `1` or `2`):
  - any event whose behavior dispatch is not yet wired answers typed **`NotPorted`** ("NotifySkillEvent: the skill's
    handler") instead of `NotRead`, **including** when `Pipeline` is `Value::Object(Some(_))` (since the
    `LastKillExcessDamageDealt` write rule is now read; validate `LastKillExcessDamageDealt` scalar float /
    `FloatAttribute` (`array_dim == 1`, cooked `WillowGame.upk` uses `FloatAttributeProperty`) and finite
    `FinalDamage`/`PreviousHealth` in preflight, `VmError::Script` on mismatch);
  - no-op cases on a matching active skill can even succeed cleanly without behavior dispatch: events `4..=9, 12, 13,
    15, 16, 25, 26` and `>= 43` (with `Pipeline` None), event `40` when `ContextObject` is not a
    `StatusEffectDefinition`, event `41` when `ContextObject` is not a `StatusEffectDefinition` or `EventRecipient`
    does not implement `IStatusEffectTarget`, and events `11` / `14` when no `KillEvents` entry matches (checked
    load-free in preflight).

## 5. `WillowPlayerController.PlayUIAkEvent` (and `WillowPlayerPawn.PlayUIAkEvent`)

Confirms NATIVE_CONTROLLER_HELPERS.md directly from the C++ and script bodies.

### 5.1 Exact C++ and script chain

1. **`WillowPlayerController.PlayUIAkEvent(AkEvent Event)`:**
   - If `Event == None`: returns immediately (zero calls, zero writes).
   - Otherwise: calls script event `ClientPlayAkEvent(Event)` on `Self`.
2. **`Engine.PlayerController.ClientPlayAkEvent(AkEvent Event)` (script):**
   - Calls native `WwiseClientHearSound(Event, Self, Location, true, false)` and discards the returned handle.
3. **`Engine.PlayerController.WwiseClientHearSound(Event, SoundActor, Location, bStopWhenOwnerDestroyed, ...)`:**
   - If `Event == None`: returns zero handle immediately.
   - When `SoundActor` (`Self`) is non-None: queries the controller's Wwise actor-component helper, registers with the
     global Wwise audio device if initialized, and posts the Wwise event. When no Wwise audio device is initialized
     (headless mode), returns a zero handle immediately with **zero gameplay writes**.
4. **`WillowPlayerPawn.PlayUIAkEvent(AkEvent Event)`:**
   - If `Event == None`, or `Pawn.Controller` is None or not a `WillowPlayerController`: returns immediately (zero
     calls, zero writes).
   - Otherwise: calls `WillowPlayerController.PlayUIAkEvent(Event)` on `Pawn.Controller`.

**Verdict:** 100% pure Wwise audio presentation with zero gameplay field writes.

### 5.2 Off contract (settled hub ruling `2026-12-04-09`)

Keep `ParityMode::Reference` unchanged. Preflight is write-free and load-free:
- **`WillowPlayerController.PlayUIAkEvent(Event)`:**
  - receiver resident; arg 0 is `Value::Object(None)` or `Value::Object(Some(_))` (wrong kind -> `VmError::Script`);
  - if arg 0 is `Value::Object(None)`: return nothing cleanly (no-op, no headless setting needed);
  - if arg 0 is `Value::Object(Some(_))`: under settled hub ruling `2026-12-04-09` (extending decision
    `2026-12-04-05`'s explicit Off headless presentation setting, `Reference` unchanged, UNVERIFIED), return nothing
    and log a harness input without loading the `AkEvent` asset; when that headless setting is off, return typed
    `NotPorted`, "WillowPlayerController.PlayUIAkEvent: Wwise UI audio".
- **`WillowPlayerPawn.PlayUIAkEvent(Event)`:**
  - receiver resident; declares `Controller` as scalar object (`array_dim == 1`, else `VmError::Script`); arg 0 is
    object or None (`VmError::Script` otherwise);
  - if arg 0 is None, or `Controller` is None, or `Controller` is a resident non-`WillowPlayerController`: return
    nothing cleanly (no-op);
  - if `Controller` is unloaded: typed `NotRead`;
  - if `Controller` is a resident `WillowPlayerController` and arg 0 is non-None: same headless presentation rule as
    `WillowPlayerController.PlayUIAkEvent`.

## 6. Tests (synthetic fixtures)

**Shield penetration:**
1. Non-player instigator (`WillowMind` or None) or non-bullet `DamageSource` (`WillowDmgSource_Melee`, None): returns
   `false` without reading `PercentChanceInstigatedBulletDmgIgnoresShields` or calling RNG.
2. `WillowPlayerController` with `WillowDmgSource_Bullet` (or subclass) and
   `PercentChanceInstigatedBulletDmgIgnoresShields == 0.0` (and `0.001`): returns `false` with zero RNG; stage 10
   proceeds to normal shield absorption (no penetration refusal).
3. `PercentChanceInstigatedBulletDmgIgnoresShields == 100.0`: returns `true`; stage 10 skips shield absorption,
   `RecentDamage`, `NotifyRecentDamage` and `OnShieldDepleted`, leaves `IncomingDamage` unchanged, writes
   `ShieldReduction := 0.0` and `DamageDealtToShields := 0.0`, and writes `S_before` back via `SetShieldStrength`.
4. `PercentChanceInstigatedBulletDmgIgnoresShields == 50.0` (`0.001 < chance < 100`): typed `NotPorted` before any
   write (until RNG wired).
5. Mistyped / fixed-array (`array_dim > 1`) / `NaN` / infinite `PercentChanceInstigatedBulletDmgIgnoresShields`:
   `VmError::Script` before any write; unloaded instigator or `DamageSource`: typed `NotRead`; Reference unchanged.

**`Actor.SetLocation`:**
1. Static or non-movable actor after play began: returns `false`, zero writes (no collision service required).
2. Non-colliding actor (`!bCollideWorld`, `!bCollideWhenPlacing`, `!bCollideActors`, `Base` None, `Attached` empty,
   `Touching` empty): sets `bJustTeleported := true`, `Location := NewLocation`, returns `true`.
3. `SpawnCollision` installed with blocked world geometry: `FindSpot` fails -> `SetLocation` returns `false` with
   `Location` and `bJustTeleported` unchanged (enabling `ResurrectAtLocation`'s `NoFailSetPawnLocation` fallback).
4. `SpawnCollision` installed with clear world geometry and `bCollideActors` true: respects encroachment/touch
   refusal when geometry is held; with no collision geometry installed: `LayerAbsent` when headless no-geometry
   teleport is off, or logged teleport write returning `true` under settled hub ruling `2026-12-04-09` (still refusing
   when `Base` non-None, `Attached` non-empty, `Touching` non-empty, or geometry held).
5. Non-finite `NewLocation` vector or mistyped / fixed-array (`array_dim > 1`) flag declaration: `VmError::Script`
   before any write; Reference unchanged.

**`Skill.NotifySkillEvent` remaining cases:**
1. Matching active skill with `Pipeline` None across events `11, 14, 17..=22, 27..=29, 32, 33, 35, 36, 40..=42`:
   every handled event reports typed `NotPorted` (no longer `NotRead`) before any write.
2. Event `11` / `14` with `KillEvents` empty or `EventConstraints` not matching (`DamageTypeConstraint`,
   `DamageSourceConstraint`, `bMustBeCriticalDamage`, `bMustBeOneShotKill`): no event fires; with `Pipeline` None,
   completes cleanly.
3. Event `40` with non-`StatusEffectDefinition` `ContextObject` and event `41` with non-`IStatusEffectTarget`
   `EventRecipient`: no event fires.
4. `Pipeline` non-None with mistyped / fixed-array `LastKillExcessDamageDealt` or non-finite `FinalDamage` /
   `PreviousHealth`: `VmError::Script` before any write; Reference unchanged.

**`PlayUIAkEvent`:**
1. `WillowPlayerController.PlayUIAkEvent(None)`: no-op even when headless presentation is off.
2. `WillowPlayerController.PlayUIAkEvent(AkEvent)` (including unloaded `AkEvent` reference): typed `NotPorted` when
   headless presentation is off; logged no-op without loading `AkEvent` when headless presentation is on.
3. `WillowPlayerPawn.PlayUIAkEvent(AkEvent)` with None `Controller` or `WillowMind` controller: no-op even when
   headless presentation is off; with `WillowPlayerController`: same headless rule as controller; unloaded
   `Controller`: typed `NotRead`; Reference unchanged.

## Open questions and settled hub rulings

1. **UNVERIFIED:** every rule above (no bl-sdk session was run).
2. **Fitted fields:** `WillowPlayerController.PercentChanceInstigatedBulletDmgIgnoresShields` and
   `WillowPlayerController.LastKillExcessDamageDealt` are identified by layout fit, UNVERIFIED (fitted).
3. **Not read:** `Actor.SetZone` internals (step 7 of `FarMoveActor`); `WillowPlayerPawn.ShieldAbsorbedAmmo` body;
   `Actor.UpdateComponents` render-proxy refresh; `WillowVehicle.PlayUIAkEvent` native implementation.
4. **Settled hub rulings (2026-12-04, decision `2026-12-04-09`, extending `2026-12-04-05`, Off only, `Reference`
   unchanged, UNVERIFIED):**
   - **`WillowPlayerController.PlayUIAkEvent` / `WillowPlayerPawn.PlayUIAkEvent`:** approved as headless Off
     presentation no-ops when the explicit headless presentation setting is enabled (logged as harness inputs, no
     `AkEvent` load).
   - **`Actor.SetLocation` on no-geometry headless worlds (link 14):** approved to extend the no-geometry headless
     teleport stand-in ONLY when no collision geometry / `SpawnCollision` service is installed AND `Base` is None,
     `Attached` is empty, and `Touching` is empty (logged as a harness input); whenever collision geometry is held (or
     the headless setting is off), keep the real `FindSpot`/`CheckEncroachment` check or typed refusal.

## Live checks that would confirm the rules (bl-sdk, the RTSE way; none run, no session granted)

1. **Shield penetration.** Fire bullet shots from Maya with `PercentChanceInstigatedBulletDmgIgnoresShields` at `0`
   (verify zero bypasses and normal shield absorption), then boosted to `100` via a temporary test modifier (verify
   shield strength stays unchanged while health drops by full damage and `ShieldReduction == 0`).
2. **`Actor.SetLocation` on respawn.** Hook `WillowPlayerPawn.ResurrectAtLocation` during link 14 bleed-out respawn
   and log `SetLocation`'s return value, `bJustTeleported`, `Location`, `Base` and `Touching` before and after.
3. **`Skill.NotifySkillEvent` events 11 and 40/41.** With an active kill skill and an incendiary weapon, log
   `WillowPlayerController.LastKillExcessDamageDealt` after an overkill bullet kill and hook
   `SkillDefinition.OnStatusEffectTypeBegin` / `OnStatusEffectTypeEnd` to check argument values.
4. **`PlayUIAkEvent`.** Hook `WillowPlayerController.PlayUIAkEvent` and `PlayerController.ClientPlayAkEvent` during
   down-state setup: verify `None` skips `ClientPlayAkEvent` and non-`None` calls only `WwiseClientHearSound` with no
   gameplay state writes.
