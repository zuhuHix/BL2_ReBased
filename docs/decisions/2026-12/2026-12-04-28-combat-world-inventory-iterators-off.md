## 2026-12-04: Wire InventoryManager.InventoryActors and ItemActors into the Off combat world

AI-assisted (Antigravity / Gemini 4 Neon). Lane IMPL-COMBAT-INVENTORY-ITERATORS, branched from `origin/main`
(`418bc9673`). Clean room: wires the already-ported `ow_inventory::manager::register_iterators` (implemented from
`docs/verification/NATIVE_INVENTORY_ACTORS.md` and `NATIVE_WEAPON_RULES.md`) into `ow-cli`'s Off combat world; this
lane did not read the executable, `local/analysis/`, Ghidra, or REA output. No real-game session was run. Every rule
remains UNVERIFIED in the running game. Off only; `ParityMode::Reference` is completely unchanged.

- **Context.** On slice links 3 (`kill_enemy`) and 5 (`loot_drop_on_kill`), death/loot scripts iterate
  `Engine.InventoryManager.InventoryActors(class,object,bool)`, which was already implemented in `ow-inventory`
  (`ow_inventory::manager::register_iterators`) and bound by `ow_inventory::manager::Pack`, but not yet wired into
  `ow-cli`'s Off combat world (`crates/ow-cli/src/cmd/combat.rs`).
- **What was decided:**
  - In `crates/ow-cli/src/cmd/combat.rs` (`world`, inside `if mode == ParityMode::Off`): added
    `ow_inventory::manager::register_iterators(&mut world.vm)?;` alongside
    `ow_inventory::attach_mesh::bind_engine_attach(&mut world.vm)?;`.
  - In `crates/ow-inventory/src/manager.rs` and `crates/ow-inventory/src/manager/inventory_actors.rs`: added
    per-iterator marker services (`ItemActorsBound` and `InventoryActorsBound`, matching `attach_mesh.rs`'s
    `EngineAttachBound` pattern) so calling `register_iterators` in `combat::world()` and again via
    `ow_inventory::manager::Pack` succeeds without duplicate-iterator errors, while any external duplicate binding of
    either key still raises `VmError::Registration`.
  - `ParityMode::Reference` remains untouched (returns `Ok(())` without registering iterators or markers).
- **Tests:**
  - `crates/ow-cli/src/cmd/combat/tests.rs` (`combat_world_binds_inventory_iterators_in_off_only`): synthetic packages
    confirming `Engine.InventoryManager.InventoryActors` and `WillowGame.WillowInventoryManager.ItemActors` are bound
    in `ParityMode::Off`, stay unbound in `ParityMode::Reference`, and tolerate repeat registration.
  - `crates/ow-cli/src/cmd/combat/pack_wiring_tests.rs`: declared both iterators in the synthetic `Engine.upk` and
    `WillowGame.upk` so the combined combat-world + inventory-pack + action-skill-pack registration test exercises
    both iterators with zero duplicate registrations and zero native shadows.
- **Verified:** synthetic unit tests and workspace gates. **Not verified:** everything in the running game.
- **Sensitive files:** none.
