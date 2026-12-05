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
Controller DamageInstigator)`. Stage 10 consults this rule with `(Pipeline.DamageSource, Pipeline.DamageInstigator)`
whenever `S_before > 0.0`.

- **Early rejections (no attribute read, no RNG draw):** the rule answers `false` without touching attributes or RNG
  when `DamageInstigator` is `None` or not a `WillowGame.WillowPlayerController` (for example an AI `WillowMind` or a
  plain `Controller`), or when `DamageSource` is `None` or neither `WillowGame.WillowDmgSource_Bullet` nor a subclass
  of it.
- **Threshold guard (no RNG draw):** for a `WillowPlayerController` instigator and a bullet `DamageSource`, the rule
  reads `chance = DamageInstigator.PercentChanceInstigatedBulletDmgIgnoresShields` (single-precision float, identified
  by layout fit, UNVERIFIED (fitted)). Whenever `chance <= 0.001` (covering Maya's default `0.0` and any controller
  without a shield-bypass bonus), it answers `false` without drawing from the RNG.
- **Random roll (only when `chance > 0.001`):** draws from the C runtime `rand()` (integers `0..=32767`), converts the
  draw to a single-precision percentage `roll = (rand() as f32) * (1.0 / 32767.0) * 100.0` in `[0.0, 100.0]`, and
  answers `true` iff `roll <= chance`.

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

### 3.1 Behavioral rules for `UWorld.FarMoveActor` (`Actor.SetLocation` and `NoFailSetPawnLocation`)

`Actor.SetLocation(NewLocation)` invokes `UWorld.FarMoveActor` as a top-level, non-test move with collision checks
enabled. `WillowPlayerController.NoFailSetPawnLocation(P, Loc)` invokes the same routine as a top-level, non-test move
with collision checks disabled.

#### Refused movement

- **Static or immovable actor:** once the world has begun play, attempting to move a static actor (`bStatic`) or an
  immovable actor (`bMovable` clear) is refused immediately. The call answers `false` with zero field writes and skips
  all component, touch, and zone updates.
- **World-placement failure:** when collision checks are enabled and the actor participates in world placement
  (`bCollideWorld`, or `bCollideWhenPlacing` off-client, i.e. `NetMode != NM_Client`), the routine computes the actor's
  cylinder extent (using `CollisionComponent`'s `CollisionRadius` and `CollisionHeight` when it is an attached
  `CylinderComponent`, otherwise `Actor.GetBoundingCylinder`, NATIVE_SPAWN_EXTENT.md) and runs the shared
  `UWorld.FindSpot` search (NATIVE_SPAWN_PLACEMENT.md section 3, using `bCollideComplex` against BSP, `bWorldGeometry`
  actors, and swept movers, never ordinary actors or pawns). If `FindSpot` finds no clear spot, the move is refused
  without running the actor encroachment check. When a world has no level geometry, `FindSpot`'s first box test is
  clear and keeps the requested destination unchanged.
- **Actor encroachment failure:** when collision checks are enabled, placement succeeded (or did not apply), and the
  actor checks actor encroachment (`bCollideActors` set and `bNoEncroachCheck` clear), the routine runs the shared
  `UWorld.CheckEncroachment` check (NATIVE_ENCROACHMENT_CHECK.md section 2) in non-touching mode (`bTouch = false`),
  testing only blocking overlaps and sending no touch events. Actors with `bCollideActors` clear pass immediately. An
  encroacher (`bCollideActors` set **and** either a qualifying physics mode — `PHYS_RigidBody` or `PHYS_Interpolating`
  — or `bCollideAsEncroacher` set) temporarily tests at the candidate destination with refreshed components against the
  actor collision hash (which is empty when the world has no hash), checking non-self, non-world-geometry,
  non-based-on-self blocking overlaps (`BlockZeroExtent` / `BlockNonZeroExtent`, `IsBlockedBy`, optional pushing of
  `bPushedByEncroachers` movers, and `IsEncroachedBy`). If blocked, the actor restores its prior location and rotation,
  refreshes components, and fails the move.
- **External relocation during checks:** if an external callback changed `Actor.Location` during the placement or
  encroachment checks for a non-encroacher actor — that is, any actor not satisfying `bCollideActors` **and**
  (`PHYS_RigidBody`, `PHYS_Interpolating`, or `bCollideAsEncroacher`), so a `PHYS_RigidBody` or `PHYS_Interpolating`
  actor with `bCollideActors` clear is a non-encroacher and takes this early exit — on a non-test move, the routine
  exits immediately without writing `Location`, skips component refresh, `RelativeLocation` recomputation, touch
  refresh, and `Actor.SetZone`, and returns whether the checks had succeeded.
- **Updates that still run after a failed move:** for a non-test move that fails placement or encroachment (other than
  an immediate exit — static/immovable refusal or external-relocation early exit, both of which skip component refresh,
  `RelativeLocation` recomputation, and touch refresh), `Location`, `bJustTeleported`, `Base`, and `Attached` are left
  unchanged and `Actor.SetZone` does not run, **yet the routine still runs component refresh (`Actor.UpdateComponents`),
  then (for eligible attached moves under the rule below) `RelativeLocation` recomputation, and then (when
  `bCollideActors` is set) touch refresh (`Actor.FindTouchingActors`)**.

#### Successful movement

When checks pass (or are bypassed) and no external relocation aborted the move, the routine commits the teleport in
this observable order and returns `true`:

- Marks `bJustTeleported` true.
- For a top-level move (not an attached-child move), detaches the actor from its current base via `Actor.SetBase` with
  a `None` base, upward normal `(0, 0, 1)`, actor notification enabled, and no skeletal component.
- Recursively moves all non-`None` attached children (below) before writing the parent's own `Location` to the
  destination (either the requested point or the adjusted spot returned by `FindSpot`).
- Refreshes components via `Actor.UpdateComponents`, then (for an eligible attached-actor move, below) recomputes
  `RelativeLocation` **between** component refresh and touch refresh.
- When `bCollideActors` is set, refreshes touching overlaps via `Actor.FindTouchingActors` at the actor's location and
  rotation: queries the world's actor collision hash (empty when the world has no hash), calls `BeginTouch` on both
  actors for each new non-self, non-based-on-self, non-`WorldInfo`, non-blocking overlap whose flags match the extent,
  and calls `EndTouch` for each non-`None` entry in `Touching` that is no longer overlapping. When both the collision
  hash and `Touching` are empty, this produces zero writes and zero events.
- Updates the actor's physics zone via `Actor.SetZone` (runs only when the move succeeds).

#### Attached-actor effects

- During a successful commit, after unbasing the parent (if top-level) and **before** writing the parent's new
  `Location`, every non-`None` entry in the parent's `Attached` array is moved recursively by the displacement
  `(DestLocation - OldLocation)`. Each child move is marked as an attached move and inherits whether collision checks
  are disabled (so `NoFailSetPawnLocation` also bypasses checks on attached children).
- Because the child move is an attached move, the child does **not** clear its `Base`.
- For an eligible attached move (the child still has a non-`None` `Base`, `bHardAttach` is clear, `Physics` is not
  `PHYS_Interpolating`, and `BaseSkelComponent` is `None`) — including both successful moves and ordinary placement or
  encroachment failures — `RelativeLocation := Location - Base.Location` is recomputed **between component refresh
  (`Actor.UpdateComponents`) and touch refresh (`Actor.FindTouchingActors`)**. Immediate exits (static/immovable
  refusal or external-relocation early exit) skip all three (component refresh, `RelativeLocation` recomputation, and
  touch refresh). Because recursive child moves run before the parent writes its own `Location`, a child based on the
  parent observes the parent's pre-move `Location` during that recomputation.

### 3.2 Geometry vs no-geometry behavior and Off contract for `Actor.SetLocation`

Keep `ParityMode::Reference` unchanged.

- **Preflight** (write-free, load-free, before any write):
  - receiver resident; arg 0 is a `Vector` struct (`X`, `Y`, `Z` finite `Value::Float`, `array_dim == 1`), else
    `VmError::Script`;
  - declares scalar (`array_dim == 1`) `bStatic`, `bMovable`, `bCollideWorld`, `bCollideWhenPlacing`,
    `bCollideComplex`, `bCollideActors`, `bNoEncroachCheck`, `bCollideAsEncroacher`, `bJustTeleported` (bools),
    `Physics` (byte), `Location` (Vector struct), `Base` (object), `Attached` (array of objects) and `Touching` (array
    of objects), else `VmError::Script`.
- **Static or immovable after play began:** returns `false` with zero writes (no collision service needed).
- **Non-None `Base`, non-empty `Attached`, or non-empty `Touching`:** typed `NotRead` (naming `SetBase`, `Attached`
  recursive move, or `FindTouchingActors` un-touch), before any write.
- **Collision-service classification (`ow_world::placement::collision_model(vm)`):** `ow_world::placement::NoLevel`
  implements `SpawnCollision` and returns `holds_no_geometry() == true` (whereas geometry-bearing services return
  `holds_no_geometry() == false`, `crates/ow-world/src/placement.rs`). To give `Some(NoLevel)` one single unambiguous
  outcome, the Off contract partitions worlds strictly by whether level geometry is held:
  1. **No level geometry (`collision_model(vm)` is `None` OR `Some(m)` with `m.holds_no_geometry() == true`, i.e.
     `NoLevel`) — settled hub ruling (2026-12-04, decision `2026-12-04-09`, extending decision `2026-12-04-05`, Off
     only, `Reference` unchanged, UNVERIFIED):**
     - **When the explicit headless no-geometry teleport setting is enabled:** explicitly covers **both**
       `collision_model == None` and `Some(NoLevel)` (`holds_no_geometry() == true`) whenever `Base` is `None`,
       `Attached` is empty, and `Touching` is empty. Dry-run `bJustTeleported := true` and `Location := NewLocation`
       via `Heap::check_write_in`, commit both, log a harness input (noting no level geometry and skipped
       `FindTouchingActors`/`SetZone`), and return `true`.
     - **When the headless no-geometry teleport setting is off (one shared write-free outcome for BOTH `None` and
       `Some(NoLevel)`):**
       - Both `collision_model == None` and `Some(NoLevel)` (`holds_no_geometry() == true`) produce the **same**
         write-free refusal before any write:
         - when `bCollideActors` is true (including touch-only actors with `bNoEncroachCheck` set): refuse **before any
           write** with typed `NotRead` ("Actor.SetLocation: FindTouchingActors overlap query and SetZone");
         - when `bCollideActors` is false: refuse **before any write** with typed `NotRead` ("Actor.SetLocation:
           SetZone (physics zone update)").
  2. **Level geometry is held (`collision_model(vm)` is `Some(m)` with `m.holds_no_geometry() == false`):**
     The headless no-geometry teleport setting **never** applies here, even when enabled. Every path has an explicit
     result and write boundary:
     - **World-placement check (`bCollideWorld`, or `bCollideWhenPlacing` with `NetMode != NM_Client`):** run shared
       `FindSpot` (`ow_world::placement`). If `FindSpot` returns `false` (blocked spot): return **`false`** cleanly
       with **zero writes** (`Location` and `bJustTeleported` unchanged, enabling `ResurrectAtLocation`'s
       `NoFailSetPawnLocation` fallback). If `FindSpot` returns `true` (at `NewLocation` or an adjusted destination
       `L`): hold `L` as the candidate destination without writing yet.
     - **Encroachment check (`bCollideActors` true and `bNoEncroachCheck` false):** run `CheckEncroachment`
       (`bTouch = false`), reusing NATIVE_ENCROACHMENT_CHECK.md section 3's Off boundaries (colliding primitive attach
       step or blocking overlap -> typed `NotRead` before any write).
     - **Touch-only actor (`bCollideActors` true, `bNoEncroachCheck` true, world placement disabled):** skips
       `FindSpot` and `CheckEncroachment`, then reaches `FindTouchingActors` overlap query and `SetZone` -> refuses
       **before any write** with typed `NotRead` ("Actor.SetLocation: FindTouchingActors overlap query and SetZone"),
       leaving `Location` and `bJustTeleported` unchanged.
     - **World-only actor passing `FindSpot` (`bCollideActors` false, `FindSpot` succeeded at requested or adjusted
       destination `L`):** skips `CheckEncroachment` and `FindTouchingActors`, then reaches unread `SetZone` -> does
       **not** commit `L` or `bJustTeleported`; refuses **before any write** with typed `NotRead` ("Actor.SetLocation:
       SetZone (physics zone update)") so there are zero partial writes.
     - **Colliding actor passing `FindSpot` and `CheckEncroachment` (`bCollideActors` true):** refuses **before any
       write** with typed `NotRead` ("Actor.SetLocation: FindTouchingActors overlap query and SetZone"), leaving
       `Location` and `bJustTeleported` unchanged.
     - **Non-colliding actor (`!bCollideWorld`, `!bCollideWhenPlacing` or `NM_Client`, `!bCollideActors`):** skips
       `FindSpot`, `CheckEncroachment`, and `FindTouchingActors`, and refuses **before any write** with typed `NotRead`
       ("Actor.SetLocation: SetZone (physics zone update)") because level geometry/zones are held and `SetZone` is
       unread.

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

Updates NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md section 5.1 and aligns with the resolved preflight contract in
[NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md](NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md) section 1.4:
- **Pending controller overkill write (`Pipeline` non-`None` with a `WillowPlayerController` `SkillInstigator`) —
  preserve `NotRead`:** because `WillowPlayerController.LastKillExcessDamageDealt` is currently identified only by
  layout fit past `MapProperty` (`UNVERIFIED (fitted)`), keep `NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md`
  section 1.4's refusal bar intact. Whenever a matching active skill receives `Pipeline = Value::Object(Some(_))`:
  - require `Pipeline` resident (else `NotRead`) and validate `DamageSummary` scalar fields (`FinalDamage`,
    `DamageDealtToShields`, `PreviousHealth` finite floats, `bWasCrit` bool, else `VmError::Script`);
  - if `SkillInstigator` is a `WillowPlayerController` (requiring residency, else `NotRead`), **keep returning typed
    `NotRead` ("Skill.NotifySkillEvent: WPC overkill field write") before any write** until that controller field is
    confirmed past `MapProperty`. Because the overkill prelude runs before the event switch, this refusal applies even
    when the event has no behavior handler or no matching `KillEvents` entry — never silently drop a pending overkill
    write by treating the call as a no-op.
- **Every event `0..=42` (plus `>= 43` no-op) is now read (superseding the older blanket rules in
  [NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md](NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md) section 5.1 where any non-null
  `Pipeline` returned `NotRead` and no-handler events without damage returned `NotPorted`).** On a matching active
  skill (with `State != Deactivated`, and when `Paused` only events `1` or `2`), **when no pending controller write
  applies** (i.e. `Pipeline` is `None`, or `SkillInstigator` is `None` or a resident non-`WillowPlayerController`):
  - **no-op cases (strictly scoped to calls with no pending controller write):** events `4..=9, 12, 13, 15, 16, 25, 26`,
    and `>= 43`; event `40` when `ContextObject` is not a `StatusEffectDefinition`; event `41` when `ContextObject` is
    not a `StatusEffectDefinition` or `EventRecipient` does not implement `IStatusEffectTarget`; and events `11` / `14`
    when no `KillEvents` entry matches (checked load-free in preflight);
  - **event-data preflight before `NotPorted`:** if a handled event requires event-specific data that is unmapped,
    unreadable, or unloaded — in particular, **event `41` (`SEVT_OnStatusEffectTypeEnd`)** when `ContextObject` is a
    `StatusEffectDefinition` and `EventRecipient` implements `IStatusEffectTarget` while `OngoingEffects` fields remain
    unmapped — preserve typed **`NotRead`** before any write (matching
    [NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md](NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md) section 1.4);
  - **otherwise (only after event-data preflight passes):** any handled event whose behavior dispatch is not yet wired
    answers typed **`NotPorted`** ("NotifySkillEvent: the skill's handler") before any write.

## 5. `WillowPlayerController.PlayUIAkEvent` (and `WillowPlayerPawn.PlayUIAkEvent`)

Confirms NATIVE_CONTROLLER_HELPERS.md directly from the C++ and script bodies.

### 5.1 Behavioral chain

- **`WillowPlayerController.PlayUIAkEvent(AkEvent Event)`:** ignores a `None` event with zero calls and zero writes;
  for a non-`None` event, invokes script `ClientPlayAkEvent(Event)` on `Self`.
- **`Engine.PlayerController.ClientPlayAkEvent(AkEvent Event)` (script):** forwards the event to native
  `WwiseClientHearSound(Event, Self, Location, true, false)` and discards the returned handle.
- **`Engine.PlayerController.WwiseClientHearSound(Event, SoundActor, Location, bStopWhenOwnerDestroyed, ...)`:**
  returns a zero handle immediately when `Event` is `None`. When `SoundActor` is non-`None`, it queries the
  controller's Wwise actor-component helper, registers with the global Wwise audio device if initialized, and posts the
  Wwise event; when no Wwise audio device is initialized (headless mode), it returns a zero handle immediately with
  **zero gameplay writes**.
- **`WillowPlayerPawn.PlayUIAkEvent(AkEvent Event)`:** ignores `None` events and pawns whose `Controller` is `None` or
  not a `WillowPlayerController` (zero calls, zero writes); otherwise forwards `Event` to
  `WillowPlayerController.PlayUIAkEvent` on `Pawn.Controller`.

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
2. No level geometry (`collision_model` is `None` **and** `Some(NoLevel)` where `holds_no_geometry() == true`): with
   headless no-geometry teleport enabled and `Base` `None`, `Attached` empty, `Touching` empty, both representations
   commit `bJustTeleported := true`, `Location := NewLocation`, log a harness input, and return `true` (and both still
   refuse with `NotRead` before any write when `Base` is non-`None`, `Attached` is non-empty, or `Touching` is
   non-empty); with headless teleport disabled, **both** `None` and `Some(NoLevel)` assert the same write-free typed
   `NotRead` outcome (`FindTouchingActors` overlap query and `SetZone` when `bCollideActors` is true; `SetZone` when
   `bCollideActors` is false), with zero writes.
3. Geometry-bearing `SpawnCollision` (`holds_no_geometry() == false`) with blocked world geometry: `FindSpot` fails ->
   `SetLocation` returns `false` with `Location` and `bJustTeleported` unchanged (enabling `ResurrectAtLocation`'s
   `NoFailSetPawnLocation` fallback), even when headless no-geometry teleport is enabled.
4. **World-only actor passing `FindSpot` at an adjusted destination `L`** (`bCollideWorld = true`, `bCollideActors =
   false`, geometry-bearing `SpawnCollision`): `FindSpot` succeeds at adjusted `L`, skips `CheckEncroachment` and
   `FindTouchingActors`, and refuses **before any write** with typed `NotRead` (`SetZone`) — verifying `Location` and
   `bJustTeleported` stay unchanged (never partially commits `L`).
5. **Touch-only actor** (`bCollideActors = true`, `bNoEncroachCheck = true`, `bCollideWorld = false`,
   `bCollideWhenPlacing = false`): under a geometry-bearing `SpawnCollision`, or under **either** `collision_model ==
   None` or `Some(NoLevel)` with headless teleport disabled, skips `FindSpot` and `CheckEncroachment` and refuses
   **before any write** with the same typed `NotRead` (`FindTouchingActors` overlap query and `SetZone`); under
   **either** `None` or `Some(NoLevel)` with headless teleport enabled (and empty `Base`/`Attached`/`Touching`),
   commits `bJustTeleported := true`, `Location := NewLocation`, logs, and returns `true`.
6. Non-finite `NewLocation` vector or mistyped / fixed-array (`array_dim > 1`) flag declaration: `VmError::Script`
   before any write; Reference unchanged.

**`Skill.NotifySkillEvent` remaining cases:**
1. Matching active skill with `Pipeline` `None` across handled events (`11, 14` with a matching `KillEvents` entry,
   `17..=22, 27..=29, 32, 33, 35, 36, 40` with a `StatusEffectDefinition`, and `42`): once event-data preflight passes,
   every unwired handled event reports typed `NotPorted` (no longer `NotRead`) before any write; for event `41` with a
   `StatusEffectDefinition` and `IStatusEffectTarget` while `OngoingEffects` fields remain unmapped, preserves typed
   `NotRead` before any write.
2. Event `11` / `14` with `KillEvents` empty or `EventConstraints` not matching (`DamageTypeConstraint`,
   `DamageSourceConstraint`, `bMustBeCriticalDamage`, `bMustBeOneShotKill`), event `40` with
   non-`StatusEffectDefinition` `ContextObject`, and event `41` with non-`IStatusEffectTarget` `EventRecipient`: when
   no controller write is pending (`Pipeline` `None`, or non-`WillowPlayerController` `SkillInstigator`), completes
   cleanly with no event fired.
3. **`Pipeline` non-`None` with a `WillowPlayerController` `SkillInstigator`:** preserves typed `NotRead`
   ("Skill.NotifySkillEvent: WPC overkill field write") before any write — **including** on no-handler events (such as
   event `4`) and unmatched `KillEvents` / `40` / `41` calls — so pending overkill writes are never silently dropped.
4. `Pipeline` non-`None` with non-finite `FinalDamage` / `DamageDealtToShields` / `PreviousHealth` or mistyped
   `DamageSummary` fields: `VmError::Script` before any write; unloaded `Pipeline` or `SkillInstigator`: typed
   `NotRead`; Reference unchanged.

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
3. **Not read:** `Actor.SetZone` internals (post-commit physics-zone update in `FarMoveActor`);
   `WillowPlayerPawn.ShieldAbsorbedAmmo` body; `Actor.UpdateComponents` render-proxy refresh;
   `WillowVehicle.PlayUIAkEvent` native implementation.
4. **Settled hub rulings (2026-12-04, decision `2026-12-04-09`, extending `2026-12-04-05`, Off only, `Reference`
   unchanged, UNVERIFIED):**
   - **`WillowPlayerController.PlayUIAkEvent` / `WillowPlayerPawn.PlayUIAkEvent`:** approved as headless Off
     presentation no-ops when the explicit headless presentation setting is enabled (logged as harness inputs, no
     `AkEvent` load).
   - **`Actor.SetLocation` on no-geometry headless worlds (link 14):** approved to extend the no-geometry headless
     teleport stand-in when **no level geometry is held** — explicitly covering both `collision_model(vm) == None` and
     `Some(NoLevel)` (`holds_no_geometry() == true`) — AND `Base` is `None`, `Attached` is empty, and `Touching` is
     empty (logged as a harness input); whenever a geometry-bearing `SpawnCollision` service is installed
     (`holds_no_geometry() == false`), or when the headless setting is off, keep the real `FindSpot`/`CheckEncroachment`
     check or typed refusal.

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
