## 2026-12-04: Native skill-event dispatch, status-effect clear, dialog TriggerGroupEvent, and ActionSkill completion

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-SKILL-EVENT-DISPATCH-AND-STATUS-CLEAR`, docs only: no
production code or test baseline changed. All rules are **UNVERIFIED in the running game** (no live bl-sdk session was
taken).

- **Why.** Four unread native slices blocked Maya's reactive/kill skills, elemental status teardown, live dialog
  dispatch, and Phaselock's expiry/cooldown handoff:
  1. `SkillEffectManager.NotifySkillEvent` matching-skill loop, `bAllowSkillActivation` re-entrancy guard, and
     `DeferredSkillActivationList` drain (`#828`'s `NotPorted` boundary).
  2. `StatusEffectsComponent.ClearAllStatusEffects` non-empty teardown (`ActiveStatusEffects`, `ActiveEmitters`,
     `ActiveEffectSounds`, `ClearDenStats`, `OngoingEffects`, `LastPrimaryStatusEffect`, and `OwnerTarget`).
  3. `WillowDialogManager.TriggerGroupEvent` (`#833`'s live-manager `NotRead` boundary).
  4. `ActionSkillArchetype` completion handshake (`Skill.Refresh`, `NATIVE_SKILLS.md:329`), `StartActiveSkillCooldown`,
     and the previously unlocated native caller of `ActionSkillCooldownComplete`.
- **What was written.**
  - New note [the verification note](../../verification/NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md)
    (`docs/verification/NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md`) with full own-words rules, Off
    preflight/commit contracts (`ParityMode::Reference` unchanged), synthetic test lists, live checks, and open items.
  - Updated rows in `docs/verification/NATIVE_INDEX.md` and added short "Read since" pointers in
    `NATIVE_GO_DOWN_PATH.md`, `NATIVE_SKILLS.md`, `NATIVE_ACTION_SKILL.md`, and `NATIVE_DIALOG.md`.
  - Docs-only row in `docs/verification/GATES.md`.
- **Evidence:** local read-only Ghidra 12.1.4 readings under `tools/ue_lock.ps1` (`SkillEffectManager`
  `NotifySkillEvent`, `NotifySkillDamagedEvent`, `DeferActivateSkill`, FIFO drainer, `Skill` `NotifySkillEvent` and
  `NotifySkillDamagedEvent` + `EventConstraints` filter, `StatusEffectsComponent` `ClearAllStatusEffects`,
  `StopEffectSound`, `ClearDenStats`, `RemoveDenStatForStatusEffect`, `GearboxDialogManager`/`WillowDialogManager`
  `TriggerGroupEvent`, `FindEvent`, `GetEventData`, `WillowDialogEventTag.IsValid`, `SetAsCurrentEventContext`,
  `Skill.Refresh`, `SkillEffectManager.RefreshSkillsForInstigator`, and `WillowHUDGFxMovie.UpdateActionSkill`);
  `research/script_disasm.py` on `WillowGame.upk`; `tools/ghidra/class_layout.py` on cooked classes and structs. Raw
  output stays under ignored `local/analysis/sedsc/`.
- **Findings** (UNVERIFIED in game):
  - `SkillEffectManager.NotifySkillEvent` (and `NotifySkillDamagedEvent`) clears `bAllowSkillActivation`, iterates
    `ActiveSkills` calling `Skill.NotifySkillEvent` on matching `SkillInstigator` with non-None `Definition`, then sets
    `bAllowSkillActivation := true` and drains `DeferredSkillActivationList` in strict FIFO order via script
    `ActivateSkill` while `bAllowSkillActivation` stays true, **passing an empty delegate** even though
    `DeferActivateSkill` stored `StateChangeDelegate`. `Skill.NotifySkillEvent` cases 11 and 14 walk
    `Definition.KillEvents` (not `EventResponses`) using OR-of-AND `EventConstraints`.
  - `StatusEffectsComponent.ClearAllStatusEffects(bFadeOut)` tears down `ActiveEmitters` (`TearOff` on
    `StatusEffectReplicatedEmitter` when `bFadeOut`, else `DestroyActor`), stops/fades `ActiveEffectSounds`, runs
    `OnDurationEnd` behaviors and deduplicated `SkillEffectManager.NotifySkillEvent(41)` (with `EventInstigator = None`,
    `EventRecipient = WPC`) over `ActiveStatusEffects`, runs `ClearDenStats` (translating types 1..6 to AI den stats
    2..7), resets `OngoingEffects` to 7 zeroed structs, empties the three arrays, sets `bStatusEffectsCleared := true`,
    and clears `LastPrimaryStatusEffect` calling `OwnerTarget.ReactToPrimaryStatusEffect(None)` if it changed.
  - `WillowDialogManager` inherits `GearboxDialogManager.TriggerGroupEvent` and `GetEventData` directly: checks
    `Tag.IsValid()` (`bOncePerSession` and `bMultiplayerOnly` on `WillowDialogEventTag`), client gate, `FindEvent`
    (first exact match wins, else last ancestor match), `EventDataPool` reuse with 20-bit `UseCount` wrap, binds
    `CurrentEventContext`, and runs `ActivateOutput(0)` synchronously (no audio device leaves `IsActive()` false).
  - In `Skill.Refresh`, an expired timed skill with `ActionSkillArchetype != None` caches `MyActionSkill`; **if no
    action skill actor exists it skips expiry** (correcting `NATIVE_ACTION_SKILL.md` section 12a), otherwise
    calls `OnActionSkillWantsToDeactivate` once (`bWantsToDeactivate := true`, never reset because every cast spawns a
    new `Skill` via `New`) and waits until `IsDeactivateBlocked` returns false before clearing `CachedActionSkill` and
    calling `Skill.Deactivate`. `ActionSkillCallback(true)` triggers `StartActiveSkillCooldown` (`RefillPercentage`),
    and `ActionSkillCooldownComplete` is called from `WillowHUDGFxMovie.UpdateActionSkill` when the HUD sees the pool
    reach 0 (audio presentation only).
- **Proposed Off rules and open items:**
  - Exact write-free, load-free preflights and contracts for all four items are in
    `NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md` (`ParityMode::Reference` unchanged).
  - **Hub question (Item 2):** Approve adding `StatusEffectsComponent.ClearAllStatusEffects`'s `ActiveEffectSounds`
    Wwise audio stop/fade to `2026-12-04-05`'s logged Off headless presentation stand-in (while still emptying
    `ActiveEffectSounds` and keeping non-empty `ActiveEmitters` as `NotRead`)?
  - Unread items kept `NotRead`: `WillowPlayerController` overkill float write past `MapProperty`,
    `IStatusEffectTarget.ReactToPrimaryStatusEffect(None)`, AI den removal when den is set, `bOncePerSession` lookup,
    and full dialog graph runner for matched events.
- **Hub ruling (2026-12-04):** Agreed with the analyst recommendation for `StatusEffectsComponent.ClearAllStatusEffects`
  (Off only, Reference unchanged, UNVERIFIED): approve adding `ActiveEffectSounds` Wwise audio stop/fade to decision
  `2026-12-04-05`'s explicit headless Off presentation stand-in (logged as a harness input, skipping Wwise stop/fade
  while still clearing `ActiveEffectSounds`), and keep non-empty `ActiveEmitters` (`TearOff` / `DestroyActor`) as typed
  `NotRead` until emitter actor teardown is ported.
- **Review r1 (#835):** Rebased onto `origin/main` (`0c70b77e0`); removed the struct storage-width figure (`H1`),
  settled Hub ruling `2026-12-04-13` directly in `NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md` (`H2`), updated the
  superseded sentences in `NATIVE_ACTION_SKILL.md` (`M1`) and `NATIVE_DIALOG.md` + `NATIVE_INDEX.md` (`M2`), flagged the
  `EventInstigator = None` instigator-match consequence on event 41 for re-check (`M3`), replaced listing phrasing with
  plain-English behaviour (`L1`), replaced vtable phrasing with `does not override TriggerGroupEvent` (`L2`), and
  replaced the stale line reference with `section 12a, Open` (`L3`).
