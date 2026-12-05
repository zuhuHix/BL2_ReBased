# Native Maya Action-Skill Tail: `FlagExpressionEvaluator` & `SpecialMoveComponent` Remaining Gaps (2026-12-05)

AI-assisted (Antigravity / Gemini 4 Neon). Analyst lane
`ANALYST-MAYA-ACTION-SKILL-FLAGS-AND-SPECIAL-MOVE`, decision `2026-12-05-17`.

**How this was read.**

- Native bodies were read from `Borderlands2.exe` with headless read-only Ghidra 12.1.4
  (`tools/ghidra/run.ps1 -ReadOnly`, under the machine lock `tools/ue_lock.ps1`).
- Every class, struct, property, enum, interface, and script function name was verified against
  the installed cooked packages (`Core.upk`, `Engine.upk`, `GameFramework.upk`,
  `GearboxFramework.upk`, `GFxUI.upk`, `IpDrv.upk`, `OnlineSubsystemSteamworks.upk`,
  `WillowGame.upk`, `WinDrv.upk`) via `research/script_disasm.py` and
  `tools/ghidra/class_layout.py`.
- Raw decompiler output stays under ignored `local/analysis/maya_action_skill_tail/`. This note
  is written in plain own-words behavioral prose: it reproduces no decompiler output,
  pseudo-code, quoted script statements, hex addresses, struct offsets, storage widths, or table
  indices.
- **Every rule recorded here is UNVERIFIED in the running game.** Section 5 lists the `bl-sdk`
  live checks that would confirm them.
- **Clean room.** This lane edits documentation only (`ParityMode::Off` implementation awaits a
  follow-up lane; `ParityMode::Reference` remains unchanged).

**Why it matters.** Following `ANALYST-MAYA-SKILL-TREE-GAPS` (PR `#888`), the only remaining
unread native specs in `crates/ow-skills/` were the `NotRead` stops inside
`crates/ow-skills/src/action_skill/flag_expression.rs` and
`crates/ow-skills/src/action_skill/special_move.rs`. This note supplies clean-room behavioural
contracts for every remaining unread native behavior across both modules (runtime refusals remain
on `main` until implemented).

## Summary of target stops closed

| Area | Current Rust stops (`crates/ow-skills/src/action_skill/`) | Natives / types settled | Confidence | Status |
|---|---|---|---|---|
| Part 1 (`flag_expression.rs`) | Lines `341, 394, 408, 420, 631, 642, 651, 714, 725, 736, 777, 833, 878, 888, 894, 907` | Timed tests (`FLAG_HasBeenTrueForXSeconds`, `FLAG_HasBeenFalseForXSeconds`) and opposite-timestamp zeroing; `IRuleEngineOwner` 9-UPK census (`GearboxMind` only); `IFlagProvider` across all 3 implementers (`RuleEngine` / `GearboxRuleEngine` read-only lookup vs `GearboxMind` / `WillowPlayerController` auto-create); all 6 `FlagValueResolver` subclasses (`RuleEngine`, `ObjectFunction`, `ObjectProperty`, `Multiple`, `FromContext`, `Transformed`); computed-flag + `ValueResolver` hand-off; `IsFalse` with neither field | high | UNVERIFIED |
| Part 2 (`special_move.rs`) | Lines `238, 272, 681, 751, 758, 776, 873, 874, 898, 1024, 1027, 1030` | `SpecialMoveDefinition.IsLocalAuthority(None)`; `SetReplicatedSMData` across all 4 `SpecialMoveInterface` implementers (`GearboxPawn`, `WillowInteractiveObject`, `WillowVehicle`, `WillowPopulationPoint`); `NextSpecialMove` reverse-prepended queueing and `Stop` queue drain; completion callback missing-function no-op and zero-filled extra parameters; missing script events (`FindFunctionChecked`); `Owner == None` and `Owner != SMI` actor separation in `Play` and `Queue`; `Queue` unconditional `Role < ROLE_Authority` server forward | high | UNVERIFIED |

---

## 1. Part 1: `FlagExpressionEvaluator` Remaining Gaps (`flag_expression.rs`)

This completes [NATIVE_FLAG_EXPRESSION_EVALUATE.md](NATIVE_FLAG_EXPRESSION_EVALUATE.md) (Open
Questions 1–5) and closes every remaining unread native rule in
`crates/ow-skills/src/action_skill/flag_expression.rs`.

### 1.1 Timed flag tests (`FLAG_HasBeenTrueForXSeconds`, `FLAG_HasBeenFalseForXSeconds`) and flag timestamp rules (UNVERIFIED)

Closes `flag_expression.rs:394` and fixes a timestamp-clearing discrepancy at
`flag_expression.rs:833`.

**Observed native behavior:**

1. **Threshold evaluation:** For `Rule.EFlagEvalType` values `2`
   (`FLAG_HasBeenTrueForXSeconds`) and `3` (`FLAG_HasBeenFalseForXSeconds`),
   `FlagExpressionEvaluator.Evaluate` evaluates `Rule.FlagEvalConditional.TimeSeconds`
   (`AttributeInitializationDefinition.AttributeInitializationData`) with `ContextSource` to
   obtain a float threshold before dispatching to either the store path or the definition path.
2. **Timestamp clearing on state transitions (correction to `flag_expression.rs:833`):**
   - When a flag transitions from `false` (`0`) to `true` (`1`): sets `Value = 1`, `Raised = 1`,
     `Lowered = 0`, `RaisedTime = now`, **`LoweredTime = 0.0`**, and `Duration = 0.0`.
   - When a flag transitions from `true` (`1`) to `false` (`0`) (both in explicit `SetValue` and
     in timed-flag expiry): sets `Value = 0`, `Raised = 0`, `Lowered = 1`, `LoweredTime = now`,
     **`RaisedTime = 0.0`**, and `Duration = 0.0`.
   - When `SetValue` writes the same boolean value again: always clears `Duration = 0.0`; if
     refresh is requested, updates `RaisedTime = now` (when true) or `LoweredTime = now` (when
     false) without clearing the opposite timestamp.
3. **Held-true and held-false elapsed time on an `Object.Flag` entry:**
   - First runs timed-flag expiry: when `Value != 0` and `Duration > 0.0001`, if `now < RaisedTime`
     or `now - RaisedTime > Duration` (strictly greater than `Duration`), lowers the flag using
     the `true -> false` transition above (`LoweredTime = now`, `RaisedTime = 0.0`,
     `Duration = 0.0`).
   - **Time held true (`HasBeenTrueForXSeconds`):** if `Value != 0` and `now > RaisedTime`, the
     elapsed time is `now - RaisedTime`; otherwise `0.0`. The test returns `true` when
     `threshold <= elapsed_true_time` (so a threshold `<= 0.0` returns `true` even when
     `elapsed_true_time == 0.0`, including on a false flag).
   - **Time held false (`HasBeenFalseForXSeconds`):** after running the expiry check above, if
     `Value != 0`, the elapsed false time is `0.0`; otherwise (`Value == 0`), if
     `now > LoweredTime`, the elapsed false time is `now - LoweredTime`, else `0.0`. The test
     returns `true` when `threshold <= elapsed_false_time`.
4. **Definition-path dispatch for types `2` and `3`:**
   - If `FlagDefinition == None`, `Context == None`, or `FlagDefinition.ValueResolver == None`:
     returns `false` immediately with zero writes.
   - Otherwise resolves `ContextResolverChain` to obtain the resolved context.
   - If `FlagDefinition.EvaluationExpression` is non-`None`: evaluates `EvaluationExpression` on
     the resolved context and hands the resulting boolean to `FlagDefinition.SetValue` (§1.5),
     discarding the direct boolean return.
   - Invokes `ValueResolver`'s `HasBeenTrueForXSeconds(FlagDef, resolved_context, threshold)` or
     `HasBeenFalseForXSeconds(FlagDef, resolved_context, threshold)` method.

### 1.2 `IRuleEngineOwner` 9-UPK census (UNVERIFIED)

Closes `flag_expression.rs:341`.

- Across all nine cooked code packages (`Core`, `Engine`, `GameFramework`, `GearboxFramework`,
  `GFxUI`, `IpDrv`, `OnlineSubsystemSteamworks`, `WillowGame`, `WinDrv`),
  **`GearboxFramework.GearboxMind` is the only class implementing `IRuleEngineOwner`**.
- `GearboxMind.GetRuleEngine()` returns `GearboxMind.MyRuleEngine`.
- Any synthetic non-`GearboxMind` class implementing `IRuleEngineOwner` in a test fixture has no
  native counterpart and may keep a typed `NotRead` refusal.

### 1.3 `RuleEngine`'s flag store and `IFlagProvider` across all three implementers (UNVERIFIED)

Closes `flag_expression.rs:408, 420, 714, 725, 736, 777`.

**9-UPK census:** Across all nine cooked code packages, exactly three class roots implement
`GearboxFramework.IFlagProvider`:

1. `GearboxFramework.GearboxMind`
2. `GearboxFramework.RuleEngine` (inherited by `GearboxFramework.GearboxRuleEngine`)
3. `WillowGame.WillowPlayerController`

All three hold the same three reflected properties: `DynamicFlagDefinitions`
(`Array<FlagDefinition>`), `DynamicFlags` (`Array<RuleEngine.DynamicFlagInstanceData>`, each
containing `DynamicFlag` of `Object.Flag` and `LastEvaluatedExpressionTime` of `float`), and
`DynamicFlagDefLookup` (native `MapProperty` mapping `FlagDefinition` to its index in
`DynamicFlags`).

**Observed native lookup behavior (`IFlagProvider.GetFlag(FlagDef)`):**

- **All three classes:** If `FlagDef` is `None`, returns no entry (`None`).
- **Critical difference — auto-creation on missing `FlagDef`:**
  - **`RuleEngine` (and `GearboxRuleEngine`):** **Does NOT auto-create missing entries.** It
    only looks up `FlagDef` in `DynamicFlagDefLookup`. If `FlagDef` is absent, lookup returns
    `None` with **zero writes**; consequently, on the store path (and through
    `RuleEngineFlagValueResolver`), every test (`IsTrue`, `IsFalse`, `HasBeenTrueForXSeconds`,
    `HasBeenFalseForXSeconds`) answers **`false`** for an absent definition.
  - **`GearboxMind` and `WillowPlayerController`:** **Auto-create missing entries.** When
    `FlagDef` is absent from `DynamicFlagDefLookup`, they call `AddDynamicFlag(FlagDef)` (which
    appends `FlagDef` to `DynamicFlagDefinitions` if not already present, appends one zeroed
    `DynamicFlagInstanceData` to `DynamicFlags`, and inserts the index into
    `DynamicFlagDefLookup`) and then look it up again.
- **Per-frame computed-flag refresh (all three classes, when an entry is found):**
  - If `FlagDef.EvaluationExpression` is non-`None` and the entry's
    `LastEvaluatedExpressionTime` differs from `WorldInfo.TimeSeconds`:
    - Evaluates `FlagDef.EvaluationExpression` with:
      - `this` on `GearboxMind` and `WillowPlayerController`;
      - **`RuleEngine.GetContextSource()`** on `RuleEngine` / `GearboxRuleEngine` — specifically
        **`None`** on base `RuleEngine` and **`GearboxRuleEngine.MyGearboxMind`** on
        `GearboxRuleEngine`.
    - Updates the entry's `DynamicFlag` via `SetValue(answer, refresh = false)` (§1.1 item 2).
    - Writes `WorldInfo.TimeSeconds` to `LastEvaluatedExpressionTime`.
- **Store-path tests on `RuleEngine` (`IsTrue`, `IsFalse`, `HasBeenTrueForXSeconds`,
  `HasBeenFalseForXSeconds`):** All four call `RuleEngine`'s `IFlagProvider.GetFlag(FlagDef)`.
  If no entry is returned, all four return `false`. Otherwise they run the corresponding
  `Object.Flag` test (§1.1) on the returned entry.
- **Out-of-step arrays (`flag_expression.rs:777`):** In the executable, `AddDynamicFlag` skips
  appending to `DynamicFlagDefinitions` if `FlagDef` already appears there, and `GetFlag`
  indexes `DynamicFlags` using the index stored in `DynamicFlagDefLookup`. Because the Rust port
  does not store `DynamicFlagDefLookup` as a `MapProperty` and derives indices by scanning
  `DynamicFlagDefinitions`, refusing `DynamicFlagDefinitions.len() != DynamicFlags.len()` as
  `NotRead` remains an appropriate defensive guard in `Off` until `MapProperty` is ported.

### 1.4 All six `FlagValueResolver` subclasses (UNVERIFIED)

Closes `flag_expression.rs:631, 878, 888, 894`. Across all nine cooked code packages, exactly
six concrete subclasses of `GearboxFramework.FlagValueResolver` exist:

1. **`GearboxFramework.RuleEngineFlagValueResolver`** (previously read for `IsTrue`/`IsFalse`,
   now complete for timed tests and `SetValue`):
   - Resolves the `IFlagProvider` store: if the resolved context is a `RuleEngine` or implements
     `IFlagProvider`, uses it; otherwise if it is an `Engine.Pawn` with a non-`None` `Controller`
     whose rule engine is non-`None`, uses that `RuleEngine`; else no store (`false`).
   - Looks up `FlagDef` in that store (§1.3 — auto-creating on `GearboxMind` /
     `WillowPlayerController`, **not** auto-creating on `RuleEngine`).
   - `IsTrue`, `IsFalse`, `HasBeenTrueForXSeconds`, `HasBeenFalseForXSeconds`: run the
     corresponding `Object.Flag` test (§1.1) on the entry, or return `false` when no store or no
     entry exists.
   - `SetValue(FlagDef, Context, Value)`: if an entry is returned by lookup, updates it via
     `SetValue(Value, refresh = false)` and returns `true`; else returns `false`.
2. **`GearboxFramework.ObjectFunctionFlagValueResolver`** (`CheckRate`, `FunctionCall`; closes
   `flag_expression.rs:878, 888, 894`):
   - Queries the resolved context via `QueryInterface(IFlagProvider)` (finding the pawn's
     controller / mind or a component's owner's store) and looks up `FlagDef` there (§1.3). If no
     store or no entry exists, all four test methods return `false`.
   - Computes elapsed time since last change (`now - RaisedTime` when `Value != 0`, else
     `now - LoweredTime`). When `elapsed >= CheckRate`:
     - Parses the function name from `FunctionCall` and looks it up on the resolved context via
       non-throwing `FindFunction` (not `FindFunctionChecked`).
     - Requires the function to exist, have no fixed native opcode slot, be callable in the
       object's current state (probe check), and carry `FUNC_Defined` or `FUNC_Native`. If any
       check fails (including a **missing function** or empty `FunctionCall`), the invocation
       yields **`0.0`** without error.
     - Invokes the function on the resolved context with zero-filled arguments (any trailing
       arguments encoded in `FunctionCall` are parsed by the helper; standard callers pass a bare
       function name with zero arguments).
     - Reads the return value **only** if the function's return property is one of three Core
       property classes:
       - `Core.FloatProperty`: used directly as `float`;
       - `Core.IntProperty`: converted from signed 32-bit integer to `float`;
       - `Core.BoolProperty`: converted from unsigned 32-bit raw bool word (`0` or nonzero
         bitmask) to `float`.
       - Any other return type (void, `ByteProperty`, `ObjectProperty`, `NameProperty`,
         `StrProperty`, structs, etc.) yields **`0.0`**. *(Note: `flag_expression.rs:882`
         currently accepts `Value::Byte` as numeric; the executable checks only `FloatProperty`,
         `IntProperty`, and `BoolProperty`.)*
     - **Rounding rule (`flag_expression.rs:888`):** Converts the resulting `float` to an integer
       using **round-to-nearest-even** (`appRound`: e.g. `0.5 -> 0` false, `0.51 -> 1` true,
       `1.5 -> 2` true, `-0.5 -> 0` false, `-0.51 -> -1` true), then calls
       `SetValue(rounded != 0, refresh = true)` on the flag entry.
   - Then runs `IsTrue`, `IsFalse`, `HasBeenTrueForXSeconds`, or `HasBeenFalseForXSeconds` (§1.1)
     on the flag entry. `SetValue` updates the flag entry directly (`refresh = false`) without
     calling `FunctionCall`.
3. **`GearboxFramework.ObjectPropertyFlagValueResolver`** (`PropertyName` of `FName`):
   - Walks the resolved context's class property chain looking for a `StructProperty` whose name
     matches `PropertyName` (case-insensitive `FName`), is readable, and whose struct type is
     `Core.Object.Flag`.
   - `IsTrue`, `IsFalse`, `HasBeenTrueForXSeconds`, `HasBeenFalseForXSeconds`: if found, copies
     the `Object.Flag` struct to a temporary local value and evaluates the flag test (§1.1) on
     that copy (so timed-flag expiry during a read does **not** write back to the object's
     property!). Returns `false` if the property is absent or not an `Object.Flag` struct.
   - `SetValue(FlagDef, Context, Value)`: if found, updates the object's `Object.Flag` property
     in place via `SetValue(Value, refresh = false)` and returns `true`; else `false`.
4. **`GearboxFramework.MultipleFlagValueResolver`** (`FlagToLookUp` of `FlagDefinition`,
   `AggregationType` of `MultipleFlagValueResolver.ValueResolveAggregationType`:
   `0 = AGGREG_AtLeastOne`, `1 = AGGREG_All`, `2 = AGGREG_None`):
   - Queries the resolved context for `GearboxFramework.IFlagProviderGroup`.
   - **9-UPK census:** **Zero classes** across all nine cooked code packages implement
     `IFlagProviderGroup`, so on every stock game class `QueryInterface(IFlagProviderGroup)`
     returns `None` and all four tests return `false` with zero writes.
   - When a context does implement `IFlagProviderGroup`, iterates each member object exposed by
     the group interface and evaluates `FlagToLookUp` on it using the requested test (`IsTrue`,
     `IsFalse`, `HasBeenTrueForXSeconds`, `HasBeenFalseForXSeconds`):
     - `AGGREG_AtLeastOne` (`0`): returns `true` immediately on the first member whose evaluation
       is `true`, otherwise `false`.
     - `AGGREG_All` (`1`) and `AGGREG_None` (`2`): in the executable, the accumulator initializes
       to `0` (`false`) and requires the prior accumulator to be nonzero on each iteration, so
       both branches always yield `false` (latent executable quirk; in `Off`, if a synthetic
       object ever implements `IFlagProviderGroup`, keep typed `NotRead` on the unread
       group-member iterator).
   - `SetValue`: always returns `false` (read-only no-op).
5. **`WillowGame.FromContextFlagValueResolver`** (`MyFlagDef` of `FlagDefinition`):
   - If `MyFlagDef` is `None`: returns `false` for all five operations.
   - Otherwise delegates `IsTrue`, `IsFalse`, `HasBeenTrueForXSeconds`,
     `HasBeenFalseForXSeconds`, and `SetValue` directly to `MyFlagDef` with the resolved context.
6. **`WillowGame.TransformedFlagValueResolver`** (`Transform` of
   `AIPawnBalanceDefinition.EAITransformed`: `EAIT_None`, `EAIT_Fire`, `EAIT_Shock`,
   `EAIT_Corrosive`, `EAIT_Slagged`, `EAIT_Custom`):
   - Checks whether the resolved context is a `WillowGame.WillowAIPawn` whose `TransformType`
     byte equals `Transform`.
   - `IsTrue` and `HasBeenTrueForXSeconds` (ignoring the duration threshold): returns `true` iff
     the resolved context is a `WillowAIPawn` and `TransformType == Transform`; otherwise
     `false`.
   - `IsFalse` and `HasBeenFalseForXSeconds` (ignoring the duration threshold): returns the
     boolean negation of `IsTrue` (so `true` when the resolved context is not a `WillowAIPawn` or
     has a different `TransformType`).
   - `SetValue`: always returns `false` (read-only no-op).

### 1.5 Computed-flag hand-off (`EvaluationExpression` + `ValueResolver`) and `IsFalse` with neither field (UNVERIFIED)

Closes `flag_expression.rs:642, 651, 907`.

1. **Computed flag with a `ValueResolver` (`flag_expression.rs:642`):**
   - When `FlagDefinition.EvaluationExpression` is non-`None` (in `IsTrue`, `IsFalse`,
     `HasBeenTrueForXSeconds`, or `HasBeenFalseForXSeconds`), `FlagDefinition` evaluates
     `EvaluationExpression.Evaluate(resolved_context)` to boolean `answer`, and then calls
     `FlagDefinition.SetValue(resolved_context, answer)`:
     - If `FlagDefinition.ValueResolver` is `None`: `SetValue` returns `false` immediately
       without touching `ContextResolverChain` or any store.
     - If `FlagDefinition.ValueResolver` is non-`None`: `SetValue` **re-runs
       `FlagDefinition.ContextResolverChain` starting from `resolved_context`**, producing a
       re-resolved context, and calls `ValueResolver.SetValue(FlagDef, re_resolved_context,
       answer)`!
   - For `IsTrue`, the return value is `answer`; for `IsFalse`, the return value is `!answer`;
     for `HasBeenTrueForXSeconds` and `HasBeenFalseForXSeconds`, execution then invokes
     `ValueResolver`'s timed test on `resolved_context` with the evaluated threshold.
2. **`IsFalse` with neither `EvaluationExpression` nor `ValueResolver` (`flag_expression.rs:651`):**
   - Unlike `FlagDefinition::IsTrue` (which checks `ValueResolver != None`), `FlagDefinition::IsFalse`
     omits the `ValueResolver != None` check and dereferences `ValueResolver` unconditionally (a
     null-pointer crash in `Borderlands2.exe`).
   - In `Off`, return a typed `VmError::Script` (invalid `FlagDefinition`: `IsFalse` with neither
     `EvaluationExpression` nor `ValueResolver`) rather than inventing a boolean answer.
3. **Missing `Evaluate` on `EvaluationExpression` (`flag_expression.rs:907`):**
   - In the executable, `EvaluationExpression` has reflected type `Engine.ExpressionEvaluator`
     and is called via C++ virtual dispatch rather than script `FindFunction`. In `Off`, require
     `EvaluationExpression` to be an `Engine.ExpressionEvaluator` (else `VmError::Script`);
     subclasses whose native `Evaluate` is not yet ported continue to surface their standard
     unbound/unported refusal.

### 1.6 `ParityMode::Off` contract for Part 1

- Preserve `flag_expression.rs`'s existing canonical `WriteCounters` partial-writes marking and
  load-free `IRuleEngineOwner` / `IFlagProvider` / `AI_INTERFACE` preflight discipline.
- Extend `check_store` / flag-store operations to support all three `IFlagProvider` classes:
  - `GearboxMind` and `WillowPlayerController`: auto-create on miss, evaluate
    `EvaluationExpression` with `store` as context.
  - `RuleEngine` and `GearboxRuleEngine`: **do not auto-create on miss** (return `None` ->
    `false` with zero writes); on hit, evaluate `EvaluationExpression` with `None` (base
    `RuleEngine`) or `MyGearboxMind` (`GearboxRuleEngine`, requiring `MyGearboxMind` to be
    resident or loaded per `flag_expression.rs`'s reach-on-use load rule).
- Support timed tests `2` and `3`: evaluate `TimeSeconds` (`AttributeInitializationData`) via
  `ow-attr`, run expiry with opposite-timestamp zeroing (`RaisedTime = 0.0` on lower,
  `LoweredTime = 0.0` on raise), and compare `threshold <= elapsed_true_time` /
  `threshold <= elapsed_false_time`.
- Support all six `FlagValueResolver` subclasses per §1.4 (including `ObjectFunctionFlagValueResolver`
  missing-function `0.0` fallback, `Float`/`Int`/`Bool`-only return conversion, and
  round-to-nearest-even conversion).
- Support computed-flag + `ValueResolver` hand-off per §1.5 (evaluating `EvaluationExpression`,
  then running `SetValue` with the second `ContextResolverChain` pass before returning / running
  timed test).
- Return `VmError::Script` on `IsFalse` with neither `EvaluationExpression` nor `ValueResolver`.
- `ParityMode::Reference` remains unchanged (unbound).

---

## 2. Part 2: `SpecialMoveComponent` Remaining Gaps (`special_move.rs`)

This completes [NATIVE_SPECIAL_MOVE_PLAY.md](NATIVE_SPECIAL_MOVE_PLAY.md),
[NATIVE_SET_REPLICATED_SMDATA.md](NATIVE_SET_REPLICATED_SMDATA.md), and
[NATIVE_SPECIAL_MOVE_QUEUE.md](NATIVE_SPECIAL_MOVE_QUEUE.md), closing every remaining unread
native behavior in `crates/ow-skills/src/action_skill/special_move.rs`.

### 2.1 `SpecialMoveDefinition.IsLocalAuthority(SMI)` when `SMI == None` (UNVERIFIED)

Closes `special_move.rs:272`.

- When `SMI` is `None`, or `SMI.GetActor()` returns `None`, `IsLocalAuthority` returns
  **`false`** cleanly with zero writes.
- Otherwise compares `actor.Role >= ROLE_AutonomousProxy` when `bClientHasAuthority` is true, or
  `actor.Role >= ROLE_Authority` when `bClientHasAuthority` is false.

### 2.2 `SetReplicatedSMData` across all four `SpecialMoveInterface` implementers (UNVERIFIED)

Closes `special_move.rs:681` and Open Question 1 of `NATIVE_SET_REPLICATED_SMDATA.md`.

**9-UPK census:** Across all nine cooked code packages, exactly four native class roots
implement `GearboxFramework.SpecialMoveInterface`:

1. **`GearboxFramework.GearboxPawn`** (inherited by `WillowPawn`, `WillowPlayerPawn`,
   `WillowAIPawn`): copies `SMD`, `Data`, `PlayRateScale`, and `Duration` into
   `ReplicatedSMData` (`SpecialMoveInterface.ReplicatedSpecialMoveData`), increments
   `ReplicatedSMData.DirtyCounter` wrapping `255 -> 0`, and sets `Actor.bNetDirty = true`.
2. **`WillowGame.WillowInteractiveObject`**: **identical** to `GearboxPawn` — writes the same
   four fields into `WillowInteractiveObject.ReplicatedSMData`, increments `DirtyCounter`
   wrapping `255 -> 0`, and sets `bNetDirty = true`.
3. **`WillowGame.WillowVehicle`**: **identical** to `GearboxPawn` — writes the same four fields
   into `WillowVehicle.ReplicatedSMData`, increments `DirtyCounter` wrapping `255 -> 0`, and sets
   `bNetDirty = true`.
4. **`WillowGame.WillowPopulationPoint`**: **exact no-op** — writes nothing and does not modify
   `bNetDirty`.

### 2.3 `SpecialMoveDefinition.NextSpecialMove` chaining and `Stop` queue drain (UNVERIFIED)

Closes `special_move.rs:898` and Open Question 3 of `NATIVE_SPECIAL_MOVE_PLAY.md`.

**Observed native behavior:**

1. **Queueing `NextSpecialMove` inside `Start` (after writing `CurrentSMData` and `StartTime`,
   before `SetReplicatedSMData` / `ServerStarted` / `ClientStarted`):**
   - Starting from `Next = CurrentSMData.SMD.NextSpecialMove`, while `Next` is non-`None`:
     - Prepends one `SpecialMoveData` at **index `0`** of `SMDQueue` with:
       - `SMD = Next`
       - `Data = parent_request.Data` (copied from the `Play` call's `Data` argument)
       - `PlayRateScale = 1.0`
       - `Duration = 0.0`
       - `CallbackName = NAME_None`
       - `CallbackObject = None`
     - Advances `Next` to `Next.NextSpecialMove`.
   - Because each follow-up is inserted at index `0`, a chain `A -> B -> C` places `[C, B]` into
     `SMDQueue` (reverse order).
   - **Zero-duration interaction:** If `ClientStarted` later returns `<= 0.0`, `Start` calls
     `Stop(bClearQueue = true, bInterrupted = false)`, which empties `SMDQueue` — wiping any
     `NextSpecialMove` entries that `Start` just prepended.
2. **Draining `SMDQueue` at the end of `Stop` (after `ClientFinished` and the completion
   callback):**
   - Only when `SMI` is non-`None`, `CurrentSMData.SMD` is `None`, and `SMDQueue` is non-empty
     (note: if `bClearQueue` was `true`, `SMDQueue` was emptied at the start of `Stop`, so this
     step is a no-op):
     - Removes and takes `SMDQueue[0]` (unconditionally, even if the gates below fail — it does
       not loop to later entries).
     - If the popped entry's `SMD` is non-`None`, passes `IsLocalAuthority(SMI)`, and passes
       `AuthorityCanPlay(SMI)`: starts that popped move through `Start` with all six fields of
       the popped `SpecialMoveData` (`SMD`, `PlayRateScale`, `Duration`, `CallbackName`,
       `CallbackObject`, `Data`).

### 2.4 Completion callback (`CallbackName` / `CallbackObject`) and missing script events (UNVERIFIED)

Closes `special_move.rs:238, 751, 758, 776`.

1. **Completion callback dispatch (`Stop`, after `ClientFinished`, when `old_smd.IsLocalAuthority(SMI)`
   is true):**
   - If `CallbackName == NAME_None` or `SMI == None`: returns immediately (no-op).
   - Resolves `Target = CallbackObject` if non-`None`, else `SMI`'s actor.
   - Looks up `CallbackName` on `Target` using non-throwing `FindFunction` (not
     `FindFunctionChecked`).
   - **Missing or non-callable function:** If `Target` does not declare `CallbackName`, or the
     function has a fixed native opcode slot or lacks both `FUNC_Defined` and `FUNC_Native`,
     returns immediately as a **silent no-op** (never an error).
   - **Parameter passing for arbitrary signatures:** Allocates a zero-initialized parameter frame
     for all parameters of `CallbackName`, then walks the function's parameter properties
     (`CPF_Parm`) and copies `bInterrupted` (`bool`) into every non-return parameter whose name
     matches `'bInterrupted'` (case-insensitive `FName`). All other parameters keep their zero
     default values (`false`, `0`, `0.0`, `None`, `""`, zeroed struct, empty array), and the
     function is invoked on `Target`.
2. **Missing definition script events (`AuthorityCanPlay`, `ServerStarted`, `ClientStarted`,
   `ServerFinished`, `ClientFinished`):**
   - All five native event wrappers invoke `FindFunctionChecked` (fatal error if absent). In
     `Off`, a `SpecialMoveDefinition` class that does not declare one of the reached events is a
     `VmError::Script` (not `NotRead` and not a silent no-op).
   - **Out-parameter write-back on `ClientStarted`:** `SpecialMoveDefinition.ClientStarted(SMI,
     out SMData)` copies `SMData` back into `CurrentSMData` upon return; the `Off` commit should
     propagate any `out SMData` mutations made by `ClientStarted` back into `CurrentSMData`
     before checking `duration <= 0.0`.

### 2.5 `Owner == None`, `Owner != SMI`, and `Queue`'s server forward (UNVERIFIED)

Closes `special_move.rs:873, 874, 1024, 1027, 1030`.

1. **`SpecialMoveComponent.Play` with `Owner == None`:**
   - `GetSMDToPlay`, `IsLocalAuthority`, and `AuthorityCanPlay` all read `SMI`, not `Owner`.
   - When both gates pass and `Owner` is `None`: `Play` **empties `SMDQueue`**, then enters
     `Start`. `Start` sees `CurrentSMData.SMD` (if set) and calls `Stop`, which itself immediately
     exits because `Owner == None` (leaving `CurrentSMData` untouched). `Start` then checks
     `Owner != None`, fails, and returns **`0.0`** without writing `CurrentSMData`/`StartTime` or
     invoking `ServerStarted`/`ClientStarted`. Back in `Play`, the network-client forward check
     also guards `Owner != None` and skips.
2. **`SpecialMoveComponent.Play` with `Owner != SMI` actor:**
   - Every actor read/write is explicitly separated in the executable:
     - `Owner` supplies `Role` for the exact `ROLE_Authority` check in `Start` and `Stop`, and
       for the `< ROLE_Authority` network-client forward guard in `Play`.
     - `SMI` supplies the actor for `GetSMDToPlay`, `IsLocalAuthority`, `AuthorityCanPlay`,
       `SetReplicatedSMData`, `ServerStarted`, `ClientStarted`, `ServerFinished`,
       `ClientFinished`, default `CallbackObject`, and `ServerSpecialMove_Play`.
3. **`SpecialMoveComponent.Queue` with `Owner == None`, `Owner != SMI`, and `Role < ROLE_Authority`:**
   - `IsLocalAuthority` uses `SMI`; if `CurrentSMData.SMD == None`, delegates to `Play` (passing
     `Data = None`); else appends to `SMDQueue`.
   - **Unconditional post-check on `Owner.Role`:** After the `IsLocalAuthority` block (whether it
     passed or failed!), `Queue` reads `Owner.Role` **without null-checking `Owner`** and, if
     `Owner.Role < ROLE_Authority` (with **no** `WorldInfo.NetMode == NM_Client` check), calls
     `SMI.ServerSpecialMove_Queue` with all seven arguments!
   - Therefore in `Off`:
     - `Owner == None` in `Queue` is a null-pointer dereference in the executable -> refuse
       write-free with `VmError::Script` (invalid component state: `Queue` requires non-`None`
       `Owner`).
     - `Owner != SMI` in `Queue` is completely specified (read `Owner.Role` for the `< ROLE_Authority`
       check, pass `SMI` to `IsLocalAuthority` and `Play` / `ServerSpecialMove_Queue`), removing
       `QUEUE_OWNER_MISMATCH`.
     - `Owner.Role < ROLE_Authority` in `Queue` forwards to the server (`ServerSpecialMove_Queue`)
       -> reclassify from `NotRead` to **`NotPorted`** (network play, matching `Play`'s
       `ServerSpecialMove_Play` refusal).

### 2.6 `ParityMode::Off` contract for Part 2

- Keep all existing load-free residency (`resident` / `loaded`) and code-load (`loaded_method`)
  guards in `special_move.rs` (those are port write-safety guards, not unread native rules).
- Update `is_local_authority_of`: return `false` when `SMI` is `None`.
- Update `record_preflight` / `write_record`: allow `GearboxPawn` (and subclasses),
  `WillowInteractiveObject`, `WillowVehicle` (all writing `ReplicatedSMData` + `DirtyCounter` +
  `bNetDirty`), and `WillowPopulationPoint` (exact no-op — no `ReplicatedSMData` or `bNetDirty`
  required).
- Support `NextSpecialMove` in `Play`: during load-free preflight, walk the `NextSpecialMove`
  chain requiring each definition to be resident (`NotRead` if unloaded) and acyclic
  (`VmError::Script` on cycle, using a visited set); during commit `Start`, prepend each
  follow-up at index `0` of `SMDQueue` with `Data = request.Data`, `PlayRateScale = 1.0`,
  `Duration = 0.0`, `CallbackName = NAME_None`, `CallbackObject = None`.
- Support `callback_of`: missing `CallbackName` on `Target` yields `Callback::None` (silent
  no-op); any callable function signature is supported by zero-filling all parameters and setting
  every non-return `BoolProperty` parameter named `bInterrupted` (case-insensitive) to
  `bInterrupted`.
- Reclassify missing `AuthorityCanPlay` / `ClientStarted` / `ClientFinished` / `ServerStarted` /
  `ServerFinished` (when class code is loaded and the function is genuinely absent) from
  `NotRead` to `VmError::Script` (matching `FindFunctionChecked`).
- Support `Owner == None` in `Play` (clear `SMDQueue` after gates pass and return `0.0` without
  writing `CurrentSMData` or firing start/stop events) and `Owner != SMI` in both `Play` and
  `Queue` using the exact actor split in §2.5; refuse `Owner == None` in `Queue` with
  `VmError::Script`, and reclassify `Queue`'s `Owner.Role < ROLE_Authority` server forward from
  `NotRead` to `NotPorted`.
- Propagate `ClientStarted`'s `out SMData` back into `CurrentSMData` before checking
  `duration <= 0.0`.
- **Post-write refusal marking (`after_partial_writes`):** any refusal or error raised during
  script callbacks (`ServerStarted`, `ClientStarted`, `ServerFinished`, `ClientFinished`,
  completion callback, or nested `Start` from `Stop`'s queue drain) after `CurrentSMData`,
  `StartTime`, `SMDQueue`, or `ReplicatedSMData` has been mutated must carry
  `after_partial_writes`.
- `ParityMode::Reference` remains unchanged (unbound).

---

## 3. Hub Rulings Check

**Zero new Hub rulings are needed.** Both modules cover pure gameplay/state evaluation, flag
storage, special-move queue/callback state, and actor replication records; no headless
presentation, rendering, or audio stand-in is required.

---

## 4. Synthetic Test Plan for the Follow-Up Implementation Lane

All tests must use **synthetic fixtures only** (`AGENTS.md` rule 9):

1. **Part 1 — `flag_expression.rs`:**
   - **Timed tests & timestamps:** `FLAG_HasBeenTrueForXSeconds` and
     `FLAG_HasBeenFalseForXSeconds` with `TimeSeconds` evaluated at thresholds below, equal to,
     and above `now - RaisedTime` / `now - LoweredTime`; verify timed-flag expiry lowers the
     flag, sets `LoweredTime = now`, clears `RaisedTime = 0.0`, and `false -> true` clears
     `LoweredTime = 0.0`.
   - **`RuleEngine` vs `GearboxMind` / `WillowPlayerController` stores:**
     - `RuleEngine` store path on an absent `FlagDefinition`: returns `false` for all four test
       types with **zero writes** (`DynamicFlagDefinitions` and `DynamicFlags` stay empty).
     - `RuleEngine` / `GearboxRuleEngine` store path on an existing entry with
       `EvaluationExpression`: refreshes once per `TimeSeconds` using `None` (base `RuleEngine`)
       or `MyGearboxMind` (`GearboxRuleEngine`).
     - `WillowPlayerController` `IFlagProvider`: auto-creates on miss and refreshes
       `EvaluationExpression` with the controller as context.
   - **All 6 `FlagValueResolver` subclasses:**
     - `ObjectFunctionFlagValueResolver`: missing function sets flag to `false` (no error);
       `Float` `0.5` rounds to `0` (`false`), `0.51` rounds to `1` (`true`), `-0.5` rounds to
       `0` (`false`), `-0.51` rounds to `-1` (`true`); `Byte`/`Str`/`Object` returns yield `0.0`
       (`false`).
     - `ObjectPropertyFlagValueResolver`: reads an `Object.Flag` property (does not mutate on
       read expiry), returns `false` when absent or wrong type; `SetValue` mutates in place.
     - `FromContextFlagValueResolver`: delegates to `MyFlagDef` (`false` when `None`).
     - `TransformedFlagValueResolver`: `IsTrue` / `HasBeenTrueForXSeconds` matches
       `WillowAIPawn.TransformType == Transform` (`false` on non-`WillowAIPawn`); `IsFalse` /
       `HasBeenFalseForXSeconds` returns `!IsTrue`.
     - `MultipleFlagValueResolver`: returns `false` on objects not implementing
       `IFlagProviderGroup`.
   - **Computed-flag + `ValueResolver` hand-off:** `FlagDefinition` with both
     `EvaluationExpression` and `ValueResolver` updates the store via `SetValue` (running
     `ContextResolverChain` again as read), returns `ans` / `!ans` for `IsTrue` / `IsFalse`, and
     runs the resolver's timed test for types `2` and `3`.
   - **`IsFalse` with neither `EvaluationExpression` nor `ValueResolver`:** returns
     `VmError::Script` write-free.
2. **Part 2 — `special_move.rs`:**
   - `IsLocalAuthority(None)` returns `false`.
   - `SetReplicatedSMData` on synthetic `WillowInteractiveObject` and `WillowVehicle` writes
     `ReplicatedSMData` (`SMD`, `Data`, `PlayRateScale`, `Duration`, `DirtyCounter` wrapping
     `255 -> 0`) and sets `bNetDirty = true`; on `WillowPopulationPoint` performs an exact no-op.
   - `NextSpecialMove` chain `A -> B -> C` prepends `[C, B]` onto `SMDQueue` with `Data = A`'s
     `Data`, `PlayRateScale = 1.0`, `Duration = 0.0`, no callback; a cyclic `NextSpecialMove`
     refuses write-free with `VmError::Script`; `ClientStarted` returning `0.0` wipes `SMDQueue`.
   - Completion callback: missing `CallbackName` is a silent no-op; callback `(int A, bool
     bInterrupted, float B)` receives `(0, bInterrupted, 0.0)`; callback with no `bInterrupted`
     parameter receives zero-filled arguments.
   - Missing `ClientStarted` / `ClientFinished` / `ServerStarted` / `ServerFinished` /
     `AuthorityCanPlay` on a loaded class returns `VmError::Script`.
   - `Play` with `Owner == None` (gates pass) clears `SMDQueue` and returns `0.0` without writing
     `CurrentSMData`; `Play` with `Owner != SMI` reads `Owner.Role` and writes `SMI.ReplicatedSMData`;
     `Queue` with `Owner == None` returns `VmError::Script` write-free; `Queue` with
     `Owner.Role < ROLE_Authority` returns `NotPorted`.
   - `ParityMode::Reference` remains unbound for all natives in both modules.

---

## 5. `bl-sdk` Live Confirmation Plan (All Rules Currently UNVERIFIED)

Every rule above is **UNVERIFIED** in the running game until confirmed in a sanctioned `bl-sdk`
session (`docs/verification/REALGAME_GROUND_TRUTH.md`):

1. **Part 1 (`FlagExpressionEvaluator`):** On an enemy AI pawn with a populated `MyRuleEngine`,
   evaluate a `FlagExpressionEvaluator` referencing a `FlagDefinition` absent from
   `MyRuleEngine.DynamicFlagDefinitions` (`FLAG_IsFalse`) and confirm it returns `False` without
   inserting an entry into `MyRuleEngine.DynamicFlagDefinitions`. On Maya's
   `WillowPlayerController`, verify `DynamicFlagDefinitions` / `DynamicFlags` auto-create on flag
   lookup. Confirm `TransformedFlagValueResolver` against a slagged vs unslagged enemy AI pawn.
2. **Part 2 (`SpecialMoveComponent`):** On Maya (`WillowPlayerPawn`), an interactive object
   (`WillowInteractiveObject`), a vehicle (`WillowVehicle`), and a population point
   (`WillowPopulationPoint`), trigger a special move and verify `ReplicatedSMData.DirtyCounter`
   increments on the first three and remains unchanged on `WillowPopulationPoint`. Test
   `SpecialMoveDefinition.IsLocalAuthority(None)` returning `False`, and verify a special-move
   callback with a missing function name completes without error.
