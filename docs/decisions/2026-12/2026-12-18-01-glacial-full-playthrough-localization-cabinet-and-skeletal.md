## 2026-12-18: Glacial_P full-playthrough parity — runtime localization, synthesized InteractiveObjectDefinition props, and 3D skeletal loot containers

AI-assisted (Antigravity / Gemini 4 Neon).

## Context

After landing the HUD bootup, `FStaticMeshElement.EnableCollision`, and Glacial intro choreography fixes, playtesting
`Glacial_P` and inspecting `Glacial_P.upk`, `Glacial_Dynamic.upk`, `Startup.upk`, and `WillowGame/Localization/INT/`
identified three remaining gaps blocking a full, authentic playthrough of the first map:

1. **Missing 3D interactive-object props (`Ep1_WeaponLocker` gun cabinet, `GenericButton` breaker switch, `Bank_Igloo` vault):**
   Placed `WillowGame.WillowInteractiveObject` actors in `Glacial_Dynamic.upk` do not own direct `StaticMeshComponent`
   children under `TheWorld.PersistentLevel`. Instead, their static meshes live as subobjects inside their referenced
   `InteractiveObjectDefinition` (for example `MedicalCabinet_02`, `MedicalCabinetDoorL_03`, `MedicalCabinetDoorR_03`,
   `AutoJunkPile`, `Button`, `ButtonRed`, and `Vault`), which `Scene::load` did not walk. As a result, Claptrap's gun
   cabinet and power breaker switch were invisible in the 3D scene.
2. **Invisible skeletal loot containers (`PopulationOpportunityPoint`):**
   `Glacial_P.upk` and `Glacial_Dynamic.upk` place 66+ lootable container points referencing 14 cooked skeletal lootable
   archetypes (`Skel_BullymongPile`, `Skel_CardboardBox`, `Skel_CashBox`, `Skel_DahlChest_Ammo`, `Skel_Dumpster`,
   `Skel_HyperionAmmoLocker`, `Skel_HyperionChest`, `Skel_Hyperion_Misc2`, `Skel_HyperionMiscLocker`, `Skel_Mailbox`,
   `Skel_StorageLocker`, `Skel_StrongBox`, `Skel_Toilet`, `Skel_TreasureChest`) with `Anim_Lootables` `Open` animations.
   `PlayWorld` updated `Snapshot::loot_container_updates`, but `PlayDrawer` never decoded or drew those skeletal meshes,
   and `spawn_container_loot_drops` fell back to synthetic weapon names when the player started unarmed instead of
   drawing from the pre-rolled `Startup.upk` weapon pool.
3. **Stand-in text instead of installed game localization & missing live subtitles:**
   `EarlyCampaignController` emitted clean-room stand-in captions and objective labels rather than reading the user's
   installed `WillowGame/Localization/INT/Ake_VO_*.int` subtitles, `Startup.upk` `MissionDefinition` /
   `MissionObjectiveDefinition` text (`M_Ep1_Champion`, `M_Ep2_Henchman`), map `InteractionIconDefinition` prompts
   (`Icon_Ep2_OpenLocker`, `Icon_DefaultOpen`, `Icon_DefaultUse`), `MissionItemDefinition` names (`ID_ClaptrapsEye`),
   and `WorldDiscoveryArea` triggers (`WorldDiscoveryArea_1`, `WorldDiscoveryArea_3`). Furthermore, `PlayWorld` did not
   mirror `story_dialog_requests` into `Snapshot::dialog_subtitle`, and `PlayDrawer` gated `rects_dialog_subtitle`
   behind `!bl2_hud_ready` even though `UI_HUD/HUD.swf` contains no subtitle widget (in Borderlands 2, UE3 renders
   subtitles on the viewport canvas above the HUD).

## Decision

1. **Runtime game-text localization catalog (`crates/ow-assets/src/localization.rs`, `crates/ow-host/src/early_campaign.rs`, `crates/ow-host/src/main.rs`):**
   - Add `IntFile`, `SubtitleCatalog` (with UTF-16-LE/BE/UTF-8 decoding, BL2 inline markup stripping, and
     `_live_`/`_echox_`/`_echo_` delivery-tag fallback), `MissionTextCatalog`, `MapTextCatalog`, and `GameTextCatalog`.
   - Load `GameTextCatalog::load_for_map` at runtime on the Phase 2 startup worker from the player's own installed
     Borderlands 2 `.int` and `.upk` files; zero game-derived text is stored in the repository.
   - Hydrate `EarlyCampaignController` subtitles, Chapter 1 mission titles/objectives (`M_Ep1_Champion` ->
     `M_Ep2_Henchman`), `[E]` prompts (`Icon_Ep2_OpenLocker`, `Icon_DefaultUse`), `ID_ClaptrapsEye`, 2D XY
     `WorldDiscoveryArea` triggers, and Knuckle Dragger's titlecard SFX (`Ak_Play_Cin_Titlecard_Knuckledragger`).
   - Mirror `story_dialog_requests` into `PlayWorld::set_dialog_subtitle`, allow up to 3 wrapped subtitle lines in
     `rects_dialog_subtitle`, and render subtitles above native `HUD.swf` whenever no modal menu is open.
2. **Opt-in `WillowInteractiveObject` `InteractiveObjectDefinition` static-mesh synthesis & animated cabinet doors (`crates/ow-assets/src/scene.rs`, `crates/ow-assets/src/movement/sanctuary.rs`, `crates/ow-assets/src/movement/level.rs`, `crates/ow-host/src/lightmap.rs`, `crates/ow-host/src/play.rs`):**
   - Add opt-in `Scene::synthesize_interactive_object_definition_placements(&mut defs, &mut space)` invoked only from
     `sanctuary::load_for_play_at` (leaving `Scene::load_at` and `--walk` bit-identical). It resolves placed
     `WillowGame.WillowInteractiveObject` actors without direct `StaticMeshComponent`s, walks their
     `InteractiveObjectDefinition` subobjects, deduplicates multi-state subobjects to their closed/default pose, composes
     local component transforms onto the actor world pose, and emits synthetic negative-export `ExportKey` placements
     guarded in `movement/level.rs` and `lightmap.rs`.
   - Extract `MedicalCabinetDoorL_03` (`-24300` uu) and `MedicalCabinetDoorR_03` (`+24151` uu) as `CabinetDoorSlot`s and
     swing both 3D cabinet doors open smoothly via `DoorTransformUpdate` when `Ep1_WeaponLocker` is searched.
3. **Pooled GPU-skinned 3D skeletal loot container renderer & real rolled chest/boss loot (`crates/ow-host/src/interact.rs`, `crates/ow-host/src/loot_meshes.rs`, `crates/ow-host/src/loot.rs`, `crates/ow-host/src/play/drawer.rs`, `crates/ow-host/src/play.rs`):**
   - Add `LootContainerMeshHint` covering all 14 Glacial skeletal lootable archetypes and preserve exact per-container
     mesh hints via `extract_map_loot_container_registry_from_packages` (excluding story interactive objects
     `Ep1_WeaponLocker`, `Bank_Igloo`, and `ClaptrapsSecretStash_Igloo` from generic WD2 containers).
   - Add `LootContainerMeshLayer` and non-blocking `LootContainerMeshLoadHandle` reusing `SkinnedSharedPipelines`,
     decoding each archetype's cooked `SkeletalMesh`, diffuse textures, and `Anim_Lootables` `Open` `AnimSequence`, and
     drawing up to 64 nearby containers per frame inside `PlayDrawer::draw_world`.
   - Prioritize early-campaign story interactables over generic adjacent WD2 containers, add `LootWorldState::pick_pooled_weapon`
     so WD2 weapon chests and boss drops spawn authentic `Startup.upk`-rolled weapons even from an unarmed start, and
     add celebratory boss loot fountains (weapon + ammo + cash + health).

## Verification status

- **Verified against local installed Borderlands 2 packages (read-only) & live Vulkan 1280x720 captures:**
  - `ow-assets` `real_install_loads_glacial_localization_subtitles_missions_prompts_and_areas`: 1,891 subtitles, 133
    missions, 22 map prompts, 2 `WorldDiscoveryArea` volumes, 2 mission items, and 15 station names loaded cleanly.
  - `ow-assets` `real_install_glacial_synthesizes_cabinet_button_bank_and_stash`: 7 synthesized interactive-object
    placements on `Glacial_P` (`MedicalCabinet_02`, `MedicalCabinetDoorL_03`, `MedicalCabinetDoorR_03`, `AutoJunkPile`,
    `Button`, `ButtonRed`, `Vault`) plus direct `ClapStash`.
  - `ow-host` `real_install_loads_glacial_loot_container_skeletal_meshes_and_open_clips`: 14/14 Glacial skeletal loot
    container templates decoded with diffuse textures and `Open` `AnimSequence` clips.
  - `ow-host` `real_install_glacial_full_playthrough_cabinet_loot_and_localization`: full Chapter 1 progression chain
    (spawn -> Claptrap -> Gun Cabinet -> Power Switch -> Knuckle Dragger -> Claptrap's Eye -> Southern Shelf portal)
    verified with 66 extracted loot containers and 2 swinging cabinet door slots.
  - Live 1280x720 Vulkan screenshots visually inspected: Windshear Waste opening with verbatim `.int` subtitle,
    Claptrap's Place `WorldDiscoveryArea` + closed 3D gun cabinet (`[E] SEARCH CABINET`), opened 3D gun cabinet with
    both doors swung open + `AutoJunkPile` + Dahl Basic Repeater equipped + `p1.init` `"weapon"` + 3-line verbatim
    subtitle, and closed/opened 3D skeletal Hyperion red weapon chest animating open with purple/orange beams and a
    `Startup.upk`-rolled weapon card.
- **UNVERIFIED in live `Borderlands2.exe`:** Exact live-game `WorldDiscoveryArea` radius fallback when `WorldAreaRadius`
  is absent, exact cabinet door swing duration (`0.55s`), exact boss loot fountain drop table counts, and exact
  subtitle bar styling/placement compared frame-for-frame against `Borderlands2.exe`.
