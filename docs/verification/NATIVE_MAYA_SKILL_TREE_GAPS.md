# Native Maya Skill-Tree Gaps: Proficiencies, `InitPlayerSkillTree` Reset & Delivery, State Out-Structs, `GetSMComponent`, and `ActionSkill` Multi-Provider Dispatch (2026-12-05)

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane `ANALYST-MAYA-SKILL-TREE-GAPS`, decision
`2026-12-05-15`.

**How this was read.**

- Native bodies were read from `Borderlands2.exe` with headless read-only Ghidra 12.1.4
  (`tools/ghidra/run.ps1 -ReadOnly`, under the machine lock `tools/ue_lock.ps1`).
- Script callers (`WillowPlayerController.RunStreamingDataEvent`, `ServerUpgradeSkill`,
  `ClientResetSkillTree`, `UpdateSkillsAfterTreeReset`) and reflected struct/class layouts
  (`SkillTreeSkillStateData`, `SkillTreeBranchStateData`, `SkillTreeTierStateData`,
  `SkillTreeBranchDefinition`, `SkillTreeBranchLayoutDefinition`, `TierLayout`, `GlobalsDefinition`,
  `ActionSkill`, `GearboxPawn`, `ISkillTreeListener`) were inspected from the installed
  `WillowGame.upk` and `GearboxFramework.upk` using `research/script_disasm.py` and
  `tools/ghidra/class_layout.py`.
- Raw decompiler output stays under ignored `local/analysis/maya_skills/`. This note is written
  in plain own-words behavioral prose: it reproduces no decompiler listings, pseudo-code, quoted
  script statements, hex addresses, struct offsets, storage widths, or vtable indices.
- **Every rule recorded here is UNVERIFIED in the running game.** Section 7 lists the `bl-sdk`
  live checks that would confirm each rule.
- **Clean room.** This lane edits documentation only (`ParityMode::Off` implementation and
  `ParityMode::Reference` are unchanged by this lane; `ParityMode::Reference` remains unchanged
  in the follow-up implementation lane as well).

**Why it matters.** With all 14 vertical-slice links now analyzed, the remaining `NotRead` stops
inside `crates/ow-skills/` block end-to-end work on Maya's Motion, Harmony, and Cataclysm skill
trees (`ServerUpgradeSkill`, `Initialize(None)`, proficiencies, existing-tree `InitPlayerSkillTree`
reset, pending skill-tree load delivery, `GearboxPawn.GetSMComponent` on un-instanced components,
and `ActionSkill` behavior events on consumers with zero or multiple providers). This note supplies
clean-room behavioural contracts for all four analyst clusters in one pass (runtime refusals remain
on `main` until implemented).

## Summary of target stops closed

| Cluster | Current Rust stop (`crates/ow-skills/`) | Natives / scripts settled | Confidence | Status |
|---|---|---|---|---|
| 1 | `tree.rs:23, 492, 518, 582, 852` | `PlayerSkillTree.Initialize` (`GlobalsDefinition.WeaponProficiencySkills`, `Initialize(None)`), `UpgradeSkill` (proficiency + grade-1 stat hook), `SetSkillGrade`, `GetSkillState`, `HasTrainedASkillOfType`, `AllSkills` / `AllSkillsOfType`, `GetSkillPointsSpentInTree` | high | UNVERIFIED |
| 2 | `tree/init.rs:17` and `PendingSkillTreeLoads` delivery | `WillowPlayerController.InitPlayerSkillTree` P2 (existing tree), `WillowPlayerController.ResetSkillTree`, `PlayerSkillTree.RegisterListener` / `UnRegisterListener`, `WillowPlayerController.HandleSkillTreeReset` (`OnSkillTreeReset` delegate + `UpdateSkillsAfterTreeReset`), `ClientResetSkillTree`, `WillowPlayerPawnDataManager.LoadSkillTreeDefinitionAsync` -> `RunStreamingDataEvent('SkillTreeDefinitionLoaded')` | high | UNVERIFIED |
| 3 | `tree.rs:826` (`ServerUpgradeSkill` blocked on `GetSkillState`) and `tree.rs:550` (`branch_state` discrepancy) | `PlayerSkillTree.GetSkillState`, `GetBranchState`, `GetTierState` exact out-structs (`SkillTreeSkillStateData`, `SkillTreeBranchStateData`, `SkillTreeTierStateData`), untouched-on-miss rule, and layout cell-cap accounting (`SkillTreeBranchLayoutDefinition.Tiers[TierNumber].bCellIsOccupied`) | high | UNVERIFIED |
| 4 | `action_skill.rs:809` and `action_skill.rs:872` | `GearboxPawn.GetSMComponent` (unconditional `SMComponent` read, no outer check, inherited by `WillowPawn` and `WillowPlayerPawn`) and `ActionSkill.OnActionSkillActivated` / `OnActionSkillDeactivated` (provider-filtered sequence snapshot across 0, 1, or many providers) | high | UNVERIFIED |

---

## 1. Cluster 1: `PlayerSkillTree.Initialize`, `WeaponProficiencySkills`, `Initialize(None)`, and Proficiency Behavior

### 1.1 `PlayerSkillTree.Initialize(SkillTreeDefinition SkillTreeDef)` (UNVERIFIED)

This completes `NATIVE_SKILLS.md` §3 ("`PlayerSkillTree.Initialize`") and closes the `NotRead`
stops at `crates/ow-skills/src/tree.rs:23` (unknown proficiency source) and `tree.rs:852`
(`Initialize(None)`).

**Observed native behavior:**

1. **Idempotence guard:** If the tree's initialized flag is already set, `Initialize` returns
   immediately without reading `SkillTreeDef`, without touching globals, and without modifying
   any tree state.
2. **Clear and suppress notifications:** Clears the tree's existing branches, tiers, skills, and
   definition-to-index lookup map, and sets the internal notification-suppression flag so no
   registered listener is notified during initialization.
3. **Tree-definition build (optional):**
   - When `SkillTreeDef` is non-`None`: recursively builds branch records, tier records, and
     tiered skill records starting from `SkillTreeDef.Root`, storing the root branch index (or
     none if `SkillTreeDef.Root` is `None`). Each tiered skill records its owning tier index and
     starts with its grade set to `SkillDefinition.DefaultStartingGrade`.
   - When **`SkillTreeDef` is `None`**: skips branch and tier construction (leaving branches and
     tiers empty and the root branch unset) and **does not return early**. Execution continues
     directly to step 4.
4. **Proficiency loading (`GlobalsDefinition.WeaponProficiencySkills`):**
   - Fetches the active `GlobalsDefinition` through `WillowGlobals.GetGlobalsDefinition()`.
   - When a `GlobalsDefinition` is present, appends one skill entry to the tree's skill list for
     each non-`None` `SkillDefinition` in **`GlobalsDefinition.WeaponProficiencySkills`**
     (`ArrayProperty` of `SkillDefinition`).
   - Each appended proficiency entry has **no parent tier** (sentinel parent tier index `-1`,
     outside every branch and tier), its initial grade set to
     `SkillDefinition.DefaultStartingGrade`, and its definition recorded in the tree's
     definition-to-index lookup map.
   - If the same `SkillDefinition` appears more than once (for example, both in a tier and in
     `WeaponProficiencySkills`, or repeated in `WeaponProficiencySkills`), every occurrence is
     appended to the skill table and included in the per-type chain below, while the
     definition-to-index lookup map retains the **last-inserted** entry's index.
5. **Per-type skill chains:** Rebuilds the five per-`ESkillType` (`Passive` 0, `Action` 1,
   `ActionAugment` 2, `Kill` 3, `Proficiency` 4) linked chains in skill-table insertion order
   across all entries in the skill list (tiered skills first, then proficiencies). Entries whose
   `SkillType` is outside `0..=4` are not linked into any type chain.
6. **Initial reset:** Runs the internal tree reset with `bIgnoreProficiencies = false` (§2.2).
   Because notification suppression is active, listeners are not notified; every skill's grade is
   set to `DefaultStartingGrade`, every tier's unlocked flag is cleared, and tier `0` of the root
   branch (when a root branch with a first tier exists) is marked unlocked.
7. **Finalize:** Clears the notification-suppression flag and sets the tree's initialized flag so
   subsequent calls to `Initialize` are no-ops.

### 1.2 How every `PlayerSkillTree` native handles proficiencies (UNVERIFIED)

This closes the `NotRead` stops at `crates/ow-skills/src/tree.rs:492` (`UpgradeSkill`),
`tree.rs:518` (`GetSkillState`), and `tree.rs:582` (`HasTrainedASkillOfType`), and clarifies
`SetSkillGrade`, `AllSkills` / `AllSkillsOfType`, and `GetSkillPointsSpentInTree`.

1. **Unlocked check for tierless skills (shared internal rule):** A skill's unlocked check looks
   up its parent tier only when the skill has a valid parent tier index in range of the tree's
   tiers, returning false only if that tier exists and its unlocked flag is false. When a skill
   has **no parent tier** (all proficiencies loaded from `WeaponProficiencySkills`), the tier
   check is bypassed and the skill is **always treated as unlocked (`true`)**.
2. **`PlayerSkillTree.UpgradeSkill(SkillDefinition Skill)`:**
   - Looks up `Skill` in the definition-to-index map. If absent (including `Skill == None`, or on
     an uninitialized tree), returns `false` with no state changes.
   - Checks the unlocked rule above (**always `true` for proficiencies**) and checks that the
     current grade is strictly less than `SkillDefinition.MaxGrade`. If either check fails,
     returns `false` with no state changes.
   - Calls the internal grade-update routine with `current_grade + 1` (clamping below `0` to `0`
     and at or above `MaxGrade` to `MaxGrade`). If the resulting grade differs from the stored
     grade, stores the new grade; when the skill belongs to a tier with a parent branch, runs the
     branch unlock update (`NATIVE_SKILLS.md` §2.3); **when the skill has no parent tier
     (proficiency), skips the branch unlock update** and succeeds (`true`).
   - **First-train player-stat hook (settles the open item in `NATIVE_SKILLS.md` §2.2):** When
     the grade-update routine returned `true` and the skill's new grade is **exactly `1`**, if the
     tree's outer is a `WillowPlayerController` and `Skill.SkillType` is `Action` (`1`) or `Kill`
     (`3`), the native increments a stat by `1` on `WillowPlayerController.PlayerStats`:
     - `ESkillType` `Action` (`1`): `STAT_PLAYER_UNLOCKED_ACTION_SKILL`;
     - `ESkillType` `Kill` (`3`): `STAT_PLAYER_UNLOCKED_ADRENALINE_SKILL`.
     Proficiencies (`SkillType` `4`), `Passive` (`0`), `ActionAugment` (`2`), and upgrades
     reaching grade `2` or higher never invoke this stat hook.
3. **`PlayerSkillTree.SetSkillGrade(SkillDefinition Skill, int SkillGrade)`:**
   - Looks up `Skill` in the definition-to-index map; if absent (or `Skill == None`, or tree
     uninitialized), returns `false` with no state changes.
   - Clamps `SkillGrade`: negative values become `0`; otherwise values greater than or equal to
     `SkillDefinition.MaxGrade` become `SkillDefinition.MaxGrade`. (For valid definitions where
     `MaxGrade >= 0`, this is equivalent to clamping to `0..=MaxGrade`; if a synthetic definition
     has `MaxGrade < 0` and `SkillGrade >= 0`, the executable assigns `MaxGrade`.)
   - If the clamped value equals the stored grade, returns `false` with no state changes.
   - Otherwise writes the new grade, runs the branch unlock update **only when the skill has a
     parent tier and parent branch** (skipping branch unlock for proficiencies), and returns
     `true`. Never triggers the grade-1 `PlayerStats` hook.
4. **`PlayerSkillTree.GetSkillState(SkillDefinition SkillDef, out SkillTreeSkillStateData OutSkillState)`:**
   - For a proficiency (found in the lookup map, no parent tier): zeroes `OutSkillState`, sets
     `SkillDefinition` to the entry's definition, leaves `ParentBranchDefinition = None` and
     `TierNumber = 0`, sets `SkillGrade` to the entry's current grade, sets `bIsUnlocked = true`
     (per item 1 above), and returns `true`. Full contract in §3.1.
5. **`PlayerSkillTree.HasTrainedASkillOfType(ESkillType SkillType)`:**
   - Walks the per-`SkillType` linked chain in insertion order.
   - For each entry: if it has a parent tier in range and that tier is locked, skips it; **if it
     has no parent tier (proficiency), skips the tier-unlock check (treated as unlocked)**. If
     the entry's current grade is strictly greater than `0`, returns `true`.
   - Returns `false` if no matching entry qualifies (including on an uninitialized tree).
6. **`PlayerSkillTree.AllSkills()` and `PlayerSkillTree.AllSkillsOfType(ESkillType SkillType)`:**
   - Both iterators include proficiencies (in skill-table / per-type insertion order) with no
     tier-unlock filter. On an uninitialized tree, both yield zero iterations cleanly
     (`NATIVE_L3_L5_TAIL.md` §5).
7. **`PlayerSkillTree.GetSkillPointsSpentInTree()`:**
   - Sums `PointsSpentInBranch` across all branches (§3.3). Because proficiencies belong to no
     branch or tier, they always contribute `0` to spent tree points and `0` to respec refunds.

### 1.3 `ParityMode::Off` contract for Cluster 1 (load-free, write-free preflight)

- **`Initialize(SkillTreeDef)`:**
  1. Validate receiver is a resident `PlayerSkillTree` (`NotRead` if unloaded; script error if
     wrong class). If the tree is already initialized in `Trees`, return immediately without
     reading arguments or globals.
  2. Validate argument 0 is a `SkillTreeDefinition` object handle or `None` (else script error).
  3. **Load-free preflight (before any write to `Trees`):**
     - When `SkillTreeDef` is non-`None`: require `SkillTreeDef` and every reachable
       `SkillTreeBranchDefinition`, tier `SkillDefinition`, and non-`None` branch `Layout`
       (`SkillTreeBranchLayoutDefinition`) to be resident (`NotRead` if any is an unloaded store
       handle; zero lazy loads).
     - Obtain the world's engine globals (propagating the world's `LayerAbsent` if absent) and read
       `GlobalsDefinition` (requiring it to be resident if non-`None`, `NotRead` if unloaded). When
       `GlobalsDefinition` is non-`None`, read its `WeaponProficiencySkills` array (data error if
       missing or wrong property kind) and require every non-`None` `SkillDefinition` entry in that
       array to be resident (`NotRead` if unloaded), reading its `SkillType`, `MaxGrade`, and
       `DefaultStartingGrade`.
  4. **Commit:** Build the `SkillTree` (with empty branches/tiers when `SkillTreeDef` is `None`),
     append all non-`None` proficiency entries with `place = None`, mark `proficiencies_read = true`
     (removing the old `no_proficiencies` refusal path), apply the initial reset rules with
     notifications suppressed, and store the initialized `SkillTree` in `Trees`.
- **`UpgradeSkill(Skill)` grade-1 `PlayerStats` hook (consistent with Approved Hub Ruling R2,
  `2026-12-05-06`, `NATIVE_L13_INJURED_TAIL.md` §4.3):**
  - During preflight (before mutating the skill's grade), if the call would change the grade from
    `0` to `1`, the tree's outer is a `WillowPlayerController`, and `Skill.SkillType` is `Action`
    (`1`) or `Kill` (`3`):
    - Require the outer `WillowPlayerController` to be resident (`NotRead` if unloaded) and read
      its `PlayerStats` property.
    - When `PlayerStats` is `None` (the headless harness default): no stat object exists; proceed
      with the grade update and return `true`.
    - When `PlayerStats` is non-`None`: refuse write-free with typed **`NotRead`**
      (`"PlayerSkillTree.UpgradeSkill: grade-1 Action/Kill stat increment on non-None PlayerStats (WillowBaseStats.IncrementIntStat)"`),
      matching `2026-12-05-06` R2 so `Off` never silently drops real stat or challenge updates.
  - For all other upgrades (including proficiencies, passives, action augments, and grades above
    `1`), `PlayerStats` is not read or required.
- **`SetSkillGrade`, `HasTrainedASkillOfType`, `AllSkills`, `AllSkillsOfType`,
  `GetSkillPointsSpentInTree`:** Remove all remaining `NotRead` refusals for proficiencies
  (`place == None`) and for uninitialized trees (returning `false` / `0` / empty iteration
  cleanly as above).

---

## 2. Cluster 2: `InitPlayerSkillTree` P2 (Existing Tree Reset), Listeners, and `SkillTreeDefinitionLoaded` Delivery

### 2.1 `WillowPlayerController.InitPlayerSkillTree()` P2 — existing tree path (UNVERIFIED)

This closes the `NotRead` refusal at `crates/ow-skills/src/tree/init.rs:17` (preflight step P2 in
`NATIVE_INIT_PLAYER_SKILL_TREE.md` §5).

**Observed native behavior:**

- When `WillowPlayerController.PlayerSkillTree` is already non-`None` on entry to
  `InitPlayerSkillTree()`:
  1. It does **not** allocate a new `PlayerSkillTree`, does **not** write `PlayerSkillTree`, and
     does **not** read `ThePlayerPawnDataManager`, `PlayerClass`, or `SkillTreePath` (no
     streaming load request is made or delivered).
  2. It jumps straight to invoking **`WillowPlayerController.ResetSkillTree(false, false)`**
     (`bIgnoreProficiencies = false`, `bIsCharacterLoad = false`) on the controller and discards
     the returned integer refund.

### 2.2 `WillowPlayerController.ResetSkillTree(bool bIgnoreProficiencies, optional bool bIsCharacterLoad)` (UNVERIFIED)

**Observed native behavior:**

1. **Tree reset:**
   - If `WillowPlayerController.PlayerSkillTree` is `None`: the refund is `0` and no tree reset
     runs.
   - If `WillowPlayerController.PlayerSkillTree` is non-`None`: executes `PlayerSkillTree`'s
     internal reset with `bIgnoreProficiencies`:
     1. Computes total points spent in the tree before reset (`GetSkillPointsSpentInTree()`, §3.3).
        On an uninitialized tree, this is `0`.
     2. Temporarily sets the tree's notification-suppression flag.
     3. For every skill entry in the tree's skill list: resets its grade to
        `SkillDefinition.DefaultStartingGrade`, **except** when `bIgnoreProficiencies` is `true`
        and `SkillDefinition.SkillType == Proficiency` (`4`), in which case that skill keeps its
        current grade.
     4. Clears every tier's unlocked flag (`bIsUnlocked = false`).
     5. If the tree has a valid root branch with a first tier (tier `0`), marks that root branch's
        first tier unlocked (`bIsUnlocked = true`).
     6. Clears the tree's notification-suppression flag.
     7. Computes total points spent in the tree after reset (`GetSkillPointsSpentInTree()`).
     8. Computes the refund as `points_before - points_after`.
     9. Notifies every listener registered on the tree (§2.3), in registration order, by invoking
        `ISkillTreeListener.HandleSkillTreeReset(refund)` (skipped only if notification
        suppression is still active, which happens when this internal reset is called from inside
        `PlayerSkillTree.Initialize`).
     10. Returns `refund`.
2. **Client mirror dispatch (confirms the previously `UNVERIFIED` name in `NATIVE_SKILLS.md` §3.1
   and `NATIVE_INIT_PLAYER_SKILL_TREE.md` §1 step 5):**
   - Runs regardless of whether `PlayerSkillTree` was `None` or non-`None`.
   - When the controller's `Role` is `ROLE_Authority` (`3`) **and** `bIsCharacterLoad` is `false`:
     dispatches **`WillowPlayerController.ClientResetSkillTree(bIgnoreProficiencies)`** on the
     controller.
   - Disassembling `WillowPlayerController.ClientResetSkillTree(bool bIgnoreProficiencies)` from
     `WillowGame.upk` confirms its entire body: if `Role < ROLE_Authority` (`Role < 3`), it calls
     `ResetSkillTree(bIgnoreProficiencies)` (with omitted `bIsCharacterLoad` defaulting to
     `false`); otherwise (on the authority, `Role == 3`) it returns immediately with no effect and
     cannot re-enter `ResetSkillTree`.
3. Returns `refund`.

### 2.3 `PlayerSkillTree.RegisterListener`, `UnRegisterListener`, and `WillowPlayerController.HandleSkillTreeReset` (UNVERIFIED)

**Observed native behavior:**

- **`PlayerSkillTree.RegisterListener(ISkillTreeListener Listener)`:** Appends `Listener` to the
  tree's ordered `Listeners` list only if an identical `(object, interface)` entry is not already
  present (deduplicating while preserving registration order). (The native array helper does not
  check for a null interface entry, though notifying a null entry during reset would dereference
  a null pointer.)
- **`PlayerSkillTree.UnRegisterListener(ISkillTreeListener Listener)`:** Removes all occurrences
  of `Listener` from the tree's `Listeners` list, preserving the relative order of all remaining
  listeners.
- **`WillowPlayerController.HandleSkillTreeReset(int SkillPointsReturned)`** (the controller's
  native `ISkillTreeListener` implementation, previously open in `NATIVE_SKILLS.md` §3.1):
  1. Checks the controller's `OnSkillTreeReset` delegate (stored in the reflected delegate field
     `__OnSkillTreeReset__Delegate`): when the delegate has a bound function name and its target
     object (defaulting to the controller itself when the delegate's object reference is `None`)
     is not pending kill, invokes the delegate with `(SkillPointsReturned)`.
  2. Unconditionally invokes the script function
     **`WillowPlayerController.UpdateSkillsAfterTreeReset()`**, whose body in `WillowGame.upk`:
     - calls `GetSkillManager()`; if non-`None`, calls
       `DeactivateAllSkillTreeSkillsForPlayer(Self)`;
     - sets `WillowPlayerController.KillSkillTimeRemaining` to `0.0` and calls
       `UpdateKillSkills(false)`;
     - iterates `PlayerSkillTree.AllSkills()`, calling `CheckSkillActivation(Skill)` on each
       skill;
     - calls `HandleBadassSkillActivation()`.

### 2.4 `LoadSkillTreeDefinitionAsync` and `RunStreamingDataEvent('SkillTreeDefinitionLoaded')` delivery path (UNVERIFIED)

This completes `NATIVE_INIT_PLAYER_SKILL_TREE.md` §§2–3 and defines the Off delivery contract for
draining `PendingSkillTreeLoads`.

**Observed native behavior of `WillowPlayerPawnDataManager.LoadSkillTreeDefinitionAsync`:**

1. Finds the first `.` in `SkillTreeDefinitionPath` to extract the package name prefix.
2. Checks whether the `SkillTreeDefinition` object named by `SkillTreeDefinitionPath` is already
   loaded in memory.
   - **Already loaded:** Queries `PlayerContext` for the `GearboxFramework` streaming-event
     callback interface (`IStreamingDataEvent` / `RunStreamingDataEvent`) and, when present,
     **synchronously invokes `RunStreamingDataEvent`** with:
     - `EventName`: `CallbackCustomEventName` (`'SkillTreeDefinitionLoaded'`);
     - `EventInstigator`: `Payload` (`None` from `InitPlayerSkillTree`);
     - `OtherEventParticipantObject`: the loaded `SkillTreeDefinition` object;
     - `IntParam`: `IntParam` (`0`);
     - `FloatParam`: `FloatParam` (`0.0`).
     Because this fires inside `LoadSkillTreeDefinitionAsync`, when a definition is already loaded
     this callback runs **before** step 5 of `InitPlayerSkillTree` (`ResetSkillTree(false, false)`).
   - **Not loaded, and path contains a `.`:** Allocates a pending streaming request holding all
     seven parameters. If the global immediate/synchronous-load flag is set, loads the object
     immediately and delivers `RunStreamingDataEvent` synchronously as above; otherwise queues
     the request against the package name for later streaming delivery.
   - **Not loaded, and path contains no `.`:** Drops the request silently (nothing queued, no
     callback, no error).

**Observed script behavior of `WillowPlayerController.RunStreamingDataEvent` for
`EventName == 'SkillTreeDefinitionLoaded'` (`WillowGame.upk`):**

1. Dynamic-casts `OtherEventParticipantObject` to `SkillTreeDefinition`.
2. Calls `PlayerSkillTree.Initialize(SkillTreeDef)` (native; §1.1 — note that if the cast yields
   `None`, `Initialize(None)` still loads proficiencies and marks the tree initialized).
3. Calls `PlayerSkillTree.RegisterListener(ISkillTreeListener(Self))` (native; §2.3).
4. Schedules a one-shot `0.0001` s timer for `NotifyReadyToLoadPendingSavegame` via `SetTimer`
   (`SetTimer(0.0001, false, 'NotifyReadyToLoadPendingSavegame')`).

### 2.5 `ParityMode::Off` contract for Cluster 2

- **Existing-tree `InitPlayerSkillTree()` (P2 unblocked):**
  - When P2 finds `PlayerSkillTree` is non-`None` (`tree`):
    1. **Load-free preflight (before any write):**
       - Require `tree` to be resident (`NotRead` if unloaded) and an instance of
         `WillowGame.PlayerSkillTree` (data error otherwise).
       - Read `Role` on the controller (data error if missing or wrong kind). When `Role ==
         ROLE_Authority` (`3`) and `bIsCharacterLoad` is `false`, preflight read-only
         `ClientResetSkillTree` method lookup on the controller (refusing load-free if the class
         code is unloaded or the method is an unbound native).
       - Inspect the tree's registered listeners (if any exist in `Trees` or the tree-listener
         table): require every non-`None` listener to be resident (`NotRead` if unloaded) and to
         be a `WillowPlayerController` (any other `ISkillTreeListener` implementation, such as
         `SkillTreeGFxObject`, refuses write-free with typed **`NotRead`**:
         `"PlayerSkillTree reset listener of non-WillowPlayerController class"`).
       - If any `WillowPlayerController` listener has a bound `OnSkillTreeReset` delegate target
         object, require that target object to be resident (`NotRead` if unloaded).
    2. **Commit:** Run `ResetSkillTree(false, false)` on the controller:
       - Reset grades (with `bIgnoreProficiencies = false`), clear tier unlock flags, unlock root
         tier `0` if present, compute `refund`.
       - Invoke `WillowPlayerController.HandleSkillTreeReset` for each registered listener in
         registration order (`OnSkillTreeReset` delegate if bound and target not pending kill,
         then script `UpdateSkillsAfterTreeReset()`). Because tree grades and tier flags have
         already been mutated, any `NotYet` raised while executing a listener delegate or
         `UpdateSkillsAfterTreeReset()` (or a live re-check detecting a newly registered
         non-controller or unloaded listener) is marked with `after_partial_writes` (no rollback,
         matching `NATIVE_INIT_PLAYER_SKILL_TREE.md` §5).
       - If `Role == ROLE_Authority` (`3`) and `bIsCharacterLoad == false`: dispatch
         `ClientResetSkillTree(false)` through normal VM script dispatch on the controller (on
         stock `WillowPlayerController` with `Role == 3`, the cooked `Role < 3` guard returns
         immediately without re-entering `ResetSkillTree`; on `Role < 3` the native does not
         send it).
       - Discard the integer refund and return void.
- **Standalone `WillowPlayerController.ResetSkillTree(bIgnoreProficiencies, bIsCharacterLoad)`:**
  - Uses the exact same load-free preflight and commit rules as above, returning integer `refund`.
    When `PlayerSkillTree == None`, returns `0` (and still runs the `ClientResetSkillTree` dispatch
    when `Role == 3` and `bIsCharacterLoad` is `false`).
- **`PlayerSkillTree.RegisterListener` and `UnRegisterListener`:**
  - Track registered listeners per `PlayerSkillTree` `ObjRef` in a VM service (independent of
    whether `Initialize` has run yet, since listeners can exist on an uninitialized tree).
  - `RegisterListener(Listener)`: if `Listener` is `None`, ignore without inserting (avoiding
    the native null-dereference hazard); otherwise insert if not already present, preserving
    registration order.
  - `UnRegisterListener(Listener)`: if `Listener` is `None`, no-op; otherwise remove all matching
    entries preserving remaining order.
- **Host/driver delivery of `PendingSkillTreeLoads` (closing A3 without breaking A1/A2):**
  - `InitPlayerSkillTree` keeps assumptions A1 and A2 (`NATIVE_INIT_PLAYER_SKILL_TREE.md` §5):
    it never lazily loads packages or invokes script during a fresh tree allocation, and instead
    appends dotted-path requests to `PendingSkillTreeLoads`.
  - A host or test driver draining `PendingSkillTreeLoads` pops requests in FIFO order, resolves
    each `SkillTreeRequest.path` through its package/object store outside the native (or passes
    `None` if the test explicitly exercises a failed load), and invokes
    `WillowPlayerController.RunStreamingDataEvent` on `request.player_context` with
    `(request.event, request.payload, loaded_def, request.int_param, request.float_param)`.
  - That single script call executes the cooked chain:
    `PlayerSkillTree.Initialize(def)` -> `PlayerSkillTree.RegisterListener(Self)` ->
    `SetTimer(0.0001, false, 'NotifyReadyToLoadPendingSavegame')`.
  - **Scope note on `NotifyReadyToLoadPendingSavegame`:** `SetTimer` records the timer cleanly.
    `WillowPlayerController.NotifyReadyToLoadPendingSavegame` itself is a native function whose
    body is not read in this lane; if a host advances world time past `0.0001` s and fires that
    timer without a separate save-load binding, the VM's standard unbound-native policy applies.

---

## 3. Cluster 3: `GetSkillState`, `GetBranchState`, `GetTierState`, and Layout-Capped Tier Accounting

This closes `crates/ow-skills/src/tree.rs:826` (unblocking `WillowPlayerController.ServerUpgradeSkill`,
which calls `PlayerSkillTree.GetSkillState` right after `UpgradeSkill`) and fixes a subtle
accounting discrepancy at `crates/ow-skills/src/tree.rs:550`.

### 3.1 Exact reflected out-structs (`WillowGame.upk`)

1. **`PlayerSkillTree.SkillTreeSkillStateData`** (output of `GetSkillState`):
   - `SkillDefinition`: `ObjectProperty` (`SkillDefinition`)
   - `ParentBranchDefinition`: `ObjectProperty` (`SkillTreeBranchDefinition`)
   - `TierNumber`: `IntProperty` (`int`)
   - `SkillGrade`: `IntProperty` (`int`)
   - `bIsUnlocked`: `BoolProperty` (`bool`)
2. **`PlayerSkillTree.SkillTreeBranchStateData`** (output of `GetBranchState`):
   - `BranchDefinition`: `ObjectProperty` (`SkillTreeBranchDefinition`)
   - `PointsSpentInBranch`: `IntProperty` (`int`)
   - `MaxPointsForBranch`: `IntProperty` (`int`)
   - `bIsUnlocked`: `BoolProperty` (`bool`)
3. **`PlayerSkillTree.SkillTreeTierStateData`** (output of `GetTierState`):
   - `ParentBranchDefinition`: `ObjectProperty` (`SkillTreeBranchDefinition`)
   - `TierNumber`: `IntProperty` (`int`)
   - `PointsSpentInTier`: `IntProperty` (`int`)
   - `bIsUnlocked`: `BoolProperty` (`bool`)

### 3.2 Shared `out`-parameter rule and individual native behavior (UNVERIFIED)

**Untouched-on-miss rule (all three natives):** When lookup fails (including `None` argument,
unknown skill/branch/tier, or an uninitialized `PlayerSkillTree`), the native returns `false` and
**does not modify or zero the caller's `out` struct**.

**On hit (all three natives):** The native zeroes every field of the `out` struct, writes the
fields below, and returns `true`:

1. **`PlayerSkillTree.GetSkillState(SkillDefinition SkillDef, out SkillTreeSkillStateData OutSkillState)`:**
   - Looks up `SkillDef` in the tree's definition-to-index map.
   - On hit:
     - `SkillDefinition`: the entry's `SkillDefinition`;
     - `ParentBranchDefinition`: the parent tier's parent branch's `SkillTreeBranchDefinition`, or
       `None` when the skill has no parent tier (proficiency);
     - `TierNumber`: the parent tier's `TierNumber` (0-based), or `0` when the skill has no parent
       tier (proficiency);
     - `SkillGrade`: the entry's current grade;
     - `bIsUnlocked`: the parent tier's unlocked flag, or `true` when the skill has no parent tier
       (proficiency, §1.2 item 1).
2. **`PlayerSkillTree.GetBranchState(SkillTreeBranchDefinition BranchDef, out SkillTreeBranchStateData OutBranchState)`:**
   - Finds the first branch record whose definition matches `BranchDef` (when `BranchDef` is
     non-`None`).
   - On hit:
     - `BranchDefinition`: the branch's `SkillTreeBranchDefinition`;
     - `PointsSpentInBranch`: sum of `PointsSpentInTier` (§3.3) over every tier of the branch;
     - `MaxPointsForBranch`: sum of `MaxPointsForTier` (§3.3) over every tier of the branch;
     - `bIsUnlocked`: the unlocked flag of the branch's first tier (tier `0`), or `false` if the
       branch has no tiers.
3. **`PlayerSkillTree.GetTierState(SkillTreeBranchDefinition BranchDef, int TierNumber, out SkillTreeTierStateData OutTierState)`:**
   - Finds the branch record matching `BranchDef`, then walks that branch's tiers for the tier
     whose stored `TierNumber` equals the requested `TierNumber` (exact integer match).
   - On hit:
     - `ParentBranchDefinition`: `BranchDef`;
     - `TierNumber`: the matched tier's `TierNumber`;
     - `PointsSpentInTier`: layout-capped sum of skill grades in that tier (§3.3);
     - `bIsUnlocked`: the matched tier's unlocked flag.

### 3.3 Layout cell-cap rule for BOTH `PointsSpentInTier` AND `MaxPointsForTier` (UNVERIFIED)

**Discrepancy found against `crates/ow-skills/src/tree.rs:550`:** `tree.rs` currently applies the
layout cap when summing spent points, but `SkillTree::branch_state` (`tree.rs:550–555`) sums
`MaxGrade` across **every** skill in the branch unconditionally. Reading the executable shows
that **`MaxPointsForBranch` applies the exact same per-tier layout cell cap as
`PointsSpentInBranch` and `PointsSpentInTier`**:

- For a given tier belonging to a branch whose `SkillTreeBranchDefinition` has an optional
  `Layout` (`SkillTreeBranchLayoutDefinition`):
  1. Default skill-count cap is **`3`**.
  2. When `Layout` is non-`None` and `0 <= TierNumber < Layout.Tiers.length`: the skill-count cap
     is the count of `true` elements in `Layout.Tiers[TierNumber].bCellIsOccupied`.
  3. If the tier contains no skills, both `PointsSpentInTier` and `MaxPointsForTier` are `0`.
  4. If the tier contains at least one skill, both routines start at the tier's first skill and
     walk in tier order, stopping once the number of visited skills reaches the cap (because the
     exit test occurs after visiting the current skill, a non-empty tier always counts at least
     `1` skill even if `bCellIsOccupied` had zero `true` entries — i.e., `max(1, cap)` skills).
     - `PointsSpentInTier` sums each visited skill's current `Grade`.
     - `MaxPointsForTier` sums each visited skill's `SkillDefinition.MaxGrade`.
- `PointsSpentInBranch` sums `PointsSpentInTier` over every tier of the branch;
  `MaxPointsForBranch` sums `MaxPointsForTier` over every tier of the branch.

### 3.4 `ParityMode::Off` contract for Cluster 3

- Bind `WillowGame.PlayerSkillTree.GetSkillState`, `WillowGame.PlayerSkillTree.GetBranchState`,
  and `WillowGame.PlayerSkillTree.GetTierState` in `ow_skills::tree::Pack` (keeping
  `ParityMode::Reference` unchanged).
- **Load-free, write-free preflight:**
  - Verify receiver is a resident `PlayerSkillTree`.
  - Validate argument types (`Object` for `SkillDef` / `BranchDef`, `Int` for `TierNumber`) and
    verify that the `out` argument is a writable struct value whose struct layout declares the
    exact five (`SkillTreeSkillStateData`) or four (`SkillTreeBranchStateData`,
    `SkillTreeTierStateData`) fields with matching property kinds before mutating it.
  - Because `Initialize` preflights and caches every branch `Layout` (`bCellIsOccupied` counts)
    at initialization time (§1.3), all three state queries perform **zero** heap loads.
- **Miss:** If the tree is uninitialized or lookup fails, return `false` without writing the `out`
  parameter.
- **Hit:** Write all fields of the `out` struct via the VM's out-parameter write-back and return
  `true`.
- Update `SkillTree::branch_state` in `crates/ow-skills/src/tree.rs` to compute `max_points`
  using the per-tier layout cell cap (`max(1, cap)` when a tier is non-empty, default `3` when
  `Layout` is absent or shorter than `TierNumber + 1`), matching `PointsSpentInTier`.

---

## 4. Cluster 4: `GearboxPawn.GetSMComponent` and `ActionSkill` Multi-Provider Behavior Dispatch

### 4.1 `GearboxPawn.GetSMComponent()` (UNVERIFIED)

This closes the `NotRead` stop at `crates/ow-skills/src/action_skill.rs:809` and settles Open
Question 1 of `NATIVE_SPECIAL_MOVE_COMPONENT.md`.

**Observed native behavior:**

- `GearboxPawn.GetSMComponent()` dispatches through `GearboxPawn`'s `ISpecialMoveInterface`
  implementation, whose body is a single direct read of `GearboxPawn.SMComponent`.
- Neither `WillowPawn` nor `WillowPlayerPawn` overrides `GetSMComponent` (verified across
  `GearboxFramework.upk` and `WillowGame.upk`).
- The native performs **no** outer check, **no** subobject-instancing check, **no** component
  allocation or registration, and **no** destroyed / pending-kill check. Whatever object
  reference (or `None`) is stored in `SMComponent` is returned verbatim.

**`ParityMode::Off` contract:**

- Read `GearboxPawn.SMComponent` on the receiver (`NotRead` if receiver is unloaded; script error
  if `SMComponent` is undeclared or holds a non-object value).
- Return `None` when `SMComponent` is `None` and the stored component handle otherwise,
  **removing** the `outer != Some(pawn)` `NotRead` refusal at
  `crates/ow-skills/src/action_skill.rs:835`.
- **Separation of concerns (important for callers):** Component instancing belongs to actor
  spawning (`ow_world::actors::instance_components`, decision `2026-11-19-44`), not to
  `GetSMComponent`. Any pawn spawned through `ow-world` already owns an instanced copy of
  `SMComponent` outered to itself; if a unit harness constructs a pawn directly from class
  defaults without instancing components and subsequently invokes `SpecialMoveComponent.Play`,
  `Play` operates on whatever component `SMComponent` points to (matching the executable's own
  behavior if a pawn pointed at an un-instanced component).
- `ParityMode::Reference` remains unchanged (unbound).

### 4.2 `ActionSkill.OnActionSkillActivated` and `ActionSkill.OnActionSkillDeactivated` (UNVERIFIED)

This closes the `NotRead` stop at `crates/ow-skills/src/action_skill.rs:872` ("a kernel process
with no provider or several") and refines `NATIVE_ACTION_SKILL.md` §9.

**Signatures (`WillowGame.upk`):**

- `WillowGame.ActionSkill.OnActionSkillActivated(BehaviorConsumerHandle TheConsumerHandle, WillowPawn SkillInstigator, optional WillowPawn SkillTargetIfAvailable)`
- `WillowGame.ActionSkill.OnActionSkillDeactivated(BehaviorConsumerHandle TheConsumerHandle, WillowPawn SkillInstigator)`

**Observed native behavior:**

1. **Provider lookup on the `ActionSkill` receiver:** Calls the receiver's `IBehaviorProvider`
   `GetBehaviorProviderDefinition()` method, which returns
   `ActionSkill.BehaviorProviderDefinition`.
2. **Payload construction:** Builds the positional object payload:
   - `OnActionSkillActivated`: `[SkillInstigator, SkillTargetIfAvailable]` (2 objects, either may
     be `None`);
   - `OnActionSkillDeactivated`: `[SkillInstigator]` (1 object, may be `None`).
3. **Kernel entry guards (silent no-ops):** Invokes the behavior kernel's provider-scoped
   consumer event dispatcher with `(TheConsumerHandle, ProviderDef, EventName, LinkIdFilter = -1,
   Payload)`. If the behavior kernel is absent, if `ProviderDef` is `None`, or if
   `TheConsumerHandle` does not refer to an active consumer process (including invalid handle
   `-1` or an unregistered / released handle), the call returns immediately with **zero**
   behavior executions and **no** error.
4. **Provider-scoped sequence selection across 0, 1, or multiple providers (settles
   `action_skill.rs:872`):**
   - Walks every behavior-sequence instance registered on the consumer process in list order.
   - Keeps a sequence instance **only if** both:
     1. the sequence instance is currently **enabled**, and
     2. the `BehaviorProviderDefinition` registered at that sequence instance's provider index in
        the kernel's provider table equals `ActionSkill.BehaviorProviderDefinition` by **object
        identity**.
   - **Zero providers (or zero matching enabled sequences):** The matching snapshot is empty;
     nothing fires, and the call completes cleanly as a **silent no-op**.
   - **Multiple providers on the same consumer:** Sequences belonging to **other**
     `BehaviorProviderDefinition`s on the consumer are **skipped** (never receive the event).
     Every enabled sequence whose provider definition matches `ActionSkill.BehaviorProviderDefinition`
     is snapshotted into a temporary list first (preserving list/registration order so mutations
     during firing cannot corrupt traversal), and the event is then delivered to each snapshotted
     sequence in that order with `LinkIdFilter = -1` (all outgoing links followed) and the
     positional object payload.
5. **Global event listeners:** After dispatching to the snapshotted sequences, notifies the
   kernel's global event listener list for `(EventName, LinkIdFilter = -1)` (no-op when empty).

**`ParityMode::Off` contract (load-free, write-free preflight):**

1. Validate receiver (`this`) is a resident `ActionSkill` whose class declares
   `BehaviorProviderDefinition` as an object property (script error if missing or non-object).
2. Validate argument `0` is a `BehaviorConsumerHandle` (extracting `PID`) and trailing arguments
   are object handles (or `None`).
3. Dispatch by consumer `PID` owner (`ow_behavior::kernel::natives::owner_of`):
   - Absent or released owner (including `PID == -1`): return immediately (silent no-op).
   - Crate-owned handle (`Owner::Crate`): keep typed **`NotRead`** (crate-owned handles are a
     Rust-port routing artifact for stand-in crates, not an engine concept; unchanged from
     `action_skill.rs:908`).
   - Kernel-owned handle (`Owner::Kernel`):
     1. Read `self.BehaviorProviderDefinition`. If `None`, return immediately (silent no-op).
     2. Collect all provider bindings on that kernel process (in registration order) whose
        `binding.definition == provider_def`.
     3. If zero bindings match (including a consumer with `0` providers, or a consumer holding
        only unrelated providers): return immediately (**silent no-op**, removing the
        `paths.len() != 1` `NotRead` refusal at `action_skill.rs:915`).
     4. Preflight borrow availability for every matching binding (any already lent-out re-entrant
        provider refuses with the kernel's existing `NotYet`, before firing).
     5. Fire `event` (`"OnActionSkillActivated"` or `"OnActionSkillDeactivated"`) on each
        matching binding in registration order with no link filter (`-1`) and the positional
        object payload (`Provider::fire_event` already skips disabled sequences). Any `NotYet`
        after a prior matching binding has already fired carries `after_partial_writes`
        semantics (no rollback).
- `ParityMode::Reference` remains unchanged (unbound).

---

## 5. Hub Rulings Check

**Zero new Hub rulings are needed.**

- Cluster 1 (`PlayerSkillTree.UpgradeSkill` grade-1 `Action`/`Kill` stat hook on non-`None`
  `PlayerStats`): follows existing Approved Hub Ruling R2 (`2026-12-05-06`,
  `NATIVE_L13_INJURED_TAIL.md` §4.3) — strict `NotRead` on non-`None` `PlayerStats`, clean
  execution when `PlayerStats` is `None`.
- Cluster 2 (non-`WillowPlayerController` `ISkillTreeListener` such as `SkillTreeGFxObject`):
  strict `NotRead` before any write; `WillowPlayerController` listener executes the exact read
  delegate + `UpdateSkillsAfterTreeReset()` script path.
- Clusters 3 and 4: pure native state reads/writes and provider-filtered behavior dispatch with
  no presentation, audio, or rendering stand-ins required.

---

## 6. Synthetic Test Plan for the Follow-Up Implementation Lane

All tests must use **synthetic fixtures only** (`AGENTS.md` rule 9 — no game-derived names,
paths, or stat values copied from packages or saves):

1. **Cluster 1 — `Initialize` & proficiencies (`crates/ow-skills`):**
   - `Initialize(None)` with a resident `GlobalsDefinition` holding two synthetic
     `WeaponProficiencySkills` entries (`SkillType = Proficiency`, `MaxGrade = 3`,
     `DefaultStartingGrade = 0`): succeeds with empty branches/tiers, sets `bInitialized`,
     subsequent `Initialize(def)` is a no-op; `GetSkillPointsSpentInTree() == 0`.
   - `Initialize(def)` with both tiered skills and `WeaponProficiencySkills`: `AllSkills()` and
     `AllSkillsOfType(Proficiency)` include proficiencies in insertion order; `UpgradeSkill` on a
     proficiency succeeds (`0 -> 1`), does not unlock any branch tier, leaves
     `GetSkillPointsSpentInTree() == 0`; `HasTrainedASkillOfType(Proficiency)` flips `false -> true`;
     `GetSkillState` on the proficiency returns `true` with `ParentBranchDefinition = None`,
     `TierNumber = 0`, `SkillGrade = 1`, `bIsUnlocked = true`.
   - `Initialize` preflight with an unloaded `GlobalsDefinition` or unloaded entry in
     `WeaponProficiencySkills` or unloaded branch `Layout`: returns `NotRead` without loading any
     object and without marking the tree initialized.
   - `UpgradeSkill` grade `0 -> 1` on `Action` and `Kill` skills when outer is
     `WillowPlayerController`: succeeds when `PlayerStats == None`; refuses write-free with
     `NotRead` (leaving grade at `0`) when `PlayerStats` is non-`None`; `Passive`,
     `ActionAugment`, `Proficiency`, and grade `1 -> 2` upgrades succeed even when `PlayerStats`
     is non-`None`.
   - Duplicate `SkillDefinition` across tier and `WeaponProficiencySkills`: `AllSkills` visits
     both entries while lookup (`GetSkillState` / `SetSkillGrade`) resolves the last-inserted
     entry.
2. **Cluster 2 — `InitPlayerSkillTree` P2, `ResetSkillTree`, listeners, and `RunStreamingDataEvent`:**
   - `InitPlayerSkillTree()` on a controller whose `PlayerSkillTree` is already initialized with
     spent points (both tiered skills and a proficiency) and the controller registered via
     `RegisterListener`: does not reallocate `PlayerSkillTree` and queues zero new
     `PendingSkillTreeLoads`; resets all grades (including proficiency, since
     `bIgnoreProficiencies = false`), re-locks non-root tiers, keeps root tier `0` unlocked,
     invokes `OnSkillTreeReset(refund)` delegate, then runs `UpdateSkillsAfterTreeReset()`, and
     on `Role == 3` runs `ClientResetSkillTree(false)` without re-entering `ResetSkillTree`.
   - `ResetSkillTree(true, false)` preserves `Proficiency` grades while resetting tiered skills
     and returning `points_before - points_after`.
   - `ResetSkillTree` with `PlayerSkillTree == None` returns `0` cleanly.
   - `RegisterListener` deduplicates repeated registrations and ignores `None`;
     `UnRegisterListener` removes all matches preserving remaining order; a non-controller
     listener refuses write-free with `NotRead` before mutating grades.
   - End-to-end synthetic delivery test: `InitPlayerSkillTree()` queues a dotted request into
     `PendingSkillTreeLoads`; driver drains it and invokes
     `RunStreamingDataEvent('SkillTreeDefinitionLoaded', None, synth_def, 0, 0.0)`; asserts
     `PlayerSkillTree` is initialized, controller is registered as a listener, and a `0.0001` s
     non-looping timer for `NotifyReadyToLoadPendingSavegame` is scheduled.
3. **Cluster 3 — `GetSkillState`, `GetBranchState`, `GetTierState`, and layout cap:**
   - All three natives on unknown/None arguments and on an uninitialized `PlayerSkillTree`: return
     `false` and assert sentinel pre-filled fields in the caller's `out` struct remain **byte-for-byte
     untouched**.
   - `GetSkillState` on a tiered locked skill (`bIsUnlocked = false`), unlocked skill
     (`bIsUnlocked = true`), and proficiency (`ParentBranchDefinition = None`, `TierNumber = 0`,
     `bIsUnlocked = true`).
   - `GetBranchState` and `GetTierState` on a branch whose tier has 4 skills (grades `1, 1, 1, 1`,
     `MaxGrade = 5` each):
     - with `Layout == None`: cap is `3`, so `PointsSpentInTier == 3` and
       `MaxPointsForBranch == 15` (not `20`);
     - with `Layout` having 2 `true` entries in `bCellIsOccupied`: cap is `2`, so
       `PointsSpentInTier == 2` and `MaxPointsForBranch == 10`;
     - with `Layout` having 0 `true` entries in `bCellIsOccupied`: non-empty tier still counts 1
       skill (`PointsSpentInTier == 1`, `MaxPointsForBranch == 5`).
   - Synthetic `ServerUpgradeSkill` flow calling `UpgradeSkill` followed by `GetSkillState`
     succeeds end-to-end in `Off`.
4. **Cluster 4 — `GetSMComponent` and `ActionSkill` multi-provider dispatch:**
   - `GearboxPawn.GetSMComponent()` returns `None` when `SMComponent == None`, returns the
     pawn-owned component when outer is the pawn, and **also** returns the stored component when
     its outer is another object (e.g. a synthetic class default / archetype) without raising
     `NotRead`.
   - `OnActionSkillActivated` / `OnActionSkillDeactivated`:
     - consumer with `0` providers -> silent no-op;
     - consumer with `ActionSkill.BehaviorProviderDefinition == None` -> silent no-op;
     - consumer with 2 providers (`ProviderA` matching `ActionSkill.BehaviorProviderDefinition`,
       `ProviderB` unrelated, both with an `OnActionSkillActivated` event): only `ProviderA`
       fires (with positional `[instigator, target]`), `ProviderB` does not fire;
     - consumer with 2 sequences registered under the same matching `ProviderA` (one disabled,
       one enabled): only the enabled matching sequence fires;
     - consumer with 2 enabled matching bindings in registration order: both fire in registration
       order;
     - `Owner::Crate` handle still returns typed `NotRead`;
     - `ParityMode::Reference` remains unbound for both `GetSMComponent` and `ActionSkill` events.

---

## 7. `bl-sdk` Live Confirmation Plan (All Rules Currently UNVERIFIED)

Every rule in this note is **UNVERIFIED** in the running game until checked in a sanctioned
`bl-sdk` session (`docs/verification/REALGAME_GROUND_TRUTH.md`):

1. **Cluster 1:** On Maya in Sanctuary, inspect `WillowGlobals.GetGlobalsDefinition().WeaponProficiencySkills`
   and call `PlayerSkillTree.GetSkillState` / `HasTrainedASkillOfType(4)` on an entry (confirming
   `ParentBranchDefinition == None`, `TierNumber == 0`, `bIsUnlocked == True`); on a fresh
   `PlayerSkillTree`, call `Initialize(None)` and confirm proficiencies are populated and
   `GetSkillPointsSpentInTree() == 0`.
2. **Cluster 2:** On Maya with 1+ spent skill points, call `InitPlayerSkillTree()` directly
   without clearing `PlayerSkillTree` first; confirm the same `PlayerSkillTree` object is kept,
   all grades reset to `0`, `UpdateSkillsAfterTreeReset` runs, and no new `PlayerSkillTree` is
   allocated. Also inspect `RunStreamingDataEvent` hooks during class initialization to confirm
   `SkillTreeDefinitionLoaded` ordering relative to `ResetSkillTree`.
3. **Cluster 3:** Call `GetSkillState`, `GetBranchState`, and `GetTierState` with pre-populated
   sentinel `out` structs on unknown definitions (confirming `False` return and unchanged sentinel
   fields) and on Maya's Motion / Harmony / Cataclysm branches (confirming `MaxPointsForBranch`
   matches the layout-capped sum of `MaxGrade`).
4. **Cluster 4:** Confirm `GearboxPawn.GetSMComponent()` on Maya returns her instanced
   `SMComponent`, and on a test pawn with `SMComponent` pointed at a foreign component returns
   that object without error. Hook `OnActionSkillActivated` / `OnActionSkillDeactivated` on a
   consumer with an additional unrelated `BehaviorProviderDefinition` registered and confirm only
   the `ActionSkill`'s own provider sequences fire.
