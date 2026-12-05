## 2026-12-05: Record re-entrant Actor.Destroy behavior while bPendingDelete is set

AI-assisted (Antigravity). Lane `ANALYST-DESTROY-REENTRANT`, analyst only. Docs only: no code, no dependency, and no
bounds check changed.

- **Why:** Link 14 (`bleed_out_respawn`, `bleed:50`) cleared `SetBase(None)` unbasing inside `Actor.Destroy` and
  stopped on `crates/ow-world/src/actors.rs:1459` (`"Destroy of an actor whose destroy routine is running"`). Settling
  the exact native behavior of `AActor::execDestroy` and `UWorld::DestroyActor` on re-entrant `Destroy()` unblocks the
  final Link 14 `NotRead`.
- **What:**
  - the new note `docs/verification/NATIVE_ACTOR_DESTROY_REENTRANT.md`;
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
    `UWorld::DestroyActor` calls `SetBase(None)` on the proxy, which clears `Base = None` and dispatches
    `InteractionProxy.BaseChange()`; `BaseChange` sees `Base == None` and calls `Destroy()` on `self` re-entrantly
    while `bPendingDelete == true` and `bDeleteMe == false`.
  - **`AActor::execDestroy` and `UWorld::DestroyActor` never test `bPendingDelete`:** `AActor::execDestroy` forwards
    directly to `UWorld::DestroyActor` with no flag checks. `UWorld::DestroyActor` tests `bStatic || bNoDelete`
    (returning `false`), `bDeleteMe` (returning `true`), and `Role`/`bNetTemporary` at entry, and only writes
    `bPendingDelete = true` — it never reads `bPendingDelete` anywhere.
  - **Exact `bDeleteMe` early-exit points:** when an inner re-entrant destroy finishes and sets `bDeleteMe = true`, the
    outer `UWorld::DestroyActor` checks `bDeleteMe` and returns `true` immediately after `EndState`, after receiver
    `Base` unbasing (`SetBase(None)` — the Link 14 exit point), after emptying `Attached` (before `Touching`,
    `SetOwner(None)`, level-list removal, `bDeleteMe = true`, component teardown, and timer clearing), after each
    reciprocal `EndTouch`, and after `SetOwner(None)`. It does **not** re-check `bDeleteMe` immediately after
    `Destroyed()` or `PostScriptDestroyed()`.
  - **`ow-world` contract:** remove the depth-1 `NotRead` refusal at `crates/ow-world/src/actors.rs:1459`, track active
    per-actor destroy frames with push/pop (not `retain`), add a bounded per-actor recursion-depth cap returning
    `VmError::Script` so unbounded infinite script loops cannot stack-overflow, and honor the five native `bDeleteMe`
    early-exit points so the outer destroy skips already-completed tail cleanup. Zero Hub rulings needed.
- **Verification:** docs only; `python tools/leak_gate.py --range origin/main..HEAD` and `git diff --check` pass cleanly
  (no code or tests changed). All rules stay **UNVERIFIED** in the running game until checked with bl-sdk.
