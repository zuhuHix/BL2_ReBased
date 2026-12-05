## 2026-12-04: Shield penetration, Actor.SetLocation, Skill.NotifySkillEvent cases, and PlayUIAkEvent, read as analyst

AI-assisted (Antigravity / Gemini 4 Neon). Lane ANALYST-SHIELD-PENETRATION-AND-SETLOCATION, analyst only. Docs only: no
code, no dependency, and no bounds check changed.

- **Why:** Four remaining unread slices across links 3 to 5 and 13 to 14: (1) `#822`'s unresolved shield-penetration
  refusal in `WillowDamagePipeline.AdjustDamage` stage 10; (2) `Actor.SetLocation` (`FarMoveActor` / `FindSpot` /
  `CheckEncroachment` / `FindTouchingActors`) for link 14's `ResurrectAtLocation`; (3) the remaining unread switch
  cases (`11, 14, 17..=22, 27..=29, 32, 33, 35, 36, 40..=42`) and `Pipeline` write target in `Skill.NotifySkillEvent`;
  (4) C++ confirmation that `WillowPlayerController.PlayUIAkEvent` is pure Wwise audio presentation.
- **What:**
  - the new note `docs/verification/NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md`;
  - updated rows (`WillowPlayerController.PlayUIAkEvent`, `WillowDamageSource.ShouldDamageSourcePenetrateShields`,
    `SkillEffectManager.NotifySkillEvent`, `Skill.NotifySkillEvent`, and `Actor.SetLocation` / `FarMoveActor`) in
    `docs/verification/NATIVE_INDEX.md`;
  - "read since" pointers in `NATIVE_DAMAGE_DEATH.md`, `NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md` and
    `NATIVE_CONTROLLER_HELPERS.md`;
  - a docs-only `GATES.md` row.
- **Evidence:** local read-only Ghidra 12.1.4 readings under `tools/ue_lock.ps1` (`ShouldDamageSourcePenetrateShields`,
  `CanDamageSourceBeAbsorbedByShields`, `AdjustDamage` stage 10 bypass, `Actor.SetLocation`, `UWorld.FarMoveActor`,
  `UWorld.FindSpot`, `UWorld.CheckEncroachment`, `Actor.FindTouchingActors`, `Actor.GetCylinderExtent`,
  `Actor.IsEncroacher`, `Skill.NotifySkillEvent` full switch table `0..=42` and constraint filter,
  `WillowPlayerController.PlayUIAkEvent`, `WillowPlayerPawn.PlayUIAkEvent`, `PlayerController.WwiseClientHearSound`);
  `research/script_disasm.py`; and `tools/ghidra/class_layout.py`. Raw output stays under ignored
  `local/analysis/spsl/`.
- **Findings** (UNVERIFIED in game):
  - `ShouldDamageSourcePenetrateShields` returns `false` with no RNG call when `DamageInstigator` is not a
    `WillowPlayerController`, `DamageSource` is not a `WillowDmgSource_Bullet` subclass, or
    `PercentChanceInstigatedBulletDmgIgnoresShields <= 0.001` (identified by layout fit, UNVERIFIED (fitted)). Above
    `0.001`, rolls `rand() / 32767.0 * 100.0 <= chance`. On `true`, stage 10 skips shield absorption/tracking/depletion,
    leaves `IncomingDamage` unchanged, and still calls `SetShieldStrength(S_before)`.
  - `Actor.SetLocation` calls `UWorld.FarMoveActor` (`bTest = false`, `bNoCheck = false`, `bAttachedMove = false`):
    static/immovable guard -> shared `FindSpot` (NATIVE_SPAWN_PLACEMENT.md) when `bCollideWorld` or off-client
    `bCollideWhenPlacing` -> shared `CheckEncroachment` with `bTouch = false` (NATIVE_ENCROACHMENT_CHECK.md; skipped
    when `!bCollideActors` or `bNoEncroachCheck`) -> on success sets `bJustTeleported`, `SetBase(None)`, moves
    `Attached`, writes `Location` -> always runs `UpdateComponents` and (when `bCollideActors`) `FindTouchingActors`
    (no-op when collision hash and `Touching` are both empty) -> on success runs `SetZone`.
  - All 43 `ESkillEventType` cases (`0..=42`) in `Skill.NotifySkillEvent` are now read: `Pipeline != None` writes
    `max(0, FinalDamage - PreviousHealth)` to `WillowPlayerController.LastKillExcessDamageDealt` (identified by layout
    fit, UNVERIFIED (fitted)); events 11
    and 14 filter `Definition.KillEvents` by `EventType` and `SkillDamagedEventConstraintData` (OR over entries) and
    pass 6 parameters; events 17, 18, 22, 27, 28, 32, 42 pass `(SkillInstigator)`; 19 passes none; 20, 21, 29, 33, 35
    pass `(SkillInstigator, ContextObject)`; 36 passes `(SkillInstigator, EventRecipient, ContextObject)`; 40 passes
    `(SkillInstigator, StatusEffectType)`; 41 passes `(SkillInstigator, StatusEffectType, TotalDamageDealtToHealth,
    TotalDamageDealtToShields, Duration)` from `OngoingEffects[StatusEffectType]`.
  - `WillowPlayerController.PlayUIAkEvent` returns immediately on `None`, otherwise calls `ClientPlayAkEvent` ->
    `WwiseClientHearSound` (pure Wwise audio presentation, zero gameplay writes; `WillowPlayerPawn.PlayUIAkEvent`
    forwards to `WillowPlayerController` only).
- **Hub rulings (2026-12-04):**
  - **Approved** (Off only, added to decision `2026-12-04-05`'s explicit headless presentation stand-in, logged as a
    harness input, no `AkEvent` load, Reference unchanged, UNVERIFIED): `WillowPlayerController.PlayUIAkEvent` and
    `WillowPlayerPawn.PlayUIAkEvent` as headless presentation no-ops when the explicit headless presentation setting is
    enabled.
  - **Approved** (Off only, gated by decision `2026-12-04-05`'s explicit headless teleport setting, logged as a harness
    input, Reference unchanged, UNVERIFIED): extend the no-geometry headless teleport stand-in to `Actor.SetLocation`
    ONLY when no collision geometry / `SpawnCollision` service is installed AND `Base` is None, `Attached` is empty,
    and `Touching` is empty; whenever collision geometry is held (or the headless setting is off), keep the real
    `FindSpot`/`CheckEncroachment` check or typed refusal.
- **Pre-review hygiene (#831):** rebased onto `origin/main` (`ef0b55b3e3`), merged `Actor.SetLocation` into the existing
  `NATIVE_INDEX.md` row without duplicating it, settled both approved hub rulings directly inside
  `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` and `GATES.md` (removing stale `Proposed` / `For the hub` / `Needs the
  hub` phrasing), standardized fitted field wording to `identified by layout fit, UNVERIFIED (fitted)` without
  memory-position claims, and replaced vtable wording with clean-room phrasing.
