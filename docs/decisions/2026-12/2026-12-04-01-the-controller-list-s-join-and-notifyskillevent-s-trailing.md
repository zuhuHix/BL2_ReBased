## 2026-12-04: The controller list's join and NotifySkillEvent's trailing step, read as analyst

AI-assisted (Antigravity / Claude Opus 5.5, Gemini 4 Neon). Lane ANALYST-LINK3-CONTROLLER-LIST-AND-NSE, analyst only.
Docs only: no code, no dependency, and no bounds check changed.

- **Why:** NATIVE_LINKS_5_13_14_TAIL.md left open question 5: why the combat world's `WorldInfo.ControllerList` is empty
  (leaving link 3's drop weights at `NoPoolWeight`), and what `SkillEffectManager.NotifySkillEvent`'s trailing step and
  event 37 do (blocking link 13's injured state set-up).
- **What:**
  - the new note `docs/verification/NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md`;
  - two new `NATIVE_INDEX.md` rows (`SkillEffectManager.DeferActivateSkill` and the controller post-begin-play join
    step) and two updated rows (`SkillEffectManager.NotifySkillEvent`, `Skill.NotifySkillEvent`);
  - "read since" pointers in `NATIVE_LINKS_5_13_14_TAIL.md`, `NATIVE_ACTOR_DESTROY_CONTROLLER.md`,
    `NATIVE_ACTION_SKILL.md` and `NATIVE_ENGINE_CORE.md`;
  - a docs-only `GATES.md` row.
- **Evidence:** local read-only Ghidra 12.1.4 readings under `tools/ue_lock.ps1` (the world's controller-list add and
  remove, the controller post-begin-play step across ten class tables, the actor's pre- and post-begin-play steps and
  their event names, the world spawn's two begin-play calls, `SkillEffectManager.NotifySkillEvent` and its trailing
  deferred-activation drainer, `SkillEffectManager.DeferActivateSkill`, and `Skill.NotifySkillEvent` for event 37 and
  event 0); `research/script_disasm.py`; `tools/ghidra/class_layout.py` (including `DeferredSkillActivationData`'s five
  fields); and a read-only inspection of `ow-world`, `ow-combat`, `ow-mission` and `ow-cli`. Raw output stays under
  ignored `local/analysis/l3cl/`.
- **Findings** (UNVERIFIED in game):
  - every controller class (`Controller`, `AIController`, `PlayerController`, `GearboxMind`, `WillowMind` and their
    subclasses) shares one post-begin-play step that puts the controller at the head of `WorldInfo.ControllerList` after
    `PostBeginPlay`, `SetInitialState` and the startup base search, unless `bDeleteMe` is set; no later step joins it;
  - the port's combat world has an empty `ControllerList` because `MissionScript::new`, `hit::spawn_player` and
    `spawn_enemy`'s adopt build controllers from class defaults without running `ow_world::actors::spawn`, and the
    combat world never begins play; the Off spawn also joined too early (before `PostBeginPlay`) and guarded on
    `bPendingDelete` instead of `bDeleteMe`;
  - `SkillEffectManager.NotifySkillEvent` clears `bAllowSkillActivation`, fans the event out to `ActiveSkills` entries
    whose `SkillInstigator` matches and `Definition` is set, then sets `bAllowSkillActivation` true and drains
    `DeferredSkillActivationList` through script `ActivateSkill` with an empty state-change delegate until the queue is
    empty or `bAllowSkillActivation` turns false again; with no matching skill and an empty queue, its only effect is
    setting `bAllowSkillActivation` true;
  - event 37 fires `OnDownStateBegin` on the skill's consumer with `SkillInstigator`; events 4 to 9, 12, 13, 15, 16, 25
    and 26 have no skill handler beyond the damage-data write.
- **Proposed Off rules and open items:**
  - share one write-free, load-free preflighted join helper in `ow-world` (checking residency, declared property kinds,
    cycles, duplicates and `bDeleteMe`), move the Off spawn's join past `SetInitialState` and the base-search check
    (re-checking the live list before writing), and run the same join as a logged harness input in the three combat
    controller makers (Off only; Reference unchanged);
  - bind `SkillEffectManager.NotifySkillEvent` in Off with a write-free, load-free preflight (refusing unloaded objects,
    matching skills and non-empty deferred queues with typed `NotRead` / `NotPorted` before any write; writing
    `bAllowSkillActivation` true on the supported empty path), letting link 13 advance to `ResolveContext` and
    `AddAttributeModifier`;
  - **harness joins:** approved by the hub ruling below (2026-12-04).
- **Hub ruling (2026-12-04):** approved the three logged Off-only harness joins (`MissionScript::new`, `hit::spawn_player`, `spawn_enemy` adopt) as harness inputs, using the shared write-free/load-free preflighted join helper in `ow-world` (UNVERIFIED, Reference unchanged).
- **Review r1 (#823):**
  - the join preflight checks the placed `WorldInfo` holder's residency before treating a missing `ControllerList` as a
    no-op, and dry-runs both exact writes (`NextController` and `ControllerList`) through `Heap::check_write_in` before
    either commit (`VmError::Script` on incompatible declarations);
  - `WorldController` and `ControllerPool` Off handlers (PR #824) are an explicit prerequisite for drop-weight
    evaluation, tested through production combat-world `WorldQuery` registration (`query.rs` `engine_query`);
  - `player:` and `spawn:` caller boundaries (`run.rs`) use counted-write `WriteMark` handling preserving refusal kind
    and record so a `NotRead` latches `Run`'s sticky stop; `MissionScript::new` keeps its discard-on-failure contract;
  - caller scope is explicit across `MissionScript::new`'s three callers (`cmd/combat.rs`, `cmd/mission.rs`,
    `FireMissionSlice::new`) and the map route's shared `player:` / `spawn:` steps;
  - `NotifySkillEvent` specifies argument 4 (`Pipeline`) VM optional/null representation, requires struct-array
    declaration and stored-kind checks (plus `bAllowSkillActivation` write dry-run) before committing, and reconciles
    `NATIVE_ACTION_SKILL.md`'s parameter count and direct script `ActivateSkill` call;
  - open question 4 and this file's harness-join bullet now cite the recorded 2026-12-04 hub ruling.
