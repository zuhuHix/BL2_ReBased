## 2026-12-19: Blitz Wave 3 — Boss Mechanics, Ch3 Power Core Story, SouthernShelf Door Fixes, Material Fresnel, Menumap Polish, ECHO UI, Shared Skinned LOD, Parallel Lightmaps & E2E Suites

AI-assisted (Antigravity / Gemini 4 Neon & Gemini Helium)

## Context

Following Blitz Wave 2 (`aba01edde`), 14 additional disjoint XHigh subsystem lanes from the 50-flaw showcase audit completed independently across campaign boss/story progression, deployed action-skill visuals, material shading, Menumap podium presentation, alive combat screen feedback, cross-map arrival/Kismet routing, ECHO menus, skinned GPU resource sharing, parallel lightmap/sublevel loading, camera/A* navigation polish, and automated E2E/parity suites. Additionally, the new real-install `SouthernShelf_P` E2E bot (`WE-6`) caught three cooked door-binding gaps on `SouthernShelf_P` (`CorrugatedGateHoles` Liar's Berg barrier offset from fuse box, `CorrugatedGateMed` Boom & Bewm gate radius, and `PanelHousePlatform` Captain Flynt ship elevator discovery).

## Decision

Land Blitz Wave 3 across 14 disjoint lanes (`WB-9`, `WC-2`, `WC-7`, `WC-10`, `WD-5`, `WD-9`, `WD-10`, `WD-11`, `WE-2`, `WE-5`, `WE-6`, `WE-8`, `WE-10`, `WE-11`) plus central integration glue (`render.rs`, `play.rs`, `doors.rs`, `early_campaign.rs`) with zero new crate dependencies and zero edits to `ow-container`, `ow-package`, `Cargo.toml`, or `THIRD_PARTY.md`:

- **Boss mechanics, Chapter 3 story, cooked Wwise VO & real `SouthernShelf_P` door fixes (`WB-9`, `doors.rs`, `early_campaign.rs`)**:
  - Add Knuckle Dragger roar/leap-slam/boulder/frenzy phases, Boom & Bewm Big Bertha mount/dismount + cluster flanker phases, Captain Flynt fire-immune flame cloak + critical headshot bonus, Chapter 3 (`Ice_P`) Corporal Reiss / Power Core / Sanctuary outer gate beat chain, and deduplicated cooked Wwise `AkEvent` VO triggers across Ch2/Ch3/Sanctuary (`early_campaign.rs`).
  - Fix cooked `SouthernShelf_P` door binding diagnosed by `southern_shelf_e2e`: recognize `PanelHousePlatform` as Captain Flynt's vertical ship elevator (`doors.rs`), widen `DOOR_TAG_BOOM_BEWM_GATE` to `6,000 uu` for visible `CorrugatedGateMed`, and add a Hammerlock-neighborhood fallback (`4,000 uu`) for `CorrugatedGateHoles` when no barrier sits beside `MO_Ep2_FuseBox` (`early_campaign.rs`).
- **Materials, Fresnel glass/water/ice, Menumap podium & 3D skill/inspect visuals (`WC-7`, `WC-10`, `WC-2`, `render.rs`)**:
  - Broaden multi-hop MIC diffuse chains with cycle protection, suppress untextured bright peach/pink/white fallback slabs with grounded surface tints, classify translucent glass/water Fresnel and non-FrozenLake ice sheen flags (`material.rs`), and wire `material_shader_flags_for_slot` + grazing Fresnel shading into `render.rs`.
  - Add multi-slot hero podium materials, held-weapon socket transforms, automatic grounded `PodiumContactShadowPass`, and smooth `MenumapCameraRig` dolly transitions (`play/rerez_maya.rs`).
  - Add multi-part 3D deployed action-skill descriptors (Sabre Turret, Zer0 Decoy, Deathtrap, Off-Hand Gunzerk, Buzz Axe) and 7-tier rarity-lit `InspectOrbitController` (`gear_visuals.rs`, `inventory_scene.rs`).
- **Alive combat feedback, cross-map arrival/Kismet, ECHO UI & camera/A* nav (`WD-5`, `WD-9`, `WD-10`, `WD-11`, `WE-8`, `play.rs`)**:
  - Add low-HP crimson heartbeat pulse, shield-break electric-cyan flash, elemental screen vignettes, BL2 Health Gate sliver/invulnerability helpers, and self-damage scaling (`down.rs`), wired into `PlayWorld` (`play.rs`).
  - Add bidirectional cross-map arrival spawn tag matching, proximity Fast Travel station discovery, and Kismet anchor rebuild + extended commands (`fast_travel_station.rs`, `story_kismet.rs`).
  - Add unified Mission Log switching, live BAR/Challenges token redemption, atomic Sanctuary Bank Vault & Claptrap's Secret Stash, tactical map zoom/pan clamping (`missions_movie.rs`, `challenges_movie.rs`, `inventory.rs`, `map_movie.rs`), and Skills tier-lock/respec + Inventory sort/marks + Fast Travel status badges with zero idle AVM1 churn (`skills_movie.rs`, `inventory_movie.rs`, `status_tabs.rs`, `fast_travel_movie.rs`).
  - Add landing camera dip, sprint FOV kick, bounded damage flinch, smooth ADS FOV damping, and bounded deterministic A* / wall-clearance patrol steering (`camera.rs`, `movement.rs`, `nav.rs`).
- **Skinned GPU sharing/LOD, parallel lightmaps/sublevels & E2E parity suites (`WE-2`, `WE-5`, `WE-6`, `WE-10`, `WE-11`)**:
  - Add shared `Arc<SkinnedTemplateGpu>` with copy-on-write material overrides, per-instance frustum culling, distance skinning cadence LOD, and single-pass batched compute skinning (`anim/gpu.rs`).
  - Parallelize `SceneLighting::read`, deduplicated lightmap texture decoding, `matinee_bound` scanning, and streaming sublevel pre-warming with zero-copy `Arc<Package>` sharing (`lightmap.rs`, `world.rs`).
  - Add automated synthetic + real-install `SouthernShelf_P` Ch2 E2E bot (`tests/southern_shelf_e2e.rs`), 6-family × 8-manufacturer runtime weapon parity suite (`tests/all_weapons_runtime_parity.rs`), and full `OWSV`/`.sav` roundtrip + fuzz + corruption-guard E2E suite (`tests/save_reload_roundtrip_e2e.rs`).

## Verification Status (`AGENTS.md` Rule 7)

- **Verified against local game data / automated suites**: `ctest`, `tools/verify_packages.py` (9/9 core packages, 3,339/3,339 class bodies exact), `cargo build --workspace`, `cargo test --workspace`, `crate_edges_test.py`, `decisions_index.py --check --baseline origin/main`, `leak_gate.py`, `glacial_full_playthrough_e2e` (22/22 invariants), `southern_shelf_e2e` (synthetic + real-install), `all_weapons_runtime_parity` (4/4 synthetic + 33/33 real-install cooked `WeaponTypeDefinition`s), and `save_reload_roundtrip_e2e` (11/11).
- **UNVERIFIED (host stand-ins / calibrations not confirmed live in `Borderlands2.exe`)**: Boss signature phase timings/damage ratios, Chapter 3 progression beat ordering & Wwise VO pairing, `SouthernShelf_P` door-binding heuristics, multi-hop material fallback tints & glass/water/ice Fresnel curves, Menumap podium shadow & dolly presets, 3D deployed skill primitives & inspect orbit studio lighting, alive combat screen vignette/Health Gate/self-damage timings, cross-map arrival & Kismet command heuristics, Mission/BAR/Bank/Stash/Skills/Inventory/Fast Travel UI extensions, camera dip/sprint-FOV/flinch & A* steering constants, skinned frustum/LOD distances, and parallel lightmap scheduling thresholds.
