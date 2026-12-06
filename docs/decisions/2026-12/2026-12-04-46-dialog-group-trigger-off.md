## 2026-12-04: Implement TriggerGroupEvent Off matching, pool rules, and opt-in template chatter stand-in

AI-assisted (Antigravity / Gemini 4 Neon). Lane `IMPL-DIALOG-GROUP-TRIGGER-OFF` (clean room: implemented solely from
tracked own-words verification notes without reading the executable, `local/analysis/`, Ghidra, or REA output).
Specifications:
- `docs/verification/NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md` (§3 `GearboxDialogManager.TriggerGroupEvent`,
  decision `2026-12-04-13`);
- `docs/verification/NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md` (§5 `WillowDialogManager.TriggerGroupEvent`, §6 Off
  contract, and §8 approved hub ruling, decision `2026-12-04-23`).

**Dependency:** docs PR #845 (`docs/native-gun-shots-and-dialog-group`, decision `2026-12-04-23`) must land so
`docs/verification/NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md` exists on `main`.
Status: **UNVERIFIED** in the running game. `ParityMode::Reference` is unchanged.

## Context

Two dialog behavior gaps remained in `ParityMode::Off`:

1. `crates/ow-mission/src/dialog.rs` matched `DialogEvents` only by exact path taking the last enabled match (the C++
   `src/dialog.cpp` rule) and lacked the `ParityMode::Off` `TriggerGroupEvent` exact-first / ancestor-last matching
   rule, the 20-bit `UseCount` wrap on `EventDataPool` reuse (with fresh entries starting at `UseCount == 0`), and the
   load-free/write-free VM native `GearboxDialogManager.TriggerGroupEvent` / `WillowDialogManager.TriggerGroupEvent`
   preflight and strict refusal on matching live events.
2. `crates/ow-combat/src/dialog_templates.rs` unconditionally returned `NotRead` when `TriggerTemplateEvent` /
   `StaticTriggerTemplateEvent` reached a live `WillowDialogManager` with a non-None `DefaultTemplateGroup`, whereas
   hub ruling `2026-12-04-23` approved an explicit Off opt-in headless chatter stand-in (logged as harness input,
   extending `2026-12-04-05`) for void fire-and-forget template chatter while keeping general `TriggerGroupEvent`
   strict.

## Decision

1. **`crates/ow-mission/src/dialog.rs` (`ParityMode::Off` only; `ParityMode::Reference` unchanged):**
   - **Exact-first / ancestor-last `FindEvent` matching:** in `ParityMode::Off`, walk `Tag.ParentTag` (with cycle
     guard) so `find_act` and `matching_group` take the **first enabled exact match** immediately (`Matches == 2`),
     else the **last enabled ancestor match** (`Matches == 1`). `ParityMode::Reference` remains byte-for-byte identical
     to `src/dialog.cpp` (exact path only, last enabled match wins).
   - **`EventDataPool` & `EventNode.ActivateOutput(0)`:** in `ParityMode::Off`, newly allocated pooled entries start at
     `UseCount == 0`, and reusing an inactive pooled slot resets it and increments `UseCount` modulo 2^20
     (`(UseCount + 1) & 1_048_575`); explicit `Reuse` handles preserve their identity, and synchronous
     `ActivateOutput(0)` without an audio device returns the handle with `is_active == false` without marking
     `bOncePerSession` played. Add public `trigger_group_event`, `pool_len`, `is_active`, and `Handle::{index,
     use_count}` accessors.
   - **Strict Off native `TriggerGroupEvent` and grouped `Behavior_TriggerDialogEvent` preflight
     (`register_trigger_group_event`, `find_event_match_off`, `preflight_grouped_mission_event_off`):** binds
     `GearboxFramework.GearboxDialogManager.TriggerGroupEvent` and `WillowGame.WillowDialogManager.TriggerGroupEvent`
     in `ParityMode::Off` (keep-existing; `ParityMode::Reference` binds nothing), wired into production via
     `MissionScript::bind_natives` in `crates/ow-mission/src/bridge.rs`. Enforces strictly load-free, write-free,
     `array_dim == 1` preflight (including validating `Group.DialogEvents` struct-array schema in step 3 before
     `bMultiplayerOnly` / `NM_Client` short-circuits, and refusing `ParentTag` cycles or chains exceeding depth 64):
     null `Group`/`Tag`, invalid `bMultiplayerOnly` (`NumPlayers < 2`), `!bSoundEffect && NM_Client`, or no enabled
     matching entry return `None` with zero side effects; `bOncePerSession` returns typed `NotRead`; a matching enabled
     event returns typed `NotPorted` before mutating `SharedDialogEvent`, `EventDataPool`, or `CurrentEventContext`,
     staying strict even if the template chatter stand-in is enabled. Grouped Off mission `Behavior_TriggerDialogEvent`
     requests also route through strict preflight so an ancestor-only enabled match propagates typed `NotPorted` BEFORE
     allocating `EventDataPool` state or selecting `Finished` (while exact-match mission Talk acts stay handled by the
     existing mission runner). Every semantic property read in `ParityMode::Off` (direct, nested-struct, or inherited
     archetype/CDO) is guarded with `DefStore::is_skipped_or_inherited` (write-free `NotYet { NotRead }`), and
     undefined class stubs refuse `NotRead` in `resident_off`.
2. **`crates/ow-combat/src/dialog_templates.rs` (hub ruling `2026-12-04-23`, `ParityMode::Off` only):**
   - Add explicit Off opt-in `HeadlessTemplateDialogChatter` / `enable_headless_template_dialog_chatter` (also
     satisfied by `crate::bleed_natives::HeadlessPresentation` under `2026-12-04-05`; refuses in `Reference` or on
     duplicate registration).
   - Validate non-omitted `EventTag` and optional object arguments (`Instigator`, `Other`, `ObjectParameter`), plus
     residency (including undefined class stubs) of objects whose properties are read (`WillowGlobals`,
     `GlobalsDefinition`, `WillowDialogGlobalsDefinition`, `TheDialogManager`) and `DefStore::is_skipped_or_inherited`
     on all semantic reads (`DefaultTemplateGroup`, `TheDialogManager`, `TheGlobalsDefinition`, `Dialog`, `bEnabled`),
     without requiring residency of `EventTag` or `DefaultTemplateGroup` (which are never dereferenced on the
     no-manager or headless chatter skip paths, matching `NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md` §1.3).
   - When opted in, void `TriggerTemplateEvent` / `StaticTriggerTemplateEvent` over a live `WillowDialogManager` +
     non-None `DefaultTemplateGroup` logs `TRIGGER_TEMPLATE_HEADLESS_LINE` and returns `Ok(())` with zero heap writes,
     loads, or RNG draws; when opt-in is off (default), it continues to return typed `NotRead` (`LIVE_DIALOG_MANAGER`).
3. **Synthetic tests:**
   - Added 3 synthetic tests in `crates/ow-mission/src/dialog/tests.rs` (and 1 production-wiring test in
     `crates/ow-mission/src/bridge/tests.rs`) covering exact-first / ancestor-last in Off vs last-exact-match in
     Reference, `EventDataPool` `UseCount` 20-bit wrap / reuse / no-audio `ActivateOutput(0)`, `MissionScript`
     Off-only production wiring, and native `TriggerGroupEvent` step-3 `DialogEvents` schema preflight, gates,
     residency/`array_dim != 1`/cycle rejections, Reference non-binding, and strict refusal on match even when template
     chatter opt-in is enabled.
   - Added 2 synthetic tests in `crates/ow-combat/src/dialog_templates_tests.rs` (plus `Reference` opt-in refusal and
     optional-argument validation checks) covering `hit::Pack` Off-only production wiring, default `NotRead` vs
     explicit opt-in logged chatter skip (via both `enable_headless_template_dialog_chatter` and
     `bleed_natives::enable_headless_presentation`), and cold-object refusals under opt-in.

## Verification

- **Automated tests (synthetic fixtures only; `UNVERIFIED` in the running game; Sol `high` r1 fixes on top of `19ab1e525`):**
  - `cargo test -p ow-mission -p ow-combat -j 2`: 0 warnings, 0 failures (`ow-mission` 261 passed / 1 ignored, `ow-combat` 684 passed / 2 ignored; 945 passed / 0 failed / 3 ignored total).
  - `python tests/crate_edges_test.py`: 19/19 OK.
  - `git diff --check`, `python tools/decisions_index.py --check`, and `python -I -S tools/leak_gate.py`: all green.
- **Visual validation:** not applicable (headless dialog/combat logic).
- **Runtime / real-game validation:** not run; every rule stays `UNVERIFIED` in the running game pending the live
  bl-sdk checks in `NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md` §5 and `NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md` §7.

## Open items

- Live bl-sdk verification of `TriggerGroupEvent` exact-first / ancestor-last matching, `EventDataPool` `UseCount`
  20-bit wrap, `bOncePerSession` session played-tag list, and `TriggerTemplateEvent` chatter behavior.
- Wiring the full VM-heap dialog graph runner into `GearboxDialogManager.TriggerGroupEvent` (currently refused as typed
  `NotPorted` on live event matches) and `WillowDialogEventTag.IsValid` session played-tag lookup (`NotRead`).
