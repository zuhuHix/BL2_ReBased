# Re-entrant `Actor.Destroy` while `bPendingDelete` is set (2026-12-05)

AI-assisted (Antigravity). Lane `ANALYST-DESTROY-REENTRANT`, analyst only (placeholder decision
`2026-12-05-NNN-native-actor-destroy-reentrant.md`).

- **Scope.** Link 14 (`bleed_out_respawn`, `bleed:50`) cleared `SetBase(None)` unbasing inside `Actor.Destroy` and
  stopped at `crates/ow-world/src/actors.rs:1459` (`"Destroy of an actor whose destroy routine is running"`). This note
  records the exact native behavior of `AActor::execDestroy` and `UWorld::DestroyActor` when `Destroy()` is invoked
  re-entrantly on an actor whose outer destroy is still active (`bPendingDelete` is already `true` and `bDeleteMe` is
  still `false`), documents the exact Link 14 script call pattern that triggers it, and specifies the Rust `ow-world`
  contract (including a bounded per-actor re-entrancy depth cap so pathological infinite script loops still fail cleanly
  with `VmError::Script`).
- **Method.** Local read-only headless Ghidra 12.1.4 readings of `AActor::execDestroy` and `UWorld::DestroyActor` in
  `Borderlands2.exe` (cached under ignored `local/analysis/destroy_notif/`), `Engine.Actor` flag verification via
  `tools/ghidra/class_layout.py`, and read-only UnrealScript inspection of `WillowGame.upk` (`WillowPawn`,
  `WillowPlayerPawn`, `InteractionProxy`, `PawnInteractionProxy`) via `research/script_disasm.py`. All raw analysis
  files stay under ignored `local/analysis/`.
- **Clean room.** Docs only; zero production code edits. Own-words behavioral descriptions only: no decompiler output,
  pseudocode, addresses, offsets, storage widths, alignment, listing structure, or pasted script bodies appear here.
- **Verification status.** No real-game session was run. **Every rule in this note is UNVERIFIED in the running game.**

---

## 1. Why Link 14 (`bleed_out_respawn`) triggers re-entrant `Actor.Destroy` (UNVERIFIED)

In cooked `WillowGame.upk`:

- When Maya leaves the injured state during bleed-out, `WillowPawn.DestroyInjuredInteraction` calls `Destroy()` on
  `WillowPawn.InjuredInteractionProxy` (a `WillowGame.PawnInteractionProxy`, subclass of `WillowGame.InteractionProxy`,
  which is based on Maya's `WillowPlayerPawn`, so `Base` points to Maya). The same pattern applies to
  `WillowPlayerPawn.DestroyTradeInteraction` destroying `TradeInteractionProxy`.
- Outer `Actor.Destroy` sets `bPendingDelete = true`, runs `InteractionProxy.Destroyed` and `PostScriptDestroyed`, and
  then sees `Base` is non-`None` and invokes `SetBase(None, (0, 0, 1), None, 'None')` on the proxy.
- `SetBase(None)` removes the proxy from Maya's `Attached` list, clears `proxy.Base = None`, dispatches `Detach` to
  Maya, and then dispatches `InteractionProxy.BaseChange` to the proxy.
- `InteractionProxy.BaseChange` checks whether `Base` is `None`; because `SetBase(None)` just cleared `Base`,
  `BaseChange` calls `Destroy()` on `self` **re-entrantly** while the outer `Destroy()` on the same proxy is still on
  the call stack (`bPendingDelete == true`, `bDeleteMe == false`, and `Base == None`).

Because `Base` is already `None` on the inner call, the inner destroy does not re-enter `SetBase(None)` or
`BaseChange`: it runs to completion, sets `bDeleteMe = true`, and returns `true`. Control then unwinds back to the outer
destroy right after `SetBase(None)`, where the outer destroy sees `bDeleteMe == true` and returns `true` immediately.

---

## 2. Exact native behavior in `Borderlands2.exe` (UNVERIFIED)

### 2.1 `AActor::execDestroy` (script native `Actor.Destroy`)

- `AActor::execDestroy` performs **no** check on `bPendingDelete`, `bDeleteMe`, or any other actor flag.
- After finishing script parameter parsing, it forwards directly to `UWorld::DestroyActor` (with network-force disabled
  and level modification enabled) and returns that call's boolean result to UnrealScript.

### 2.2 `UWorld::DestroyActor` — `bPendingDelete` is never tested

- At entry (while in game), `UWorld::DestroyActor` checks only:
  1. `bStatic` or `bNoDelete` -> returns `false`;
  2. `bDeleteMe` -> returns `true`;
  3. non-authority `Role` (below `ROLE_Authority`) when neither network-forced nor `bNetTemporary` -> returns `false`;
  4. `PlayerController` local-player viewport drop (returns `false`) and network-player child-connection cleanup.
- **`bPendingDelete` is not checked at entry, nor anywhere else in `UWorld::DestroyActor`.** Its only mention in the
  routine is the unconditional write setting `bPendingDelete = true` immediately after the entry guards.
- Consequently, a re-entrant call to `Destroy()` while `bPendingDelete == true` and `bDeleteMe == false` enters the full
  destroy body again: it writes `bPendingDelete = true`, fires `SeqEvent_Destroyed` entries in `GeneratedEvents`, runs
  `EndState` if in a state, invokes `Destroyed()` and `PostScriptDestroyed()`, unbases `Base` (if still non-`None`) and
  `Attached` children, untouches reciprocal `Touching` neighbors, clears `Owner` via `SetOwner(None)`, removes the actor
  from the level actor list, sets `bDeleteMe = true`, clears components and timers, and returns `true`.

### 2.3 Exact `bDeleteMe` re-check sites inside `UWorld::DestroyActor`

When an inner re-entrant destroy finishes and sets `bDeleteMe = true`, the outer `UWorld::DestroyActor` resumes and
checks `bDeleteMe` at five specific points — **and does not check it immediately after `Destroyed()` or
`PostScriptDestroyed()`**:

| Step in `UWorld::DestroyActor` | `bDeleteMe` re-checked right after? | Behavior if `bDeleteMe` is `true` |
|---|---|---|
| Entry guards | Yes (after `bStatic \|\| bNoDelete`) | Returns `true` immediately with no writes |
| `GeneratedEvents` (`SeqEvent_Destroyed`) | No | Continues to `EndState` |
| `EndState` (when in a state) | **Yes** | Returns `true` immediately |
| Script `Destroyed()` | **No** | Continues to `PostScriptDestroyed()` |
| `PostScriptDestroyed()` | **No** | Continues to `Base` / `Attached` unbasing |
| Receiver unbase (`Base != None` -> `SetBase(None)`) | **Yes** | Returns `true` immediately (**Link 14 exit point**) |
| `Attached` snapshot unbasing loop and `Attached.Empty()` | Not between children; **Yes, immediately after emptying `Attached`** | Skips `Touching`, `SetOwner(None)`, level-list removal, `bDeleteMe = true`, component teardown, and timer clearing; returns `true` immediately |
| Each reciprocal `EndTouch(other, bNoNotifySelf = true)` in `Touching` | **Yes** (after each call) | Returns `true` immediately |
| `SetOwner(None)` (when `Owner != None`) | **Yes** | Returns `true` immediately |

Key consequence for a re-entrant destroy triggered inside `Destroyed()` or `PostScriptDestroyed()` (when a script avoids
infinite recursion by clearing its trigger before re-calling `Destroy()`):

- The inner call completes and sets `bDeleteMe = true`, empties `Attached`, and clears `Base` (if any).
- Because `UWorld::DestroyActor` does not re-check `bDeleteMe` immediately after `Destroyed()` or
  `PostScriptDestroyed()`, the outer call still runs `PostScriptDestroyed()` (if triggered from `Destroyed()`), skips
  receiver unbasing (since `Base` is now `None`), runs the now-empty `Attached` snapshot/empty step, and then hits the
  post-`Attached` `bDeleteMe` gate and returns `true` without repeating `Touching`, `SetOwner(None)`, level-list
  removal, `bDeleteMe = true`, component cleanup, or timer clearing.

---

## 3. Contract for `crates/ow-world/src/actors.rs` (UNVERIFIED)

This retires `crates/ow-world/src/actors.rs:1459` (`"Destroy of an actor whose destroy routine is running"`):

1. **Allow re-entrant `Destroy()` up to a bounded per-actor depth (no `NotRead` at depth 1).**
   - Remove the depth-1 `NotYet::not_read("Destroy of an actor whose destroy routine is running", ...)` refusal in
     `destroy_preflight`.
   - Track active destroy nesting per actor accurately (push one entry on entry after `bPendingDelete = true` and pop
     exactly that one entry on exit — do **not** use `retain(|&o| o != actor)`, which would strip outer frames' entries
     when an inner frame unwinds).
   - Enforce a small bounded per-actor nesting cap (for example, `MAX_DESTROY_REENTRY_DEPTH = 8`, where normal finite
     chains such as Link 14's `PawnInteractionProxy` reach depth `2`). Because native C++ has no `bPendingDelete` guard,
     an unguarded script whose `Destroyed()` unconditionally calls `self.Destroy()` would otherwise stack-overflow. When
     the per-actor active destroy count reaches the cap in `destroy_preflight`, fail cleanly with `VmError::Script`
     (a bounded script-recursion error — not `NotYet::NotRead` and not a stack overflow).
2. **Run inner preflight normally and preserve `after_partial_writes`.**
   - On a re-entrant call where `bDeleteMe` is still `false`, `destroy_preflight` runs its normal checks (`bDeleteMe`,
     `bStatic || bNoDelete`, `Role`/`bNetTemporary`, controller guards, `EndState` lift, `GeneratedEvents`, `Base`,
     `Attached`, `Touching`, `world_drop`). If an inner call hits any `NotYet`, the outer destroy's `after_writes`
     wrapper automatically marks it `after_partial_writes` (preserving kind and record).
3. **Honor every native `bDeleteMe` early-exit check in the outer destroy.**
   - Check `is_destroyed(&vm.space, actor)?` (reading `bDeleteMe`) at the exact native positions:
     - right after `EndState` (once `EndState` dispatch exists beyond the bare-return lift),
     - right after receiver unbasing (`Base != None` -> `SetBase(None)`),
     - right after emptying `Attached` (before `Touching`, `SetOwner(None)`, level-list removal, `bDeleteMe = true`,
       `heap.destroy`, `states::forget`, `SceneLayer::forget`, and `Timers::forget`),
     - right after each reciprocal `EndTouch`, and
     - right after `SetOwner(None)`.
   - Whenever `bDeleteMe` is already `true` at any of those gates, pop the current frame's `destroying` entry and return
     `Ok(true)` immediately — do **not** repeat level-list removal, `heap.destroy`, `states::forget`,
     `SceneLayer::forget`, or `Timers::forget`, which the inner destroy already performed.
   - Note that `Destroyed()` and `PostScriptDestroyed()` (`world_drop`) intentionally do **not** have an immediate
     `bDeleteMe` return guard right after them, matching `UWorld::DestroyActor`.
4. **No Hub ruling needed.**
   - This is direct read native behavior plus a standard bounded recursion-depth guard (`VmError::Script`) against
     infinite script recursion; no headless stand-in or `HeadlessPresentation` gate is required.

---

## 4. Synthetic test plan for the implementer (AGENTS.md rule 9)

All tests use synthetic classes and actors built with existing test helpers, zero game payloads:

1. **Link 14 pattern (`BaseChange` -> re-entrant `Destroy()`):**
   - Create a synthetic base actor and an attached `READ_CLASSES` child actor (e.g., `PawnInteractionProxy` or
     `Engine.Actor`) whose `Base` is the base actor and whose script `BaseChange()` calls `self.Destroy()` when `Base`
     is `None`.
   - Call `child.Destroy()`. Verify:
     - Outer destroy sets `bPendingDelete = true`, runs `Destroyed()` once, calls `SetBase(None)` -> `BaseChange()`.
     - Inner destroy runs while `bPendingDelete == true` and `bDeleteMe == false`, skips `SetBase(None)` because `Base`
       is now `None`, runs `Destroyed()` a second time, removes `child` from the level list, sets `bDeleteMe = true`,
       and returns `true`.
     - Outer destroy sees `bDeleteMe == true` immediately after `SetBase(None)`, skips all tail cleanup (no double
       `LostChild` / double removal / double `heap.destroy`), pops its `destroying` frame cleanly, and returns `true`.
2. **Re-entrant `Destroy()` inside `Destroyed()` (finite guard):**
   - Synthetic actor with a boolean flag: on the first `Destroyed()` call it sets the flag and calls `self.Destroy()`;
     on the second `Destroyed()` call it returns without recursing.
   - Verify inner destroy completes and sets `bDeleteMe = true`, outer destroy continues through `PostScriptDestroyed` and
     the empty `Attached` step, exits at the post-`Attached` `bDeleteMe` gate, never sends `LostChild` twice, and
     returns `true` with `destroying` empty afterwards.
3. **Re-entrant `Destroy()` inside `UnTouch` or `LostChild` (`SetOwner(None)`):**
   - Verify the post-`EndTouch` and post-`SetOwner(None)` `bDeleteMe` early-exit gates return `true` immediately without
     repeating tail cleanup.
4. **Unbounded infinite re-entrant `Destroy()` (depth cap):**
   - Synthetic actor whose `Destroyed()` unconditionally calls `self.Destroy()`.
   - Verify `destroy()` stops at the per-actor depth cap with `VmError::Script` (not `NotYet::NotRead` and not a stack
     overflow) and leaves `destroying` clean after unwinding.

---

## 5. Real-game bl-sdk live-check plan (not run yet)

Follow `docs/verification/REALGAME_GROUND_TRUTH.md` (back up saves first, restore byte-identical saves/config/SDK
settings afterwards, run only in an explicit maintainer-approved real-game session):

1. Enter FFYL (`Injured`) as Maya so `InjuredInteractionProxy` spawns with `Base == Maya`, then bleed out (or let FFYL
   end) while hooking `InteractionProxy.Destroyed` and `InteractionProxy.BaseChange`.
2. Observe that `InteractionProxy.BaseChange` fires with `Base == None` during `DestroyInjuredInteraction` ->
   `InjuredInteractionProxy.Destroy()`, invokes `Destroy()` re-entrantly, runs `InteractionProxy.Destroyed` a second
   time, and returns cleanly with `bDeleteMe == true` and `InjuredInteractionProxy == None`.
