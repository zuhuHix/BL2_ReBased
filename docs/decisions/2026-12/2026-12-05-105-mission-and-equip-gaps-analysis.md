## 2026-12-05: Mission list, balance refresh, material natives, and equip NotRead gaps analysis (clean room)

AI-assisted (Antigravity). Analyst lane `ANALYST-MISSION-AND-EQUIP-GAPS` (docs only, clean room, `docs/LANE_BRIEF.md`).

### Context

Four modules across `ow-mission` and `ow-inventory` on `origin/main` (`67c36a1af`) still carried runtime `NotYet` stops of kind `NotRead`:

- `crates/ow-mission/src/mission_list.rs` (4 literal `NotRead` sites at lines 167, 341, 420, 441: `NEEDS_LOAD`, `EDGE`, `SECOND_BUILD`, `TIE`);
- `crates/ow-mission/src/balance_refresh.rs` (2 literal `NotRead` sites at lines 138, 141: `SUBCLASS`, `NEGATIVE`);
- `crates/ow-inventory/src/equip/material_natives.rs` (3 literal `NotRead` sites: line 88 invoked at lines 133, 242, 278; line 283; line 301; plus fitted grown-`Materials` zeroing at line 160);
- `crates/ow-inventory/src/equip.rs` (2 literal `NotRead` sites at lines 505, 635: `external_slots`, `weapon_type_of`; plus unread `AllParts` note at line 38).

### Decision

Recorded the complete clean-room specification closing all remaining `NotRead` stops across all four files in `docs/verification/NATIVE_MISSION_AND_EQUIP_GAPS.md`, indexed in `docs/verification/NATIVE_INDEX.md`, logged in `docs/verification/GATES.md`, and cross-linked from the existing records they extend (`NATIVE_MISSION_LIST_BUILD.md`, `NATIVE_REFRESH_BALANCE_DATA_FROM_MISSION_COMPLETION.md`, `NATIVE_INITMESHES_MATERIAL_GLOW.md`, `NATIVE_INVENTORY_EQUIP.md`).

Key findings (all binary-derived rules **UNVERIFIED** in the running game):

1. **`mission_list.rs`:** Identified `MissionTracker`'s build virtual as `Actor.Spawned`, invoked once per spawned tracker inside `World.SpawnActor` (right after `InitExecution`, right before `PreBeginPlay`), and confirmed `BuildMissionList` does not clear `MissionList` on a second call. Confirmed zero lazy package loads (iterating only objects already resident in memory), confirmed Unreal name (`ComparisonIndex`, `Number`) binary-search left-insertion on ties (reverse resident-object-table order), and confirmed the exact step-6 reorder loop (`insert(target, bucket[cand]); remove(cand); target -= 1`), including the real native unadjusted-index defect when `cand > target`.
2. **`balance_refresh.rs`:** Completed the 9-package subclass census of `WillowPlayerController`: the sole subclass (`WillowPendingLevelPlayerController`) is pure UnrealScript with no native class or vtable, so every subclass inherits the exact same current-playthrough virtual. Confirmed that a negative playthrough index passes the signed `<` check and trips the dynamic array's fatal bounds assertion (`VmError.Script`, not `NotRead`).
3. **`material_natives.rs`:** Completed the 6-class `MaterialInterface` census: `DecalMaterial` shares `Material`'s exact `GetScalarParameterValue` implementation, and `MaterialInstanceTimeVarying` evaluates constant or time-driven `InterpCurveFloat` scalar parameters (with `bAutoActivate`/`bAutoActivateAll`/`StartTime`, `CycleTime`, `bLoop`, `bNormalizeTime`) with `Parent` fallback under `ReentrantFlag`. Confirmed zero lazy package loads across `SetMaterial` and all 6 `GetScalarParameterValue` bodies, confirmed `MaterialExpressionScalarParameter` `IsA` testing against a static C++ class pointer, and confirmed grown `Materials` entries are explicitly zeroed to `None`.
4. **`equip.rs`:** Decoded `WillowInventory.ApplyExternalSlotEffectModifiers` over `AttributeSlots` (`bActivated && bExternalSlot && !bRunEffectsAsSkill && AttributeToModify != None`, context resolution preferring `OptionalOverrideContextSource` then `ContextSource`, notifications on, appending to `out AttributeModifiers` without touching `AppliedAttributeSlotEffects`). Disassembled `WillowWeapon.CalculateWeaponBaseValues` and confirmed `EvaluateInitializationData` returns `0.0` on a zeroed `AttributeInitializationData`, specifying the exact 22-attribute zero-base sequence (including the second `InstantHitMomentum = effective * 100.0` write and skipped overheat attributes) when `WeaponTypeDefinition == None`. Confirmed `AllParts` iterates indices 0..10 in exact declared struct field order with `bIncludeNameParts == false` stopping before indices 9–10.

### Verification

- Docs-only clean-room analyst lane: no production code was modified and no Rust build was run.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`, `python -I -S tools/leak_gate.py --range origin/main..HEAD`, `git diff --check origin/main...HEAD`, and a `HEAD` blob check for LF/BOM, prose hygiene, and `NATIVE_INDEX.md` formatting.
- All binary-derived rules remain **UNVERIFIED** in the running game pending live bl-sdk checks.
