# Stage 15 arming, tech-death status check, SetShadowCasting, and WillowAIPawn.SetDefaultStance (2026-12-04)

AI-assisted (Antigravity / Gemini 4 Neon), analyst lane ANALYST-STAGE15-ARM-AND-TECH-DEATH, decision
`docs/decisions/2026-12/2026-12-04-19-record-stage15-arm-condition-and-tech-death.md`. Read from the game executable
with Ghidra (`tools/ghidra/run.ps1 -ReadOnly` and local read-only scripts under the machine lock). Field names and
enum mappings come from the cooked packages (`tools/ghidra/class_layout.py`). Written in our own words: no decompiler
output, pseudo-code, addresses, offsets, or listing structure is reproduced here, and raw output stays under ignored
`local/analysis/`. **Every rule is UNVERIFIED in the running game.** Section 7 gives the bl-sdk checks that would
confirm them.

**Clean room.** The lane that wrote this note implements none of it. A fresh implementer codes the rules from this note
alone.

## 1. Summary

| Item | Native / stage | Key finding | Confidence | Status |
|---|---|---|---|---|
| 1 | `WillowDamagePipeline.AdjustDamage` stage 15 (protection timer) | Arms ONLY when `!IsProtectionTimerActive()`, pre-rounding wide product `cutoff_wide = MaxHealth * ProtectionTimerThreshold > 1.0`, **pre-hit `health >= cutoff`** (`f32`, where `cutoff` is `cutoff_wide` rounded to `f32`), AND post-hit `(health - working) < cutoff` (`f32`); skips vehicle-mounted AI instigators (`Instigator.Pawn.IsA(Vehicle)`); then clamps `new_working = max(0.0, min(working, health - floor))` in `f32` for any active timer (newly armed or already active / second-wind armed) | high | UNVERIFIED |
| 2 | `WillowPawn.GetTechDeathIndexForDamageType` | Calls `StatusEffectComp.IsAffectedWithStatusEffectFromDamageType(DamageType)`: maps `DamageType` 1 to `STATUS_EFFECT_Ignite` (1), 2 to `STATUS_EFFECT_Shock` (3), 4 to `STATUS_EFFECT_Corrosive` (2), 7 to `STATUS_EFFECT_Amp` (4), and returns false for all other values; scans `ActiveStatusEffects` for a non-None `StatusEffectDefinition` with matching `StatusEffectType` | high | UNVERIFIED |
| 3 | `WillowPlayerPawn.SetShadowCasting(bool)` | Walks `InstanceDataState.Data`; for each entry with `BodyCompositionIndex != 0` and `ComponentData` casting to `PrimitiveComponent`, writes bits 20 and 22 of the shadow bool word (fitted by declaration order as `CastShadow` and `bCastDynamicShadow`, UNVERIFIED), then marks the component for deferred reattach (`BeginDeferredReattach`); Option A settled in `2026-12-04-19` | high (walk, cast, reattach), medium-high (flag identities by fit) | UNVERIFIED |
| 4 | `WillowAIPawn.SetDefaultStance()` | Overrides `WillowPawn`'s no-op; resolves `BodyClass` via `bUseParentStances`/`AnimationParentBody`, picks `CrouchStance` (`bIsCrouched`), else `SprintStance` (`bIsCharging`), else `InjuredStance` (`bInjured != 0`), else `PatrolStance` (`bIsPatrolling`), else `RunStance` (the three `WillowAIPawn` fields past `MapProperty` are fitted by layout order, UNVERIFIED), and calls `WillowAIPawn`'s overridden `SetStance` (which short-circuits as no-op when `WillowPawn::SetStance` returns false, e.g. `Mesh == None`) | high (pick order and early exit), medium (AI field identities by fit), low (post-base AI stance hooks) | UNVERIFIED |

## 2. Stage 15 protection-timer exact arming and clamping (`WillowDamagePipeline.AdjustDamage`)

Inside `WillowDamagePipeline.AdjustDamage`, the per-stage pipeline runner executes stage 15 as its final damage
adjustment step immediately after stage 14 (averted death) and before the tail `NotifyDamageTaken` / instigator
callbacks.

Let `working` be the working `DamageSummary.FinalDamage` entering stage 15, and initialize `new_working = working`.

### 2.1 Entry guards

Stage 15 runs its arming and clamping logic **only** when ALL of the following hold (otherwise `new_working` stays
`working` and execution jumps directly to the summary write in section 2.4):

1. The victim implements `IProtectionTimer` (both the resolved interface object and interface table pointer cached on
   the pipeline are non-null).
2. `DamageInstigator` (`Controller`) is non-None.
3. `DamageInstigator.bIsPlayer` is false.
4. It is **not** the case that `DamageInstigator.Pawn` is non-None and is an `Engine.Vehicle` (`IsA(Vehicle)`). In
   other words, hits from an AI driving a vehicle bypass stage 15 protection completely.
5. The victim's cached `WillowPawn` pointer (`DamagedWillowPawn`) is non-None.

### 2.2 Exact arming condition (blocks re-arm after expiry)

Stage 15 reads the victim's current pre-hit health once into a single-precision (`f32`) float:
`health = DamagedWillowPawn.GetHealth()` (`working` is also single precision `f32`).

It then queries `IProtectionTimer.IsProtectionTimerActive()`. When that returns **false**:

1. Computes the product `cutoff_wide = DamagedWillowPawn.GetMaxHealth() * GlobalsDefinition.ProtectionTimerThreshold`
   in extended/wide floating-point precision (`ProtectionTimerThreshold` is `0.5` in shipped data), and narrows it to a
   single-precision (`f32`) float `cutoff = (f32)cutoff_wide`.
2. Evaluates three conditions in strict conjunction, with the exact precision of each comparison:
   - **`cutoff_wide > 1.0`** (strictly greater than `1.0`, evaluated on the **unrounded wide product** before narrowing
     to `f32`);
   - **`health >= cutoff`** (greater than or equal: `cutoff <= health`, compared in **single precision `f32`** using
     the `f32`-rounded `cutoff`);
   - **`(health - working) < cutoff`** (strictly less than `cutoff`, with `health - working` computed and compared
     against `cutoff` in **single precision `f32`**: the incoming hit crosses downward below `cutoff`).
3. Only when **all three** hold does stage 15 call `IProtectionTimer.EnableProtectionTimer()` (which sets
   `bIsProtectionTimerActive = true`, arms the `ProtectionTimerDurationInSeconds` = 2.0 s one-shot for
   `ProtectionTimerElapsed`, and draws `MinimumHealthMaintainedByProtectionTimer` in `[1, max(MaxHealth *
   ProtectionTimerMaintainedMaxHealthPct, 1)]` capped at current `health`, per `NATIVE_DOWN_TIMERS.md`).

**Why this resolves the post-expiry re-arm bug (PR #837):** when the 2 s protection timer expires, Maya's health sits
at the low floor (`[1, 0.1 * MaxHealth)`), which is strictly below `cutoff` (`0.5 * MaxHealth`). On the next hit
after expiry, `health >= cutoff` is **false**, so `EnableProtectionTimer()` is **not** called and the lethal hit downs
her immediately. This is consistent with the post-expiry behavior recorded in the 2026-11-12 live capture
(`NATIVE_DOWN_TIMERS.md` line 236), where Maya survived scripted hits at 0.51, 1.01, and 1.52 s and went down on the
hit at 2.03 s (note that the capture did not read the arming caller, flag, or hit instigator, so the exact arming
condition itself remains `UNVERIFIED`).

### 2.3 Clamping rule (identical for newly-armed, already-active, and second-wind-armed timers)

Immediately after the arming block, stage 15 queries `IProtectionTimer.IsProtectionTimerActive()` a **second time**.
There is no distinction between a timer armed on this hit, a timer already running from an earlier hit, or a timer
armed by `SecondWind` (`GoFromInjuredToHealthy`). When `IsProtectionTimerActive()` returns **true**:

1. Reads `floor = IProtectionTimer.GetMinimumHealthMaintainedByProtectionTimer()`.
2. Computes `cap = health - floor`.
3. Sets `new_working = working` if `working < cap`, else `new_working = cap` (i.e. `min(working, health - floor)`).
4. Clamps negative or zero values: if `new_working <= 0.0`, sets `new_working = 0.0` (so a hit while `health <= floor`
   reduces `new_working` to `0.0`).

### 2.4 Summary writes (always executed)

Even when an entry guard skipped the arming/clamping blocks, stage 15 always writes:

- `DamageSummary.ProtectionTimerReduction = working - new_working`
- `DamageSummary.FinalDamage = new_working`

## 3. `WillowPawn.GetTechDeathIndexForDamageType` status-effect branch

`NATIVE_GO_DOWN_PATH.md` section 3.4 left the step-3 test on `WillowDamageTypeDefinition.DamageType` unread. Reading
the native body and its callees confirms that step 3 calls
`StatusEffectComp.IsAffectedWithStatusEffectFromDamageType(DamageType)`, which switches on the `DamageType` byte and
forwards directly to `StatusEffectComp.IsAffectedWithStatusEffectType(StatusEffectType)`:

| `WillowDamageTypeDefinition.DamageType` byte | Mapped `EStatusEffectType` byte | Result |
|---|---|---|
| `1` (Incendiary / Fire) | `1` (`STATUS_EFFECT_Ignite`) | `IsAffectedWithStatusEffectType(1)` |
| `2` (Shock) | `3` (`STATUS_EFFECT_Shock`) | `IsAffectedWithStatusEffectType(3)` |
| `4` (Corrosive) | `2` (`STATUS_EFFECT_Corrosive`) | `IsAffectedWithStatusEffectType(2)` |
| `7` (Amp / Slag) | `4` (`STATUS_EFFECT_Amp`) | `IsAffectedWithStatusEffectType(4)` |
| any other byte (including `0`, `3`, `5`, `6`) | none | `false` (causes `GetTechDeathIndexForDamageType` to return `-1`) |

**Note the index swap:** `DamageType` 2 (Shock) maps to `StatusEffectType` 3 (`STATUS_EFFECT_Shock`), and `DamageType`
4 (Corrosive) maps to `StatusEffectType` 2 (`STATUS_EFFECT_Corrosive`).

**Self-contained `StatusEffectComp.IsAffectedWithStatusEffectType(EStatusEffectType)` scan rule:** linearly scans
`StatusEffectComp.ActiveStatusEffects` (array of `ActiveStatusEffect`) from index `0` to `Length - 1`. For each entry,
if `ActiveStatusEffect.StatusEffectDefinition` is non-None and `StatusEffectDefinition.StatusEffectType` equals the
requested `EStatusEffectType` byte, returns `true` immediately. Entries with `StatusEffectDefinition == None` are
skipped, and no duration, elapsed-time, `bEnabled`, or `bOwnerDied` fields are checked. If `ActiveStatusEffects` is
empty or no entry matches, returns `false`.

All four steps of `WillowPawn.GetTechDeathIndexForDamageType(DamageType)` are now completely read:

1. Return `-1` if `bGibbed` is true, `MyDeathDef` is None, `StatusEffectComp` is None, or `DamageType` is None.
2. Cast `DamageType` to `WillowDamageTypeDefinition`; if that fails, read byte `0` (which fails step 3 and returns
   `-1`); otherwise read its `DamageType` byte.
3. Map through the table above and scan `StatusEffectComp.ActiveStatusEffects` for any entry whose non-None
   `StatusEffectDefinition.StatusEffectType` matches the mapped `EStatusEffectType`. If none matches, return `-1`.
4. Scan `MyDeathDef.TechDeaths` in order and return the zero-based index of the first entry whose `DamageTypeTriggers`
   array contains `DamageType`; if none matches, return `-1`.

## 4. `WillowPlayerPawn.SetShadowCasting(bool)`

`NATIVE_GO_DOWN_PATH.md` section 4.4 noted that `SetShadowCasting` writes two rendering flags on body-part components
whose identities were "by fit". Reading the body and its cast helper gives the walk, bit positions, and reattach call:

1. Iterates `WillowPawn.InstanceDataState.Data` from index `0` to `Length - 1`.
2. For each entry where `BodyCompositionIndex != 0` and `ComponentData` is non-None, casts `ComponentData` to
   `Engine.PrimitiveComponent` (walking the object's class super-chain against `PrimitiveComponent`).
3. On each matching `PrimitiveComponent`, writes two bits in the component's shadow/rendering bool word to the boolean
   argument (`1` when true, `0` when false), **fitted by declaration order (`UNVERIFIED`)**:
   - **bit 20:** `PrimitiveComponent.CastShadow` (fitted, `UNVERIFIED`);
   - **bit 22:** `PrimitiveComponent.bCastDynamicShadow` (fitted, `UNVERIFIED`).
   *(`class_layout.py` places `PrimitiveComponent`'s later bool words slightly earlier than the executable layout, the
   same layout lag noted in `NATIVE_COMPONENT_SKIP_FLAG.md` for `PrimitiveComponent.BulletListener`, which itself
   remains a fit and `UNVERIFIED`. Matching bit positions 20 and 22 inside the declared shadow bool word yields
   `CastShadow` and `bCastDynamicShadow`; without a live bl-sdk read, those field identities stay fitted and
   `UNVERIFIED`.)*
4. Calls `ActorComponent::BeginDeferredReattach` (marks the component dirty for reattach, and when its `Owner` is
   attached, alive, and active, requests an owner component update; when `Owner` is None, queues global reattach).

**Hub ruling (settled in decision `2026-12-04-19`, `ParityMode::Off` only, `ParityMode::Reference` unchanged,
UNVERIFIED in game):** `SetShadowCasting` mutates only GPU shadow-casting flags and deferred scene reattachment (pure
rendering presentation state with no gameplay reads in the combat slice). **Option A is approved:** when
`InstanceDataState.Data` is empty (the headless pawn), exact no-op; when non-empty, write `CastShadow` and
`bCastDynamicShadow` on each `PrimitiveComponent` entry with `BodyCompositionIndex != 0` and log
`BeginDeferredReattach` as an explicit headless Off presentation stand-in under `2026-12-04-05`.

## 5. `WillowAIPawn.SetDefaultStance()`

`NATIVE_MAYA9_AND_AFTER.md` section 3.1 read `WillowPawn.SetDefaultStance` (empty no-op) and
`WillowPlayerPawn.SetDefaultStance`, leaving `WillowAIPawn.SetDefaultStance` unread. Checking the primary vtables of
`WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn` shows that **`WillowAIPawn` overrides both `SetDefaultStance` and
`SetStance`**:

### 5.1 `WillowAIPawn.SetDefaultStance()`

1. Resolves the stance source `BodyClassDefinition` through the shared helper (`BodyClass`, following
   `AnimationParentBody` while `bUseParentStances` is set). If the result is None, returns without action.
2. Picks the stance in this exact priority order (note the different order from `WillowPlayerPawn`, where injured
   precedes crouched and `bIsSprinting` replaces `bIsCharging` / `bIsPatrolling`):
   - `bIsCrouched` (`Pawn` bool) is true: `source.CrouchStance`;
   - else `bIsCharging` (`WillowAIPawn` bool declared past a `MapProperty`; field identity fitted by layout order,
     `UNVERIFIED`) is true: `source.SprintStance`;
   - else `bInjured` (`WillowAIPawn` byte declared past a `MapProperty`; field identity fitted by layout order,
     `UNVERIFIED`) is non-zero: `source.InjuredStance`;
   - else `bIsPatrolling` (`WillowAIPawn` bool declared past a `MapProperty`; field identity fitted by layout order,
     `UNVERIFIED`) is true: `source.PatrolStance`;
   - else: `source.RunStance`.
3. Calls `WillowAIPawn`'s `SetStance` virtual with the picked stance.

### 5.2 `WillowAIPawn`'s `SetStance` virtual

1. Calls a small pre-check helper, then invokes `WillowPawn::SetStance(Stance)` (documented in
   `NATIVE_MAYA9_AND_AFTER.md` section 3.1).
2. **Early return when `WillowPawn::SetStance` returns false:** whenever `Mesh` is None, `Stance` is None, `Role` is
   not authority, `CurrentStance == Stance`, or an override blocks the change, `WillowPawn::SetStance` returns false
   and `WillowAIPawn::SetStance` returns false **immediately** without running any AI-specific follow-up.
3. **Post-base AI hooks (only when `WillowPawn::SetStance` returns true):** runs four AI-specific follow-up steps (a
   pawn virtual update, a conditional helper when the mount/movement field is set, a conditional helper when an AI
   animation/body field is set, and a notification on the pawn's AI/controller virtual). Those four post-base callees
   were not read in detail; keep them `NotRead` in Off whenever a `WillowAIPawn` with a non-None `Mesh` actually
   transitions stance.

## 6. Proposed Off contracts and synthetic test cases (UNVERIFIED)

**`ParityMode::Reference` is unchanged** for all four items.

1. **Stage 15 (`crates/ow-combat/src/shield_stage.rs` / `damage.rs`, Off):**
   - Check all five entry guards (victim `IProtectionTimer`, non-None `Instigator`, `!Instigator.bIsPlayer`,
     `!(Instigator.Pawn is Vehicle)`, non-None `DamagedWillowPawn`).
   - When `!IsProtectionTimerActive()`: compute `cutoff_wide = f64::from(max_health) * f64::from(threshold)` (matching
     the pre-rounding wide product without depending on x87 80-bit hardware) and `cutoff = cutoff_wide as f32`; arm via
     `EnableProtectionTimer()` iff `cutoff_wide > 1.0` (`f64`), `health >= cutoff` (`f32`), and
     `(health - working) < cutoff` (`f32`).
   - Re-check `IsProtectionTimerActive()`; when true, compute in `f32`: `cap = health - floor`, `new_working = working`
     if `working < cap` else `cap`, and if `new_working <= 0.0`, set `new_working = 0.0`.
   - Always store `ProtectionTimerReduction = working - new_working` (`f32`) and `FinalDamage = new_working` (`f32`).
   - **Synthetic tests:** (a) pre-hit `health >= cutoff` and hit drops below `cutoff` arms and clamps to `floor`;
     (b) hit after timer expiry when pre-hit `health < cutoff` does **not** re-arm, so full lethal damage passes
     through; (c) already-active timer (including second-wind-armed timer) clamps even when `health < cutoff`, and when
     `health <= floor` clamps `new_working` to `0.0`; (d) `cutoff_wide <= 1.0` (tiny `MaxHealth`) does not arm; (e) AI
     in a `Vehicle` (`Instigator.Pawn.IsA(Vehicle)`) bypasses stage 15; (f) `health - working == cutoff` (exact
     boundary) does not arm, while `health == cutoff` with `working > 0` does arm.
2. **`WillowPawn.GetTechDeathIndexForDamageType` (`crates/ow-combat/src/go_down.rs`, Off):**
   - Implement the exact 4-entry `DamageType` to `EStatusEffectType` switch (1 to 1, 2 to 3, 4 to 2, 7 to 4) scanning
     `StatusEffectComp.ActiveStatusEffects` per section 3, lifting the `TECH_DEATH_KINDS` `NotRead`.
   - **Synthetic tests:** Shock damage (`2`) matches `STATUS_EFFECT_Shock` (`3`) and NOT `STATUS_EFFECT_Corrosive`
     (`2`); Corrosive damage (`4`) matches `STATUS_EFFECT_Corrosive` (`2`) and NOT `STATUS_EFFECT_Shock` (`3`);
     Incendiary (`1`) matches `1`; Amp (`7`) matches `4`; empty `ActiveStatusEffects` or other `DamageType` bytes
     return `-1`; matching entry returns first `MyDeathDef.TechDeaths` index containing `DamageType`.
3. **`WillowPlayerPawn.SetShadowCasting(bool)` (`crates/ow-combat/src/go_down.rs`, Off):**
   - **Approved Option A (settled in decision `2026-12-04-19`, Off only, `Reference` unchanged, UNVERIFIED):** empty
     `InstanceDataState.Data` is an exact no-op; non-empty writes `CastShadow` and `bCastDynamicShadow` (fitted flag
     identities, `UNVERIFIED`) on matching `PrimitiveComponent` entries (`BodyCompositionIndex != 0`) and logs
     `BeginDeferredReattach` as an explicit headless Off presentation stand-in under `2026-12-04-05`.
   - **Synthetic tests:** empty list no-ops; entry with `BodyCompositionIndex == 0` skipped; `PrimitiveComponent` entry
     toggles both `CastShadow` and `bCastDynamicShadow` cleanly; non-`PrimitiveComponent` entry skipped.
4. **`WillowAIPawn.SetDefaultStance()` (`crates/ow-combat/src/stance.rs` / `go_down.rs`, Off):**
   - Admit `WillowAIPawn`: resolve `BodyClass` via `bUseParentStances`, pick stance in the exact 5-way AI priority
     order (`bIsCrouched`, `bIsCharging`, `bInjured`, `bIsPatrolling`, else `RunStance`), then run
     `WillowPawn::SetStance` early-exit gates (`BodyClass == None`, `Mesh == None`, picked stance None, `Role !=
     ROLE_Authority`, unchanged stance, or override held) as an exact no-op; refuse `NotRead` when
     `WillowAIPawn::SetStance` would transition on a non-None `Mesh` (unread post-base AI hooks).
   - **Synthetic tests:** headless `WillowAIPawn` (`Mesh == None`) returns cleanly without error; stance priority check
     on synthetic `WillowAIPawn` verifying `bIsCrouched` beats `bIsCharging` beats `bInjured` beats `bIsPatrolling`
     beats `RunStance`; non-None `Mesh` transition refuses `NotRead`.

## 7. Live bl-sdk confirmation checks (not yet run)

1. **Stage 15 boundary & vehicle bypass:** damage Maya from `health == 0.5 * MaxHealth` (expect arm) vs `health = 0.49
   * MaxHealth` with timer off (expect no arm, direct down); let an AI Bandit Technical hit Maya from full health
   (expect vehicle instigator bypasses stage 15).
2. **`GetTechDeathIndexForDamageType`:** kill a Shocked vs Corroded AI with Shock vs Corrosive weapons and inspect
   `GetTechDeathIndexForDamageType` return index to confirm the swapped 2-to-3 and 4-to-2 mapping.
3. **`SetShadowCasting`:** call `SetShadowCasting(false)` on Maya and inspect `CastShadow` and `bCastDynamicShadow` on
   her body-part `PrimitiveComponent` entries in `InstanceDataState.Data`.
4. **`WillowAIPawn.SetDefaultStance`:** toggle `bIsCharging` and `bIsPatrolling` on a live Bandit and call
   `SetDefaultStance()` to confirm `SprintStance` and `PatrolStance` selection.

## 8. Settled hub rulings and open items

1. **Settled hub ruling (`WillowPlayerPawn.SetShadowCasting` non-empty path in Off, decision `2026-12-04-19`):** Option
   A is approved (`ParityMode::Off` only, `ParityMode::Reference` unchanged, UNVERIFIED in game): write `CastShadow`
   and `bCastDynamicShadow` (fitted flag identities, `UNVERIFIED`) on matching `PrimitiveComponent` entries in
   `InstanceDataState.Data`, and log `BeginDeferredReattach` as an explicit headless Off presentation stand-in under
   `2026-12-04-05`.
2. **Unread items left out of scope:** the four post-base AI hooks inside `WillowAIPawn::SetStance` when a non-None
   `Mesh` actually changes stance (keep `NotRead` in Off until needed).
   - **Read since (2026-12-05, decision `2026-12-05-90`):** [NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md](NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md) section 2.3 closes all four post-base hooks (`DoMovementDodge` timer, `MyWillowMind.FacingPolicy = 1`, `SpecialMove_Turn` `StopAny()`, and `GetNavigationHandle()` navmesh refresh, UNVERIFIED in game).
