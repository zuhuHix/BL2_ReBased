## 2026-12-04: RecentDamageTracker and link 13-14 bleed natives, read as analyst

AI-assisted (Antigravity / Gemini 4 Neon). Lane ANALYST-RECENT-DAMAGE-AND-LINK14-BLEED, analyst only. Docs only: no
code, no dependency, and no bounds check changed.

- **Why:** (1) NATIVE_DAMAGE_DEATH.md section 6 left `RecentDamageTracker`'s shield-side fields unnamed, so `#822`
  conservatively refused every positive non-depleting shield hit at `TRACKER`; (2) link 13 (past `AddAttributeModifier`)
  and link 14 (`bleed_out_respawn`) still met natives left unread or unresolved in NATIVE_GO_DOWN_PATH.md,
  NATIVE_RESPAWN_STATIONS.md and NATIVE_DOWN_TIMERS.md.
- **What:**
  - the new note `docs/verification/NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md`;
  - six updated rows and five new rows in `docs/verification/NATIVE_INDEX.md`;
  - "read since" pointers in `NATIVE_DAMAGE_DEATH.md`, `NATIVE_GO_DOWN_PATH.md` and `NATIVE_RESPAWN_STATIONS.md`;
  - a docs-only `GATES.md` row.
- **Evidence:** local read-only Ghidra 12.1.4 readings under `tools/ue_lock.ps1` (`RecordRecentDamage`, the
  `WillowDamagePipeline.AdjustDamage` shield stage, `Controller.NotifyRecentDamage`, `ClearAllStatusEffects`,
  `ClearPostProcessOverlayQueue`, `SetCollision`, `SetLocation`, `NoFailSetPawnLocation`, `SetRotation` and their shared
  far-move/move routines, `IsUsingVehicleEx`, `Skill.NotifySkillEvent` events 30/34/38/39, and class vtables resolved
  through the registration-to-constructor chain for `Controller`, `WillowMind`, `WillowPlayerController`, `Pawn`,
  `WillowPawn`, `WillowPlayerPawn`, `WillowGameInfo` and `StatusEffectsComponent`); `research/script_disasm.py`; and
  `tools/ghidra/class_layout.py`. Raw output stays under ignored `local/analysis/rdl14/`.
- **Findings** (UNVERIFIED in game):
  - `Engine.DamageTypeDefinition.RecentDamageTracker` has exactly three float fields (`TotalDamage`, `HealthDamage`,
    `ShieldDamage`); `RecordRecentDamage` adds `Damage` to `TotalDamage` and either `ShieldDamage` (when
    `bWasShieldDamage`) or `HealthDamage`, ignoring `DamageInstigator` and `DamageTypeDefinition`;
  - `WillowDamagePipeline`'s shield stage calls `RecordRecentDamage`'s body directly on `DamagedPawn.RecentDamage` with
    `bWasShieldDamage = true` whenever absorbed shield damage is positive and `WillowDamageTypeDef` is non-None, and
    then calls `Controller.NotifyRecentDamage` (no-op on `Controller` and on `WillowMind` without a player master; HUD
    feedback outlined on `WillowPlayerController`);
  - `StatusEffectsComponent.ClearAllStatusEffects` on an empty component calls owner `GetSkillManager` and
    `ClearDenStats`, resets `OngoingEffects` to 7 zeroed `OngoingEffectInfo` structs, and sets `bStatusEffectsCleared`;
    `SetEnabled` is script;
  - `Skill.NotifySkillEvent` link 14 events are 30 (`OnPlayerRecoveredFromDownState`), 34 (`OnPlayerResurrected`), 38
    (`OnDownStateEnd`) and 39 (`OnBledOut`);
  - `ClearPostProcessOverlayQueue` edits `WillowPlayerController.PostProcessOverlayList`; `PlayCameraAnim` and
    `StopCameraAnim` are no-ops when `CameraAnimPlayer` (by fit) is None; `IsLocalController` is always true for
    non-player controllers and standalone player controllers; `StopSounds` stops `AkComponent` audio only;
    `SetCollision` skips touch and component updates when `bCollideActors` is unchanged (`InjuredDeadInitRagdoll` /
    `InjuredDeadTermRagdoll`), writing `bBlockActors`, `bIgnoreEncroachers`, `CollisionChanged` and `bNetDirty`;
    `IsUsingVehicleEx`'s pawn virtual returns None on `Pawn` / `WillowPawn` / `WillowPlayerPawn`; `TermRagdoll` returns
    false with no writes when `Mesh` is None or `Mesh != CollisionComponent`; `SetLocation` and `NoFailSetPawnLocation`
    share the far-move routine (`bNoCheck = true` skips spot search and encroachment); `SetRotation` skips swept traces
    and skips encroachment on non-encroacher actors; `ResetAI` is gated on a non-empty AI context list;
    `MarkDLEsForUpdate` updates `DynamicLightEnvironmentComponent`s only; `RefreshPawnGearLikenessComponents` zeroes
    the two holstered-slot byte counters when inventory, mesh and slots are empty; `SetHidden` sets `bHidden` and
    `bNetDirty` and updates components only when changed.
- **Needs the hub:** decide whether headless link 14 may use (a) presentation no-ops for `WillowPlayerController.
  NotifyRecentDamage`, `WillowPawn.StopSounds`, `MarkDLEsForUpdate`, and `SetHidden`'s component refresh, (b) a slice
  no-op for `WillowGameInfo.ResetAI`, and (c) collision-free teleport for `NoFailSetPawnLocation` / `SetRotation` when
  no collision world is installed.
- **Hub rulings (2026-12-04):**
  - **Approved** (Off only, gated by an explicit headless setting, logged as harness inputs, Reference unchanged,
    UNVERIFIED): presentation no-ops for `WillowPlayerController.NotifyRecentDamage`, `WillowPawn.StopSounds`,
    `WillowPlayerPawn.MarkDLEsForUpdate`, and `Actor.SetHidden`'s component refresh; and collision-free teleport for
    `NoFailSetPawnLocation` / `Actor.SetRotation` ONLY when no collision geometry is installed (refuse with `NotRead`
    when geometry is held).
  - **Declined** for `WillowGameInfo.ResetAI` over non-empty AI lists: implement only the read empty-AI-list /
    no-AI-context no-op path, and return typed `NotRead` when registered AI entries exist.
- **Review of #827, r1:** tightened `RecordRecentDamage` and shield-stage `RecentDamage` preflight (exact struct type,
  `array_dim == 1`, finite floats/sums and finite positive `max_shield`); replaced live-actor `ResetAI` substitution
  with registered AI list membership and applied hub ruling `2026-12-04-05` directly across operative sections and
  fixtures (preserving `#822`'s shield-penetration refusal, `Actor.SetLocation`'s refusal, `SetHidden`'s state writes,
  and Reference behavior); made `ClearAllStatusEffects` preflight dispatch-free with write dry-runs first; switched
  `NativeCall::check_set_out` to `NativeCall::check_out` and documented `IsUsingVehicleEx` with `bCheckDrivenVehicle`
  false; rewrote `TermRagdoll`'s guard in plain prose; and hedged `GATES.md`'s wording.
