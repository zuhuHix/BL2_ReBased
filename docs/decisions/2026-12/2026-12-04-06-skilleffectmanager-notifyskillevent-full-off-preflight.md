## 2026-12-04: SkillEffectManager.NotifySkillEvent full Off preflight

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-NOTIFY-SKILL-EVENT-OFF, branched from
`origin/fix/rust-combat-add-modifier-prot-timer` (`2ee228e7`). Clean room: implemented from
`docs/verification/NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md` (#823) section 5 alone; this lane did not read the
executable, `local/analysis/`, Ghidra or REA output. No session was run. Every rule is UNVERIFIED in the running game.
Off only; Reference unchanged. `WorldInfo.ControllerList` join (sections 2 to 4 of #823) is not touched here.

- **What was decided**, in `ow-combat` (`skill_event.rs`, wired from `links5_13_14::register` in place of the earlier
  refusal stub):
  - **Binding:** `WillowGame.SkillEffectManager.NotifySkillEvent` bound keep-existing in `ParityMode::Off` (Reference
    binds nothing).
  - **Write-free, load-free, RNG-free preflight** (every refusal and script error happens before any write, so
    `bAllowSkillActivation` stays unchanged and no refusal carries the partial-writes prefix):
    - receiver (`this`) must be present (`VmError::Script`) and resident (`NotRead`, never loaded);
    - argument 0 (`EventType`) must be `Value::Byte`, argument 1 (`EventInstigator`) `Value::Object` or `Value::None`,
      and optional argument 4 (`Pipeline`) omitted (`arg_count <= 4` or `!c.has(4)`), `Value::None`, `Value::Object(None)`
      (no damage data), or `Value::Object(Some(_))` (damage data), else `VmError::Script`;
    - `bAllowSkillActivation` declared as a scalar bool (`array_dim == 1`, `PropKind::Bool`) with a stored
      `Value::Bool` slot and dry-run writable via `Heap::check_write_in`;
    - `ActiveSkills` declared as a dynamic array of objects (`array_dim == 1`, `PropKind::Array(PropKind::Object)`)
      with a stored `Value::Array` of `Value::Object(Some(_))` (`Value::Object(None)` or any non-object element is
      `VmError::Script`); each entry must be resident (`NotRead`, `SKILL_NOT_LOADED`, never loaded) and declare scalar
      `SkillInstigator` and `Definition` object slots with stored `Value::Object` values;
    - `DeferredSkillActivationList` declared as a dynamic array of structs (`array_dim == 1`,
      `PropKind::Array(PropKind::Struct(ty))`) with a stored `Value::Array` whose elements are `Value::Struct` of the
      declared struct type `ty` (else `VmError::Script`);
    - any matching skill (`SkillInstigator == EventInstigator`, including both `None`, and `Definition.is_some()`):
      non-None `Pipeline` -> typed `NotRead` (`DAMAGE_DATA_WRITE`); unread event (`10, 11, 14, 17..=22, 27..=29,
      31..=33, 35, 36, 40..=42`) -> typed `NotRead` naming the event; read/no-handler event (`0..=9, 12, 13, 15, 16,
      23..=26, 30, 34, 37..=39, 43..=255`) with no damage data -> typed `NotPorted` (`SKILL_HANDLER`);
    - non-empty `DeferredSkillActivationList` -> typed `NotPorted` (`DEFERRED_ACTIVATIONS`).
  - **Supported path** (no matching skill and empty `DeferredSkillActivationList`): writes
    `bAllowSkillActivation = true` and returns `Value::None`.
- **Tests** (`skill_event_tests.rs`, 5 synthetic tests covering section 7 tests 1 to 6 on invented classes):
  empty and non-matching skills setting `bAllowSkillActivation = true`, matching skills across event 37 / no-handler
  events / unread events / `Pipeline` variants / `None` instigator, non-empty `DeferredSkillActivationList`, malformed
  declarations / corrupted stored slots / wrong struct type / `None` in `ActiveSkills` / bad arguments / missing
  receiver / unloaded manager and active skill, and Reference binding nothing.
- **Verified:** synthetic unit tests and workspace gates. **Not verified:** everything in the running game.
- **Sensitive files:** none.
- **Review r1 (#828):** rebased onto `origin/main` (`8bda5b94f`, dropping already-landed `#825` commits so the diff
  spans only `#828`'s files); validated `DeferredSkillActivationList`'s declared element struct type as
  `DeferredSkillActivationData` even when empty; required `c.has(0)` and `c.has(1)` so omitting `EventInstigator`
  fails instead of acting as explicit `None`; moved events 30, 34, 38, and 39 from `NotRead` to `NotPorted` per
  `docs/verification/NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md` section 5.2. Reference remains unchanged; every rule
  stays UNVERIFIED in the running game.
- **Review r2 (#828):** matched `DeferredSkillActivationList`'s declared `StructId` against the canonical `StructId`
  resolved via `ClassTable::struct_by_path("WillowGame.SkillEffectManager.DeferredSkillActivationData")` (rejecting
  same-name foreign `Test.DeferredSkillActivationData` while accepting `:` / case-equivalent canonical paths), and
  aligned the `skill_event.rs` module doc and decision prose so events 30, 34, 38, and 39 are listed under `NotPorted`.
  Reference remains unchanged; every rule stays UNVERIFIED in the running game.
