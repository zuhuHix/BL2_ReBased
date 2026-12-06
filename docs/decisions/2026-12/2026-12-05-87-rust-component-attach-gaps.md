## 2026-12-05: Close all 6 remaining `NotRead` stops in `ow-world` `component_attach.rs` (`ParityMode::Off`)

AI-assisted (Antigravity).

### Context

`crates/ow-world/src/actors/component_attach.rs` implements the `ParityMode::Off` post-spawn component update
(`Actor.ForceUpdateComponents(false, false)` -> `MarkComponentsAsDirty(false)` + `UpdateComponentsInternal(false)` ->
`ActorComponent.ConditionalAttach`). Previously it had 6 `NotYet { NotRead }` stops (`PRE_PASS`, `NOT_A_COPY`,
`LISTED_TWICE`, unloaded/short-slot components, `ATTACHED`, and `OTHER_AI_CLASS`).

Clean-room specification `docs/verification/NATIVE_COMPONENT_ATTACH_AND_HIT_REGION_CAP_GAPS.md` section 2 (decision
`2026-12-05-86`) resolved all 6 stops from binary analysis.

### Decision

Implement all 6 closures in `crates/ow-world/src/actors/component_attach.rs` (`ParityMode::Off` only;
`ParityMode::Reference` is unchanged and 0 `native_shadows()` are added):

1. **CA1 (`AllComponents` pre-pass):** Run `ForceUpdateComponents(false, false)` -> `MarkComponentsAsDirty(false)` over
   non-null entries of `source.AllComponents` in preflight (`plan`) and `apply`:
   - On dynamic actors (`bStatic == false`), each own instanced copy in `AllComponents` gets `bNeedsReattach = true`
     before `Components` runs, feeding effective `bNeedsReattach` into `ConditionalAttach` during preflight. The
     engine's global deferred-reattach list for null-owner components is not modeled.
   - `bStatic == true` actors with non-empty `AllComponents`, non-copy entries in `AllComponents`, or components whose
     live `Owner` is unloaded/failed or has `bStatic`/`bTickIsDisabled` (triggering recursive
     `UpdateComponentsInternal(false)`) stop write-free with `NotYet { NotPorted }`.
2. **CA2 (non-copy `Components` entry):** Reclassify from `NotRead` to `NotPorted` (host shared-object protection
   boundary; native performs no copy guard).
3. **CA3 (duplicate `Components` entries):** Treat every subsequent occurrence of the same template component (directly
   or via inherited-reference mapping) in `Components` as a reflected no-op, with zero duplicate writes and zero
   duplicate `AllComponents` entries.
4. **CA4 (unloaded, failed, or short-slot component):** Check `is_unloaded`, `is_failed`, and slot-count residency and
   reclassify from `NotRead` to `NotPorted`.
5. **CA5 (`ConditionalAttach` already-attached branches):**
   - `bAttached == true`, `!effective bNeedsReattach`, `!bNeedsUpdateTransform`: clear `bSkipChildComponentUpdate` only
     (leave `Owner`, `bAttached`, `AllComponents`, and `SceneLayer` untouched).
   - `bAttached == true`, `!effective bNeedsReattach`, `bNeedsUpdateTransform == true`: clear `bNeedsUpdateTransform`
     and `bSkipChildComponentUpdate` only.
   - `bAttached == true`, `effective bNeedsReattach == true`: for all `GearboxFramework.AIComponent` subclasses with
     null or self (`source`) `Owner`, run `Detach(true)` (clearing `bAttached` and removing from `actor.AllComponents`
     when `Owner == source`) then full `Attach`; external `Owner` or non-`AIComponent` scene detach stops write-free
     with `NotYet { NotPorted }`.
6. **CA6 (complete `AIComponent` hierarchy):** Match inheritance from `GearboxFramework.AIComponent` via `is_child_of`,
   covering all 5 cooked classes (`AIComponent`, `WillowAIComponent`, `WillowAIBlackboardComponent`,
   `WillowAIDenComponent`, `WillowAIEncounterComponent`) and any script subclass.

Additionally, `declared(...)` and `optional_bool(...)` enforce `array_dim == 1` on scalar property lookups, `read(...)`
refuses skipped-decode properties (`DefStore::is_skipped_or_inherited`) with `NotYet { NotRead }`, and
`is_ai_component_checked` refuses undefined class stubs with `NotYet { NotRead }`.

### Verification Status

- **UNVERIFIED in the running game:** Every native behavior rule above comes from binary inspection recorded in
  `NATIVE_COMPONENT_ATTACH_AND_HIT_REGION_CAP_GAPS.md` section 2 and has not been confirmed in a live bl-sdk session.
- **Automated tests:** Synthetic unit tests in `crates/ow-world/src/actors/component_attach_tests.rs` and spawn/bridge
  integration tests in `ow-world`, `ow-combat`, and `ow-mission` verify all 6 closed stops, skipped-decode `NotRead`
  refusals, write-free preflight refusals, and full workspace compilation and tests.
