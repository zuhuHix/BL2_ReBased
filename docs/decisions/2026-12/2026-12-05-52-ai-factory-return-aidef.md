## 2026-12-05: Record AIFactoryBase AIDefinition/ActionSequence pooling, reset semantics, and spawn-time AIComponent.AIDef ownership

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-AI-FACTORY-RETURN-AIDEF`, branch
`docs/native-ai-factory-return-aidef`); no runtime code is edited here, and separate clean-room lanes implement these
contracts from [NATIVE_AI_CLEAR_STATE.md](../../verification/NATIVE_AI_CLEAR_STATE.md) section 1.6. Every native rule is
**UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Context

In a pre-landing integration probe combining PR `#906` (`fix/rust-add-hit-location`, which adds `NodeList` inspection
to `AIComponent.ClearState` under `2026-12-05-40`) and PR `#909` (`fix/rust-combat-awareness-wiring`, which preloads
`AIDef_PrimalBeastAdult` / `AIDef_PrimalBeastBaby` during `adopt`), all five combat links (L3, L4, L5, L13, L14)
stopped at `AIComponent.ClearState: non-null AITreeData.Action requires TheAIFactory action pool return`. (On
`origin/main`, `crates/ow-combat/src/l3_death_tail.rs:679` still returns `NotRead` for every non-null `AIDef` and does
not inspect `NodeList`.) This decision records the cooked `Ice_Dynamic.upk` `NodeList` census and the exact native
rules of `AIFactoryBase.ReturnAIDef`, `AIDefinition.Reset`, `AIFactoryBase.ReturnActionSequence`,
`ActionSequence.Reset`, `AIFactoryBase.GetAIDef`, `AIFactoryBase.GetActionSequence`, `AIComponent.InitAI`, and
spawn-time `AIComponent.AIDef` ownership.

### Decision

Record the clean-room analysis and `ParityMode::Off` implementer contracts in
[NATIVE_AI_CLEAR_STATE.md](../../verification/NATIVE_AI_CLEAR_STATE.md) section 1.6 (`ParityMode::Reference` unchanged,
zero production code changed here):

1. **Cooked `Ice_Dynamic.upk` `AIDef_PrimalBeast*` census:**
   - `GD_PrimalBeastAdult.Character.AIDef_PrimalBeastAdult` (`WillowGame.WillowAIDefinition`) declares 14 `NodeList`
     entries: 10 carry non-null cooked archetype `ActionSequence` references in `Action`, 3 carry non-null `AIResource`
     references in `Resource` (`AIResource_Leap` on two nodes, `AIResource_Throw` on one), and all 14 have `AI == None`,
     `NextTimedRun == 0.0`, and `NextTimedFail == 0.0`.
   - `GD_PrimalBeastBaby.Character.AIDef_PrimalBeastBaby` (`WillowGame.WillowAIDefinition`) declares 7 `NodeList`
     entries: 5 carry non-null cooked archetype `ActionSequence` references in `Action`, 0 carry a non-null `Resource`,
     and all 7 have `AI == None`, `NextTimedRun == 0.0`, and `NextTimedFail == 0.0`.
2. **Spawn-time `AIComponent.AIDef` ownership invariant (root cause):**
   - `Default__AIComponent` and `Default__WillowAIComponent` leave `AIDef == None` and `bInitialized == false`.
   - Disassembly of `WillowMind.Possess`, `GearboxMind.Possess`, `WillowMind.InitializeCharacterClass`,
     `WillowMind.ApplyCharacterClassDefaults`, and `WillowAIPawn.PostSpawn` confirms none of them writes
     `AIComponent.AIDef`. At spawn time, the shared cooked `AIDefinition` asset lives solely on
     `AIClassDefinition.AIDef` (used by `WillowAIPawn.InitializeBehaviorProviders` and `WillowAIPawn.PostSpawn`), while
     **`AIComponent.AIDef` remains `None` until `AIComponent.InitAI()` runs** on the first unthrottled AI tick.
   - `AIComponent.InitAI()` never stores the shared cooked template on `AIComponent.AIDef`: it obtains a **private
     per-AI runtime clone** via `TheAIFactory.GetAIDef(templateDef)` and clones each non-null
     `templateDef.NodeList[i].Action` via `TheAIFactory.GetActionSequence(templateAction)` into
     `AIComponent.AIDef.NodeList[i].Action`.
3. **Unconditional `TheAIFactory` return and reset semantics (`Borderlands2.exe`):**
   - `AIFactoryBase.ReturnAIDef` does **not** skip reset when an `AIDefinition` is absent from `AIDefinitionRecords`.
     It clears `InUse = 0` on any matching record, unconditionally appends an inactive timestamped record
     `(TimeSeconds + TimeStampedRecordLifetime, AIDef, InUse = 0)` whenever a world exists, **unconditionally invokes
     `AIDefinition.Reset()`**, and zeroes `AIComponent.AIDef = None`.
   - `AIDefinition.Reset()` unconditionally walks `NodeList`, clearing `node.AI = None`, returning every non-null
     `node.Action` via `AIFactoryBase.ReturnActionSequence` (which mirrors `ReturnAIDef` over `ActionSequences`,
     unconditionally invokes `ActionSequence.Reset()`, and zeroes `node.Action = None`), and zeroing `NextTimedRun` and
     `NextTimedFail`.
   - `ActionSequence.Reset()` dispatches script event `ActionSequence.ScriptCleanUp()` (empty no-op on
     `GearboxFramework.ActionSequence` and its sole cooked override `WillowGame.Action_Patrol.ScriptCleanUp`),
     recursively returns any non-null `ParentSequence` and `ChildSequence` to `ActionSequences` (zeroing both), invokes
     `ActionSequence.EndLatentAction()` (zeroing `StateFrame.LatentAction` and `LatentFloat`), clears `bInitialized`,
     `bDoWorkFinished`, and `bInAtomicSection`, and clears `AttachedRule`, `MyRuleEngine`, and `TheAIFactory` to `None`.
   - `GetAIDef` and `GetActionSequence` scan their pool array backwards for an entry whose object archetype equals
     `Template` (popping a match and lazily evicting non-matching entries with `TimeStamp < CurrentTime`), constructing
     a fresh runtime clone with `Template` as archetype on a pool miss (and setting `TheAIFactory` on actions).
4. **`ParityMode::Off` contract (`adopt`, `ResetAI`, and `ClearState`):**
   - **`adopt` (`crates/ow-combat/src/hit.rs`) must not bind the shared cooked `AIClass.AIDef` asset onto
     `AIComponent.AIDef`:** preloading `AIClass.AIDef` for residency is safe, while `AIComponent.AIDef` stays `None`
     until `InitAI` creates a private per-AI runtime clone. Leaving `AIComponent.AIDef == None` matches the real engine
     at spawn, lets `WillowGameInfo.ResetAI` run cleanly (`ai_def == None` heals and skips `AIDef.OnReset`), and lets
     `AIComponent.ClearState` take its exact no-op Step 2 path without corrupting shared cooked `Action` templates.
   - **`AIComponent.ClearState` (`crates/ow-combat/src/l3_death_tail.rs`, follow-up work in PR `#906` — `origin/main`
     still returns `NotRead` for every non-null `AIDef` without inspecting `NodeList`):** in follow-up work (PR `#906`
     and future pooled-cloning lanes), retain the strict write-free `NotPorted` refusal for any shared cooked /
     unverified-ownership `AIDef` carrying non-null `Action` or non-default node fields. For proven-private runtime
     `AIDef` clones, documents the full write-free preflight and commit contract for `TheAIFactory` return/reset
     (keeping duplicate-return of an already-pooled `AIDef` or `ActionSequence` explicitly unresolved as a write-free
     `NotPorted` / `UNVERIFIED` boundary until resolved before pooled cloning lands, and marking any post-write
     `ScriptCleanUp` refusal `after_partial_writes`).

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check origin/main...HEAD`.
- All native rules remain **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
