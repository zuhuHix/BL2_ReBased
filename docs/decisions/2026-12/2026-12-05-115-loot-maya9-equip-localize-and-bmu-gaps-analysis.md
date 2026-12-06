## 2026-12-05: Loot gamestage, maya9 flag and playthrough modifiers, equip residency, Object.Localize INI rules, and BlackMarketUpgrade gaps analysis

AI-assisted (Antigravity). Clean-room analyst pass (`ANALYST-LOOT-MAYA9-EQUIP-LOCALIZE-AND-BMU-GAPS`) closing all 11
remaining literal `NotYet::not_read` stops across six files on `origin/main` (`67c36a1af`): `loot_gamestage.rs` (`L62`,
`L118`), `maya9.rs` (`L68`, `L120`), `damage_type.rs` (`L112`, `L121`), `firing_mode.rs` (`L117`, `L122`), `localize.rs`
(`L222`, `L237`), and `blackmarket_upgrade.rs` (`L142`). Documentation only; zero production Rust changes; **every
binary-derived rule is UNVERIFIED in the running game.**

### Decision

Record the own-words native specifications and Off reclassification guidance in
[docs/verification/NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md](../../verification/NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md),
add summary rows to [docs/verification/NATIVE_INDEX.md](../../verification/NATIVE_INDEX.md), add a dated row to
[docs/verification/GATES.md](../../verification/GATES.md), and cross-link the six cited verification records
(`NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md`, `NATIVE_MAYA9_AND_AFTER.md`, `NATIVE_STATIC_GET_WEAPON_DAMAGE_TYPE.md`,
`NATIVE_WEAPON_GET_FIRING_MODE.md`, `NATIVE_CONTROLLER_HELPERS.md`, and `NATIVE_BLACKMARKET_UPGRADES.md`).

### Key findings (all UNVERIFIED in the running game)

1. **`WillowPlayerPawn.GetGameStage` UVHM Overpower check (`loot_gamestage.rs:118`):** compares `self.GetExpLevel()`
   (`WillowPlayerReplicationInfo.ExpLevel` with `DrivenVehicle` fallback, else `0`) against
   `GetMaximumPossiblePlayerLevelCap()`, which is the compile-time/static constant sum `80` (`50 + 11 + 11 + 8`, zero
   writers in `Borderlands2.exe`). When equal (`== 80`), returns `self.GetExpLevel() + GRI.OverpowerLevelModifier`
   (unclamped signed 32-bit addition, no DLC check); otherwise falls back to `WillowPawn.GameStage`.
2. **`FlagDefinition.ApplyFlagInitializationData` (`maya9.rs:68`):** exact `FlagDefinitionInitialization` fields are
   `FlagToSet`, `ChanceTrue`, unused `ProbabilityTrue`, and `Duration`. Exhaustive audit of `FlagValueResolver` and all
   6 subclasses in core UPKs shows the pre-roll setup virtual is an empty no-op on 5 subclasses and registers
   `FlagToSet` on `RuleEngine` (`IFlagProvider.AddFlag`) only on `RuleEngineFlagValueResolver`. `Duration` is always
   evaluated even when `chance < roll` (with `roll = rand() / 32767.0f`), and `SetValue` / `SetValueWithDuration`
   update the flag record's value, edge flags, timestamps, and duration.
3. **`BalanceModifierDefinition.ApplyPlayThroughBasedPlayerAttributeEffects` (`maya9.rs:120`):** when
   `CurrentPlaythrough > 1` and `TargetObject` is non-None, computes effective level from max
   `WillowPlayerReplicationInfo.ExpLevel` across `GRI.PRIArray` (capped at `80`, else `1`) when
   `OverpowerLevelModifier <= 0`, or `80 + OverpowerLevelModifier` when `>= 1`; clamps to `[50, max_effective_cap]`
   (using owned DLC `LevelCapIncrease` sum clamped to `[50, 80]` plus up to `10` OP levels when `CurrentPlaythrough ==
   2` and owned cap equals `80`); looks up `WillowGlobals.PlayThroughBasedBalanceModifiers[CurrentPlaythrough]`
   (populated by 1-based `PlaythroughToBalance - 1`); scans `BalanceModifiers` backwards for the last entry with
   `MinEffectiveLevel <= effective_level`; and applies `AttributeEffectsForPlayers` via the standard
   `AttributeEffectData` applier.
4. **Load-free residency guards (`loot_gamestage.rs:62`, `damage_type.rs:112, 121`, `firing_mode.rs:117, 122`):**
   `GetGameStageForSpawnedInventory`, `SetGameStageForSpawnedInventory`, `StaticGetWeaponDamageType`, and
   `GetFiringModeDefinition` perform zero object loading and zero lazy loads. Unloaded or load-failed handles in Rust
   Off mode are `ow-defs` residency conditions (`NotYet::layer_absent("ow-defs", ...)`), not unread native behavior.
5. **`Object.Localize` INI parsing (`localize.rs:222, 237`):** `[N]` array keys are never parsed specially — keys are
   stored literally as case-insensitive names (`Key[0]=...` does not match `"Key"` and does match `"Key[0]"`), and duplicate keys
   use last-occurrence-wins. `.int`/active-language files replace `%` with `` ` `` and support trailing `\\` line
   continuation. Quoted values (starting with `"`) strip one leading and optional single trailing `"`, preserve
   unescaped embedded `"` as literal `"`, and decode `\\`, `\"`, `\n`, and 2-hex-digit `\XY` escapes; unquoted `.int`
   values replace only `\n`, `\r`, and `\t`. Case-sensitive `###` truncation is confirmed (skipped when not ready).
6. **`BlackMarketUpgradeAttributeValueResolver` (`blackmarket_upgrade.rs:142`):** `reference_refusal` is Reference-only
   (Off already implements the native read rule) and should be reclassified from `NotYet::not_read` to
   `NotYet::not_ported`. Binary re-check also confirms exact `WillowPlayerController` context casting and confirms all
   three write overrides are constant-false no-ops.

### Verification

- Clean-room static analysis via `tools/ghidra/class_layout.py`, core UPK subclass census, and headless read-only
  Ghidra 12.1.4 under `tools/ue_lock.ps1` (raw output kept under ignored `local/analysis/loot_maya9_equip_localize_bmu/`).
- No production Rust code modified; `decisions_index --check`, `leak_gate`, `git diff --check`, `git merge-tree`, and
  prose hygiene gates verified on `HEAD`.
- Live game verification deferred until a maintainer bl-sdk session is granted (plan in section 7 of the verification
  record).
