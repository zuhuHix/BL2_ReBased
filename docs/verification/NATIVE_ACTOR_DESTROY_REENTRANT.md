# Re-entrant `Actor.Destroy` while `bPendingDelete` is set (2026-12-05)

AI-assisted (Antigravity). Lane `ANALYST-DESTROY-REENTRANT`, analyst only (decision
`2026-12-05-30`).

- **Scope.** On an exploratory branch that already had `SetBase(None)` unbasing inside `Actor.Destroy` wired (from
  [NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md](NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md) §4.2, PR `#899`), Link 14
  (`bleed_out_respawn`, `bleed:50`) cleared the outer `destroy_preflight`, dispatched `InteractionProxy.BaseChange`
  through `SetBase(None)` after preflight, and then stopped when `BaseChange`'s inner `Destroy()` reached the refusal
  in `destroy_preflight` (`crates/ow-world/src/actors.rs`) at `"Destroy of an actor whose destroy routine is running"`.
  (On `origin/main` `ef0b55b3e`, `SetBase(None)` unbasing inside `Actor.Destroy` is a prerequisite before the outer
  `destroy` can dispatch `InteractionProxy.BaseChange` after preflight so that the callback's inner `Destroy()` reaches
  the refusal in `destroy_preflight`.) This note records the observable native behavior of `AActor::execDestroy` and
  `UWorld::DestroyActor` when `Destroy()` is invoked re-entrantly on an actor whose outer destroy is still active
  (`bPendingDelete` is already `true` and `bDeleteMe` is still `false`), documents the Link 14 script trigger, and
  specifies the proposed Rust `ow-world` contract.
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
- Outer `Actor.Destroy` sets `bPendingDelete` to `true`, runs `InteractionProxy.Destroyed` and `PostScriptDestroyed`,
  and then sees `Base` is non-`None` and invokes `SetBase(None, (0, 0, 1), None, 'None')` on the proxy.
- `SetBase(None)` removes the proxy from Maya's `Attached` list, clears `proxy.Base` to `None`, dispatches `Detach` to
  Maya, and then dispatches `InteractionProxy.BaseChange` to the proxy.
- `InteractionProxy.BaseChange` checks whether `Base` is `None`; because `SetBase(None)` just cleared `Base`,
  `BaseChange` calls `Destroy()` on `self` **re-entrantly** while the outer `Destroy()` on the same proxy is still on
  the call stack (`bPendingDelete` is `true`, `bDeleteMe` is `false`, and `Base` is `None`).

Because `Base` is already `None` on the inner call, the inner destroy does not re-enter `SetBase(None)` or
`BaseChange`: it runs to completion, sets `bDeleteMe` to `true`, and returns `true`. Control then unwinds back to the
outer destroy right after `SetBase(None)`, where the outer destroy checks `bDeleteMe`, sees it is already `true`, and
returns `true` immediately without repeating finalization.

---

## 2. Observable native behavior in `Borderlands2.exe` (UNVERIFIED)

This section refines and supersedes the earlier completion-check summaries in
[NATIVE_ENGINE_CORE.md](NATIVE_ENGINE_CORE.md) ("Actor.Destroy") and
[NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md](NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md) §4.3.

- **No `bPendingDelete` guard:** Neither `AActor::execDestroy` nor `UWorld::DestroyActor` ever tests `bPendingDelete`.
  `AActor::execDestroy` forwards directly to `UWorld::DestroyActor` with network-force disabled and level modification
  enabled, returning that call's boolean result. `UWorld::DestroyActor` tests `bDeleteMe` (returning `true` when already
  destroyed) alongside its standard static/no-delete, authority, and player-controller refusals, and its sole interaction
  with `bPendingDelete` is writing `bPendingDelete` to `true`. Consequently, a re-entrant `Destroy()` call while
  `bPendingDelete` is `true` and `bDeleteMe` is still `false` is not refused or short-circuited: it enters normal
  actor destruction and runs to completion unless blocked by a later condition.
- **Five mid-routine completion checkpoints:** Whenever an inner re-entrant destroy completes and sets `bDeleteMe` to
  `true`, the resuming outer `UWorld::DestroyActor` checks `bDeleteMe` and returns `true` immediately (skipping all
  remaining teardown) at exactly five checkpoints:
  1. immediately after `EndState` (when the actor had a state);
  2. immediately after unbasing the receiver itself via `SetBase(None)` (the Link 14 exit point);
  3. immediately after emptying `Attached` (not between individual attached children, but once the `Attached` unbase
     pass finishes and `Attached` is cleared — prior to `Touching`, `SetOwner(None)`, level-list removal, `bDeleteMe`,
     component teardown, and timer clearing);
  4. immediately after each reciprocal `EndTouch` call during `Touching` cleanup; and
  5. immediately after `SetOwner(None)`.
- **Consequences of re-entry from `Destroyed()` or `PostScriptDestroyed()`:** `UWorld::DestroyActor` does **not** check
  `bDeleteMe` immediately after `SeqEvent_Destroyed` activation, immediately after script `Destroyed()`, or immediately
  after `PostScriptDestroyed()`. Therefore, if a finite script re-enters `Destroy()` from inside `Destroyed()` (after
  clearing its own re-entry condition so recursion terminates) and the inner destroy finishes (setting `bDeleteMe` to
  `true`, clearing `Base`, and emptying `Attached`), the outer destroy still invokes `PostScriptDestroyed()`, skips
  receiver unbasing because `Base` is now `None`, performs the now-empty `Attached` pass, and then exits cleanly at the
  post-`Attached` completion checkpoint without repeating `Touching`, `SetOwner(None)`, level-list removal,
  `bDeleteMe`, component teardown, or timer clearing. Similarly, a finite re-entrant destroy triggered inside
  `PostScriptDestroyed()` skips `Base` unbasing and exits at the post-`Attached` checkpoint.

---

## 3. Proposed contract for `crates/ow-world/src/actors.rs` (UNVERIFIED)

**Prerequisite:** Integrating `SetBase(None)` unbasing inside `Actor.Destroy` (per
[NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md](NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md) §4.2, PR `#899`) is required
on `origin/main` (`ef0b55b3e`) so that the outer `destroy` dispatches `InteractionProxy.BaseChange` through
`SetBase(None)` after preflight, allowing the callback's inner `Destroy()` to reach `destroy_preflight`. Once that
unbasing path is in place, the follow-up implementation lane can retire the re-entrancy refusal in `destroy_preflight`
(`"Destroy of an actor whose destroy routine is running"`):

1. **Allow re-entrant `Destroy()` with accurate push/pop frame tracking.**
   - Remove the `NotYet::not_read("Destroy of an actor whose destroy routine is running", ...)` refusal in
     `destroy_preflight`.
   - Track active destroy nesting per actor with matched push on entry (after setting `bPendingDelete = true`) and pop
     of that single entry on exit (rather than removing all entries for `actor` at once, which would strip an outer
     frame's record when an inner destroy unwinds).
   - **Recursion bound (`Limits::max_call_depth`):** Do **not** add a separate arbitrary host cap (such as an 8-frame
     policy cap) for bytecode re-entry. Every script re-entry path (`EndState`, `Destroyed`, `BaseChange`, `UnTouch`,
     `LostChild`) executes UnrealScript bytecode frames governed by the VM's existing `Limits::max_call_depth` check
     (`Vm::check_depth` in `crates/ow-vm/src/api.rs:1586`), which returns `VmError::Script` when exceeded (confirming
     that unbounded callback re-entry trips this limit before any stack overflow is an acceptance criterion in §4
     item 4). No non-bytecode path in `ow-world` invokes `Destroy()` re-entrantly on the same actor.
2. **Run inner preflight normally and preserve `after_partial_writes`.**
   - On a re-entrant call where `bDeleteMe` is still `false`, `destroy_preflight` runs its normal checks (`bDeleteMe`,
     static/no-delete, `Role`/`bNetTemporary`, controller guards, `EndState` lift, `GeneratedEvents`, `Base`,
     `Attached`, `Touching`, `world_drop`). If an inner call raises any `NotYet`, the outer destroy's `after_writes`
     wrapper marks it `after_partial_writes` while preserving its kind and record.
3. **Honor the five native `bDeleteMe` completion checkpoints in the outer destroy.**
   - Check `is_destroyed(&vm.space, actor)?` (`bDeleteMe`) at the five native checkpoints:
     - after `EndState` (once `EndState` dispatch runs beyond the bare-return lift),
     - after receiver `Base` unbasing (`SetBase(None)`),
     - immediately after emptying `Attached` (before `Touching`, `SetOwner(None)`, level-list removal, `bDeleteMe`,
       `heap.destroy`, `states::forget`, `SceneLayer::forget`, and `Timers::forget`),
     - after each reciprocal `EndTouch`, and
     - after `SetOwner(None)`.
   - Whenever `bDeleteMe` is already `true` at one of those checkpoints, pop the current frame's active-destroy entry
     and return `Ok(true)` immediately so already-completed tail cleanup is never repeated.
   - Intentionally do **not** short-circuit immediately after `Destroyed()` or `PostScriptDestroyed()` (`world_drop`),
     matching `UWorld::DestroyActor`'s observable behavior.
4. **No Hub ruling needed.**
   - This is direct read native behavior paired with the VM's existing `Limits::max_call_depth` recursion guard; no
     headless stand-in or `HeadlessPresentation` gate is required.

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
       `LostChild` / double removal / double `heap.destroy`), pops its active-destroy frame cleanly, and returns `true`.
2. **Re-entrant `Destroy()` inside `Destroyed()` (finite guard):**
   - Synthetic actor with a boolean flag: on the first `Destroyed()` call it sets the flag and calls `self.Destroy()`;
     on the second `Destroyed()` call it returns without recursing.
   - Verify inner destroy completes and sets `bDeleteMe = true`, outer destroy continues through `PostScriptDestroyed` and
     the empty `Attached` step, exits at the post-`Attached` `bDeleteMe` checkpoint, never sends `LostChild` twice, and
     returns `true` with active-destroy tracking empty afterwards.
3. **Re-entrant `Destroy()` inside `UnTouch` or `LostChild` (`SetOwner(None)`):**
   - Verify the post-`EndTouch` and post-`SetOwner(None)` `bDeleteMe` completion checkpoints return `true` immediately
     without repeating tail cleanup.
4. **Unbounded infinite re-entrant `Destroy()` (`Limits::max_call_depth`):**
   - Synthetic actor whose `Destroyed()` unconditionally calls `self.Destroy()`.
   - Verify `destroy()` hits the VM's existing `Limits::max_call_depth` guard returning `VmError::Script` (not
     `NotYet::NotRead` and not a Rust stack overflow) and leaves active-destroy tracking clean after unwinding.

---

## 5. Real-game bl-sdk live-check plan (not run yet)

Follow `docs/verification/REALGAME_GROUND_TRUTH.md` (back up saves first, restore byte-identical saves/config/SDK
settings afterwards, run only in an explicit maintainer-approved real-game session):

1. Enter FFYL (`Injured`) as Maya so `InjuredInteractionProxy` spawns with `Base == Maya`, then bleed out (or let FFYL
   end) while hooking `InteractionProxy.Destroyed` and `InteractionProxy.BaseChange`.
2. Observe that `InteractionProxy.BaseChange` fires with `Base == None` during `DestroyInjuredInteraction` ->
   `InjuredInteractionProxy.Destroy()`, invokes `Destroy()` re-entrantly, runs `InteractionProxy.Destroyed` a second
   time, and returns cleanly with `bDeleteMe == true` and `InjuredInteractionProxy == None`.
