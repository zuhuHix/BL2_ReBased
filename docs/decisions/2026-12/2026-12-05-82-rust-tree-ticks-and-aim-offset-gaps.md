## 2026-12-05: Close all 15 remaining NotRead stops in tree_ticks.rs and aim_offset.rs in ParityMode::Off

AI-assisted (Antigravity). Clean-room implementation lane (`IMPL-TREE-TICKS-AND-AIM-OFFSET-GAPS`, branch
`fix/rust-tree-ticks-and-aim-offset-gaps`, implementing `docs/verification/NATIVE_TREE_TICKS_AND_AIM_OFFSET_GAPS.md`
from PR `#952` / decision `2026-12-05-81` without reading `local/analysis/`, Ghidra, or disassembly output). Every
behavioral rule implemented here remains **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Close all 15 previously-tracked `Missing::NotRead` stops across `crates/ow-world/src/world/tree_ticks.rs` (**8/8
closed**) and `crates/ow-world/src/world/aim_offset.rs` (**7/7 closed**) in `ParityMode::Off`, while adding
`DefStore::is_skipped_or_inherited` `NotRead` guards on semantic property reads so skipped/tainted package decodes
cannot silently fall back to defaults (`ParityMode::Reference` unchanged, zero new native shadows):

1. **`crates/ow-world/src/world/tree_ticks.rs` (8/8 closed):**
   - **Additive auto-name while issuing notifies (§2.1):** retire `AUTO_NAME_ISSUING`; when
     `bAutoGenerateAdditiveSeqName` is set, format `"Add_" + kept_name` when the notify guard holds
     (`bIsIssuingNotifies && AnimSeqName != None`) and `"Add_None"` otherwise, looking it up write-free in preflight
     and interning/writing it to `AddAnimSeqName` on commit.
   - **Full 57-class `AnimNode`/`AnimTree` dispatch (§2.2):** replace the 28-class `EMPTY_STEP` allowlist with full
     `Engine.AnimNode` hierarchy dispatch — `Engine.AnimNodeSequenceBlendBase` (and subclasses such as
     `Engine.AnimNodeSequenceBlendByAim`) runs the sequence reset plus clearing each `Anims[i].AnimInfo`
     (`AnimSeqName = None`, `AnimSeq = None`, `AnimLinkupIndex = -1`) while preserving `Anims[i].AnimName`;
     `WillowGame.WillowAnimNodeSequenceAdditiveBlend` runs the sequence reset + additive override;
     `Engine.AnimNodeSequence` / `WillowGame.WillowAnimNodeSequence` runs the plain sequence reset; all other
     `Engine.AnimNode` subclasses are exact no-ops; non-`AnimNode` / stand-in tick entries refuse with `NotPorted`.
   - **`AnimSequence.MetaData` `AnimUnset` pass (§2.3):** when a sequence reset runs on a non-null `old_AnimSeq`,
     require `old_AnimSeq` and each non-null `MetaData` entry resident (`NotPorted`), treat base `Engine.AnimMetaData`
     and inactive `Engine.AnimMetaData_SkelControl` / `Engine.AnimMetaData_SkelControlKeyFrame` (`SkelComponent == None`
     or no non-`None` entry in `SkelControlNameList`) as no-ops, and refuse active skel-control detach or unknown
     metadata classes with `NotPorted`.
   - **Host boundaries (§§2.4–2.5):** reclassify additive mesh link-up (`LINKUP`) and residency guards (`NOT_LOADED`,
     `TICK_NODE_NOT_LOADED`) to `NotPorted`, route `SkeletalMeshComponent.UpdateAnimations()` in `bone_transform.rs`
     through `tree_ticks::plan` so both unloaded receivers (`NotPorted`) and decode-skipped `Animations` (`NotRead`)
     are enforced on the registered native path, require `Engine.AnimNode` ancestry before sequence-family dispatch,
     compute the notify guard before reading old `AnimSeq` (bypassing `AnimSeq` when guarded while keeping the
     independent additive lookup intact), dry-run every planned write (`InitTag` and node fields) via
     `Heap::check_write_in` in `plan`, and use checked `NameTable::get` lookups so foreign `NameId`s return
     `VmError::Script` write-free instead of panicking.
   - Enforce scalar `array_dim == 1` on declared fields and `Anims`/`AnimBlendInfo`/`AnimInfo` struct fields, and guard
     semantic reads (`declared` and `plan_blend_anims`, including `Anims`, `old_AnimSeq.MetaData`,
     `SkelControlNameList`, and additive preflight `SkelComponent`) with `DefStore::is_skipped_or_inherited` in Off
     so skipped slots refuse write-free in `plan` with `NotRead` before `InitTag` is written.
2. **`crates/ow-world/src/world/aim_offset.rs` (7/7 closed):**
   - **Counts past a byte (§3.1):** remove all four `PAST_A_BYTE` `NotRead` refusals; allocate `AimCpntIndexLUT` to
     full `RefSkeleton.Num()`, truncate bone and component indices to low 8 bits (`mod 256`), store component indices
     at full bone index `lut[b]`, sort `RequiredBones` ascending as bytes, and run `with_parents_bytes` over byte
     indices (infallible because only missing byte values from the finite `0..=255` domain are inserted).
   - **Host residency boundaries (§3.2):** reclassify `NODE_NOT_LOADED`, `TEMPLATE_NOT_LOADED`, and
     `COMPONENT_NOT_LOADED` from `NotRead` to `NotPorted`, checking `Engine.AnimNodeAimOffset` ancestry before receiver
     residency.
   - Enforce scalar `array_dim == 1` on reflected fields and struct fields (`AimComponents`, `BoneName`), and guard
     semantic reads (including nested skipped fields inside decoded non-empty `Profiles`) with
     `DefStore::is_skipped_or_inherited` in Off while preserving the `aim_profiles` binary-reader fallback for empty
     `Profiles`.

### Verification

- **Automated tests (synthetic fixtures):**
  - `cargo build --workspace -j 8`: exit `0`, 0 warnings.
  - `cargo test --workspace -j 8 --no-fail-fast`: `4,331 passed / 0 failed / 59 ignored` (`ow-world` 867/0/7, 0 test
    warnings; `tree_ticks` 14/0/0, `aim_offset` 21/0/0).
  - `python tests/crate_edges_test.py`: 19/19 OK.
  - `python tools/decisions_index.py --check --baseline origin/main`: OK (1 added, 0 edited).
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors (local run without private names list;
    desktop gate runs before PR publish).
  - `git diff --check`: clean; `CR=0, BOM=False` on all touched blobs.
- **Visual / runtime / real-game parity:** not run in this lane; every native rule remains **UNVERIFIED** in the
  running game until confirmed with `bl-sdk`.
