## 2026-12-05: Clean-room analysis of remaining NotRead stops in ow-attr effects and add_native

AI-assisted (Antigravity). Lane `ANALYST-ATTR-EFFECTS-AND-ADD-NATIVE-GAPS`.

### Context

Two modules in `crates/ow-attr/` on `origin/main` (`67c36a1af`) still carried `NotRead` stops or assertions:
- `crates/ow-attr/src/effects.rs` (5 `NotRead` test occurrences exercising `storage_at` / unregistered value resolvers,
  `owner_notification` on `WillowWeapon.ClipSize`, and the synthetic `TestSteps.value` stub);
- `crates/ow-attr/src/add_native.rs` (5 `NotRead` stops across preflight steps 3, 4, 6, 7, and 8: A1 unloaded
  definition, A0 unloaded context, A2 unloaded value resolver, A3 unregistered value resolver class, and load-free
  storage-probe refusal).

### Decision

Record the clean-room analysis closing all 10 remaining `NotRead` stops in
[docs/verification/NATIVE_ATTR_EFFECTS_AND_ADD_NATIVE_GAPS.md](../../verification/NATIVE_ATTR_EFFECTS_AND_ADD_NATIVE_GAPS.md)
so a separate implementer lane can close every `NotRead` in both files:

1. **Exhaustive 35-class write audit of `Engine.AttributeValueResolver` (`effects.rs` EF3–EF5, `add_native.rs` AN4):**
   - Across all 35 cooked `AttributeValueResolver` classes (1 abstract base + 34 concrete subclasses), **28 of 34
     concrete subclasses** share the exact refuse stub returning `false` for all three of `AddAttributeModifier`,
     `RemoveAttributeModifier`, and `SetAttributeBaseValue`.
   - **Only 6 concrete subclasses** override any write virtual: `ObjectPropertyAttributeValueResolver` (all 3),
     `NounAttributeValueResolver` (all 3), `AmmoResourceUpgradeAttributeValueResolver` (`Add` increments
     `AmmoResourceUpgrades[idx]` for `MT_PreAdd`/`MT_PostAdd` + calls `CalculateBaseValues(true)`, `Remove` always
     returns `true` no-op, `SetBase` writes rounded rank), `BadassAttributeValueResolver` (`SetBase` only; `Add`/`Remove`
     return `false`), `CurrencyAttributeValueResolver` (`Add` edits `GetCurrencyOnHand`/`SetCurrencyOnHand` in place,
     `SetBase` writes truncated int, `Remove` returns `false` — correcting earlier notes that treated `Currency` as
     read-only), and `ShopTimerRateValueResolver` (`Add`/`Remove` delegate to `WillowGameInfo` `'ShopTimerRate'`,
     `SetBase` returns `false`).
   - All 28 read-only concrete subclasses therefore answer `NotWritable` (`false`) for writes, and unwired write paths
     on the 4 additional writable subclasses answer `NotPorted` (never `NotRead`).
2. **Zero lazy loads in `AttributeDefinitionBase.AddAttributeModifier` (`add_native.rs` AN1–AN3, AN5):**
   - Direct inspection of `AttributeDefinitionBase.AddAttributeModifier`, `ObjectPropertyAttributeValueResolver`, and
     `NounAttributeValueResolver` confirms zero lazy package loads. Reclassify A1 (`L89`), A0 (`L92`), A2 (`L122`), and
     `load_free_refusal` (`L130` / `eval.rs:211`) from `NotRead` to `NotPorted` while preserving exact write-free,
     load-free, RNG-free preflight order.
3. **`effects.rs` script verification and test hygiene (EF1–EF2):**
   - `Engine.AttributeEffect.ApplyAttributeEffects` and `RemoveAttributeEffects` are 100% pure UnrealScript matching
     `effects.rs`. Replace `TestSteps.value`'s synthetic `NotRead` (`L874`) with `NotPorted`, and update `L1322`
     (`WillowWeapon.ClipSize`) in lockstep once the separate `storage.rs` `OnAttributeValueChanged` lane lands.

### Verification status

- **Verified:** none in the running game (no live bl-sdk session was run).
- **UNVERIFIED:** every binary-derived rule in `NATIVE_ATTR_EFFECTS_AND_ADD_NATIVE_GAPS.md`, including the 35-class
  write classification, the four newly decoded writable resolvers, and zero lazy loads.
- **Docs-only scope:** zero production code edits and zero Rust builds in this analyst lane; `ROADMAP.md`,
  `THIRD_PARTY.md`, and `LICENSE` untouched.
