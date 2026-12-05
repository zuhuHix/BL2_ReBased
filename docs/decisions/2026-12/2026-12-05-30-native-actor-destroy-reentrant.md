## 2026-12-05: Record re-entrant Actor.Destroy behavior while bPendingDelete is set

AI-assisted (Antigravity). Lane `ANALYST-DESTROY-REENTRANT`, analyst only. Docs only: no code, no dependency, and no
bounds check changed.

- **Why:** On an exploratory branch with `SetBase(None)` unbasing already wired inside `Actor.Destroy` (from
  `NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §4.2, PR `#899`, which is a prerequisite on `origin/main` `ef0b55b3e`
  so the outer `destroy` dispatches `InteractionProxy.BaseChange` through `SetBase(None)` after preflight), Link 14
  (`bleed_out_respawn`, `bleed:50`) cleared the outer preflight, dispatched `BaseChange`, and stopped when the
  callback's inner `Destroy()` reached the refusal in `destroy_preflight` (`crates/ow-world/src/actors.rs`) at
  `"Destroy of an actor whose destroy routine is running"`. Settling the exact native behavior of `AActor::execDestroy`
  and `UWorld::DestroyActor` on re-entrant `Destroy()` gives the follow-up implementation lane the clean-room rule for
  that path.
- **What:**
  - the new note `docs/verification/NATIVE_ACTOR_DESTROY_REENTRANT.md`;
  - cross-references in `docs/verification/NATIVE_ENGINE_CORE.md` and
    `docs/verification/NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §4.3 marking their earlier completion-check
    summaries as superseded on the five checkpoints;
  - one updated row (`Actor.Destroy`) and one new row in `docs/verification/NATIVE_INDEX.md`;
  - a docs-only row in `docs/verification/GATES.md`.
- **Evidence:** local read-only headless Ghidra 12.1.4 readings of `AActor::execDestroy` and `UWorld::DestroyActor` in
  `Borderlands2.exe` (under ignored `local/analysis/destroy_notif/`), `Engine.Actor` flag layout via
  `tools/ghidra/class_layout.py`, and read-only UnrealScript inspection of `WillowGame.upk` (`WillowPawn`,
  `WillowPlayerPawn`, `InteractionProxy`, `PawnInteractionProxy`) via `research/script_disasm.py`. Raw output stays
  under ignored `local/analysis/`.
- **Findings** (all **UNVERIFIED** in the running game):
  - **Exact Link 14 trigger:** `WillowPawn.DestroyInjuredInteraction` calls `Destroy()` on `InjuredInteractionProxy`
    (`WillowGame.PawnInteractionProxy`, subclass of `InteractionProxy`), whose `Base` is the player pawn. Outer
    `UWorld::DestroyActor` calls `SetBase(None)` on the proxy, which clears `Base` and dispatches
    `InteractionProxy.BaseChange()`; `BaseChange` sees `Base` is `None` and calls `Destroy()` on `self` re-entrantly
    while `bPendingDelete` is `true` and `bDeleteMe` is `false`.
  - **`AActor::execDestroy` and `UWorld::DestroyActor` never test `bPendingDelete`:** `AActor::execDestroy` forwards
    directly to `UWorld::DestroyActor` with no flag checks. `UWorld::DestroyActor` only writes `bPendingDelete` to
    `true` and never reads it anywhere.
  - **Five `bDeleteMe` completion checkpoints:** when an inner re-entrant destroy finishes and sets `bDeleteMe` to
    `true`, the outer `UWorld::DestroyActor` checks `bDeleteMe` and returns `true` immediately after `EndState`, after
    receiver `Base` unbasing (`SetBase(None)` — the Link 14 exit point), immediately after emptying `Attached` (before
    `Touching`, `SetOwner(None)`, level-list removal, `bDeleteMe`, component teardown, and timer clearing), after each
    reciprocal `EndTouch`, and after `SetOwner(None)`. It does **not** re-check `bDeleteMe` immediately after
    `Destroyed()` or `PostScriptDestroyed()`.
  - **Proposed `ow-world` contract (prerequisite: `SetBase(None)` unbasing from PR `#899`):** remove the re-entrancy
    `NotRead` refusal in `destroy_preflight` (`crates/ow-world/src/actors.rs`), track active per-actor destroy frames
    with matched push/pop (not `retain`), rely on the VM's existing `Limits::max_call_depth` (`crates/ow-vm/src/api.rs`)
    to bound infinite bytecode re-entry cleanly with `VmError::Script` (no arbitrary 8-frame host cap), and honor the
    five native `bDeleteMe` completion checkpoints so the outer destroy skips already-completed tail cleanup. Zero Hub
    rulings needed.
- **Verification:** docs only; `python tools/leak_gate.py --range origin/main..HEAD` and `git diff --check` pass cleanly
  (no code or tests changed). All rules stay **UNVERIFIED** in the running game until checked with bl-sdk.
