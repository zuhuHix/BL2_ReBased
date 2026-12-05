# `WillowAIPawn.AddHitLocation` and `WillowAIPawn.TakeDamage` post-kill tail (2026-12-05)

AI-assisted (Antigravity). Lane `ANALYST-ADD-HIT-LOCATION`, analyst only (placeholder decision
`2026-12-05-NNN-native-add-hit-location.md`).

- **Scope.** Link 3 (`kill_enemy`, `hit:0:9999::Bullet`) cleared `TryFullBodyGib` cleanly and hit one remaining
  unbound native near the end of `WillowAIPawn.TakeDamage`: `WillowGame.WillowAIPawn.AddHitLocation(vector)`. This note
  records the exact native behavior of `WillowAIPawn.AddHitLocation` (and its companion body-chain helper
  `WillowAIPawn.GetHitLocationBody`), audits every statement after `AddHitLocation` in `WillowAIPawn.TakeDamage` on a
  lethal kill, and documents the early-exit gates of `WillowAIPawn.PlayHardFlinch` so links 3 and 5 clear the tail of
  `WillowAIPawn.TakeDamage` in one pass.
- **Method.** Local read-only headless Ghidra 12.1.4 readings of `AWillowAIPawn::execAddHitLocation`,
  `AWillowAIPawn::execGetHitLocationBody`, and `AWillowAIPawn::execPlayHardFlinch` in `Borderlands2.exe` under
  `tools/ue_lock.ps1`, paired with cooked class and struct layouts (`WillowGame.WillowAIPawn`,
  `WillowGame.WillowAIPawn.DamageLocationData`, `WillowGame.BodyClassDefinition`) via `tools/ghidra/class_layout.py`
  and read-only UnrealScript inspection of `WillowGame.upk` (`WillowAIPawn.TakeDamage`,
  `WillowAIPawn.DamageCanCauseHardFlinch`, `WillowAIPawn.ReplicatedEvent`, `WillowMind.PawnDied`) via
  `research/script_disasm.py`. All raw analysis files stay under ignored `local/analysis/add_hit_loc/`.
- **Clean room.** Docs only; zero production code edits. Own-words behavioral descriptions only: no decompiler output,
  pseudocode, addresses, offsets, storage widths, alignment, listing structure, or pasted script bodies appear here.
- **Verification status.** No real-game session was run. **Every rule in this note is UNVERIFIED in the running game.**

---

## 1. `WillowGame.WillowAIPawn.AddHitLocation(vector HitLocation)` and `GetHitLocationBody()` (UNVERIFIED)

### 1.1 Exact read behavior

- **Signature:** `native function AddHitLocation(vector HitLocation)` on `WillowGame.WillowAIPawn` (void return).
- **Root body-class walk (shared with `WillowAIPawn.GetHitLocationBody()`):**
  1. Reads `WillowPawn.BodyClass` (`BodyClassDefinition`).
  2. If `BodyClass` is non-`None`, follows `BodyClassDefinition.AnimationParentBody` repeatedly until an ancestor has
     `AnimationParentBody == None`, selecting that root `BodyClassDefinition`.
  3. Notably, neither `AddHitLocation` nor `GetHitLocationBody` checks `BodyClassDefinition.bUseDamageLocationParent` —
     both walk `AnimationParentBody` unconditionally to the root ancestor.
- **Guards (any failing condition returns immediately with zero writes):**
  1. A live game world (`WorldInfo`) must be present.
  2. The resolved root `BodyClassDefinition` must be non-`None`.
  3. `rootBody.bShowDamageLocations` must be `true`.
- **Throttle and writes:**
  1. Reads the current world time `now = WorldInfo.TimeSeconds`.
  2. Compares `now - self.DamageLocationInfo.Time` against `rootBody.DamageLocationTime`:
     - If `now - self.DamageLocationInfo.Time >= rootBody.DamageLocationTime` (strictly:
       `rootBody.DamageLocationTime <= now - self.DamageLocationInfo.Time`):
       - Writes `self.DamageLocationInfo.Location = HitLocation - self.Location` (component-wise `X`, `Y`, `Z` — stored
         as a pawn-local offset relative to `Actor.Location`).
       - Sets `self.bNetDirty = true`.
       - Writes `self.DamageLocationInfo.Time = now`.
     - Otherwise: returns with zero writes.

**Cooked struct verification (`WillowGame.upk`):**

- `WillowAIPawn.DamageLocationInfo` is of struct type `WillowAIPawn.DamageLocationData`, declaring two fields:
  - `Time` (`FloatProperty`) — also updated with `WorldInfo.TimeSeconds` on clients in `WillowAIPawn.ReplicatedEvent`
    when `VarName == 'DamageLocationInfo'`.
  - `Location` (`Object.Vector`).
- `BodyClassDefinition` declares `AnimationParentBody` (`ObjectProperty` of `BodyClassDefinition`),
  `bShowDamageLocations` (`BoolProperty`), and `DamageLocationTime` (`FloatProperty`).

### 1.2 `ParityMode::Off` contract (for `crates/ow-combat/src/l3_death_tail.rs`)

Match `l3_death_tail.rs`'s existing load-free residency and cycle-guard conventions:

1. Validate `this` (`WillowAIPawn`) is resident (`require_resident`), and unpack the single `HitLocation` vector
   argument (`X`, `Y`, `Z` finite floats).
2. Read `WillowPawn.BodyClass`. If `None`, return `Ok(Value::None)` with zero writes.
3. Walk `BodyClassDefinition.AnimationParentBody` to the root ancestor with a visited-set / `BODY_CHAIN_LIMIT` cycle
   guard (returning `VmError::Script` on a cycle or depth overflow, and refusing write-free with typed `NotRead` if any
   visited `BodyClassDefinition` along the chain is an unloaded store handle).
4. Read `bShowDamageLocations` on the root `BodyClassDefinition`. If `false`, return `Ok(Value::None)` with zero
   writes.
5. Read `WorldInfo` from the receiver (`Actor.WorldInfo`); if `None`, return `Ok(Value::None)` with zero writes. Require
   `WorldInfo` to be resident (`NotRead` if unloaded) and read `WorldInfo.TimeSeconds` (`now`).
6. Read `rootBody.DamageLocationTime`, `self.DamageLocationInfo.Time`, and `self.Location`.
7. If `now - self.DamageLocationInfo.Time >= rootBody.DamageLocationTime`:
   - Write `self.DamageLocationInfo.Location = (HitLocation.X - Location.X, HitLocation.Y - Location.Y, HitLocation.Z - Location.Z)`.
   - Write `self.DamageLocationInfo.Time = now`.
   - Write `self.bNetDirty = true`.
8. Return `Ok(Value::None)`.

**No Hub ruling needed:** pure reflected state, zero presentation or engine-layer dependencies.

---

## 2. Audit of `WillowAIPawn.TakeDamage` after `AddHitLocation` on a lethal kill (UNVERIFIED)

In cooked `WillowGame.upk`, after `WillowPawn.TakeDamage(...)` (which runs `Died` -> `WillowMind.PawnDied` ->
`WillowMind.Destroy()` on a lethal kill), `WillowAIPawn.TakeDamage` executes the following sequence when
`Damage > 0.0` and `DType != 6`:

1. `StartCringe(DType, bIsStatusEffect)` — already bound in `crates/ow-combat/src/hit.rs`.
2. **`WillowAIPawn.AddHitLocation(HitLocation)`** — covered by §1 above.
3. `GetHitRegionForTakenDamage(InstigatedBy, HitInfo)` — already bound in `crates/ow-combat/src/hit.rs`.
4. `WillowAIPawn.CheckInjured(HitLocation, HitRegion, bIsStatusEffect, InstigatedBy)` — already bound in
   `crates/ow-combat/src/l3_death_tail.rs` (exits immediately with zero writes when `bDeleteMe || bIsDead`).
5. **`WillowAIPawn.PlayHardFlinch(HitLocation, HitRegion, InstigatedBy)`** — reached only if
   `DmgDef != None && DmgDef.bCauseHardFlinch && (Damage / GetMaxHealth()) > DmgDef.HardFlinchPercent &&
   DamageCanCauseHardFlinch()` (where `DamageCanCauseHardFlinch` walks `BodyClass` via `bInjuredUseParent` /
   `AnimationParentBody` and returns `!bOnlyHardFlinchWhenInjured`). Currently **unbound** in `crates/ow-combat/`.
6. `if (MyWillowMind != None) MyWillowMind.NotifyAttackedBy(Attacker, true)` — **not reached on a lethal kill**,
   because `WillowPawn.TakeDamage` -> `Died` -> `PawnDied` already destroyed `MyWillowMind` (destroyed actor references
   evaluate as `None` in UnrealScript).

### 2.1 `WillowGame.WillowAIPawn.PlayHardFlinch(vector HitLocation, BodyHitRegionDefinition HitRegion, Controller InstigatedBy)` — early-exit gates (UNVERIFIED)

So a lethal hit from any damage type with `bCauseHardFlinch == true` cannot hit an unbound native right after
`CheckInjured`, we also read `AWillowAIPawn::execPlayHardFlinch`:

- **Early-exit gates (in exact order; any hit returns immediately with zero writes):**
  1. `BodyClass == None` -> return.
  2. `Controller == None` -> return.
  3. `MyWillowMind == None` -> return.
  4. `MyWillowMind.SpecialMoveComponent == None` -> return.
  5. `IsDead()` (`bDeleteMe || bIsDead`) -> return.
  6. Friendly-fire / combatant check against `InstigatedBy` -> return when blocked.
  7. `MyWillowMind.SpecialMoveComponent.IsPlayingSpecialMove()` -> return when already playing a special move.
  8. Active special-move / AI-class hard-flinch allow check -> return when disallowed.
- **Live flinch body (when all gates pass):** resolves the hit-flinch body via `bInjuredUseParent` /
  `AnimationParentBody`, picks a random animation from `AIClass` override or `BodyClass` directional/crit/generic
  hard-flinch animation arrays (using `rand()`), plays it on `SpecialMoveComponent`, and registers `'HardFlinchFinished'`
  when duration > 0.
- **`ParityMode::Off` contract (in `crates/ow-combat/src/l3_death_tail.rs`):**
  - Bind `WillowGame.WillowAIPawn.PlayHardFlinch`: check `BodyClass == None`, `Controller == None`, `MyWillowMind == None`,
    `MyWillowMind.SpecialMoveComponent == None`, and `bDeleteMe || bIsDead` (requiring `this` and any inspected
    `MyWillowMind` to be resident); if any early-exit gate triggers (always true on a lethal kill), return
    `Ok(Value::None)` with zero writes. Otherwise refuse cleanly with typed `NotRead`
    (`"WillowAIPawn.PlayHardFlinch: live hard-flinch animation selection and special move"`).

---

## 3. Synthetic test plan for the implementer (AGENTS.md rule 9)

All tests use invented synthetic classes and objects, zero game payloads:

1. **`WillowAIPawn.AddHitLocation`:**
   - `BodyClass == None` or root `BodyClass.bShowDamageLocations == false` or `WorldInfo == None` -> exact no-op
     (`DamageLocationInfo` and `bNetDirty` unchanged).
   - `BodyClass` chains through `AnimationParentBody` (even with `bUseDamageLocationParent == false`) to a root whose
     `bShowDamageLocations == true` and `DamageLocationTime == 0.5`:
     - First hit at `WorldInfo.TimeSeconds = 1.0`, `Location = (10, 20, 30)`, `HitLocation = (15, 18, 42)` with initial
       `DamageLocationInfo.Time = 0.0` -> writes `DamageLocationInfo.Location = (5, -2, 12)`,
       `DamageLocationInfo.Time = 1.0`, and `bNetDirty = true`.
     - Second hit at `WorldInfo.TimeSeconds = 1.2` (`1.2 - 1.0 < 0.5`) -> throttled no-op (`DamageLocationInfo` and
       `bNetDirty` unchanged).
     - Third hit at `WorldInfo.TimeSeconds = 1.5` (`1.5 - 1.0 >= 0.5`) -> updates `DamageLocationInfo.Location`,
       `DamageLocationInfo.Time = 1.5`, and sets `bNetDirty = true`.
   - Cyclic `AnimationParentBody` -> returns `VmError::Script`; unloaded `BodyClass` or `AnimationParentBody` -> returns
     typed `NotRead` with zero writes.
2. **`WillowAIPawn.PlayHardFlinch`:**
   - Dead pawn (`bIsDead == true` or `bDeleteMe == true`), or `BodyClass == None`, or `Controller == None`, or
     `MyWillowMind == None`, or `MyWillowMind.SpecialMoveComponent == None` -> exact no-op returning `Ok(Value::None)`.
   - Live pawn with all five present -> refuses with typed `NotRead` and zero writes.

---

## 4. Real-game `bl-sdk` live-check plan (not run yet)

Follow `docs/verification/REALGAME_GROUND_TRUTH.md` (back up saves first, restore byte-identical saves/config/SDK
settings afterwards, run only in an explicit maintainer-approved real-game session):

1. Shoot an AI pawn whose root `BodyClassDefinition.bShowDamageLocations` is `true` and read `DamageLocationInfo.Time`
   and `DamageLocationInfo.Location` immediately before and after `TakeDamage`: verify `DamageLocationInfo.Location`
   equals `HitLocation - Pawn.Location` and `DamageLocationInfo.Time` updates to `WorldInfo.TimeSeconds` only when the
   elapsed interval is at least `DamageLocationTime`.
2. Kill a baby skag (`WillowAIPawn`) with lethal bullet damage and confirm `WillowAIPawn.TakeDamage` finishes cleanly
   after `AddHitLocation` -> `CheckInjured` without triggering `PlayHardFlinch` or `NotifyAttackedBy`.
