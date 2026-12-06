## 2026-12-05: Close DamageTypeAttributeValueResolver and attribute storage NotRead gaps

AI-assisted (Antigravity).

### Context

`crates/ow-attr/src/value_resolvers/damage_type.rs` (6 sites: DT1–DT6) and `crates/ow-attr/src/storage.rs`
(6 sites: STG1–STG6) held 12 remaining runtime `NotRead` stops, documented in the clean-room analysis note
`docs/verification/NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md` (decision `2026-12-05-93`).

### Decision

Implement all 12 closures from `NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md` in `ow-attr`, retiring all 12 prior
`NotRead` stops in `damage_type.rs` and `storage.rs` while adding a typed `NotRead` decode-skip guard via
`DefStore::is_skipped_or_inherited` in `damage_type.rs`:

1. **`crates/ow-attr/src/value_resolvers/damage_type.rs` (DT1–DT6):**
   - Evaluate `ValueIfNotMatched` first (unconditionally, before inspecting `Context` or `DamageTypes`), matching
     native evaluation order so a non-constant or malformed fallback refuses before any match check.
   - Check `IsA(WillowWeapon)` over `Context`'s class inheritance chain (bounded at 256 hops; refusing undefined
     class stubs with `NotPorted`); any defined non-weapon context (including `WillowItem`, `Pawn`, `Controller`, or
     `Object`) returns `ValueIfNotMatched` cleanly without error.
   - Reclassify the `ParityMode::Reference` parity-policy gate (`DT1`), all four unloaded-handle checks (`DT3`–`DT6`:
     resolver, context, `WeaponTypeDefinition`, `ElementalPartDefinition`), and the slotless stand-in boundary from
     `NotRead` to `NotPorted`, keeping `ParityMode::Reference` unchanged and preserving zero-load, zero-write behavior.
   - Validate scalar (`array_dim == 1`) declarations and `DefStore::is_skipped_or_inherited` decode-skip guards on
     resolver, weapon, and struct fields read by the resolver.
2. **`crates/ow-attr/src/storage.rs` & `crates/ow-attr/src/api.rs` (STG1–STG6):**
   - Add additive `Storage::NonNumeric { owner, prop }` (`Storage` is `#[non_exhaustive]`): non-numeric properties
     carrying attribute flags (such as the four plain-flagged `Core.Object.Flag` struct properties, or synthetic
     companions on a non-numeric property) read as `0.0` and succeed as write-free no-ops on add/remove/set-base
     (notifying on add/set-base if flagged and skipping notification on remove); stack-flagged non-numeric properties
     without companions continue to return `AttrError::BadData`.
   - Implement all 8 `OnAttributeValueChanged` virtual overrides from the exhaustive 2,355-vtable sweep in
     `owner_notification`, retiring `Notified::NotRead`:
     - `Engine.ResourcePool` (`CurrentValue`): existing clamp to `[MinValue, MaxValue]`.
     - `WillowGame.Skill` (`Grade`): existing `bForceRefreshModifiersNextTick = true`.
     - `WillowGame.WillowWeapon` (`ClipSize`): computes `GetRemainingAmmo()` (`InvManager.bInfiniteAmmo`, live
       `AmmoPool` via `PoolManager.ResourcePools[PoolIndexInManager]` + `PoolGUID` check, `bUseOverheatBehavior`
       `OverheatAmmo`, else `StoredAmmo`) and clamps `ReloadCnt = min(ReloadCnt, min(avail, ClipSize))` downward only.
     - `WillowGame.WillowInteractiveObject` (`MaxHealth`): when `abs(Health - float(LastMaxHealth)) <= 0.0001` or
       `float(MaxHealth) < Health`, sets `bNetDirty = true` and `Health = float(MaxHealth)`; unconditionally updates
       `LastMaxHealth = MaxHealth`.
     - `WillowGame.WillowPlayerReplicationInfo` (`bClassModIsBuffingTeam*`): sets `bClassModIsBuffingTeam` to the
       wrapping 32-bit integer sum of all five team-buff counters.
     - `WillowGame.WillowGameInfo` (`ShopTimerRate`): when `GameReplicationInfo` is a `WillowGameReplicationInfo`,
       copies `ShopTimerRate` and `SecondsUntilShopsReset` onto it and resets `SecondsUntilShopTimerResend = 10.0`.
     - `WillowGame.WillowInventoryManager`: returns typed host actions `InventoryManagerUnreadyExcessWeapons`
       (`WeaponReadyMax`) and `InventoryManagerAchievementCheck` (`InventorySlotMax_Misc` when `Owner` is a
       player-controlled `WillowPawn`; `NoEffect` otherwise).
     - `WillowGame.WillowPlayerPawn` (`UseInjuredDefinitionOverride`): `NoEffect` when `Mesh == None`, else typed
       host action `PlayerPawnInjuredOverride`.
     - All other classes (remaining 2,328 `Object` / `Actor` vtables) and non-matching properties return
       `Notified::NoEffect`.
   - Enforce scalar (`array_dim == 1`) + `PropKind` validation, residency checks for slotless resource stand-ins, and
     write-free preflight before writes. Added 0 `native_shadows()`.

### Verification

- **Status:** All binary-derived rules implemented here remain **`UNVERIFIED` in the running game** until live
  `bl-sdk` confirmation checks (section 5 of `NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md`) are run.
- Verified with synthetic unit tests in `crates/ow-attr/src/value_resolvers/damage_type_tests.rs`,
  `crates/ow-attr/src/storage.rs`, and `crates/ow-attr/src/effects.rs`, full workspace `cargo build --workspace` and
  `cargo test --workspace`, `python tests/crate_edges_test.py`, `python tools/decisions_index.py --check`, and
  `python -I -S tools/leak_gate.py`.
