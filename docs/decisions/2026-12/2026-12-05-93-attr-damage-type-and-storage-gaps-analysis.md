## 2026-12-05: Clean-room analysis of remaining NotRead stops in ow-attr damage_type and storage

AI-assisted (Antigravity). Lane `ANALYST-ATTR-DAMAGE-TYPE-AND-STORAGE-GAPS`.

### Context

Two modules in `crates/ow-attr/` on `origin/main` (`21cb3aee9`) still carried `NotRead` stops:
- `crates/ow-attr/src/value_resolvers/damage_type.rs` (6 `NotRead` paths: `Reference` mode refusal, non-item context
  without `DefinitionData`, and unloaded/slotless handle checks on resolver, context, `WeaponTypeDefinition`, and
  `ElementalPartDefinition`);
- `crates/ow-attr/src/storage.rs` (6 `NotRead` paths: stack-flagged and plain-flagged non-numeric properties in
  `storage_of`, plus all unread `OnAttributeValueChanged` owner classes returning `NotRead` in `owner_notification`).

### Decision

Record the clean-room analysis closing all 12 remaining `NotRead` stops in
[docs/verification/NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md](../../verification/NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md)
so a separate implementer lane can close every `NotRead` in both files:

1. **`WillowGame.DamageTypeAttributeValueResolver` (`damage_type.rs`, DT1–DT6):**
   - `GetValue` evaluates `ValueIfNotMatched` first (unconditionally), casts `Context` via `IsA(WillowWeapon)` (returning
     `ValueIfNotMatched` for any non-`WillowWeapon` context including `None` and `WillowItem`, closing `L84`), resolves
     the weapon's damage type via `StaticGetWeaponDamageType(DefinitionData)`, compares exact object-name equality
     (name and instance number) across `DamageTypes` in ascending index order, and returns the first matched entry's
     `ValueIfMatched` (else `ValueIfNotMatched`). `GetBaseValue` delegates to `GetValue`; `Add`/`Remove`/`SetBase`
     return `false`.
   - Zero lazy object loads occur in either routine: reclassify all unloaded/slotless handle checks (`L69`, `L75`) and
     any `Reference` parity-policy gate (`L51`) from `NotRead` to `NotPorted`.
2. **Non-numeric attribute properties (`storage.rs:425`, `L445`, `L453`, STG1–STG2):**
   - Full cooked-package census across all nine script packages plus `Startup.upk` finds zero non-numeric stack or
     notifying properties, zero flagged `BoolProperty` (or Object/Name/Str/Array/Delegate) properties, and exactly 4
     plain-flagged `StructProperty` (`Core.Object.Flag`) properties.
   - All non-numeric `Property` subclasses inherit null companion getters and empty no-op recompute/apply virtuals:
     reads check only `FloatProperty`/`IntProperty`/`ByteProperty` cast flags and return `0.0` otherwise; stack-flagged
     without companions raises `"Modifier stack not found"` (`BadData`); plain-flagged add/remove/set-base succeed as
     write-free no-ops returning `true`.
3. **Exhaustive `OnAttributeValueChanged` override map (`storage.rs:597`, `L677`, STG3–STG6):**
   - An exhaustive sweep of all 2,355 `Object` and `Actor` class virtual tables in `Borderlands2.exe` confirms exactly
     **8** overrides in the entire game—matching the exact 8 owner classes of all 13 notifying properties in the cooked
     packages (`ResourcePool`, `Skill`, `WillowWeapon`, `WillowInteractiveObject`, `WillowPlayerReplicationInfo`,
     `WillowGameInfo`, `WillowInventoryManager`, and `WillowPlayerPawn`)—with no subclass of `ResourcePool` or `Skill`
     re-overriding it, and all remaining 2,328 classes inheriting `Object`'s empty no-op.
   - `WillowWeapon` (`ClipSize`), `WillowInteractiveObject` (`MaxHealth`), `WillowPlayerReplicationInfo`
     (`bClassModIsBuffingTeam*`), and `WillowGameInfo` (`ShopTimerRate`) are fully specified; `WillowInventoryManager`
     (`WeaponReadyMax` -> `UnreadyExcessWeapons()`, `InventorySlotMax_Misc` -> achievement check /
     `ClientUnlockAchievement`) and `WillowPlayerPawn` (`UseInjuredDefinitionOverride` -> `WillowAnimNodeBlendSwitch`
     `"InjuredOverride"`) have exact no-op guards and clean host-layer `NotPorted` boundaries; all other classes return
     `NoEffect`, retiring `NotRead` from `Notified`.

### Verification status

- **Verified:** none in the running game (no live bl-sdk session was run).
- **UNVERIFIED:** every binary-derived rule in `NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md`, including
  `DamageTypeAttributeValueResolver`, non-numeric property attribute handling, and all eight `OnAttributeValueChanged`
  overrides.
- **Docs-only scope:** zero production code edits and zero Rust builds in this analyst lane; `ROADMAP.md`,
  `THIRD_PARTY.md`, and `LICENSE` untouched.
