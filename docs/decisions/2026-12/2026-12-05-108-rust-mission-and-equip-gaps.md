## 2026-12-05: Close all remaining NotRead stops in mission_list, balance_refresh, material_natives, and equip (ParityMode::Off)

AI-assisted (Antigravity). Clean-room implementation lane `IMPL-MISSION-AND-EQUIP-GAPS` (branch `fix/rust-mission-and-equip-gaps`), implementing the binary-derived rules published in `docs/verification/NATIVE_MISSION_AND_EQUIP_GAPS.md` (PR `#978`, decision `2026-12-05-105`) without reading raw Ghidra dumps, listings, or `local/analysis/`. **Every binary-derived behavioral rule implemented here remains UNVERIFIED in the running game** until confirmed via live `bl-sdk` observation.

### Decision

Retire all 11 prior literal `NotRead` stops (13 call sites) across `mission_list.rs`, `balance_refresh.rs`, `material_natives.rs`, and `equip.rs`, while preserving `ParityMode::Reference` byte-for-byte unchanged, adding `0` new `native_shadows()`, and wiring typed `NotRead` decode-skip guards via `DefStore::is_skipped_or_inherited` across property reads in all four files:

1. **`crates/ow-mission/src/mission_list.rs` (4 `NotRead` sites closed):**
   - Reclassify `SECOND_BUILD` (lifecycle invariant: `MissionTracker.Spawned` runs once per spawned tracker via `World.SpawnActor`), `NEEDS_LOAD` (host preload boundary: native `BuildMissionList` performs zero lazy loads), and `TIE` (host ordering boundary: native binary search steps left on `<= 0` inserting equal keys in reverse global object-array visit order, which is unmodelled across packages) to `NotYet { NotPorted }` on `RECORD_GAPS`.
   - Reclassify the confirmed native step-6 reorder-pass index-shift defect (`EDGE`, `cand > target`) to `VmError::Script` before any field write.
   - Harden scalar property/record-field access (`array_dim == 1`), residency checks (`is_unloaded || is_failed || slotless_resource`, propagating `HeapError::Stale`), `DefStore::is_skipped_or_inherited` decode-skip guards, and bounds-checked `s.fields.get_mut(def_field)`.
2. **`crates/ow-mission/src/balance_refresh.rs` (2 `NotRead` sites closed):**
   - Remove the strict-subclass `NotRead` guard (`SUBCLASS`): across the 9 cooked packages, `WillowPlayerController` has only one subclass (`WillowPendingLevelPlayerController`, pure UnrealScript with no native override), so every `WillowPlayerController` subclass inherits the exact same playthrough getter.
   - Reclassify negative playthrough indices (`NEGATIVE`) to `VmError::Script` (native uses a signed `<` check and trips a fatal dynamic-array bounds check).
   - Harden scalar property/field access (`array_dim == 1`), `DefStore::is_skipped_or_inherited` decode-skip guards, and residency checks (`is_unloaded || is_failed || slotless_resource`, propagating `HeapError::Stale`).
3. **`crates/ow-inventory/src/equip/material_natives.rs` (3 literal / 5 call-site `NotRead`s closed + grown-array note updated):**
   - Reclassify unloaded/failed/short-resource residency refusals (`SET_MATERIAL_NOT_LOADED`, `SCALAR_NOT_LOADED`) and unready `Engine.MaterialExpressionScalarParameter` (`expression_class_not_ready`) to `NotYet { NotPorted }` on `RECORD_GAPS` (binary-confirmed zero lazy loads).
   - Upgrade `SetMaterial`'s grown `Materials` entries zeroed to `None` from fitted to binary-confirmed (`UNVERIFIED` in the running game).
   - Complete the 6-class `MaterialInterface.GetScalarParameterValue` dispatch: handle `Engine.DecalMaterial` identically to `Engine.Material`, implement `Engine.MaterialInstanceTimeVarying` in full (finite constant `ParameterValue` when `ParameterValueCurve.Points` is empty; active curve evaluation at `WorldInfo.TimeSeconds - StartTime` with `CycleTime`/`bLoop`/`bNormalizeTime` and `CIM_Linear`/`CIM_Constant`/cubic Hermite `InterpCurveFloat` modes; `NotPorted` when an active curve has no `WorldInfo` clock; inactive curve fallback to `Parent` under cycle-guarded read-only `ReentrantFlag` check; finiteness checks on all floats), and classify any unknown synthetic native material subclass as `NotPorted`.
   - Harden `Materials`, `field_of`, and `struct_field` with `array_dim == 1`, `DefStore::is_skipped_or_inherited` decode-skip guards, and bounds checks.
4. **`crates/ow-inventory/src/equip.rs` (2 `NotRead` sites closed + `AllParts` order note updated):**
   - Replace the `external_slots` `NotRead` stub with real external-slot effect collection via `natives::external_slot_effects` over initialized `item.AttributeSlots` (capped by `AttributeSlotMaxActivated` clamped to `1..=19`, default `19`; qualifying iff `bActivated && bExternalSlot && !bRunEffectsAsSkill && AttributeToModify != None`), applied and appended to `ExternalAttributeModifiers` with all-or-nothing rollback and without touching `AppliedAttributeSlotEffects`.
   - Remove `weapon_type_of`'s `NotRead` and implement the exact `WeaponTypeDefinition == None` zero-base path in `calculate_weapon_base_values`: preflights all 22 non-overheat stack attributes write-free (including modifier residency, scalar `array_dim == 1`, and decode-skip checks), writes zero bases in exact script order (`CombineForm::Vm5F`, no notifications), executes the second `InstantHitMomentum` write scaling its post-stack effective float value by `100.0`, and leaves the 3 overheat attributes (`OverheatRegenDelay`, `FireRegenDelay`, `RegenRate`) untouched.
   - Harden `read`, `write`, and `record_struct` with `array_dim == 1` and `DefStore::is_skipped_or_inherited` decode-skip guards, and record binary confirmation of `AllParts` declared slot order (`0..=8` with `bIncludeNameParts == false`; `UNVERIFIED` in the running game).

### Verification

- Automated build & tests: `cargo build --workspace -j 8` (0 warnings), `cargo test --workspace -j 8 --no-fail-fast` (0 failures), `python tests/crate_edges_test.py` (19/19 OK), `python tools/decisions_index.py --check --baseline origin/main`, `python tools/leak_gate.py --range origin/main..HEAD` (0 errors), `git diff --check`, LF-only (`CR=0`, `BOM=False`), and `git merge-tree --write-tree origin/main HEAD` clean.
- Synthetic unit tests (`AGENTS.md` rule 9) in `mission_list_tests.rs`, `balance_refresh_tests.rs`, `material_natives_tests.rs`, and `equip/tests.rs` cover every closed path, edge case, and write-free error boundary.
- Visual validation: N/A (mission/material/equip native logic only).
- Real-game validation: none run (`UNVERIFIED` in the running game).
