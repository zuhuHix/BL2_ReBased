# Attribute effects and `AddAttributeModifier` remaining `NotRead` stops (2026-12-05)

AI-assisted (Antigravity). Lane `ANALYST-ATTR-EFFECTS-AND-ADD-NATIVE-GAPS` (decision
`docs/decisions/2026-12/2026-12-05-95-attr-effects-and-add-native-gaps-analysis.md`). Clean-room analyst note (docs
only, zero production code edits): **a separate implementer lane codes from this note alone.**

**Sources:**
- **bl-sdk live reads:** none (no live session was granted).
- **The port** on `origin/main` (`67c36a1af`): `crates/ow-attr/src/effects.rs`, `crates/ow-attr/src/add_native.rs`,
  `crates/ow-attr/src/eval.rs`, `crates/ow-attr/src/registry.rs`, `crates/ow-attr/src/value_resolvers/mod.rs`,
  `crates/ow-attr/src/value_resolvers/noun_tests.rs`, and `crates/ow-inventory/src/equip/add_modifier_tests.rs`,
  together with prior verification notes [NATIVE_ATTRIBUTES.md](NATIVE_ATTRIBUTES.md) (sections 1, 6, and 7) and
  [NATIVE_ADD_ATTRIBUTE_MODIFIER.md](NATIVE_ADD_ATTRIBUTE_MODIFIER.md).
- **Cooked script & class census:** UnrealScript inspection via `research/script_disasm.py` of
  `Engine.AttributeEffect.ApplyAttributeEffects` and `RemoveAttributeEffects`; complete class-hierarchy census of all
  **35** `AttributeValueResolver` classes across all nine script packages (`Core`, `Engine`, `GameFramework`,
  `GearboxFramework`, `WillowGame`, `GFxUI`, `IpDrv`, `OnlineSubsystemSteamworks`, `AkAudio`); and
  `tools/ghidra/class_layout.py` on `AmmoResourceUpgradeAttributeValueResolver`, `CurrencyAttributeValueResolver`, and
  `ShopTimerRateValueResolver`.
- **Native executable:** Ghidra 12.1.4 headless, read-only, under `tools/ue_lock.ps1`, performing an exhaustive sweep of
  all **35** `AttributeValueResolver` class virtual tables across all three write virtuals (`AddAttributeModifier`,
  `RemoveAttributeModifier`, and `SetAttributeBaseValue`), plus inspecting `AttributeDefinitionBase.AddAttributeModifier`,
  `ObjectPropertyAttributeValueResolver`, and `NounAttributeValueResolver`. Raw outputs stay under ignored
  `local/analysis/`.

This note is written in our own words: no decompiler output, pseudo-code, addresses, byte offsets, storage widths,
vtable indices, or listing structure are reproduced here. **Every binary-derived rule below is UNVERIFIED in the
running game.** Section 5 gives the bl-sdk live confirmation checks.

---

## 1. Inventory of all 10 remaining `NotRead` paths

All remaining `NotRead` stops in `crates/ow-attr/src/effects.rs` (5) and `crates/ow-attr/src/add_native.rs` (5) are
closed below (0 `NotRead` stops left in either file once implemented):

| ID | File & lines | Existing stop | Finding (UNVERIFIED in game) | Implementer action |
|---|---|---|---|---|
| EF1 | `crates/ow-attr/src/effects.rs:874` (asserted at `L1570`, `TestSteps.value` in unit tests) | synthetic `NotRead` for non-constant `InitData` | Test-only stub (`production` `apply_effects` uses `Chains.value` -> `evaluate_init`); zero unread native logic | Replace test-double `NotRead` with `NotPorted` (or synthetic test error) while keeping mid-apply cleanup assertions |
| EF2 | `crates/ow-attr/src/effects.rs:1322` (`a_skill_grade_change_flags_the_refresh_and_other_owners_are_not_read`) | `Notified` `NotRead` on `WillowWeapon.ClipSize` | Tracked in the separate `storage.rs` `OnAttributeValueChanged` analysis and implementation lane (`effects.rs` delegates notification directly to `storage.rs`) | Update test `L1322` in lockstep once `storage.rs` implements `WillowWeapon.ClipSize` and retires `NotRead` from `Notified` |
| EF3 | `crates/ow-attr/src/effects.rs:1365` (`add_modifier` via `storage_at` `L56` -> `sys.value_resolver`) | unregistered `AttributeValueResolver` class (`NotRead`) | **Exhaustive 35-class sweep:** 28 of 34 concrete `AttributeValueResolver` subclasses return `false` (`NotWritable`) for all three of `Add`, `Remove`, and `SetBase`; only **6** concrete subclasses ever override any write virtual (`ObjectProperty`, `Noun`, `AmmoResourceUpgrade`, `Badass`, `Currency`, `ShopTimerRate`), all 6 now decoded | Treat all 28 read-only concrete subclasses as `NotWritable` (`false`) for writes; unwired writable subclasses (`AmmoResourceUpgrade`, `Currency`, `ShopTimerRate`, `Badass`) return `NotPorted` until their host layer is wired |
| EF4 | `crates/ow-attr/src/effects.rs:1598` (`apply_with` error-cleanup via `storage_at` `L56`) | unregistered resolver mid-chain during `apply_with` (`NotRead`) | Same exhaustive 35-class write sweep as EF3; `ApplyAttributeEffects` is pure UnrealScript (`Engine.upk`) with zero hidden native logic | Update cleanup test to exercise a `NotPorted` writable-resolver or host-layer error instead of `NotRead` |
| EF5 | `crates/ow-attr/src/effects.rs:1661` (`remove_effects` error-continuation via `storage_at` `L56`) | unregistered resolver during `remove_effects` (`NotRead`) | Same exhaustive 35-class write sweep as EF3; `RemoveAttributeEffects` is pure UnrealScript (`Engine.upk`) | Update continuation test to exercise a `NotPorted` error instead of `NotRead` |
| AN1 | `crates/ow-attr/src/add_native.rs:69` via `L89` (step 3 / A1) | unloaded definition handle `attr` (`NotRead`) | Binary check confirms `AttributeDefinitionBase.AddAttributeModifier` performs zero lazy object loads | Reclassify `unloaded` (`L69`) from `NotRead` to `NotPorted` (host residency boundary) |
| AN2 | `crates/ow-attr/src/add_native.rs:69` via `L92` (step 4 / A0) | unloaded context handle `context` (`NotRead`) | Zero lazy object loads in `ObjectProperty` or `Noun` add paths | Reclassify from `NotRead` to `NotPorted` (host residency boundary) |
| AN3 | `crates/ow-attr/src/add_native.rs:69` via `L122` (step 6 / A2) | unloaded value resolver handle `r` (`NotRead`) | Zero lazy object loads in `ValueResolverChain` walk | Reclassify from `NotRead` to `NotPorted` (host residency boundary) |
| AN4 | `crates/ow-attr/src/add_native.rs:126` (step 7 / A3, `self.value_resolver(space, r)`) | unregistered value resolver class (`NotRead`) | **Exhaustive 35-class sweep:** only **5** classes in the entire game ever accept `AddAttributeModifier` (`ObjectProperty`, `Noun`, `AmmoResourceUpgrade`, `Currency`, `ShopTimerRate`); all other 29 concrete subclasses (including `Badass`) return `false` (`NotWritable`) | For all 29 non-addable cooked concrete subclasses, answer `false` (or register non-writable write behavior); for unwired addable classes (`AmmoResourceUpgrade`, `Currency`, `ShopTimerRate`), refuse `NotPorted` (never `NotRead`) |
| AN5 | `crates/ow-attr/src/add_native.rs:130` (step 8, `eval.load_free` -> `eval.rs:211` `load_free_refusal`) | unloaded handle during load-free storage probe (`NotRead`) | Binary check confirms neither `NounAttributeValueResolver.AddAttributeModifier` nor `EvaluateInitializationData` triggers lazy package loads | Reclassify `load_free_refusal` (`eval.rs:211`) from `NotRead` to `NotPorted` (host residency boundary) |

---

## 2. Exhaustive 35-class write audit of `AttributeValueResolver` (EF3–EF5, AN4)

**UNVERIFIED in the running game (high confidence from an exhaustive sweep of all 35 `AttributeValueResolver` classes
in `Borderlands2.exe` and all nine cooked script packages).**

### 2.1 Complete cooked class census and write-virtual classification

Across all nine cooked script packages, there are **35** classes deriving from `Engine.AttributeValueResolver` (1
abstract base class + 34 concrete subclasses). Every one of the 35 class virtual tables was resolved in
`Borderlands2.exe` across all three write virtuals (`AddAttributeModifier`, `RemoveAttributeModifier`,
`SetAttributeBaseValue`):

1. **Abstract base (`Engine.AttributeValueResolver`):** all three write virtuals log `"Pure virtual not implemented"`
   and return `false`.
2. **28 of 34 concrete subclasses share the exact refuse stub (`return false`) for ALL THREE write virtuals**
   (`AddAttributeModifier`, `RemoveAttributeModifier`, and `SetAttributeBaseValue`):
   - **16 already registered in `crates/ow-attr/src/value_resolvers/mod.rs`:**
     `GearboxFramework.ConditionalAttributeValueResolver`, `GearboxFramework.ConstantAttributeValueResolver`,
     `GearboxFramework.ConstraintAttributeValueResolver`, `GearboxFramework.RandomAttributeValueResolver`,
     `GearboxFramework.SimpleMathValueResolver`, `WillowGame.AmmoDropWeightAttributeValueResolver`,
     `WillowGame.AttributeSlotEffectAttributeValueResolver`, `WillowGame.BlackMarketUpgradeAttributeValueResolver`,
     `WillowGame.DamageTypeAttributeValueResolver`, `WillowGame.GlobalAttributeValueResolver`,
     `WillowGame.ManufacturerAttributeValueResolver`, `WillowGame.PlayThroughCountAttributeValueResolver`,
     `WillowGame.PlayerSkillAttributeValueResolver`, `WillowGame.ResourcePoolStateAttributeValueResolver`,
     `WillowGame.TargetableAttributeValueResolver`, `WillowGame.WeaponTypeAttributeValueResolver`.
   - **12 not yet registered in `value_resolvers/mod.rs` (100% read-only for writes):**
     `Engine.ReadOnlyObjectPropertyAttributeValueResolver`,
     `GearboxFramework.ObjectFunctionAttributeValueResolver`,
     `GearboxFramework.StateAttributeResolver`,
     `GearboxFramework.TimeValueResolver`,
     `WillowGame.AIResourceAttributeValueResolver`,
     `WillowGame.ClassDropWeightValueResolver`,
     `WillowGame.LevelNameAttributeValueResolver`,
     `WillowGame.PlayerClassAttributeValueResolver`,
     `WillowGame.PlayerClassCountAttributeValueResolver`,
     `WillowGame.PlayerStatAttributeValueResolver`,
     `WillowGame.TargetMetaInfoValueResolver`,
     `WillowGame.WeaponAmmoResourceAttributeValueResolver`.
   - *(Count check: 16 registered read-only + 12 unregistered read-only = 28 read-only concrete subclasses; plus 6
     writable subclasses below = 34 concrete subclasses + 1 abstract base = 35 total.)*
3. **ONLY 6 concrete subclasses in the entire game override ANY write virtual:**

| # | Class | `AddAttributeModifier` | `RemoveAttributeModifier` | `SetAttributeBaseValue` | Currently registered in `ow-attr`? |
|---|---|---|---|---|---|
| 1 | `Engine.ObjectPropertyAttributeValueResolver` | **Yes** (property add) | **Yes** (property remove) | **Yes** (property set-base) | Yes (read + write wired) |
| 2 | `GearboxFramework.NounAttributeValueResolver` | **Yes** (noun add) | **Yes** (noun remove) | **Yes** (noun set-base) | Yes (read + write wired) |
| 3 | `WillowGame.AmmoResourceUpgradeAttributeValueResolver` | **Yes** (decoded below) | **Yes** (always returns `true` no-op!) | **Yes** (decoded below) | No (unregistered) |
| 4 | `WillowGame.BadassAttributeValueResolver` | `false` (refuse stub) | `false` (refuse stub) | **Yes** (decoded below) | Yes (read only; write `NotPorted`) |
| 5 | `WillowGame.CurrencyAttributeValueResolver` | **Yes** (decoded below) | `false` (refuse stub) | **Yes** (decoded below) | Yes (read only; write previously assumed `false`) |
| 6 | `WillowGame.ShopTimerRateValueResolver` | **Yes** (decoded below) | **Yes** (decoded below) | `false` (refuse stub) | No (unregistered) |

### 2.2 Behavioral contracts for the 4 additional writable subclasses (UNVERIFIED in game)

#### 1. `WillowGame.AmmoResourceUpgradeAttributeValueResolver` (`AssociatedResource`, `AmmoResourceUpgradesArrayIndex`)

- **Inputs:** `Context`, `Modifier` (for add/remove) or `BaseValue` (for set-base), `bSuppressNotify`, and resolver
  properties `AssociatedResource` and `AmmoResourceUpgradesArrayIndex`.
- **Observable results:**
  - **`AddAttributeModifier(Context, Modifier, bSuppressNotify)`:** Returns `false` if `Context` is not a
    `WillowPlayerController`, `AmmoResourceUpgradesArrayIndex` is outside `0..=7`, `Modifier` is `None`, or
    `Modifier.Type` is neither `MT_PreAdd` (`1`) nor `MT_PostAdd` (`2`) (`MT_Scale` (`0`) returns `false`). Otherwise
    returns `true`.
  - **`RemoveAttributeModifier(Context, Modifier, bSuppressNotify)`:** Unconditionally returns **`true`** (permanent
    upgrade; exact no-op).
  - **`SetAttributeBaseValue(Context, BaseValue, bSuppressNotify)`:** Returns `false` if `Context` is not a
    `WillowPlayerController` or `AmmoResourceUpgradesArrayIndex` is outside `0..=7`; otherwise returns `true`.
- **Side effects and observable ordering constraints:**
  - On a successful `AddAttributeModifier`, increments
    `WillowPlayerController.AmmoResourceUpgrades[AmmoResourceUpgradesArrayIndex]` by `floor(Modifier.Value + 0.5)`
    (nearest integer, half-up), marks `WillowPlayerController.bNetDirty = true`, and then resolves
    `IResourcePoolProvider` on `Context` for `this.AssociatedResource`; if a live pool is found, invokes script
    `ResourcePool.CalculateBaseValues(true)`.
  - On a successful `SetAttributeBaseValue`, writes `floor(BaseValue + 0.5)` directly into
    `WillowPlayerController.AmmoResourceUpgrades[AmmoResourceUpgradesArrayIndex]`, marks `bNetDirty = true`, and then
    invokes script `ResourcePool.CalculateBaseValues(true)` on the `AssociatedResource` pool if present.
  - `RemoveAttributeModifier` produces zero state changes.
  - **Host boundary in `ow-attr`:** Until `WillowPlayerController` ammo-upgrade storage and `CalculateBaseValues`
    dispatch are wired into `ow-attr`, `Add` / `SetBase` refuse `NotPorted` (never `NotRead`); `Remove` is an exact
    no-op returning `true`.

#### 2. `WillowGame.CurrencyAttributeValueResolver` (`FormOfCurrency` byte `ECurrencyType`)

*(Correction to `NATIVE_ATTRIBUTES.md` section 6 / `NATIVE_ATTR_RESOLVERS.md`: `CurrencyAttributeValueResolver` is NOT
read-only; it overrides both `AddAttributeModifier` and `SetAttributeBaseValue`, while `RemoveAttributeModifier` uses
the refuse stub returning `false`.)*

- **Inputs:** `Context`, `Modifier` (for add/remove) or `BaseValue` (for set-base), `bSuppressNotify`, and resolver
  property `FormOfCurrency`.
- **Observable results:**
  - **`AddAttributeModifier(Context, Modifier, bSuppressNotify)`:** Returns `false` if `Context` is not a
    `WillowPlayerReplicationInfo`; otherwise returns `true`.
  - **`RemoveAttributeModifier`:** Always returns `false` (refuse stub).
  - **`SetAttributeBaseValue(Context, BaseValue, bSuppressNotify)`:** Returns `false` if `Context` is not a
    `WillowPlayerReplicationInfo`; otherwise returns `true`.
- **Side effects and observable ordering constraints:**
  - On a successful `AddAttributeModifier`, reads the current integer amount via
    `PRI.GetCurrencyOnHand(FormOfCurrency)`, updates it when `Modifier != None` (`MT_Scale` (`0`) scales the current
    amount as single-precision float by `Modifier.Value` and truncates toward zero; `MT_PreAdd` (`1`) and `MT_PostAdd`
    (`2`) add `Modifier.Value` in single-precision float and truncate toward zero; any other modifier type leaves the
    amount unchanged), and writes the result via `PRI.SetCurrencyOnHand(FormOfCurrency, cur)`.
  - On a successful `SetAttributeBaseValue`, writes `BaseValue` truncated toward zero via
    `PRI.SetCurrencyOnHand(FormOfCurrency, trunc_i32(BaseValue))`.
  - `RemoveAttributeModifier` produces zero state changes.
  - **Host boundary in `ow-attr`:** `Add` / `SetBase` refuse `NotPorted` (never `NotRead`) until
    `WillowPlayerReplicationInfo` currency setters are wired into `ow-attr`; `Remove` returns `false`.

#### 3. `WillowGame.ShopTimerRateValueResolver` (no script fields)

- **Inputs:** `Context`, `Modifier`, `bSuppressNotify`, and the world's `GameInfo`.
- **Observable results:**
  - **`AddAttributeModifier(Context, Modifier, bSuppressNotify)`:** Returns `false` if the world's `GameInfo` is absent
    or not a `WillowGameInfo`; otherwise returns **`true`** regardless of the inner `AddModifier` return value.
  - **`RemoveAttributeModifier(Context, Modifier, bSuppressNotify)`:** Returns `false` if `WillowGameInfo` is absent;
    otherwise returns **`true`** regardless of the inner `RemoveModifier` return value.
  - **`SetAttributeBaseValue`:** Always returns `false` (refuse stub).
- **Side effects and observable ordering constraints:**
  - When `WillowGameInfo` is present, `AddAttributeModifier` invokes
    `WillowGameInfo.AddModifier(Modifier, 'ShopTimerRate', bSuppressNotify)` and `RemoveAttributeModifier` invokes
    `WillowGameInfo.RemoveModifier(Modifier, 'ShopTimerRate', bSuppressNotify)`.
  - `SetAttributeBaseValue` produces zero state changes.
  - **Host boundary in `ow-attr`:** `Add` / `Remove` can either delegate directly through `cx.world.game_info()` to the
    storage `add_modifier_by_name` / `remove_modifier_by_name` helpers for `'ShopTimerRate'` or refuse `NotPorted` until
    wired (never `NotRead`); `SetBase` returns `false`.

#### 4. `WillowGame.BadassAttributeValueResolver`

- **Inputs:** `Context`, `Modifier` / `BaseValue`, `bSuppressNotify`, and the resolver's reward index.
- **Observable results:**
  - **`AddAttributeModifier` / `RemoveAttributeModifier`:** Both return `false` (refuse stub).
  - **`SetAttributeBaseValue(Context, BaseValue, bSuppressNotify)`:** Returns `true` when `Context` is a
    `WillowPlayerController` and the resolved reward index is not `-1`; otherwise returns `false`. (Confirms
    `NATIVE_ATTRIBUTES.md` section 6.)
- **Side effects and observable ordering constraints:**
  - On a successful `SetAttributeBaseValue`, updates the controller's badass-reward rank for the resolved index with
    `trunc_i32(BaseValue + 0.5)`.
  - `AddAttributeModifier` and `RemoveAttributeModifier` produce zero state changes.
  - **Host boundary in `ow-attr`:** `SetBase` refuses `NotPorted` (never `NotRead`) until the player profile / badass
    subsystem is wired; `Add` / `Remove` return `false`.

### 2.3 Impact on `effects.rs` and `add_native.rs` step 7 (A3)

- Because **every** concrete `AttributeValueResolver` class in the game is now classified for writes:
  - In `add_native.rs` (`L126`), `AddAttributeModifier` only ever writes through 5 classes (`ObjectProperty`, `Noun`,
    `AmmoResourceUpgrade`, `Currency`, `ShopTimerRate`). The other 29 concrete classes—including all 12 unregistered
    read-only classes and `Badass`—always return `false` for `AddAttributeModifier`!
  - In `effects.rs` (`storage_at` `L56`, `check_modifier_chain` `L81`), write operations (`add_modifier`,
    `remove_modifier`, `set_base`, `check_modifier_chain`) never need to refuse `NotRead` on any of the 34 concrete
    cooked `AttributeValueResolver` subclasses: the 28 read-only classes answer `None` (`NotWritable`), and any unwired
    write method among the 4 newly decoded writable classes (`AmmoResourceUpgrade`, `Currency`, `ShopTimerRate`, `Badass`)
    answers `NotPorted`!
- **`AttributeEffect.ApplyAttributeEffects` and `RemoveAttributeEffects` (`Engine.upk` script verification):**
  - Script inspection via `research/script_disasm.py` confirms both are 100% pure UnrealScript with zero hidden native code.
  - `ApplyAttributeEffects` iterates `InAttributeEffects`, allocates `New(ContextSource) Core.AttributeModifier`, sets
    `Modifier.Type` and `Modifier.Value = EvaluateInitializationData(BaseModifierValue, ContextSource, Override)`, copies
    `Attribute = InData.AttributeToModify`, tries `Attribute.ResolveContext(Override)` (when override != `None`) then
    `Attribute.ResolveContext(ContextSource)` (when context == `None`), and if `Context != None` and
    `Attribute.AddAttributeModifier(Context, Modifier)` returns `true`, appends the record to `OutModifiers`.
  - `RemoveAttributeEffects` iterates `EffectModifiers`, calls `Attribute.RemoveAttributeModifier(Context, Modifier)` for
    every entry with `Context != None` (ignoring return values), and sets `EffectModifiers.Length = 0`.
  - Both match `crates/ow-attr/src/effects.rs`'s `apply_with` / `remove_effects` loops completely.

---

## 3. Zero lazy loads in `AttributeDefinitionBase.AddAttributeModifier` (AN1–AN3, AN5)

**UNVERIFIED in the running game (high confidence from direct executable inspection).**

Inspection of `AttributeDefinitionBase.AddAttributeModifier`, `ObjectPropertyAttributeValueResolver.AddAttributeModifier`,
and `NounAttributeValueResolver.AddAttributeModifier` confirms:

1. **Zero lazy package loads:** none of these routines ever calls `LoadObject`, `FindObject`, or package loading.
   `attr`, `context`, every `ValueResolverChain` entry, and any definition referenced by a missing noun entry's
   `DefaultValue` (`InitializationDefinition`, `BaseValueAttribute`) are read directly as live resident pointers in
   memory.
2. **Exact residency reclassification:**
   - **AN1 (`add_native.rs:69` via `L89`):** unloaded definition handle `attr` -> reclassify `unloaded` (`L69`) from
     `NotRead` to `NotPorted`.
   - **AN2 (`add_native.rs:69` via `L92`):** unloaded context handle `context` -> reclassify from `NotRead` to
     `NotPorted`.
   - **AN3 (`add_native.rs:69` via `L122`):** unloaded value resolver handle `r` -> reclassify from `NotRead` to
     `NotPorted`.
   - **AN5 (`add_native.rs:130` -> `eval.rs:211` `load_free_refusal`):** unloaded handle encountered inside `load_free`
     during `check_modifier_chain` -> reclassify `load_free_refusal` (`eval.rs:211`) from `NotRead` to `NotPorted`.
   - Keep the exact write-free, load-free, RNG-free preflight ordering (`A1`, `A0`, chain shape, `A2`, `A3`, load-free
     `probe_storage`, write) and terminal `after_partial_writes` wrapping intact.

---

## 4. Unit-test impact for the implementer lane

1. **`crates/ow-attr/src/effects.rs`:**
   - `TestSteps.value` (`L874`) and its assertion (`L1570`): switch synthetic refusal from `NotRead` to `NotPorted`
     while preserving the exact rollback/free assertions.
   - `a_skill_grade_change_flags_the_refresh_and_other_owners_are_not_read` (`L1297`, `L1322`): update once `storage.rs`
     implements `WillowWeapon.ClipSize` and retires `NotRead` from `Notified`.
   - `the_chain_answers_by_its_last_resolver_without_rollback` (`L1365`), `an_error_mid_apply...` (`L1598`), and
     `remove_effects_tries_every_record_and_returns_the_first_error` (`L1661`): update unregistered-resolver error tests
     to expect `NotPorted` (for an unwired writable resolver or synthetic `NotPorted` fixture) and add tests verifying
     that read-only subclasses (such as `ReadOnlyObjectPropertyAttributeValueResolver`) answer `NotWritable` (`false`)
     on `add_modifier`, `remove_modifier`, and `set_base`.
2. **`crates/ow-attr/src/value_resolvers/noun_tests.rs` (`L1161`) and
   `crates/ow-inventory/src/equip/add_modifier_tests.rs` (`L207-301`):**
   - `add_modifier_tests.rs` (`L210`, `L246-301`): update `not_read` helper for A1, A0, A2, and unloaded-default probe
     refusals to assert `NotPorted` (keeping all `UNLOADED` text checks, zero-write/zero-load/zero-draw counter checks,
     and still-unloaded handle checks intact).
   - `noun_tests.rs:1150-1165`: update A3 test (`the_shared_add_refuses_an_unregistered_resolver_class_before_writing`)
     to assert `NotPorted` for an unwired writable resolver (and add a test verifying an unregistered read-only cooked
     subclass returns `false` with zero writes).

---

## 5. Live bl-sdk confirmation checks (not yet run)

1. **`CurrencyAttributeValueResolver` writes:** apply a `MT_PreAdd` `+100` modifier through a currency attribute
   definition onto a live `WillowPlayerReplicationInfo` and verify `GetCurrencyOnHand` increases by `100` and
   `AddAttributeModifier` returns `true`, while `RemoveAttributeModifier` returns `false` leaving currency unchanged.
2. **`AmmoResourceUpgradeAttributeValueResolver` writes:** apply a `MT_PostAdd` `+1` modifier through an ammo-upgrade
   attribute onto a live `WillowPlayerController` and verify `AmmoResourceUpgrades[idx]` increments by `1`,
   `CalculateBaseValues(true)` refreshes the ammo pool, and `RemoveAttributeModifier` returns `true` without decrementing
   the upgrade count.
3. **`ShopTimerRateValueResolver` writes:** apply a `MT_Scale` modifier through a `ShopTimerRateValueResolver`
   attribute and verify `WillowGameInfo.ShopTimerRate` updates and triggers `WillowGameInfo.OnAttributeValueChanged`.
4. **Read-only subclasses:** call `AddAttributeModifier`, `RemoveAttributeModifier`, and `SetAttributeBaseValue` on a
   definition backed by `ReadOnlyObjectPropertyAttributeValueResolver` and confirm all three return `false` with no
   change.
