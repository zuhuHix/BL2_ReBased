## 2026-12-05: Close all 6 remaining NotRead stops in ow-combat hit_region_cap

AI-assisted (Antigravity). Lane `IMPL-HIT-REGION-CAP-GAPS` (branch `fix/rust-hit-region-cap-gaps`, clean room:
implemented solely from `docs/verification/NATIVE_COMPONENT_ATTACH_AND_HIT_REGION_CAP_GAPS.md` section 3, decision
`2026-12-05-86`, without reading `local/analysis/`, Ghidra databases, or disassembly output). Every native rule below
remains **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Close all **6 / 6** previously-tracked `NotRead` stops (`HR1`–`HR6`) in `crates/ow-combat/src/hit_region_cap.rs` in
`ParityMode::Off` (and wire `damage_type` / `hit_location` pass-through in `crates/ow-combat/src/damage.rs`) while
adding Off `DefStore::is_skipped_or_inherited` `NotRead` guards on every semantic property read (including
`RecentDamageEvents[6]` while keeping write-only `bNetDirty` schema-only), enforcing ancestry-before-residency in
`plan_cap_with` and `is_player_actor`, leaving `ParityMode::Reference` unchanged, adding `0` `native_shadows()`, and
keeping `crates/ow-world/src/actors/component_attach.rs` untouched:

1. **3-family `IHitRegionConsumer` dispatch and `GetHealthValuesForOwner` (`HR1`):**
   - Accept `WillowGame.WillowPawn`, `WillowGame.WillowVehicle`, and `WillowGame.WillowInteractiveObject` (and all
     subclasses); any other actor class returns an exact write-free no-op (`D` unchanged, zero writes).
   - Resolve owner health by `Engine.Pawn` (`WillowPawn`, `WillowVehicle`) vs scalar
     `bIsWillowInteractiveObject == true` (otherwise `(0, 0)`).
2. **`SeqEvent_TakeHitRegionDamage.HandleDamage` (`HR2`):**
   - Run step 8 over `Owner.GeneratedEvents` after steps 4–7 with `(int)FinalDamage` truncation, evaluating all 6
     write-free early-exit gates (`bEnabled`, `MinDamageAmount`, `IsValidDamageType` via `DamageTypes` /
     `IgnoreDamageTypes` / `DamageHitRegion`, `IsValidDamageTypeDefinition` via `DamageTypeDefinitions` /
     `IgnoreDamageTypeDefinitions`, and `bPlayerOnly && !IsPlayer`).
   - Accumulate sub-threshold `CurrentDamage` (`UsePercentOfMaxHealthLimit` on `Pawn` vs `DamageThreshold`) in the
     commit plan (dry-run in `check_commit`), and stop with `NotPorted` (`KISMET`) before any write when
     `CurrentDamage >= target - 0.001`.
3. **`DamageTriggeredReactions` and `DamageTriggers` filtering (`HR3`):**
   - Implement `bOnlyTriggeredOnOwnerDeath` overriding `bDamageThreshold` when `dies` is true, and evaluate
     `DamageTriggers` (`GoreTriggerData`: `HealthPctDamageThreshold <= recent1 / M`, `DamageTypeTrigger`, and
     `DamageSourceTrigger` subclass match) before stopping with `NotPorted` (`BEHAVIORS`) on a firing reaction.
4. **Region death (`HR4`, `HR5`):**
   - Skip `None` entries in `RegionDeathBehaviors` (`RunBehaviors` null-skipping rule); stop with `NotPorted`
     (`BEHAVIORS`) on non-null `RegionDeathBehaviors` or non-empty `BehaviorProviderDefinition.BehaviorSequences`,
     otherwise set `Damage := M` and `bHasGored := true`.
5. **Exhaustive 12-class `Controller` damage-number dispatch (`HR6`):**
   - Non-Willow controllers (9 classes) and `WillowMind` without a `WillowAIPawn` holding a non-null `PlayerMaster`
     are exact write-free no-ops.
   - `WillowPlayerController` (including `WillowPendingLevelPlayerController`, or forwarded from
     `WillowMind.MyWillowPawn.PlayerMaster`) updates the `RecentDamageEvents[6]` ring buffer (coalescing matching
     dirty entries within `0.2s`, inserting with `Owner.Location` fallback when `HitLocation == (0,0,0)` and
     `WillowDamageTypeDefinition` cast, setting `bNetDirty = true`, advancing `CurrentPlayerRecentDamageEventIndex =
     (idx + 1) % 6`, or dropping cleanly when full) when `WorldInfo` and `RecentDamageEvents[6]` are wired, else stops
     with `NotPorted` (`DAMAGE_NUMBERS`).
6. **Pre-Sol hardening:**
   - Enforced `is_unloaded || is_failed || slotless/no-layout` residency checks (`NotPorted`), scalar `array_dim == 1`
     checks on all scalar properties and struct fields (and exact `array_dim == 6` on `RecentDamageEvents`), write-free
     preflight + `check_commit` dry-run for every pending write, and `after_partial_writes` wrapping in `commit_cap`.

### Verification

- **Automated tests (synthetic fixtures only):**
  - `cargo build --workspace -j 8`: pass (`0` warnings).
  - `cargo test --workspace -j 8 --no-fail-fast`: **4,331 passed, 0 failed, 59 ignored** (`11/11` in
    `hit_region_cap::tests` and `adjust_damage_end_to_end_schema_stage15_and_hit_region_cap` passing).
  - `python tests/crate_edges_test.py`: **19/19 OK**.
  - `python tools/decisions_index.py --check --baseline origin/main`: OK (`1 added, 0 edited`).
  - `python -I -S tools/leak_gate.py --range origin/main..HEAD`: 0 errors (local worktree has no private names list).
  - `git diff --check`: clean; `CR = 0`, `BOM = False` across all touched files.
- **Visual / real-game validation:** none run (all rules remain **UNVERIFIED** in the running game).
