# Gates and the current baseline

Layout: the gate commands and the standing baselines come first, then the dated rows, newest first, then the Rust
host's gates and the tests outside ctest. For a number that moves with every lane (the workspace test count, the
slice gate) the current baseline is the newest row that reports it. Older rows are in
`docs/verification/gates-archive/`, and no gate needs them.

## Every change
- Build (Windows; CMake ships with VS Build Tools):
  `export PATH="/c/Program Files (x86)/Microsoft Visual Studio/18/BuildTools/Common7/IDE/CommonExtensions/Microsoft/CMake/CMake/bin:$PATH"`,
  then `cmake --build build --config Release --parallel`. A fresh configure pins the project's MSVC toolset:
  `cmake -S . -B build -T version=14.50`.
- `ctest --test-dir build -C Release --output-on-failure`
- `python tools/verify_packages.py --reader build/Release/ow-package.exe`
- `cargo build --workspace` and `cargo test --workspace` (Rust toolchain pinned by `rust-toolchain.toml`).

## When the VM, missions or the slice change
- `python tools/verify_fire_event_order.py --self-test` and `python tools/verify_fire_event_order.py --reader build/Release/ow-package.exe`
- Compare `--slice-run` output before and after against a copy of the previous build, and explain every difference.
- The rows' slice-gate figures are from the Rust `ow-package --slice-gate --cooked <dir>` (`docs/TOOLING.md`,
  "`ow-host`: the Rust host"). The rows report it as run on the installed game, under the machine lock.

- The slice gate's `-Shield` run was a UE5-host run and left the tree with it; its last numbers are history
  (`git show 08bcf3e:docs/verification/GATES.md`).

## When combat changes
- `python tools/verify_combat_pawn.py --self-test`, and `--vm <json>` on a fresh `--combat-run`.
- `python tools/verify_combat_pawn.py --live` checks the formulas against ignored live dumps when they exist.

## Records
- `python tools/decisions_index.py --check --baseline origin/main` after adding, editing or moving decisions (with the
  default baseline, `HEAD`, it passes trivially on committed work). Add `--at HEAD` to check the committed blobs.
- `python tools/leak_gate.py --range origin/main..HEAD` before a push, and `--text <file>` on a PR description
  (`docs/TOOLING.md`, "Leak gate").

## Standing baselines
The last result on record for each gate, with the row it comes from and what it ran on, as of the last time rows were
moved out (2026-11-26). A newer row below wins. Whoever moves rows out brings every line up to date first
(`gates-archive/README.md`), so that a gate's last result is never only in the archive.
- ctest: 173 of 173 passed (row PHASE-0R-READER-CHECK, 2026-11-25, pc-hummer runner, main a3b548d; in the archive).
- `verify_packages`: 9 packages, 3,339/3,339 class bodies exact with the C++ reader and with the Rust reader (the same
  row).
- `cargo test --workspace`: 4,064 passed / 0 failed / 59 ignored (row IMPL-LINK7-HUD-TARGETING, its review r2 of #810,
  2026-11-26, pc-hummer, branch fix/rust-link7-hud from main d118d2b; below). A lane's figure is its own branch's.
- `crate_edges_test.py`: OK (the same row). Its last recorded count is 19 tests (row FIX-BEHAVIOR-CONTEXT-OBJECT,
  2026-11-18, pc-hummer; in the archive).
- Installed Off strict `--slice-gate`: 8 ok / 6 not ok of 14, 8.500/14 = 60.7% (row IMPL-LINK7-HUD-TARGETING,
  2026-11-26, pc-hummer, release build under the machine lock, "on d118d2b" in the row's words; below). The row has
  each link's stop.
- Fire event order: the self-test passes and 33 of 33 rules hold on the installed packages with the C++ reader (row
  FIX-BEHAVIOR-CONTEXT-OBJECT, 2026-11-18, pc-hummer, base 2fcae040; in the archive).
- `verify_combat_pawn --vm`: 55 pass / 0 fail / 4 missing of 59 on the S-a to S-f run, and 97 pass / 0 fail /
  4 missing / 1 open of 102 with the loot run added (row "After lane Sg", 2026-10-09; in the archive). No later run
  is on record here or in the archive.
- The Rust host's gates: each baseline stands with its gate under "When the Rust host changes".

## Dated rows, newest first

A lane adds its row directly under the next line, above the newest row, in the form of the rows below.

Update this file in the commit that changes a number. Paste real output in reports; do not copy these numbers.

**WAVE1-PERF-R3-PHASE-BC-LIVE-AND-85-MAP-AUDIT (2026-12-14, pc-hummer + zuhuPC, on main 78fd3074d / PRs #1150-#1172):**
AI-assisted (Antigravity / Gemini 4 Neon). Visual polish, Linux Aspyr casing, unified Menumap boot, Mega-Optimization
Rounds 1–3, Wave 1 CI/UX, Phase B+C live gameplay wiring, and full 85-map breadth audit:
- **Visual polish, Linux Aspyr & boot (`PRs #1150-#1154`)**: `Master_Player` 3-zone default Vault Hunter skin paint
  compositor (6/6 classes), crisp `#FFCC00` Pause/Front-End focus + `$WillowBody` full-charset party card + `"SAVE & QUIT"`,
  unified `Menumap` boot & Pause return, and canonical lowercase Linux Aspyr `.upk` stem & class matching (`decision 2026-12-13-01`;
  resolved `223/497` white Sanctuary textures on Linux Aspyr to `501/501`, `0` failed).
- **Mega-Optimization Rounds 1–3 & Wave 1 (`PRs #1155-#1163, #1169`)**: dirty-cached Ruffle HUD & `OW_PERF_LOG=1`;
  tuned `dev`/`dev-play` Cargo profiles (`Cargo.toml`); WGSL light early-outs & frustum light culling; shared `WeaponRollSession`
  & parallel Sanctuary startup; auto-wired `DeviceType` (`0.75x` iGPU render scale + opaque Depth Pre-Pass + dropping map UPK
  buffers before frame 1); parallel streaming sublevel & `StaticMesh` decoding; path-scoped/cached GitHub Actions CI (`CI-10X-FAST`);
  instant-opening animated blue digistruct loading screen (`UX-LOADING-SCREEN`); and single-pass `build_global_index` + parallel
  `PackageStore::find_global` (`decision 2026-12-14-01`, cutting `Sanctuary_P` `Scene::load` from `10,415 ms` to `5,489–5,779 ms`
  with bit-for-bit identical scene/materials/lights digests).
- **Phase B + Phase C live in `ow-host --play` (`PRs #1164-#1168, #1170, #1172`)**: opening combat maps (`Glacial_P`,
  `SouthernShelf_P`, `Ice_P`) with walkable `FastTravelStationsState::initial_spawn_exit_point` fallback & biome atmosphere hints;
  data-driven `PopulationOpportunityDen` world enemies (`WorldEncounterDirector`, combat AI, elemental DoTs & loot explosions);
  `CampaignMissionRunner` hydrated from `Startup.upk` with NPC `!`/`?` markers & waypoints; all 6 Vault Hunter `ActionSkillRuntime`s
  + Maya combat triggers; clean-room pure-Rust PC `.sav` (`WSG` v2) importer (`--import-bl2-save`); and Catch-A-Ride vehicle
  driving physics, mounted turret & kiosk (`vehicles.rs`).
- **Phase 5 Automated Breadth Audit (`PR #1171`, `docs/verification/MAP_BREADTH_AUDIT.md`)**: swept all **85** discovered
  installed persistent/entry maps (`37` base playable `*_P`, `3` base entry, `45` DLC `*_P` across 9 DLC packs; `1,925` skipped
  non-map packages) in `426.83 s` (`median 5,015 ms/map`): **85/85** `Scene::load_at` `Ok` (`0` `Err`, `0` `Panic`),
  **19,385/19,385** distinct static meshes decoded, **74/85** walkable spawn settlement (**35/37** base playable; `10 Falling`,
  `1 NoSpawn`), `7,627,591` collision brushes, `17,200` materials (`5` read errors), `30,041` dynamic lights, `73` interactive
  Fast Travel stations (`0` errors).
- **Automated checks (`pc-hummer`, main `78fd3074d`, 0 warnings)**: `cargo build --workspace`: exited 0; `cargo test --workspace --quiet`:
  **6,229 passed / 0 failed / 154 ignored** (48 suites; `ow-host --lib`: **959 passed / 0 failed / 100 ignored**, `ow-host --bin`:
  **5 passed / 0 failed**); `cargo build --release -p ow-host`: exited 0 (`62 s` Windows `pc-hummer`, `63.4 s` Linux `zuhuPC`);
  `python tests/crate_edges_test.py`: **21/21 OK**; `python tools/verify_packages.py --reader target/debug/ow-package.exe`:
  **9/9 core packages, 3,339/3,339 class bodies exact**; `ctest`: not run (`build/` absent in this checkout; no C++ files modified).
- **Visual & host runtime checks (NVIDIA GeForce RTX 5070 Ti, Vulkan, `1280x720`, release `78fd3074d`, under `tools/ue_lock.ps1`)**:
  (1) `SouthernShelf_P`: loaded in `5.7 s`, auto-fell back to walkable `FastTravelStationsState::initial_spawn_exit_point` (`Physics::Walking`),
  `64` world enemy dens, `257` loot containers, `2,116` instanced draws, `494` textures / `0` failed, live `LV 1 MARAUDER` &
  `LV 1 BULLYMONG` health/shield bars rendered over Liar's Berg;
  (2) `Glacial_P`: loaded in `4.9 s`, `6` world enemy dens, `975` instanced draws, `380` textures / `0` failed;
  (3) `Sanctuary_P` Pause Menu: loaded in `6.0 s`, `1,880` instanced draws, `501` textures / `0` failed, `play world halted: no`,
  `stops 0`, crisp gold `RESUME`, `SAVE & QUIT`, and `$WillowBody` party card (`Maya 8`, `Invite friend...`).
- **Honest parity note**: All newly added Phase B/C gameplay systems, `.sav` protobuf field mappings, vehicle physics,
  loading screen stand-in, and headless 85-map audit results remain **`UNVERIFIED`** against the running `Borderlands2.exe`
  (host checks do not claim real-game parity or "all maps work").

**WAVE-FG-PLAY-SPLIT-SCOPES-PODIUM-AUDIO-LIGHTS-CHESTS-AI-GATE-COMPLETE (2026-12-13, pc-hummer + zuhuPC, on main 6117b3fb6 + animated-enemy pose_state fix / PRs #1137-#1149):**
AI-assisted (Antigravity / Gemini 4 Neon). Real-game `bl-sdk` + `script_disasm.py` parity calibration (`PRs #1137-#1138`,
recorded in `docs/verification/WAVE_DE_REALGAME_PARITY.md`: live `FrontendGFxMovie` layout with
`menu.lobbyMenuDeco._visible = false`, exact 40/40 sight `bScoped` and per-sight `ZoomedEndFOV` formula,
`ZoomedFOVLerpPct = 0.35`, `p1.crosshairs.outer._visible` suppression, `20.0 * 1.13^level` melee scaling, live
`Menumap` `CameraActor_2` / `PlayerStandIn_2` framing), `play.rs` split into 8 focused submodules (`PR #1139`),
Wave F + WG1 subsystems (`PRs #1140-#1146`: native `UI_Scopes.Scopes` Ruffle driver, all 6/6 Vault Hunters skeletal 3D
`Menumap` podium extractor/renderer, Wwise zone music & Sanctuary NPC voice director, Sanctuary `PointLight`/`SpotLight`
+ dynamic `TransientLightPool` GPU lighting, animated 3D loot chests + native `UI_HUD.HUD` `p1.outerequip.equipcard`
ground-loot comparison card, skeletal enemy `AnimSequence` combat clips & dynamic enemy AI, multi-map `MapZoneProfile`
& `FastTravelWarpState`), interactive 14-link `--play` Phase 4 vertical-slice gate evaluator (`PR #1147`), and live
wiring into `ow-host --play` (`PR #1148`, plus animated-enemy `PawnPoseState::is_dead()` Phaselock/combat/observer fix).
Automated checks (Windows `pc-hummer`, 0 warnings): `cargo test --workspace -- --quiet`: **6,120 passed / 0 failed /
149 ignored** (48 suites; `ow-host --lib`: **884 passed / 0 failed / 96 ignored**, including 14/14 synthetic interactive
`PlayWorld` vertical-slice gate + negative/idle guard tests); `cargo build --release -p ow-host`: exited 0 (`30.62s`,
0 warnings); `python tests/crate_edges_test.py`: **21/21 OK**; `python tools/verify_packages.py --reader
target/debug/ow-package.exe`: **9/9 core packages, 3,339/3,339 class bodies exact**; `leak_gate.py`: 0 errors.
Runtime & visual proofs on NVIDIA GeForce RTX 5070 Ti (Vulkan, `1280x720`, 0 skipped frames, `stops 0`):
(1) `Menumap --play --front-end` with `select_class zero` and `select_class krieg`: live cel-shaded 3D skeletal Zer0
(`Zer0 - Assassin [1/4]`) and DLC Krieg (`Krieg - Psycho [1/4]`) in `Idle_Inventory` on `PlayerStandIn_2`, median
`0.392 ms` frame time, `40` installed Fast Travel destinations discovered;
(2) `Sanctuary --play` with `ads_on`: native BL2 `UI_Scopes.Scopes` Vladof reticle + Cyrillic rangefinder + Fire icon
with transparent center aperture composited live over 3D Sanctuary (`1,880` draws, `501` textures / `0` failed, `97`
extracted Sanctuary loot containers, median `1.153 ms` frame time, `play world halted: no`, `stops 0`).
Real-game parity note: live `bl-sdk` observations in `WAVE_DE_REALGAME_PARITY.md` are confirmed on the running game
(saves/config/SDK restored byte-identically); all newly added Wave F/G host stand-ins (scope/podium/audio/lighting/chest/AI
heuristics and the interactive `--play` 14-link host gate) remain `UNVERIFIED` against the running game.

**TRACK-P-POLISH-ANIMSEQ-MASTER-GUN-INK-LIVE-TICK-COMPLETE (2026-12-08, pc-hummer, Runner R Final Proof, on main 005646652 / PRs #1027-#1030):**
AI-assisted (Antigravity / Gemini 4 Neon). Track P continuous Sanctuary live `GameplayWorld` ticking (`stops 0` with live
Maya health `90` and `LV 01` streaming into the real BL2 Scaleform HUD), pure-Rust native `.upk` `AnimSequence` decoding
(`873/873` BL2 sequences, all 9 Maya hands `AnimSet`s / `232` clips including `Phase_Lock_Lift`, `procedural_pose=false`),
3D procedural WGSL Phaselock vortex + counter-rotating tether rings, live GPU `Master_Gun` WGSL shading + tangent-space
normal maps across all 4 rolled starter weapons (`100%` diffuse + normal), and Borderlands 2 comic cel ink outlines
(`P1`-`P4`, PRs `#1027`-`#1030`, decisions `2026-12-08-05` through `2026-12-08-08`) recorded on `main`
(`00564665254ec2d3667b47f962885f627c152081`, exact Runner R final proof tree
`2a3bb009527236285a0b10f29ecb34f519cdfa68`). Automated builds and tests (Rust 1.96.0, Temurin JDK 21.0.13+9):
`cargo build --workspace --locked -j 8` and `cargo build --release -p ow-host --locked -j 8` exited 0 (0 warnings;
release `ow-host.exe` `38,873,600` bytes); `cargo test --workspace --locked -j 8 --no-fail-fast -q`: 5,531 passed /
0 failed / 72 ignored (48 suites, 0 warnings); `cargo test -p ow-assets --locked -j 8 --lib swf_movie -- --ignored`:
1/1 passed (0.65s); `cargo test -p ow-assets --locked -j 8 --lib anim_seq -- --ignored`: 1/1 passed (0.72s; 9 Maya hands
`AnimSet`s / 232 sequences bound to `Hands_Siren`, plus 873/873 sequences across `GD_Siren_Streaming_SF.upk`,
`Startup.upk`, and `Sanctuary_Dynamic.upk` with exact byte exhaustion); `cargo test -p ow-host --locked -j 8 --lib -- --ignored --test-threads=1 anim::gpu vfx::tests bsp_draw::tests terrain_draw::tests ui::tests hud_movie::tests render::tests world::tests::sanctuary_gameplay_world_brings_up_live_maya`
(with `OW_BL2_ROOT` set): 20 passed / 0 failed (0 `wgpu` validation errors); `tests/crate_edges_test.py`: 20/20 OK;
`decisions_index.py`: OK; `leak_gate.py`: 0 errors, 0 warnings; `ctest` not run on Runner R (`build/` is not configured
there). Runtime & visual proofs on NVIDIA GeForce RTX 5070 Ti (Vulkan, 0 `wgpu` validation errors across all runs):
(1) `ow-host --walk` exited 0 (`PASS`, `fell through: false, stuck: false`, `3562.2 uu`, 1,050 ticks, digest
`fd6551c9598c8ec7`); (2) headless `ow-host --slice-gate` exited 0, 14/14 ok, `X = 14.000/14 = 100.0%`; (3) windowed GPU
`ow-host --slice-gate --windowed` exited 0, 14/14 ok, `X = 14.000/14 = 100.0%`, 1,154 frames presented (0 skipped),
1,880 draw calls, `ui_wgpu=true`, 622 Ruffle `wgpu` UI compositor frames; (4) zero-flag `ow-host --map Sanctuary --play`
showcase runs (`1280x720`, median `16.11-16.39 ms`, 0 skipped frames, 499 textures uploaded with 0 failed,
`play world halted: no`, **`stops 0`** across all 3 runs) visually verified Maya's native `Phase_Lock_Lift` Siren hand
pose, 3D Phaselock vortex + counter-rotating rings, BL2 comic ink outlines with zero sky artifacts, live VM `90` health
and `LV 01` in `UI_HUD.HUD`, and live GPU `Master_Gun` + normal maps on Pistol (`Vladof Resolute Dart`, `29/210` ->
`27/210`), Shotgun (`Tediore Top-notch Octo`, `4/80` + circular crosshair bloom), and SMG (`Dahl Smooth SMG` digital
desert camo, `25/360`). Real-game parity: not run (`UNVERIFIED` in the running game; all decoded `AnimSequence` layouts,
procedural 3D Phaselock, `Master_Gun` WGSL shader, comic ink outlines, Matinee `Actor.Attached` refresh, and HUD mapping
rules await live `bl-sdk` verification).

**TRACK-U-BL2-SCALEFORM-HUD-AND-SANCTUARY-VM-COMPLETE (2026-12-08, pc-hummer, Runner R Combined Final Proof, on main f9a384871 / PRs #1022-#1025):**
AI-assisted (Antigravity / Gemini 4 Neon). Track U real Borderlands 2 Scaleform HUD (`UI_HUD.HUD` via native Rust
`SwfMovie` conversion and embedded Ruffle `wgpu` compositing, suppressing the legacy 5x7 bitmap HUD box and duplicate
2D crosshair by default in windowed `--play`) plus Sanctuary `GameplayWorld` VM bring-up in `ParityMode::Off`
(`U1`-`U5`, PRs `#1022`-`#1025`, decisions `2026-12-08-01` through `2026-12-08-04`) recorded on `main`
(`f9a3848718f7608cac0a3b0104162ec1b17ee4b6`, exact Runner R combined proof tree
`356d3ef8d4b59532c5da58e26d38e0ce05dee27b`). Automated builds and tests (Rust 1.96.0, Temurin JDK 21.0.13+9):
`cargo build --workspace --locked -j 8` and `cargo build --release -p ow-host --locked -j 8` exited 0 (0 warnings;
release `ow-host.exe` `38,626,816` bytes); `cargo test --workspace --locked -j 8 --no-fail-fast -q`: 5,511 passed /
0 failed / 69 ignored (48 suites, 0 warnings); `cargo test -p ow-assets --locked -j 8 --lib swf_movie -- --ignored`:
1/1 passed (all 5 native BL2 HUD SWFs converted in 0.64s debug / ~273 ms release); `cargo test -p ow-host --locked -j 8 --lib -- --ignored --test-threads=1`
(with `OW_BL2_ROOT` set, targeting the 17 GPU/UI/HUD tests + `world::tests::sanctuary_gameplay_world_brings_up_live_maya`):
18 passed / 0 failed (0 `wgpu` validation errors; live Sanctuary Maya `HealthPool = 90.4 / 90.4`, `ShieldPool = None`,
`ExpLevel = 1`, `12` live pawns = Maya + 11 Sanctuary NPCs); `tests/crate_edges_test.py`: 20/20 OK; `decisions_index.py`:
OK; `leak_gate.py`: 0 errors, 0 warnings; `ctest` not run on Runner R (`build/` is not configured there). Runtime &
visual proofs on NVIDIA GeForce RTX 5070 Ti (Vulkan, 0 `wgpu` validation errors across all runs): (1) `ow-host --walk`
exited 0 (`PASS`, `fell through: false, stuck: false`, `3562.2 uu`, 1,050 ticks, digest `fd6551c9598c8ec7`); (2) headless
`ow-host --slice-gate` exited 0, 14/14 ok, `X = 14.000/14 = 100.0%`; (3) windowed GPU `ow-host --slice-gate --windowed`
exited 0, 14/14 ok, `X = 14.000/14 = 100.0%`, 1,207 frames presented (0 skipped), 1,880 draw calls, `ui_wgpu=true`,
604 Ruffle `wgpu` UI compositor frames; (4) zero-flag `ow-host --map Sanctuary --play` combined proof (`1280x720`,
median `16.619 ms`, p95 `18.198 ms`, 0 skipped frames, 499 textures uploaded with 0 failed) brought up `Sanctuary_P`
`GameplayWorld` live (`2099` actors across 10 levels, `0` refused, `WillowPlayerController_0`, `WillowPlayerPawn_0`,
`12` live pawns, zero `PlayerController.SetViewTarget` fallback stop), loaded native BL2 `UI_HUD.HUD` (`5` movies,
`9` virtual SWF assets, `4,163 KiB` in `272.838 ms`), and visually verified honeycomb cyan shield, red health, `LV 08`
XP bar, active Phaselock gold flames Siren icon (`AA-Siren.swf`), draining magenta/cyan Siren eye emblem, `3 / 3`
grenades, live Pistol (`29 / 210` -> `27 / 210`), Shotgun (`5 / 80` -> `4 / 80` + circular crosshair bloom), and SMG
(`26 / 360`) HUD states (tick 1 still notes pre-existing Matinee `Actor.Attached` `NotRead` and `DownController::observe`
`NumSuccessiveInjuries` property-kind diagnostics). Real-game parity: not run (`UNVERIFIED` in the running game; all
`SwfMovie` conversion, Ruffle HUD driver, and Sanctuary VM bring-up rules await live `bl-sdk` verification).

**TRACK-G-PLAYABLE-MAYA-GUNS-COMPLETE (2026-12-07, pc-hummer, Runner R G5-PLAY-PROOF, on main 0f8c29eff / PRs #1017-#1020):**
AI-assisted (Antigravity / Gemini 4 Neon). Track G playable Maya first-person arms, live 3D Gestalt-assembled 4-slot
rolled weapons, shooting VFX, Phaselock (`F`), and compact HUD (`G1`-`G5`, PRs `#1017`-`#1020`, decisions
`2026-12-07-17` through `2026-12-07-20`) recorded on `main` (`0f8c29eff76c304a36a2d88d61c61374e21b865b`, exact Runner R
`G5-PLAY-PROOF` tree `81e6a58d03351d45a0ed6833258fef6a3d731d42`). Automated builds and tests (Rust 1.96.0, Temurin JDK
21.0.13+9): `cargo build --workspace --locked -j 8` and `cargo build --release -p ow-host --locked -j 8` exited 0
(0 warnings; release `ow-host.exe` `38,032,896` bytes); `cargo test --workspace --locked -j 8 --no-fail-fast -q`: 5,480
passed / 0 failed / 66 ignored (48 suites, 0 warnings); `cargo test -p ow-host --locked -j 8 -- --ignored anim::gpu
vfx::tests bsp_draw::tests terrain_draw::tests ui::tests render::tests`: 16 passed / 0 failed (0 `wgpu` validation
errors); `tests/crate_edges_test.py`: 20/20 OK; `decisions_index.py`: OK; `leak_gate.py`: 0 errors, 0 warnings; `ctest`
not run on Runner R (`build/` is not configured there). Runtime & visual proofs on NVIDIA GeForce RTX 5070 Ti (Vulkan,
0 `wgpu` validation errors across all runs): (1) `ow-host --walk` exited 0 (`PASS`, `fell through: false, stuck: false`,
`3562.2 uu`, 1,050 ticks, digest `fd6551c9598c8ec7`); (2) headless `ow-host --slice-gate` exited 0, 14/14 ok,
`X = 14.000/14 = 100.0%`; (3) windowed GPU `ow-host --slice-gate --windowed` exited 0, 14/14 ok,
`X = 14.000/14 = 100.0%`, 1,168 frames presented (0 skipped), 1,880 draw calls, `ui_wgpu=true`, 585 Ruffle `wgpu` UI
compositor frames; (4) zero-flag `ow-host --map Sanctuary --play` visual proof captures (`1280x720`, ~60 FPS median
`16.60-16.69 ms`, 0 skipped frames, 499 textures uploaded with 0 failed) natively decoded Maya's Siren arms
(`GD_Siren_Streaming_SF.upk:Char_Siren.Hands_Siren`: 47 bones, 2,204 verts, 3,692 tris, diffuse + normal) and assembled
4/4 rolled starter 3D Gestalt weapons (`Vladof Resolute Dart` Pistol, `Dahl Smooth SMG`, `Jakobs Filled Scarab` AR,
`Tediore Top-notch Octo` Shotgun, all `muzzle=true`), visually verified across Pistol + Phaselock cast & glowing purple
orb, 8-pellet Shotgun fire (tracers + impact sparks), SMG fire, and compact bottom-right HUD with zero white blowout.
Real-game parity: not run (`UNVERIFIED` in the running game; all decoded SkeletalMesh LOD0, Gestalt assembly, Master_Gun
paint, procedural IK arms pose, weapon attachment, spring feel, VFX, Phaselock, and HUD rules await live `bl-sdk`
verification).

**TRACK-V-SANCTUARY-VISUALS-COMPLETE-C2 (2026-12-07, pc-hummer, Runner R Candidate 2, on main ef7e7c306 / PRs #1012-#1015):**
AI-assisted (Antigravity / Gemini 4 Neon). Track V Sanctuary visuals & renderer upgrade (`V1`-`V5`, PRs `#1012`-`#1015`,
decisions `2026-12-07-13` through `2026-12-07-16`) recorded on `main` (`ef7e7c3069e7edf561260b2f809b72d1f164f263`, exact
Runner R Candidate 2 tree `99390d0f787cd357b145c5892751ed08f0f223dd`). Automated builds and tests (Rust 1.96.0, Temurin
JDK 21.0.13+9): `cargo build --workspace --locked -j 8` and `cargo build --release -p ow-host --locked -j 8` exited 0
(0 warnings); `cargo test --workspace --locked -j 8 --no-fail-fast -q`: 5,446 passed / 0 failed / 63 ignored (48 suites,
0 warnings); `cargo test -p ow-host --locked -j 8 -- --ignored bsp_draw::tests terrain_draw::tests ui::tests render::tests`:
9 passed / 0 failed (0 `wgpu` validation errors); `tests/crate_edges_test.py`: 20/20 OK; `decisions_index.py`: OK;
`leak_gate.py`: 0 errors, 0 warnings; `ctest` not run on Runner R (`build/` is not configured there). Runtime & visual
proofs on NVIDIA GeForce RTX 5070 Ti (Vulkan, 0 `wgpu` validation errors across all runs): (1) `ow-host --walk` exited 0
(`PASS`, `fell through: false, stuck: false`, `3562.2 uu`, 1,050 ticks, digest `fd6551c9598c8ec7`); (2) headless
`ow-host --slice-gate` exited 0, 14/14 ok, `X = 14.000/14 = 100.0%`; (3) windowed GPU `ow-host --slice-gate --windowed`
exited 0, 14/14 ok, `X = 14.000/14 = 100.0%`, 1,157 frames presented (0 skipped), 1,880 draw calls, `ui_wgpu=true`,
620 Ruffle `wgpu` UI compositor frames; (4) `Sanctuary` (`1280x720`, 35 frames, median `16.445 ms`, p95 `23.471 ms`):
`4,126` drawn, `305` hidden helpers, `8` terrain meshes (`10,390` tris), `12` BSP batches (`571` tris), `996` dynamic
lights, `499` textures uploaded (`0` failed, `0` grey materials), `untextured after` reduced from `9 no-mat, 149 no-diffuse`
to `3 no-mat, 64 no-diffuse` (all 64 blended-skipped), visual capture confirmed zero white blowout; (5) `Fyrestone_P`
(`1280x720`, 35 frames, median `16.658 ms`, p95 `17.337 ms`): `4,003` drawn, `210` hidden, `6` terrain meshes (`66,406`
tris), `2` BSP batches (`12` tris), `187` dynamic lights, `341` textures (`0` failed, `0` grey materials), visual capture
confirmed zero blowout. Real-game parity: not run (`UNVERIFIED` in the running game; all decoded visual, material,
terrain, BSP, normal-map, emissive, fog, and dynamic-light rules await live `bl-sdk` verification).

**OPTION-1-HOST-SLICE-GATE-COMPLETE-C11 (2026-12-07, pc-hummer, Runner R Candidate 11, on main 435e89946 / PR #1010):**
AI-assisted (Antigravity / Gemini 4 Neon). Option 1 playable Rust host vertical slice (`ow-host --play` / `ow-host --slice-gate`,
Steps 6 and 7 of `docs/rust-port/SLICE_RUN_PLAN.md`) recorded on `main` (`435e8994654426faede190f6b2e29f6e8675ca3c`,
exact Runner R Candidate 11 tree `4bbae2a2ce897a78bd0329dbdc5b7890e0fe80cb`, after all 12/12 PRs `#999`-`#1010` landed,
decisions `2026-12-07-01` through `2026-12-07-12`). Automated builds and tests (Rust 1.96.0, Temurin JDK 21.0.13+9):
`cargo build --workspace --locked -j 8` and `cargo build --release -p ow-host --locked -j 8` exited 0 (0 warnings);
`cargo test --workspace --locked -j 8 --no-fail-fast -q`: 5,416 passed / 0 failed / 60 ignored (0 warnings);
`tests/crate_edges_test.py`: 20/20 OK; `tests/*slice*test*.py`: 284/284 OK; `decisions_index.py`: OK; `leak_gate.py`: 0 errors,
0 warnings; `ctest` not run on Runner R (`build/` is not configured there). Runtime proofs under `tools/ue_lock.ps1`
(`ParityMode::Off`, `strict` grading via `tools/check_slice_run_off.py`, maintainer-approved port-fixture `FIGHT_AREA`
and `EQUIP_WEAPON`): (1) headless `ow-host --slice-gate` exited 0, grader exit 0 (`GATE PASS`), 14/14 ok, 0 notyet,
0 errors, `X = 14.000/14 = 100.0%` (`1` synthetic Ruffle UI movie, 14 headless frames stepped, 14 HUD sync updates);
(2) windowed GPU `ow-host --slice-gate --windowed` exited 0, grader exit 0 (`GATE PASS`), 14/14 ok, 0 notyet, 0 errors,
`X = 14.000/14 = 100.0%`, 1,435 frames presented (0 skipped), 1,883 draw calls, `ui_wgpu=true`, 756 Ruffle `wgpu` UI
compositor frames on NVIDIA GeForce RTX 5070 Ti, clean auto-exit; (3) `ow-host --walk` exited 0 (`PASS`,
`fell through: false, stuck: false`, `3562.2 uu`, 1,050 ticks, digest `fd6551c9598c8ec7`); (4) headless CLI
`ow-package --slice-gate` exited 0, grader exit 0 (`GATE PASS`), 14/14 ok, 0 notyet, 0 errors, `X = 14.000/14 = 100.0%`.
Real-game parity: not run (`UNVERIFIED` in the running game; host stand-ins, port fixtures, and binary-derived rules
await live `bl-sdk` verification).
**PHASE-4-HEADLESS-COMPLETE-JOB-188 (2026-12-07, pc-hummer, Runner R JOB 188, on main 02df5d4b / PR #861):** AI-assisted
(Antigravity). Final Phase 4 headless baseline recorded on `main` (`02df5d4b8510bbde3c93a26f85eb9ed859d2d732`, exact
Runner R JOB 188 tree `e1e8a7419be2f33424d8150566b4b51543bc60c3`, after all 177/177 Phase 4 PRs landed). Automated
builds and tests: `cargo build --workspace -j 8` and `cargo build --release -p ow-cli -j 8` exited 0 (0 warnings);
`cargo test --workspace -j 8 --no-fail-fast -q`: 5,280 passed / 0 failed / 59 ignored (1 non-blocking test-only
`unused_mut` warning in `crates/ow-defs/src/store/collection/tests.rs:84`); `tests/crate_edges_test.py`: 19/19 OK;
`ctest` not run on Runner R (`build/` is not configured there). Visual validation: not run. Runtime (headless host):
installed `ParityMode::Off` strict `--slice-gate` x2 under `tools/ue_lock.ps1` exited 0 / 0, 14/14 ok (`L1 spawn_maya`
through `L14 bleed_out_respawn`), 0 notyet, 0 errors, `X = 14.000/14 = 100.0%`, `dup_links = 0`, identical output across
both runs. Real-game parity: not run (`UNVERIFIED` in the running game; the passing headless host gate is not real-game
parity, and the Phase 4 gate waits on `ow-host --play`).

**ANALYST-ATTR-BALANCED-AND-WORLD-MISC-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-attr-balanced-and-world-misc-gaps from main 67c36a1af):** AI-assisted (Antigravity). New record
`docs/verification/NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md` (+5 `NATIVE_INDEX.md` rows and cross-links in 4 cited
`NATIVE_*.md` records) documents clean-room contracts (docs only; runtime refusals remain until implemented) for all 14 literal runtime `NotRead` stops (18 call sites) plus 3 fitted/open items across
`crates/ow-attr/src/resolve_native.rs` (2 sites), `crates/ow-attr/src/context_resolvers/balanced.rs` (2 sites +
`QueryInterface` delegation refinement), `crates/ow-world/src/world/weapon_hold.rs` (1 helper / 3 call sites +
parent-receiver proof), `crates/ow-world/src/world/proxy_natives.rs` (5 sites / 7 call sites, including full
`FindTouchingActors`, 322-actor 2-body `SetHardAttach` audit, and `bNotifyActor = false` correction), and
`crates/ow-world/src/world/primitive_scale.rs` (4 sites + exact `Owner` `ObjectFlags` + 79-primitive `UpdateTransform`
and 322-actor `ForceUpdateComponents(false)` audits). All binary-derived rules remain `UNVERIFIED` in the running
game. Decision `2026-12-05-107`.

**ANALYST-MISSION-AND-EQUIP-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-mission-and-equip-gaps from main
67c36a1af):** AI-assisted (Antigravity). New record `docs/verification/NATIVE_MISSION_AND_EQUIP_GAPS.md` (+4
`NATIVE_INDEX.md` rows and cross-links in 4 cited `NATIVE_*.md` records) documents clean-room contracts (docs only; runtime refusals remain until implemented) for all 11 literal runtime `NotRead` stops
(13 call sites) plus 2 bonus fitted/unread checks across `crates/ow-mission/src/mission_list.rs` (4 sites),
`crates/ow-mission/src/balance_refresh.rs` (2 sites), `crates/ow-inventory/src/equip/material_natives.rs` (3 sites /
5 call sites + `L160` grown-slot zeroing), and `crates/ow-inventory/src/equip.rs` (2 sites + `L38` `AllParts` iterator).
All binary-derived rules remain `UNVERIFIED` in the running game. Decision `2026-12-05-105`.

**ANALYST-WORLD-NAV-DATASTORE-LEVELUP-AND-PATH-NAME-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-world-nav-datastore-levelup-and-path-name-gaps from main 67c36a1af):** AI-assisted (Antigravity). Recorded
[NATIVE_WORLD_NAV_DATASTORE_LEVELUP_AND_PATH_NAME_GAPS.md](NATIVE_WORLD_NAV_DATASTORE_LEVELUP_AND_PATH_NAME_GAPS.md)
closing all remaining `NotRead` stops across four files: (1) `crates/ow-world/src/world/nav_join.rs` (11 sites):
decoded the exact `Engine.Level` untagged tail layout through the six nav/cover/pylon list references (verified as a
structural oracle on 18/18 Sanctuary level files and 37/37 base-game `*_P.upk` maps with 0 failures), identified the
per-point engine call as `AddToNavigationOctree` (zero script-visible writes on `NavigationPoint`, `CoverLink`, and
`Pylon`), and established native nested nav-pair gating and unchecked pointer splices reclassifying the 10
list-validation refusals; (2) `crates/ow-world/src/world/datastore.rs` (4 sites): decoded
`WillowDownloadableContentManager.HasCompatibilityData` (`CachedCompatibilityInfo.{A,B,C,D}` non-zero),
`StaticGetDlcContentIdForCurrentMap` (`WorldInfo` outermost package + optional `FakeEntry` substitution against
`Expansions[*].LevelDependencyList.LevelList[*].PersistentMap`), `UIDataProvider_Settings` two-pass
`SettingsArrayProviders` construction (`LocalizedSettingsMappings` + `PVMT_IdMapped` `PropertyMappings`, 1 entry on
`Default__WillowOnlineGameSettings`), and all 4 native `PROVIDER_FUNCTIONS` (`ParseArrayDelimiter`,
`BindProviderInstance`, `UnbindProviderInstance`, `GetProviderFieldType`); (3) `crates/ow-world/src/levelup.rs` (5
sites): named and byte-verified all 10 `StatusEffectsComponent` status-effect resistance stack attributes for
`WillowPlayerController` and `WillowMind`, decoded `WillowMind`'s direct `Skill` update pass (constraints, timed
expiry, state transitions, stack-modifier detach/re-attach, target rebuild, grade + `BonusUpgradeList` formula), and
confirmed zero lazy package loads across all three overrides; (4) `crates/ow-vm/src/path_name.rs` (3 sites): confirmed
`Object.PathName(None)` returns `"None"`, decoded `GetPathName` outerless fallback and `:` vs `.` delimiter rule, and
verified the engine's object allocator rejects `InOuter == None` for non-package classes. No code changed in this branch, so
no measured number on `main` moved. UNVERIFIED in game. Decision `2026-12-05-103`.

**ANALYST-INVENTORY-PICKUP-TAKE-AND-HUD-HARNESS-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-inventory-pickup-take-and-hud-harness-gaps from main 67c36a1a):** AI-assisted (Antigravity). New native
verification note `NATIVE_INVENTORY_PICKUP_TAKE_AND_HUD_HARNESS_GAPS.md` closes all 18 remaining literal `NotRead`
stops across `crates/ow-inventory/src/pickup_take.rs` (4 sites plus delegated `VEHICLE_POOL` already closed by
`2026-12-05-44`) and `crates/ow-inventory/src/hud_harness.rs` (14 sites across headless HUD setup and the
pickup-targeting line walk) from read-only Ghidra 12.1.4 inspection of `Borderlands2.exe` and all 9 cooked script
packages: complete 15-class `Engine.WillowInventory.IsDLCRequirementMet` census (base/Weapon true, 4-class
`WillowWeapon` and 9-class `WillowItem` share `DefinitionData.BalanceDefinition.DlcItemSet`), full
`DownloadableItemSetDefinition.CanUse` -> `CanConsume` -> `IsInstalled && IsLicensed` chain through
`WillowDownloadableContentManager` (pure-data false on missing `PackageDef` or zero `LicenseMask`, else typed DLC
entitlement `LayerAbsent`), zero lazy loads for `AMMO_NOT_LOADED` / `BALANCE_NOT_LOADED` / `HUD_DEFINITION` /
`LINE_UNLOADED` (`NotPorted`), complete `ClientSetHUD` / `WillowHUD.Destroyed` / `CreateHUDMovie` inspection, exact
IEEE 754 octree and slab rules for `LINE_MALFORMED`, complete 5-class `WillowPawn` trace-filter census (adding
`WillowAICranePawn` and `DeployableTurretActor`), `Volume.bPawnsOnly` pawn-cast rejection for `WillowHUD`, and
`Terrain.ShouldTrace` (`TraceFlags & 8192` on resolved primitive `Owner` only). No code changed in this branch, so no
measured number on `main` moved. UNVERIFIED in game. Decision `2026-12-05-99`.

**ANALYST-ATTR-EFFECTS-AND-ADD-NATIVE-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-attr-effects-and-add-native-gaps from main 67c36a1af):**
AI-assisted (Antigravity). Decision `2026-12-05-95` and `NATIVE_ATTR_EFFECTS_AND_ADD_NATIVE_GAPS.md` close all 10
remaining `NotRead` paths across `crates/ow-attr/src/effects.rs` (5) and `crates/ow-attr/src/add_native.rs` (5) for
follow-up implementer lanes (all binary-derived rules UNVERIFIED in the running game): (1) exhaustive 35-class sweep of
all cooked `AttributeValueResolver` subclasses in `Borderlands2.exe` confirms 28 of 34 concrete subclasses share the
`false` refuse stub across `AddAttributeModifier`, `RemoveAttributeModifier`, and `SetAttributeBaseValue`, while only 6
override any write virtual (`ObjectProperty`, `Noun`, `AmmoResourceUpgrade` `Add`/`Remove`-true-no-op/`SetBase`,
`Badass` `SetBase`-only, `Currency` `Add`/`SetBase`, and `ShopTimerRate` `Add`/`Remove`), all decoded in full; (2) zero
lazy object loads across `AttributeDefinitionBase.AddAttributeModifier`, `ObjectProperty`, and `Noun`, reclassifying
A1/A0/A2/load-free probe residency stops and unwired writable resolvers from `NotRead` to `NotPorted`; and (3) confirms
`AttributeEffect.ApplyAttributeEffects`/`RemoveAttributeEffects` are pure UnrealScript matching `effects.rs`. Docs only;
no Rust build or code edits run.

**ANALYST-GESTALT-AND-ACTOR-TAKE-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-gestalt-and-actor-take-gaps from main 221bff25):** AI-assisted (Antigravity).
`NATIVE_GESTALT_AND_ACTOR_TAKE_GAPS.md` closes all 14 remaining `NotRead` stops across
`crates/ow-inventory/src/gestalt.rs` (8 paths) and `crates/ow-world/src/world/actor_take.rs` (6 paths): (1) confirms
`WillowWeapon.BuildCompositeMesh` performs zero lazy `LoadObject` calls and `SkeletalMeshComponent.InitGestaltMeshDataFromOther`
is an exact no-op on self-copy (array-copy self-assignment guards), reclassifying all 8 residency / stand-in / decode
`NotRead` paths in `gestalt.rs` (`NOT_LOADED`, `STAND_IN`, `COMPONENT_NOT_LOADED`, `RECEIVER_NOT_LOADED`,
`ARGUMENT_NOT_LOADED`, `NOT_DECODED`) to host-only `NotPorted`; (2) confirms `Actor.ComponentList` walks `Components`
with a live 0-based index (`COMPONENTS_CHANGED` reclassifies to `NotPorted` under `ow-vm`'s snapshot `IteratorResult`);
(3) proves across all 21 `Pawn` subclasses (19 native dispatch tables + script-only `WillowVehicle_Turret`) that
`Engine.Pawn.GetAVehicle()` returns non-null if and only if the object is an `Engine.Vehicle` subclass, closing both
`PAWN_ANSWER` and `VEHICLE_ANSWER` in `Controller.IsUsingVehicle` (`NOT_LOADED` reclassifies to `NotPorted`); and
(4) proves `Actor.SetOwner` runs its owner-visibility refresh live **after** `LostChild`/`GainedChild` with
`bNeedsReattach = true` confirmed directly (closing `REFRESH_CHANGED`; unported `BeginDeferredReattach` global-queue /
`bStatic` / `bTickIsDisabled` cases reclassify to `NotPorted`). No code changed, so no measured number moved.
UNVERIFIED in game. Decision `2026-12-05-89`.

**ANALYST-MAYA-SKILL-TREE-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-maya-skill-tree-gaps from main
ef0b55b3):** AI-assisted (Antigravity / Gemini 4 Neon). `NATIVE_MAYA_SKILL_TREE_GAPS.md` documents clean-room contracts
for all four remaining `NotRead` analyst clusters in `crates/ow-skills/` for Maya's Motion, Harmony, and Cataclysm
skill trees (runtime refusals remain on `main` awaiting a follow-up lane; every rule is UNVERIFIED in the running
game): (1) `PlayerSkillTree.Initialize` reads `GlobalsDefinition.WeaponProficiencySkills` (appended without a parent
tier), `Initialize(None)` still loads proficiencies/links/resets/marks initialized, and proficiencies are always
unlocked in `UpgradeSkill` / `GetSkillState` / `HasTrainedASkillOfType` while skipping branch unlocks (`UpgradeSkill`
grade-1 `Action`/`Kill` stat hook increments `STAT_PLAYER_UNLOCKED_ACTION_SKILL` /
`STAT_PLAYER_UNLOCKED_ADRENALINE_SKILL` on `PlayerStats`, following approved Hub ruling `2026-12-05-06` R2 strict
`NotRead` when `PlayerStats` is non-`None`); (2) `InitPlayerSkillTree` P2 on an existing tree skips allocation/load and
calls `ResetSkillTree(false, false)` (confirming `ClientResetSkillTree` on authority when `bIsCharacterLoad` is false),
`RegisterListener`/`UnRegisterListener` deduplicate/remove listeners, `WillowPlayerController.HandleSkillTreeReset`
fires `OnSkillTreeReset` then `UpdateSkillsAfterTreeReset()`, and `LoadSkillTreeDefinitionAsync` ->
`RunStreamingDataEvent('SkillTreeDefinitionLoaded')` delivery contract closes `PendingSkillTreeLoads`; (3)
`GetSkillState`, `GetBranchState`, and `GetTierState` exact out-structs, untouched-on-miss rule, and layout cell cap
(`SkillTreeBranchLayoutDefinition.Tiers[TierNumber].bCellIsOccupied`, default 3, min 1 on non-empty tier) shared by
both `PointsSpentInTier` and `MaxPointsForBranch` (fixing a discrepancy at `tree.rs:550`); (4)
`GearboxPawn.GetSMComponent` is an unconditional `SMComponent` read with no outer check, and
`ActionSkill.OnActionSkillActivated` / `OnActionSkillDeactivated` filter a consumer's enabled sequences by
`ActionSkill.BehaviorProviderDefinition` identity across 0, 1, or multiple providers (silent no-op when 0 match). No
code changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-15`.

**HEADLESS-OFF-SLICE-GATE-14-OF-14 (2026-12-05, pc-hummer, Runner R JOB 152, on main 1e0281e / PR #996):** AI-assisted
(Antigravity). Baseline recorded on `main` (`1e0281e97a38858e1783f10b6a77bc98ed9d948c`, after 60 PRs landed through
`#996`). Automated build and tests: `cargo build --workspace` and `cargo build --release -p ow-cli` exited 0 (0
warnings); `cargo test --workspace --no-fail-fast`: 4,558 passed / 0 failed / 59 ignored; `tests/crate_edges_test.py`:
19/19 OK; `tools/verify_packages.py --reader target/release/ow-package.exe`: 9/9 packages, 3,339/3,339 class bodies
exact (verified on Runner R JOB 151 `#889`, unchanged in `#996`); `ctest` not run on Runner R (`build/` is not
configured there). Runtime (headless host): installed Off strict `--slice-gate` x2 under `tools/ue_lock.ps1` exited 0 /
0, 14/14 ok (`L1` to `L14`), 0 notyet, 0 errors, `X = 14.000/14 = 100.0%`, `dup/twice = 0`, `rerun diff = 0`. Visual
and real-game parity: not run (UNVERIFIED in the running game; the passing headless host gate is not real-game parity).

**ANALYST-COMPONENT-ATTACH-SKELETAL-AND-TREE-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-component-attach-skeletal-and-tree-gaps from main 46d458852):** AI-assisted (Antigravity). Analyst Batch 2
of 2: NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md documents the 44 listed literal `NotYet::not_read` sites across
10 simulation-engine files (`ow-inventory` `attach_mesh.rs`, `particle_activation.rs`, `pickup_particles.rs`,
`pickup_rb.rs`, `psc_color.rs`, `equip/particle_effect.rs`; `ow-world` `bone_transform.rs`, `collision_setters.rs`,
`component_setters.rs`, `tree_lookup.rs`) on `origin/main` `46d458852` (analysis complete; runtime refusals remain on
`main` awaiting Off implementer lanes): (1) `SkeletalMeshComponent.HideBoneByName` updates reflected
`BoneVisibilityStates` (`2` explicit / `0` hidden-by-parent / `1` visible) and zeroes matching `SpaceBases` scale,
touching PhysX only when `PhysBodyOption` is non-zero and `PhysicsAssetInstance` is present; `Actor.AttachComponent` on
`bAttached` detaches first (removing from prior `Owner.Components` and handling nested `SkeletalMeshComponent.Attachments`
plus `ParentAnimComponent` cleanup, or refusing nested skeletal detach as `LayerAbsent("scene detach")`); (2) immediate
`conditional_update` reattach stops (`particle_activation.rs:362, 365`) run regardless of owner tick flags, while
deferred `BeginDeferredReattach` (`REATTACH_OWNER`) and `BeginDeferredUpdateTransform` (`C2`) invoke
`Owner.ForceUpdateComponents(false)` strictly on static or tick-disabled live non-template owners, and ownerless
`REATTACH_SCENE` and `D` are pure scene/render proxy refreshes (`LayerAbsent` / `HeadlessPresentation`); (3)
`ParticleSystemComponent` `StopAudio` requires non-null `SourceComponent`, non-zero `AkPlayingId`, and `IsPlaying`
(`LOOPING_UNREAD` zero `AkPlayingId` is not playing), `PHYSX` is a rendering-tier config boundary, `SetTemplate(None)`
resets and clears `bAcceptsLights` and `WarmupTime` without activate/reattach, and `ActivateSystem` with null `Template`
skips delay/audio steps while updating `bIsActive`, `bHasBeenActivated`, and `LastRenderTime`; (4)
`SpawnPickupParticles` calls `DestroyPickupParticles` when `PickupParticles` is null, loads
`GD_AnemonePackageDef.ItemSetDef_Anemone` and reads `RainbowRarityLocatorStickOverride` on `RARITY_Rainbow`, and
`InitializePickupForRBPhysics` `NO_ASSET` calls `InitializeRBPhysics` (`Actor.InitRBPhys`, default `LayerAbsent`, with
the logged at-rest no-op strictly within decision `2026-12-04-32` R3's L5 `WillowItem` scope); (5) `ForceSkelUpdate`
runs zero-dt `TickAnimNodes`, `TickMorphTargets`, `UpdateLOD`, `UpdateSkelPose`, and `ConditionalUpdateTransform` with
temporary `LastRenderTime`, `SetActorCollision` `OWNER_STEP` calls `Owner.FindTouchingActors`
(`LayerAbsent("spatial collision")`), and `FindAnimNode` (`GATHER`: depth-first pre-order `GetNodes`) and
`FindSkelControl` (`FOREIGN`) perform zero `Outer` or copy-membership checks; (6) 16 pure residency/harness guards
reclassify to `LayerAbsent`, and `FlagExpressionEvaluator` (`particle_effect.rs:222`, walking `FlagChain` /
`FlagDefinition` / `TimeSeconds`) requires transitive residency and loaded-code preflight before reclassification.
Workspace sanity census on `origin/main` `46d458852`: 1,114 non-comment `NotRead` calls across 204 production files. No
code changed in this branch, so no measured number on `main` moved. Visual and real-game parity: not run (UNVERIFIED in
the running game). Decision `2026-12-05-119`.

**ANALYST-COMBAT-TIMERS-AND-RECENT-DAMAGE-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-combat-timers-and-recent-damage-gaps from main 67c36a1af):** AI-assisted (Antigravity). Decision
`2026-12-05-111` and verification record `docs/verification/NATIVE_COMBAT_TIMERS_AND_RECENT_DAMAGE_GAPS.md` analyze the
14 listed literal `NotYet::not_read(...)` stops across three files on `67c36a1af` (docs only; Rust implementation and
reclassification remain pending in follow-up implementer lanes):
`crates/ow-combat/src/protection_timer.rs` (`L133`, `L144`, `L156`, `L201`, `L279`),
`crates/ow-combat/src/recent_damage.rs` (`L254`, `L301`, `L306`, `L309`, `L314`), and
`crates/ow-world/src/timers.rs` (`L212`, `L224`, `L258`, `L265`), plus 3 `NATIVE_INDEX.md` rows and cross-links in
`NATIVE_DOWN_TIMERS.md`, `NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md`, and `NATIVE_ENGINE_CORE.md`. Every binary-derived
rule is `UNVERIFIED` in the running game (no bl-sdk session). No Rust code edited; docs gates (`decisions_index`,
`leak_gate`, `git diff --check`, LF/BOM/7-pipe/hygiene, `merge-tree`) checked on `HEAD`.

**ANALYST-LOOT-MAYA9-EQUIP-LOCALIZE-AND-BMU-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-loot-maya9-equip-localize-and-bmu-gaps from main 67c36a1af):** AI-assisted (Antigravity).
NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md supplies clean-room evidence for follow-up Off implementer PRs closing
all 11 remaining literal `NotYet::not_read` stops across six files on `67c36a1af` (`loot_gamestage.rs:62,118`,
`maya9.rs:68,120`, `damage_type.rs:112,121`, `firing_mode.rs:117,122`, `localize.rs:222,237`,
`blackmarket_upgrade.rs:142`; runtime refusals remain on `main` awaiting implementation): (1)
`WillowPlayerPawn.GetGameStage` compares `GetExpLevel()` against static constant `GetMaximumPossiblePlayerLevelCap() =
80` (`50 + 11 + 11 + 8`) and returns `exp_level + GRI.OverpowerLevelModifier` unclamped on match; (2)
`FlagDefinition.ApplyFlagInitializationData` uses `FlagToSet`/`ChanceTrue`/`Duration` (ignoring `ProbabilityTrue`),
audits all 7 `FlagValueResolver` classes (5 empty setup no-ops; only `RuleEngineFlagValueResolver` registers `FlagToSet`
on `RuleEngine`), always evaluates `Duration`, draws CRT `rand() / 32767.0f`, and writes flag-record state; (3)
`BalanceModifierDefinition.ApplyPlayThroughBasedPlayerAttributeEffects` computes clamped effective level (`[50,
max_effective_cap]` with owned DLC caps + up to 10 OP), looks up `WillowGlobals.PlayThroughBasedBalanceModifiers`
(indexed by 1-based `PlaythroughToBalance - 1`), scans `BalanceModifiers` backwards for `MinEffectiveLevel <=
effective_level`, and applies `AttributeEffectsForPlayers`; (4) all 5 residency guards across `loot_gamestage.rs`,
`damage_type.rs`, and `firing_mode.rs` are load-free native reads -> reclassify to `LayerAbsent("ow-defs")`; (5)
`Object.Localize` performs zero `[N]` array-key parsing (literal case-insensitive key lookup, duplicate keys last-wins), applies
`.int` `%`->`` ` `` and `\\` line continuation, preserves unescaped embedded `"` inside quoted values with
`\\`/`\"`/`\n`/`\XY` hex escapes, replaces `\n`/`\r`/`\t` on unquoted `.int` values, and skips `###` cut when not ready;
(6) `blackmarket_upgrade.rs:142` is Reference-only -> reclassify to `NotPorted` (also confirms exact
`WillowPlayerController` cast and read-only write overrides). No code changed, so no measured number on `main` moved.
UNVERIFIED in game. Decision `2026-12-05-115`.

**ANALYST-MISSION-VENDORS-AND-ATTR-RESOLVER-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-mission-vendors-and-attr-resolver-gaps from main 67c36a1a):** AI-assisted (Antigravity).
NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md supplies clean-room evidence for a follow-up Off implementation
closing all 13 remaining literal `NotRead` stops across `crates/ow-mission/src/interactive.rs` (4),
`crates/ow-mission/src/vendors.rs` (3), `crates/ow-attr/src/value_resolvers/currency.rs` (2),
`crates/ow-attr/src/value_resolvers/random.rs` (2), and `crates/ow-ai/src/awareness/iterators.rs` (2) (runtime
refusals remain on `main` awaiting implementation): (1) `WillowPlayerController` golden-key count
(`GetNumGoldenKeysAvailable` summing 3-byte profile records locally and returning `RemoteNumGoldenKeysAvailable`
remotely), `PayForUsedObject` silent no-op without `WillowPlayerReplicationInfo`, exhaustive 28-class `IUsable`
cost-query census across all 6 core packages (`WillowInteractiveObject`, `WillowAIPawn`, `WillowPawn`,
`InteractionProxy`, `WillowTrigger`, `WillowVehicle`), and `WillowInteractiveObject.IsComponentUsable` shared across
all 13 interactive-object classes; (2) `WillowVendingMachine.GenerateInventory` two-phase attachment roll (30-slot
cap, featured stage/awesome override, completed-`MissionItemDefinition` filter, no deduplication), player sell and
buy-back prices (`WillowInventory.GetMonetaryValue` raw `MonetaryValue * Quantity`), and authority `WillowGameInfo`
shop reset countdown (10 s `WillowGameReplicationInfo` resends, `bIsShopping` deferral, `IShop.ResetInventory`
dispatch, client tick); (3) `CurrencyAttributeValueResolver` `WillowPlayerReplicationInfo` cast confirmed at high
confidence, Reference-only `refused` reclassification, and correction to `NATIVE_ATTR_RESOLVERS.md`
(`AddAttributeModifier` and `SetAttributeBaseValue` call `SetCurrencyOnHand` immediately, only
`RemoveAttributeModifier` is a false no-op), plus `RandomAttributeValueResolver` integer `span > 512` single-precision
`f32` multiply and constant-false write stubs across `Random`, `AmmoDropWeight`, and `Constraint` resolvers; and
(4) `TargetIteratorPrioritizeNearbyTarget` (`MaxDistance <= 0.0`) and `WillowTI_PrioritizeIdle`
(`MaxAICurrentlyTargeting <= 0` / absent) unguarded `f32` division with ordered IEEE-754 comparison clamping (`0/0` `NaN` -> `1.0`)
and direct `OnePriority = 1.0` for non-`WillowPawn` / non-`WillowInteractiveObject` targets. No code changed in this
PR, so no measured number on `main` moved. UNVERIFIED in game. Decision `2026-12-05-113`.

**ANALYST-WORLD-LEVEL-CONTROL-AND-SPAWN-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-world-level-control-and-spawn-gaps from main 67c36a1af):** AI-assisted (Antigravity). Decision
`2026-12-05-109` and verification record `docs/verification/NATIVE_WORLD_LEVEL_CONTROL_AND_SPAWN_GAPS.md` audit and
close all 14 remaining literal `NotYet.not_read(...)` stops across six `crates/ow-world` files on `67c36a1af`:
`spawn_balance.rs` (`L62`, `L68`), `touch_trace.rs` (`L60`, `L65`), `world/all_controllers.rs` (`L49`, `L90`),
`world/anim_node_lookup.rs` (`L193`, `L200`, `L211`), `world/control_arrays.rs` (`L167`, `L179`, `L206`), and
`world/physx_level.rs` (`L129`, `L138`), plus 6 `NATIVE_INDEX.md` rows and cross-links in all 6 cited `NATIVE_*.md`
notes. Every binary-derived rule is `UNVERIFIED` in the running game (no bl-sdk session). No Rust code edited; docs
gates (`decisions_index`, `leak_gate`, `git diff --check`, LF/BOM/7-pipe/hygiene, `merge-tree`) checked on `HEAD`.

**ANALYST-VM-INTERFACE-INSTANCING-AND-PICKUP-SPAWN-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-vm-interface-instancing-and-pickup-spawn-gaps from main 67c36a1a):** AI-assisted (Antigravity). New native
verification note `NATIVE_VM_INTERFACE_INSTANCING_AND_PICKUP_SPAWN_GAPS.md` closes every remaining runtime `NotRead`
stop across `crates/ow-vm/src/interface_read_only.rs` (lines 111, 192), `crates/ow-world/src/actors/instancing.rs` (10
call sites via helpers at lines 444, 448), and `crates/ow-combat/src/l5_pickup_spawn.rs` (lines 260, 531, 1094) from
read-only Ghidra 12.1.4 inspection of `Borderlands2.exe` and all 9 installed script packages: zero lazy loads in
`Object.QueryInterface` (and its interface-table lookup) and all 19 `l5_pickup_spawn.rs` natives (`NotPorted` residency
boundaries); complete two-pass spawn instancing (property-copy pass flag `4194304` on object properties, CDO delegate
re-pointing, non-delegate self-reference unchanged, component-instancing pass flag `524288`, recursive nested instancing
with outer remapping, name-disambiguated inherited stand-ins, shared parent-CDO fallback); complete 15-class `Engine.WillowInventory.GetUniqueID` census (`Engine.Weapon` shares base `0`); and complete 3-class
`IWeaponBoneController` census (`WillowSkelControlLerpSingleBone`, `WillowSkelControl_RotateFlapFromFiring`,
`WillowSkelControl_RotateWeaponBoneFromFiring`) with `SkelControlBase.ControlName` matching and all 4
`NotifyWeaponBoneControl` actions (`0..=3`). No code changed in this branch, so no measured number on `main` moved.
UNVERIFIED in game. Decision `2026-12-05-102`.

**ANALYST-WORLD-PAWN-MESHES-ONLINE-MISSION-NUMBERS-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-world-pawn-meshes-online-mission-numbers-gaps from main 67c36a1af):**
AI-assisted (Antigravity). Decision `2026-12-05-97` and `NATIVE_WORLD_PAWN_MESHES_ONLINE_MISSION_NUMBERS_GAPS.md` close
all 15 remaining `NotRead` paths across `crates/ow-world/src/world/pawn_meshes.rs` (5), `online.rs` (5), and
`mission_numbers.rs` (5) for follow-up implementer lanes (all binary-derived rules UNVERIFIED in the running game):
(1) `pawn_meshes.rs`: cooked `SkeletalMeshComponent` property order confirms `Mesh.RootMotionMode = 3` (`RMM_Accel`)
and `Mesh.RootMotionRotationMode = 1` (`RMRM_RotateActor`) with zero lazy loads (`NO_HELPER` and unloaded/failed
`BodyClass` -> `NotPorted`); (2) `online.rs`: 9-package census confirms `Engine.GameInfo.ChangeName` has 0 subclass
overrides and `OnlineSubsystemSteamworks` is the sole concrete `OnlineSubsystem` in PC BL2, `WillowPlayerInput.SetupInputDevices`
is pure native input-device/keybind table rebuilding (`NotPorted`), and `OnlineSubsystemSteamworks.Init` sets
`PlayerInterface = this` and Steamworks login state (`OnlineSetUp` gates -> `NotPorted`); (3) `mission_numbers.rs`: 0
strict `WillowGameReplicationInfo` subclasses and sole `WillowPlayerController` subclass (`WillowPendingLevelPlayerController`)
is pure script (no C++ `GetCurrentPlaythrough` override), `GetActiveMissionNumber` dereferences `GetAllMissions` entries
unchecked (`None` -> `Script` bad data), and `WillowGFxMovie3D.FocusOn` Y-clamp uses exact IEEE 754 `if y < -bound {
-bound } else if y < bound { y } else { bound }`. Docs only; no Rust build or code edits run.

**ANALYST-ATTR-DAMAGE-TYPE-AND-STORAGE-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-attr-damage-type-and-storage-gaps from main 21cb3aee9):**
AI-assisted (Antigravity). Decision `2026-12-05-93` and `NATIVE_ATTR_DAMAGE_TYPE_AND_STORAGE_GAPS.md` close all 12
remaining `NotRead` paths across `crates/ow-attr/src/value_resolvers/damage_type.rs` (6) and
`crates/ow-attr/src/storage.rs` (6) for follow-up implementer lanes (all binary-derived rules UNVERIFIED in the running
game): (1) `WillowGame.DamageTypeAttributeValueResolver` `GetValue` evaluates `ValueIfNotMatched` first, casts `Context`
via `IsA(WillowWeapon)` (returning `ValueIfNotMatched` for any non-weapon context), runs `StaticGetWeaponDamageType`,
compares exact object names (name and instance number) across `DamageTypes`, and performs zero lazy loads (reclassifying unloaded/slotless/Reference
stops to `NotPorted`); (2) full cooked-package census (0 flagged non-numeric stack/notify or `BoolProperty` fields; 4
plain-flagged `Core.Object.Flag` `StructProperty` fields) plus 17-class `Property` override audit confirms non-numeric
attribute properties return `0.0` on read and no-op returning `true` on plain add/remove/set-base; and (3) exhaustive
2,355-class sweep of `Borderlands2.exe` enumerates all 8 and only 8 `OnAttributeValueChanged` overrides (`ResourcePool`,
`Skill`, `WillowWeapon`, `WillowInteractiveObject`, `WillowPlayerReplicationInfo`, `WillowGameInfo`,
`WillowInventoryManager`, `WillowPlayerPawn` — exact bijection with all 13 notifying properties), with all other 2,328
classes inheriting `Object`'s empty no-op (`NoEffect`). Docs only; no Rust build or code edits run.

**ANALYST-GAMEPLAY-BALANCE-SKILLS-AND-VM-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-gameplay-balance-skills-and-vm-gaps from main 67c36a1af):** AI-assisted (Antigravity).
NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md analyzes the 13 listed `NotYet::not_read` stops (plus confirms load-free
residency at `default_physics.rs:105` and covers shared `WeaponTypeAttributeValueResolver` at `manufacturer.rs:37`)
across 11 Rust files (`ow-attr`, `ow-balance`, `ow-combat`, `ow-mission`, `ow-skills`, `ow-vm`) on `origin/main`
`67c36a1af`; analysis is complete for these 13 listed stops, while the runtime refusals remain present on `main` until
implementer PRs land (other stops outside this list stay tracked separately; `ow-balance`'s Off playthrough modifier has
since landed on `main` in `#872` while `ParityMode::Reference` remains untouched): (1) `ManufacturerAttributeValueResolver` (`WillowInventory.GetManufacturer()` pure virtual on abstract base,
`DefinitionData.ManufacturerDefinition` on `WillowWeapon`/`WillowItem`) and `WeaponTypeAttributeValueResolver`
(`WillowWeapon` check) both evaluate `ValueIfNotMatched` once before matching and return that saved value on misses or
non-matching contexts, and `PlayerSkillAttributeValueResolver` hashes `AssociatedSkill == None` into
`PlayerSkillTree.SkillDefinitionToIndex` -> miss -> `0.0` (reading `PlayerSkillTreeSkillData.Grade`); (2) UVHM item
stage cap adds `min(OverpowerLevelModifier, 10)` only when `GetMaxExpLevel == 80` and returns the cap directly with zero
Overpower bonus for partial pack subsets, `GetExpPointsRequiredForLevel` evaluates the full
`GlobalsDefinition.ExpPointsRequiredForLevel` `AttributeInitializationData` against `WorldInfo` for positive requested
levels (including level `1`) on warm calls and refreshes cached level-1 first on cold/dirty calls before evaluating
requested levels above `1` (shifting/clamping only when cached level-1 `> 0`; non-positive requests `level <= 0`, cold
level-1 reuse vs second evaluation, and full dirty-flag triggers remain open/`UNVERIFIED`), and
`WillowRegionDefinition.GetRegionGameStage` reads `DownloadableExpansionDefinition.RegionBalanceData` (clamped against
`GlobalsDefinition.RegionBalanceData.Num() - 1`); (3) `default_physics.rs:105` is load-free (`LayerAbsent("ow-defs")`),
5-class `WillowPawn.GetDefaultPhysics` census gives `ObjectArchetype.Physics` (or `PHYS_Falling`) for
`WillowPawn`/`WillowPlayerPawn` and shared AI logic for `WillowAIPawn`/`WillowAICranePawn`/`DeployableTurretActor`,
null/non-`Pawn` `ObjectArchetype` is an exact no-op in `SetDefaultPhysics`, `Actor.SetCollision` clears `Touching`,
delivers `UnTouch` to both the initiating actor and touching neighbors, and clears cached collision state on attached
collidable `PrimitiveComponent`s before storing new flags when disabling collision (one-sided/null `Touching` entries
and Kismet touch events remain open/`UNVERIFIED`), writes the three collision booleans, refreshes live attached
components on non-CDO actors before `CollisionChanged` (scoping any headless no-op strictly to physics-scene work), runs
the spatial overlap query when enabling collision, fires `CollisionChanged`, and marks `bNetDirty` true, and
`AttributeStartingValuesNew` is pure script
(`WillowPawn.GetAttributeStartingValuesFromCharacterClass` applying `AttributeCategory.Attributes` after each class's
`AttributeStartingValues` in parent-first order); (4)
`WillowPendingLevelPlayerController` is the sole `WillowPlayerController` subclass (pure script, 7 functions, zero
`GetCurrentPlaythrough` overrides) and `SkillEffectManager.DeactivateAllSkillsForInstigator` calls `Skill.Deactivate` in
a live-index traversal over `ActiveSkills`; (5) string-to-float calls `MSVCR100.DLL::_wtof` (returns `0.0` on C99
hex-float strings) and opcode 66 decimal `DelegateFunction` runs one unified dispatch path for local and instance
delegates (clearing pending-kill slots in place, preserving `ow-vm`'s decoded operand roles, and invoking the declared
fallback only when the slot is known to have no source link — refusing/deferring unknown-linkage unbound calls before
evaluating arguments). No code changed in this
branch, so no measured number on `main` moved. UNVERIFIED in game. Decision `2026-12-05-118`.

**ANALYST-STANCE-AND-DEATH-TOSS-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-stance-and-death-toss-gaps from main 221bff25f):**
AI-assisted (Antigravity). Decision `2026-12-05-90` and `NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md` analyze the 12 listed
`NotRead` paths across `crates/ow-combat/src/stance.rs` (6) and `crates/ow-combat/src/death/toss.rs` (6) for follow-up
implementer lanes (docs-only; runtime refusals remain present on `main` until an implementer PR lands, and all
binary-derived rules are UNVERIFIED in the running game): (1) `WillowPawn.SetStance` aim-disable rotation branch copies
`Pawn.DesiredRotation = Pawn.Rotation` and invokes `Controller.SetRotation(Pawn.Rotation)` preserving all landed
`Actor.SetRotation` outcomes (`bDeleteMe`/static/immovable rejection, equal-rotation early success before
attachment/collision checks, and collision/attachment refusals); (2) `WillowAIPawn.SetStance` (shared by
`WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor`) runs four post-base hooks after base returns `true`
(Hook 1 `bAllowMovementDodges` + parent-walked `MovementDodgeTime` `DoMovementDodge` timer via 15-bit `rand()`, Hook 2
`MyWillowMind.FacingPolicy = 1`, Hook 3 `SMComponent.StopAny()` only on active `SpecialMove_Turn` noting `StopAny` is
already bound as a presentation no-op in `death.rs:75-86`, Hook 4 `GetNavigationHandle()` navmesh refresh with
on-demand `ClientNavigationHandle` creation on `NM_Client`, classifying absent timer/special-move/navmesh layers as
`LayerAbsent` and documenting `OnExitStance`/`OnEnterStance` post-event `after_partial_writes` handling); and (3) zero
package or on-demand asset loads across stance and loot-toss routines (distinct from Hook 4's on-demand client
navigation-handle creation on `NM_Client`), reclassifying all 9 residency/CDO/cross-crate boundaries (`stance.rs`
`NOT_LOADED`/`CRATE_OWNED` and `death/toss.rs` `resident`) from `NotRead` to `LayerAbsent` (`ow-defs` /
`ow-behavior`). Docs only; no Rust build or code edits run.

**ANALYST-AI-FACTORY-RETURN-AIDEF (2026-12-05, pc-hummer, docs only, on docs/native-ai-factory-return-aidef from main
36afe723):** AI-assisted (Antigravity). Addendum in NATIVE_AI_CLEAR_STATE.md section 1.6 records the analysis for the
pre-landing integration blocker observed when combining `#906` (`ClearState` `NodeList` guard) with an earlier revision
of `#909` (before commit `4e12108`) that bound the shared cooked `AIDef` onto `AIComponent.AIDef`: (1)
cooked `Ice_Dynamic.upk` census shows `AIDef_PrimalBeastAdult` carries 10 cooked `Action` templates (and 3 `Resource`
entries) across 14 `NodeList` entries and `AIDef_PrimalBeastBaby` carries 5 cooked `Action` templates (0 `Resource`)
across 7 entries; (2) in `Borderlands2.exe`, `AIFactoryBase.ReturnAIDef`, `AIDefinition.Reset`,
`AIFactoryBase.ReturnActionSequence`, and `ActionSequence.Reset` run unconditionally (never skipping reset when absent
from `AIDefinitionRecords`), wiping every `NodeList[*].Action` to `None`, running `ActionSequence.ScriptCleanUp` (empty
on `ActionSequence` and `Action_Patrol`), returning `ParentSequence`/`ChildSequence`, calling `EndLatentAction`, and
clearing flags/rule/factory pointers; (3) `Default__WillowAIComponent`, `WillowMind.Possess` /
`InitializeCharacterClass`, and `WillowAIPawn.PostSpawn` all leave `AIComponent.AIDef == None` until `InitAI` binds a
private per-AI runtime clone via `TheAIFactory.GetAIDef` / `GetActionSequence` (while the cooked asset stays on
`AIClass.AIDef`). Commit `4e12108` on open PR `#909` already implements the fix (`adopt` preloads `AIClass.AIDef`
without binding the shared cooked asset onto `AIComponent.AIDef`), pending landing on `main` and final gate measurement.
No code changed in this PR, so no measured number on `main` moved. UNVERIFIED in game. Decision `2026-12-05-52`.

**ANALYST-RESOURCE-POOL-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-resource-pool-gaps from main
ef0b55b3):** AI-assisted (Antigravity). NATIVE_RESOURCE_POOL_GAPS.md supplies clean-room evidence for a follow-up Off
implementation closing all 16 behavioural `NotRead` gaps across `crates/ow-combat/src/hit/pools.rs` (14 total; 5
loader/residency guards kept) and `crates/ow-world/src/pools.rs` (8 total; 1 service-wiring guard kept; runtime refusals
remain on `main` awaiting implementation): (1) shared `ResourcePool` post-stamp hook across all 5 subclasses (4 empty
no-ops; `ShieldResourcePool` runs the shield-primed hook on **both** `ResetIdleTimer` and `SetCurrentValue`,
correcting `ow-world`'s `SetCurrentValue` assumption, and unchecked `ShieldDef` maps to `VmError::Script`); (2)
`ResourcePoolManager.CreatePoolAtIndex` spawning when `Mgr` is `None` and `PoolDef` is non-`None`, cross-manager
`DeletePool` deleting `PoolRef`'s `Resource` from `Mgr`, and `ApplyCharacterClassStartingValues` passing
`bReinitializeExistingPool = false` with no upfront non-authority/unspawned-manager refusal (closing
`NATIVE_CLASS_STARTING_VALUES.md` open question 3); (3) complete 3-tree `IResourcePoolProvider` census (`Controller`,
`GameReplicationInfo`, `WillowVehicleBase`/`WillowVehicle`), generic `ResourceContextResolver` dispatch and `None` on
non-providers in `query_pool`, and `Controller.GetResourcePoolForResourceDefinition` driven-`WillowVehicle` fallback;
(4) complete 5-class `WillowPawn` census for `GetExpLevel`, `IsStaggered`, and 3-class `DropCombatPerch` (full drop
body read; projectile init boundary maps to `LayerAbsent`). No code changed, so no measured number moved. UNVERIFIED in
game. Decision `2026-12-05-44`.

**ANALYST-L14-BLEED-OUT-RESPAWN (2026-12-05, pc-hummer, docs only, on docs/native-l14-bleed-out-respawn from main
c4e7c3cd1):** AI-assisted (Antigravity / Gemini 4 Neon). [NATIVE_L14_BLEED_OUT_RESPAWN.md](NATIVE_L14_BLEED_OUT_RESPAWN.md)
traces the full Link 14 (`bleed_out_respawn`, `bleed:50`) UnrealScript call graph and supplies clean-room evidence for
future Off implementations of all 19 remaining unread/partial/unported Link 14 native functions (`Skill.GetSkillState`,
`Skill.IsSkillForInstigator`, `Core.Object.NotEqual_InterfaceInterface`, `WillowPlayerController.GetInjuredDefinition`,
`WillowHUD.GetHUDMovie`, `WillowHUD.StartFade`, `Pawn.SetAnchor` exact fields,
`WillowGlobals.GetVehicleLifetimeManager` lazy spawn, `VehicleLifetimeManager.NotifySetCinematicMode`,
`WorldInfo.GetStreamingPersistentMapName`, `SkeletalMeshComponent.GetBoneLocation`,
`PrimitiveComponent.SetRBCollidesWithChannel`, `MaterialInterface.GetMaterial`,
`ParticleSystemComponent.DeactivateSystem`, `Emitter.SetTemplate`, `EmitterPool.SpawnEmitter`,
`WorldSoundManager.StaticPlayWorldAkEvent`, and `WillowEffectCoordinator.PushEffect` / `PopEffect`), plus
`Actor.Trace`'s `WillowPlayerPawn` source virtual (`T3` analysis closed; runtime refusal remains on `origin/main`
awaiting implementation) and approved Hub rulings L14-R1..L14-R3 (Option A) (including `Actor.SetLocation` in
`ResurrectAtLocation`). No code changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-11`.

**ANALYST-INVENTORY-GLOBALS-AND-MATERIAL-INSTANCES-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-inventory-globals-and-material-instances-gaps from main 36afe723):** AI-assisted (Antigravity).
`NATIVE_INVENTORY_GLOBALS_AND_MATERIAL_INSTANCES_GAPS.md` documents the 13 recorded `NotRead` stops across
`crates/ow-inventory/src/globals.rs` (7 sites) and `crates/ow-inventory/src/equip/material_instances.rs` (6 sites):
(1) `WillowGlobals.GetGlobalsDefinition` first-load path (both null and non-`GlobalsDefinition` values) overwrites
`TheGlobalsDefinition` from `DefaultGlobalsDefinitionName` and numbers `ChallengeList.PlayerChallenges`
(`ECT_LevelObject` writes `LevelChallengeObjectGroupIdx` from 0, skipping 20 and base-game `Fyrestone_FindChest`,
halting past 127; `ECT_DesignerTriggered` writes `LevelChallengeOneOffIdx` from 0); (2) `PopulationMaster` and
`WillowPopulationMaster.RemoveSpawnedActor` (all 2 classes in hierarchy + all 8 `PopulationOpportunity` subclasses)
handles `VehicleSpawnStationSlots` removal and authority `GRI.PlayerSpawnedVehicles` sync, re-entrant `OpportunityList`
scanning, `ActiveActorCost`, `OnActorDeath`/`AllActorsRemoved`, `bIsDead` vs `bShouldRemove` deferred compaction,
`ActorsRemovedWhileUnloaded`, and exact write-free no-op when untracked; (3) `MeshComponent.GetMaterial` exhaustive
4-family dispatch across all 20 subclasses (`SkeletalMeshComponent`, `StaticMeshComponent` LOD 0 `MaterialIndex`,
`ApexComponentBase` `ApexAsset`, base `MeshComponent`) and `MaterialInstance.SetParent`/`SetVectorParameterValue`
exhaustive 3-class dispatch (`MaterialInstance`, `MaterialInstanceConstant`, `MaterialInstanceTimeVarying`); and
(4) reclassifies all 7 host class-load / residency / stand-in stops to `NotPorted`. No code changed, so no measured
number moved. UNVERIFIED in game. Decision `2026-12-05-83`.

**ANALYST-ANIM-TREE-COPY-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-anim-tree-copy-gaps from main
ef0b55b3):** AI-assisted (Antigravity). NATIVE_ANIM_TREE_COPY_GAPS.md documents clean-room contracts for the nine
recorded behavioural `NotRead` stops in `crates/ow-world/src/world/anim_tree_copy.rs` (runtime stops await the
follow-up implementation lane): complete 59-class `AnimNode` link fix-up census (54 no-ops, 3 AimOffset adding
`WillowAnimNodeAimOffset_BoundaryTurret`, 2 AnimTree), complete 7-class `MorphNodeBase` gather/copy/init
(`RootMorphNodes`, `NodeConns[i].ChildNodes[j]`, `InitMorphNodes`), `ROOT_CHILDREN` (`AnimTree`/`WillowAnimTree` root
copy + `Children[0].Anim`-only remap), `REBUILD` (`bRebuildAnimTickArray` clearing `Children[1..].Anim` on
`Engine.AnimNodeSlot` subclasses), `PARENTS` (2-implementation `BuildParentNodesArray`), `TAG_COLLISION` (`Transient`
`NodeTickTag`, archetype reset to the class default object with zero field writes, direct `BuildAnimTickArray` tag
check), `IN_STATE` (zero state-scoped `PostInitAnimTree` overrides in cooked packages), complete 5-override
`PostInitAnimTree` census (adding `Engine.SkeletalMeshActorMAT` and `Engine.SVehicle`), and `OWN_MESH`
(`Engine.Pawn.CacheAnimNodes` scanning `Mesh.AnimTickArray` for `Engine.AnimNodeSlot` subclasses into `Pawn.SlotNodes`).
No code changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-37`.

**ANALYST-ANIM-NODE-INIT-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-anim-node-init-gaps from main
ef0b55b3):** AI-assisted (Antigravity). NATIVE_ANIM_NODE_INIT_GAPS.md documents clean-room contracts for all remaining
behavioural `NotRead` stops in `crates/ow-world/src/world/anim_node_init.rs` (runtime stops await the follow-up
implementation lane): `ON_INIT` (confirmed `OnInit` event), `SEQUENCE_CHANGE` (`CachedBoneAtoms` clear +
`AnimMetaData_SkelControl` / `AnimMetaData_SkelControlKeyFrame` cleanup on `MetaDataSkelControlList`), `CAMERA`
(`StopCameraAnim` base vs `WillowAnimNodeSequence` override), `ADDITIVE_AUTO_NAME_ISSUING` (unconditional `"Add_None"` +
`SetAddAnim`) and `ADDITIVE_LINKUP` (`AnimSet.GetMeshLinkupIndex` building `LinkupCache` / `BoneToTrackTable` /
translation flags), `set_active_child` (`AnimNodeBlendList.SetActiveChild` shared by all 20 subclasses +
`AnimNodeSlot.SetTargetAnim` shared by all 4 subclasses including `OnAnimEnd`), `ENTRY_WEIGHTS`
(`AnimNodeSpecialMoveBlend` / `WillowAnimNode_WeaponRecoil` per-bone entry weight builder), and a complete 59-class
`Engine.AnimNode` census across all nine cooked code packages (46 classes mapped to existing A-H/Slot with
`WillowAnimNode_AddCameraBone` builder override, plus 13 classes across 12 dedicated Engine/WillowGame `InitAnim`
overrides including `AnimNodeCrossfader` -> B). No code changed, so no measured number moved. UNVERIFIED in game.
Decision `2026-12-05-35`.

**ANALYST-BODY-COMPOSITION-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-body-composition-gaps from main
ef0b55b3):** AI-assisted (Antigravity). NATIVE_BODY_COMPOSITION_GAPS.md resolves all remaining analyst evidence gaps in
`crates/ow-world/src/world/body_composition.rs` (runtime refusals remain on `main` awaiting implementation): (1)
`ReattachWeapons` (`REATTACH_UNREAD`, `REATTACH_OVERRIDE`, `HELD_WEAPON`) and `MESH_NOT_SKELETAL`
(`WillowPawn.ReattachWeapons` sole definition in all 9 UPKs; `WillowWeapon.AttachThirdPersonMeshToComponent` pure
reflected-state early exit on `ThirdPersonMesh == None`, third-person visual `NotPorted` when non-`None`); (2)
`SOCKET_DETACH` (`Engine.ActorComponent.DetachFromAny`), `SOCKET_PARENT_ANIM` (`ParentAnimComponent != None` skips
`Attachments`/`AttachedToSkelComponent` while still returning `true`), `SOCKET_DECAL` (`bAcceptsDynamicDecals = true` +
`BeginDeferredReattach` via `component_setters.rs`), `ACTOR_SOCKETS` (`Engine.SocketComponent` lookup +
`GetWorldBodyAttachmentBase` delegation), and `other_target` (all 130+ non-`SkeletalMeshComponent` classes inherit
`Engine.ActorComponent.WorldBodyAttachComponent`); (3) `REBUILD` (reverse entry teardown + empty + rebuild),
`CLIENT_APPLY` (`ApplyReplicatedInstanceDataState`), `MENU_MODES` (`EBodyCompositionApplicationMode` 1/2/4/5 visibility
toggles via `component_setters.rs`), `OBJECT_TEMPLATES` (`IDT_Object` `SkelControlBase` +
`IDT_ActorTemplate`/`IDT_PickupTemplate` spawning as `IDT_Actor`), `unknown_type` (`Made::No`), and `HIT_REGION` (gore
visual replay + `BodyHitRegionDefinition.BehaviorProviderDefinition` registration in `BehaviorKernel`, exact no-op when
`None`/empty). Zero Hub rulings needed. No code changed, so no measured number moved. UNVERIFIED in game. Decision
`2026-12-05-31`.

**ANALYST-SET-PHYSICS-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-set-physics-gaps from main ef0b55b3):**
AI-assisted (Antigravity). NATIVE_SET_PHYSICS_GAPS.md (decision `2026-12-05-27`) documents clean-room behavioral
contracts for the recorded unread native gaps in `crates/ow-world/src/world/set_physics.rs` across all 410
`Engine.Actor` subclasses (339 native + 71 script-only; runtime refusals remain on `main` awaiting implementation):
(1) all 7 `SetPhysics` overrides (`Actor`, `Pawn`, `SVehicle` mode filter with `bAllowPhysFlying`, `WillowPawn`,
`WillowAIPawn`, `DeployableTurretActor` forcing `PHYS_Custom (14)`, and `ApexDestructibleActor` / `WillowAICranePawn`
no-ops); (2) `WillowAIPawn` `NAV_MESH` (`MyWillowMind.WillowNav`, `FixMode == PathFix_Failed`,
`CachedPathParams.SearchExtent`, `ActiveSpecialNavMeshMove == GBXNAVSPECIALMOVE_ForceMoveToDestination`, `Anchor`
validity) and `RIGID_EVENT` (`WillowAIPawn.Stagger(None)`); (3) all 4 `SetBase` overrides across all 410 `Actor` classes
(`Actor` + 5 forwarding overrides, `Pawn` writing `Floor`, `WillowAIPawn` restoring non-zero `Floor` when
`AIClass.bIsCrawler`), resolving `BASE_CLEAR` and `BASE_SETTER`; (4) all 4 `FindBase` / 2 `FindFloor` overrides
(`NavigationPoint`/`TargetPoint`/`DynamicPylon` no-op when `WorldInfo.bBegunPlay`, `DeployableTurretActor`,
`WillowVehicle` fallback) and `BASE_EXTENT` (cylinder-extent fallback to `Engine.Actor.GetBoundingCylinder`); (5)
`Engine.CylinderComponent` swept-box line test equations and remaining geometry/residency boundaries. Zero Hub rulings
needed. No code changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-27`.

**ANALYST-INVENTORY-PICKUP-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-inventory-pickup-gaps from main
ef0b55b3):** AI-assisted (Antigravity / Gemini 4 Neon). NATIVE_INVENTORY_PICKUP_GAPS.md (decision `2026-12-05-24`)
documents clean-room behavioral contracts for the remaining unread native gaps (`NotRead`) in
`crates/ow-inventory/src/pickup.rs`, `pickup_targeting.rs`, and `pickup_cost.rs` (runtime refusals remain on `main`
awaiting implementation): (1) `pickup.rs`: `GetInventoryPawn` / `GetPawnInventoryManager` vehicle/driver resolution
across all 21 `Pawn` subclasses, 9-UPK `DroppedPickup`/`IPickupable` census (`DroppedPickup` and `WillowPickup` are the
only two implementers/subclasses; `DroppedPickup.Pickupable_IsEnabled` returns `true`,
`GetPickupableInventoryDefinition` returns `None` on null `Inventory` and calls `WillowInventory`'s native
`GetInventoryDefinition`, and `Engine.Weapon` shares `Engine.WillowInventory`'s `None` stub for 15/15 coverage); (2)
`pickup_targeting.rs`: `WillowGlobals.GetGlobalsDefinition` first-load and challenge numbering, HUD suspend query
(`IsDead` + `Controller.IsUsingVehicle(true)` across all 21 `Pawn` classes and `DrivenVehicle`), post-score
`WillowPlayerPawn`-only cast, `shrink_step` `PlayerController.IsSplitscreenPlayer` rule, and unguarded `WPlayerOwner`
dispatch confirmation; (3) `pickup_cost.rs`: `IPickupable` cost query (`DroppedPickup` returns `false`, `WillowPickup`
reads `bCostsToPickUp`/`CostsToPickUpType`/`CostsToPickUpAmount`) and golden-key affordability/payment
(`GetNumGoldenKeysAvailable`, `RemoteNumGoldenKeysAvailable`, `CachedProfileSettings` setting `WPS_GoldenKeysEarned =
162`, returning `0` cleanly when `CachedProfileSettings == None`, `SpendGoldenKey`). Zero Hub rulings needed. No code
changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-24`.

**ANALYST-MAYA-ACTION-SKILL-FLAGS-AND-SPECIAL-MOVE (2026-12-05, pc-hummer, docs only, on
docs/native-maya-action-skill-flags-and-special-move from main ef0b55b3):** AI-assisted (Antigravity / Gemini 4 Neon).
`NATIVE_MAYA_ACTION_SKILL_TAIL.md` documents clean-room behavioral contracts for the remaining unread native behavior in
`crates/ow-skills/src/action_skill/flag_expression.rs` and `crates/ow-skills/src/action_skill/special_move.rs` (runtime
refusals remain on `main` awaiting a follow-up lane; every rule is UNVERIFIED in the running game; zero new Hub rulings
needed): (1) `FlagExpressionEvaluator`: timed tests `FLAG_HasBeenTrueForXSeconds` / `FLAG_HasBeenFalseForXSeconds` with
opposite-timestamp zeroing on state transitions (`flag_expression.rs:833`), 9-UPK `IRuleEngineOwner` census
(`GearboxMind` only), `IFlagProvider` across all 3 implementers (`RuleEngine`/`GearboxRuleEngine` do not auto-create
missing entries and use `GetContextSource()`, while `GearboxMind`/`WillowPlayerController` auto-create), all 6
`FlagValueResolver` subclasses (`ObjectFunction` missing-function `0.0` fallback, `Float`/`Int`/`Bool`-only return
handling, round-to-nearest-even; `ObjectProperty` copy-on-read; `Multiple` with 0 `IFlagProviderGroup` classes;
`FromContext`; `Transformed`), computed-flag `ValueResolver` hand-off (`SetValue` re-runs `ContextResolverChain`), and
`IsFalse` with neither field (`VmError::Script`); (2) `SpecialMoveComponent`: `IsLocalAuthority(None)` -> `false`,
`SetReplicatedSMData` across all 4 `SpecialMoveInterface` classes (`WillowInteractiveObject`/`WillowVehicle` match
`GearboxPawn`, `WillowPopulationPoint` is an exact no-op), `NextSpecialMove` reverse-prepended queueing and `Stop`
queue drain, completion callback missing-function no-op and zero-filled extra parameters, missing definition script
events (checked function lookup -> `VmError::Script`) plus `ClientStarted` `out SMData` write-back, and `Owner == None`
/ `Owner != SMI` actor separation in `Play` and `Queue` (`Queue` `Role < ROLE_Authority` unconditional server forward ->
`NotPorted`). No code changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-17`.

**ANALYST-ATTR-RESOLVER-GAPS (2026-12-04, pc-hummer, docs only, on docs/native-attr-resolver-gaps from main 0c70b77e,
merged with main 36afe723):** AI-assisted (Antigravity / Gemini 4 Neon). NATIVE_ATTR_RESOLVER_GAPS.md supplies
clean-room evidence and contracts for the six remaining `NotRead` native gaps in `crates/ow-attr/`: (1)
`EquippedInventoryAttributeContextResolver` (`IBodyPawn.GetAWillowPawn` and `WillowPawn` / `WillowVehicleBase`
implementations); (2) `AttributeSlotEffectAttributeValueResolver` and `IAttributeSlotEffectProvider`
(`GetInventoryDefinition` across `WillowWeapon` / `WillowItem` subclasses, `AttributeSlotMaxActivated` limit, first
activated `SlotName` match); (3) `ResourcePoolStateAttributeValueResolver` and `ResourcePool.IsResourcePoolInState`
(shared across all five pool classes; `bIntegerOnlyUpdates` truncation on `RPS_Filled`, double-precision `0.0001`
tolerance, `CurrentValue < MaxValue` on `RPS_Depleted`, `IsRegenerating != 0` on `RPS_Regenerating`); (4)
`TargetableAttributeValueResolver` (write virtuals all false; `IsChampion` across every native `ITargetable` class and
`DoesSpawnChampion` across all nine balance classes); (5) `INounAttributeProvider` open step 3 (`WillowMind` matches
`GearboxMind`; remaining pawn/weapon subclasses match their bases); and (6) `ObjectPropertyAttributeValueResolver` /
`ReadOnlyObjectPropertyAttributeValueResolver` (superclass lookup proven, missing properties return `0.0` / `false`,
plain non-attribute properties return `0.0` on `ObjectProperty` and read `Float`/`Int`/`Byte` on
`ReadOnlyObjectProperty`), and records approved Hub rulings R1-R2 (Off only: `0.0` for out-of-range enum bytes in
`AttributeSlotEffect`/`ResourcePoolState`, `false` for base/inventory `DoesSpawnChampion`). No code changed, so no
measured number moved. UNVERIFIED in game. Decision 2026-12-04-38.

**ANALYST-AI-HOLDS-AND-SCRIPTED-MOVEMENT (2026-12-04, pc-hummer, docs only, on
docs/native-ai-holds-and-scripted-movement from main 0c70b77e, merged with main 36afe723):** AI-assisted (Antigravity /
Gemini 4 Neon). NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md supplies clean-room evidence and contracts for the remaining
`NotRead` gaps in `ow-ai` (`actions.rs`, `movement.rs`) and `ow-combat` (`pools.rs`): (1)
`WillowAIComponent.Hold`/`Release`/`OnHold` (hard-attach `GetParent()` recursive check, pure-script `SetLookAtTarget`),
`AIComponent`/`WillowAIComponent` `InitAI` per-AI `AIDef` and action cloning, `GearboxMind`/`WillowMind` `InitSequence`,
`StopState` atomic clear and `GotoState('Auto')`, periodic-update lock (both `bInitialized` and `bInAtomicSection`),
`ActionSequence.IsActionReadyToFinish` across all 13 native subclasses (`StateFrame.Code == None`), and
`AIComponent.ActivateEvent`; (2) `WaitForPawnToTurn` (`WillowPawn.GetAimDirection`), tree-action vs rule-engine state
step (`Update()` then raw-delta step, no `ParentSequence` notice) and rule-engine `ParentSequence` cleanup
(`Rule.MyActionSequence`), `WillowMind.IsInScriptedMovement` (`FollowActor` `Pawn` `bDeleteMe` or `bIsDead` clear),
`GetPopOpDen`, `ShouldLookAtPlayer`, and `CheckForPerch` (`PerchAnimData.Key` == `BodyClass.BodyTag`); and (3)
`ApplyCharacterClassStartingValues` (`bReinitializeExistingPool = false` on all six `CreatePool` calls,
duplicate/non-authority invalid reference), `DropCombatPerch` D2 (`WillowAICranePawn`, `DeployableTurretActor` inherit
unchanged) and D3 body (`WillowProjectile.ExpLevel`), plus `IsStaggered` S2 (`WillowPlayerPawn` false; crane/turret
inherit `WillowAIPawn`), and records approved Hub rulings R1-R2 (extending `2026-12-04-05`, Off only). No code changed,
so no measured number moved. UNVERIFIED in game. Decision 2026-12-04-35.

**ANALYST-L3-DEATH-TAIL-NATIVES (2026-12-04, pc-hummer, docs only, on docs/native-l3-death-tail-natives from main
8bda5b94, rebased onto ef0b55b3):** AI-assisted (Antigravity / Gemini 4 Neon). NATIVE_L3_DEATH_TAIL.md supplies evidence
for future implementation of all five remaining unread L3/L5 death-chain natives: (1) `WillowPawn.IsCharmed()`
(non-virtual, `CharmedParent != None`, exact Runner R stop); (2) `Pawn.IsChampion()` (direct dispatch to
`ITargetable.IsChampion()`); (3) `WillowPawn.PlayTechDeath` (gates on `MyDeathDef`, `bGibbed`, `ForceTechDeathIndex` /
`GetTechDeathIndexForDamageType`, and censorship/`bCensorGibs`; normal kills return `false`); (4)
`WillowMind.ActivateEventRule` (`MyRuleEngine` + `AIComponent` bound `AI`/`AIDef` gates; exact no-op returning `false`
when absent); and (5) `WillowAIPawn.CheckInjured` (initial `IsDead()` early exit for post-death calls, plus live
`BodyClass` `bInjuredUseParent`/`bCanBeInjured`/`InjuredHealthPct` path). No code changed, so no measured number moved.
UNVERIFIED in game. Decision 2026-12-04-21.

**ANALYST-COMPONENT-ATTACH-AND-HIT-REGION-CAP-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-component-attach-and-hit-region-cap-gaps from main 36afe723):** AI-assisted (Antigravity).
`NATIVE_COMPONENT_ATTACH_AND_HIT_REGION_CAP_GAPS.md` closes six explicit `NotRead` sites per module (12 explicit sites
across `crates/ow-world/src/actors/component_attach.rs` and `crates/ow-combat/src/hit_region_cap.rs`, retaining shared
residency and decode-skip refusals):
(1) `Actor.ForceUpdateComponents` / `ActorComponent.ConditionalAttach` records the `MarkComponentsAsDirty` pre-pass
over `AllComponents` (reconciled with `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md:157` and `instancing.rs:420`),
confirms `UpdateComponentsInternal` has no copy guard (host shared-object protection reclassifies to `NotPorted`),
tracks duplicate `Components` entries explicitly in `plan` (`AIComponent` no-op on second visit; non-`AIComponent`
duplicates `NotPorted`), documents the three `bAttached == true` branches (`bNeedsReattach`, `bNeedsUpdateTransform`, or
neither), and confirms all 5 `AIComponent` classes (`AIComponent`, `WillowAIComponent`, `WillowAIBlackboardComponent`,
`WillowAIDenComponent`, `WillowAIEncounterComponent`) share identical native attach/detach/transform/validity entries;
(2) `IHitRegionConsumer` / `HitRegionHelper.AddDamageToHitRegion` records the complete 3-family consumer dispatch
(`WillowPawn`, `WillowVehicle`, `WillowInteractiveObject` + exact no-op for non-consumers + `GetHealthValuesForOwner`),
`SeqEvent_TakeHitRegionDamage.HandleDamage` 6-gate filter and cumulative `CurrentDamage` accumulation after
allowed-damage/cap rules (passing `DamageType` from `damage.rs:829`), `GoreTriggerData` (`DamageTriggers`) filtering and
per-consumer `PlayDamage`/`ReplicateDamageEffect` rules, `RegionDeathBehaviors` null-skipping and `OnRegionDeath`, and
exhaustive 12-class `Controller` damage-number dispatch (no-op on all 9 non-Willow controllers and unmastered
`WillowMind`, with `WillowPlayerController` / mastered `WillowMind` `NotPorted`); and (3) reclassifies remaining host
residency/instancing and unported Kismet/behavior/HUD hooks to `NotPorted`. No code changed, so no measured number
moved. UNVERIFIED in game. Decision `2026-12-05-86`.

**ANALYST-NAV-POINTS-AND-WEAPON-MATERIAL-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-nav-points-and-weapon-material-gaps from main 36afe7232, merged with main 06c4f866):** AI-assisted (Antigravity).
`NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md` closes all 15 remaining `NotRead` stops across
`crates/ow-world/src/world/nav_points.rs` (7 sites) and `crates/ow-inventory/src/equip/weapon_material.rs` (8 sites;
zero `NotRead`s remain in either file; `ParityMode::Reference` remains unbound for both): (1)
`WorldInfo.AllNavigationPoints` yields every entry in `WorldInfo.NavigationPointList` when `BaseClass == None`
(`NONE_BASE`), walks only `NavigationPointList` -> `nextNavigationPoint` without consulting `Level.Actors` or deletion
flags (`DELETED`, live `UNPLACED`, and `UNREACHED` checks removed; matching `NATIVE_MAP_LOAD.md` section 5.1 where
placed points such as `WillowAIMoveNode` legitimately sit outside the saved chain), and turns cyclic, dangling, or
non-`NavigationPoint` entries into `VmError::Script` (unloaded/short entries -> `NotPorted`); (2)
`WillowWeapon.BuildWeaponMaterial` reclassifies lazy residency and class/CDO readiness guards (`NOT_LOADED`,
`class_not_ready`) to `NotPorted`, returns `None` write-free when `Weapon == None` (`NO_WEAPON`, via the non-`Package`
null-outer allocation refusal) or when `MaterialClass` is abstract (`Engine.MaterialInstance`, via the non-editor
abstract-class allocation refusal), rejects `MaterialClass == None` (`NO_CLASS`) and non-`MaterialInstance` classes as `VmError::Script`,
implements `FallbackMeshComp.GetMaterial(0)` across all concrete `SkeletalMeshComponent` subclasses (`MESH_MATERIAL`),
and folds all 9 non-name parts' `MaterialVectorParameterValues` onto `VectorParameterValues` for both
`MaterialInstanceConstant` and `MaterialInstanceTimeVarying` (and base `MaterialInstance` no-op, retiring
`outside_family` and `VECTOR_SETTER`). No code changed, so no measured number moved. UNVERIFIED in game. Decision
`2026-12-05-70`.

**ANALYST-TREE-TICKS-AND-AIM-OFFSET-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-tree-ticks-and-aim-offset-gaps from main 36afe723):** AI-assisted (Antigravity).
NATIVE_TREE_TICKS_AND_AIM_OFFSET_GAPS.md closes the **15** listed `NotRead` stops across
`crates/ow-world/src/world/tree_ticks.rs` (**8/8**) and `crates/ow-world/src/world/aim_offset.rs` (**7/7**): (1)
`tree_ticks.rs` — `WillowGame.WillowAnimNodeSequenceAdditiveBlend.SetAnim` builds `"Add_"` + the node's current
`AnimSeqName` after the parent `SetAnim`, so `AUTO_NAME_ISSUING` implements directly as `"Add_" + kept_name`;
exhaustive 57-class `AnimNode` / `AnimTree` scan finds exactly 52 empty no-ops, 3 sequence-family nodes, and 2
`AnimNodeSequenceBlendBase` / `AnimNodeSequenceBlendByAim` nodes (clearing each `Anims[i].AnimInfo` while keeping
`AnimName`), replacing the 28-class allowlist (non-`AnimNode` / stand-in reclassifies as `NotPorted`);
`AnimSequence.MetaData` `AnimUnset` scan finds only 3 classes (base `AnimMetaData` no-op; `AnimMetaData_SkelControl` /
`KeyFrame` skel-control detach reclassifies as `NotPorted`, empty/no-`SkelComponent`/empty-list implemented directly);
`Engine.AnimSet` mesh link-up index lookup and link-up table builder fully read (`LINKUP` reclassifies as `NotPorted`
native cache boundary); and `NOT_LOADED` / `TICK_NODE_NOT_LOADED` reclassify as `NotPorted`; (2) `aim_offset.rs` —
required-bones rebuilding and parent-bone insertion impose no `> 256` bone or `> 255` component limit
(`AimCpntIndexLUT` sized to `RefSkeleton.Num()`, indices truncate to low 8 bits mod 256), closing all 4 `PAST_A_BYTE`
stops directly, while `NODE_NOT_LOADED`, `TEMPLATE_NOT_LOADED`, and `COMPONENT_NOT_LOADED` reclassify to `NotPorted`.
No code changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-81`.

**ANALYST-TARGETABLE-RESOLVER-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-targetable-resolver-gaps from main
36afe7232):** AI-assisted (Antigravity). `NATIVE_TARGETABLE_RESOLVER_GAPS.md` supplies complete clean-room censuses and
rules closing all 10 remaining `NotRead` stops in `crates/ow-attr/src/value_resolvers/targetable.rs`: (1) across all 37
cooked `Engine.ITargetable` classes (`Pawn`, `WillowInteractiveObject`, `WillowProjectile`), all 13 interactive object
classes, all 3 projectile classes, and 12 of 21 `Pawn` classes (including `WillowWeaponPawn`) unconditionally return
`false`, while both `WillowAIPawn` (3 classes) and `WillowVehicle` (6 classes) share one native body reading
`Pawn.BalanceDefinitionState.BalanceDefinition` and calling `DoesSpawnChampion()` (returning `false` when absent);
(2) across all 9 cooked `Engine.BaseBalanceDefinition` classes, both `AIPawnBalanceDefinition` and
`VehicleBalanceDefinition` return their scalar boolean `Champion`, `InteractiveObjectBalanceDefinition` silently
returns `false`, and the other 6 classes share the base body logging a pure-virtual warning and returning `false`;
(3) all three `TargetableAttributeValueResolver` write virtual slots (`AddModifier`, `RemoveModifier`, `SetBaseValue`)
share one unconditional `return false` no-op stub (`Targetable::storage` returns no storage in Off); and (4) unloaded
handle, incomplete/capped class-table walk, and out-of-scope `ParityMode::Reference` stand-in refusals are reclassified
from `NotRead` to `NotPorted`. Zero code changed, so no measured number moved. UNVERIFIED in game. Decision
`2026-12-05-61`.

**ANALYST-BEHAVIOR-KERNEL-PASS2-AND-INSTANCEDATA (2026-12-04, pc-hummer, docs only, on
docs/native-behavior-kernel-pass2-and-instancedata from main 5ecc6d82, merged with main 36afe723):** AI-assisted
(Antigravity / Gemini 4 Neon). NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md supplies clean-room evidence and
contracts for all remaining unread native rules across `ow-behavior`'s `pass2.rs`
(`BehaviorSequenceCustomEnableCondition` exhaustive 3-class census including
`BehaviorSequenceEnableByMultipleConditions` `EMCL_OR`/`EMCL_AND` veto hooks, per-instance objectives via
`IMissionObjective.GetObjectiveBit()` + `MissionTracker.IsObjectiveBitSet`, `bCreateWaypoint`
`MissionObjectiveWaypointComponent` hooks with approved Hub ruling R1 extending `2026-12-04-05`, `WorldInfo == None`,
and running-provider state), `run.rs` (`BehaviorBase.RunBehaviors` discards `NextExecutionDelayTime`,
`Engine.IInstanceData` / `Engine.InstanceDataHelper` entry kinds and script dispatch, `StaticGetAllBehaviorContexts`
append semantics plus parameter-order correction putting `Contexts` at index 1, `GearboxFramework.GearboxAnimDefinition`
`OnStart`/`OnServerStart` notifying `Actor.GeneratedEvents` rather than advancing due threads, and
`SpecialMoveComponent.CanPlayBehaviorData` `PlayLocal` using `Engine.Pawn` ownership + direct native
`Controller.IsLocalPlayerController()`), and `pawn_providers.rs` (`WillowAIPawn.InitializeBehaviorProviders`,
idempotent duplicate provider registration, `ProcessReplicatedBehaviorConsumerState` deterministic bit-index apply
step, and direct confirmation of `DefaultHitRegion` list membership and
`StanceTypeDefinition.GetBehaviorProviderDefinition`). No code changed, so no measured number moved. UNVERIFIED in
game. Decision `2026-12-04-48`.

**ANALYST-BLEND-SETTERS-AND-SKELMESH-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-blend-setters-and-skelmesh-gaps from main ef0b55b3):** AI-assisted (Antigravity).
NATIVE_BLEND_SETTERS_AND_SKELMESH_GAPS.md documents clean-room contracts for a follow-up implementation lane covering
the 7 listed behavioural `NotRead` stops in `crates/ow-world/src/world/blend_setters.rs` (6 of 8 sites; 2
`FIND_NOT_LOADED` loader guards stay unchanged) and `crates/ow-world/src/world/skeletal_mesh.rs` (1 of 8 sites,
`ATTACHED` row 9; 7 residency and LOD-entry schema guards stay unchanged; docs-only, runtime refusals remain on `main`
awaiting implementation): (1) `AnimNode.FindAllAnimNodes` `NO_TICK_LIST` fallback via pre-order depth-first `GetNodes`
across all 59 `AnimNode` subclasses (2 implementations: leaf `AnimNode` and recursive `AnimNodeBlendBase`); (2)
`AnimNodeBlend.SetBlendTarget` across all 9 subclasses (3 native bodies: base, additive/per-bone setting
`Children[0].Weight = 1.0`, and `WillowAnimNode_Simple` switching on `bAdditive`), all 6 script registration keys,
editor-mode global flag confirmed `false` in shipping game (`NOT_RENDERED_FLAG`), and non-null `SkelComponent` check on
`bSkipBlendWhenNotRendered`; (3) `AnimNodeBlendList.SetActiveChild` across all 20 subclasses (1 shared native body)
including `bPlayActiveChild` -> `AnimNodeSequence.ReplayAnim()` -> `PlayAnim(bLooping, Rate, 0.0)` across all 5
`AnimNodeSequence` subclasses; and (4) `SkeletalMeshComponent.SetSkeletalMesh` scoped reattach guard no-op when
`ActorComponent.Scene` is zero even when `bAttached` is true (`LayerAbsent("the render scene")` when `Scene` is
non-zero). No code changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-39`.

**ANALYST-SKEL-BOUNDS-AND-RENDER-HOOKS-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-skel-bounds-and-render-hooks-gaps from main ef0b55b3):** AI-assisted (Antigravity).
NATIVE_SKEL_BOUNDS_AND_RENDER_HOOKS_GAPS.md documents clean-room contracts for a follow-up implementation lane to close
the listed behavioural `NotRead` stops in `crates/ow-world/src/world/skeletal_bounds.rs` (8 of 9 listed sites resolved
or reclassified; Hub port guard `TEMPLATE` kept until `new` applies templates) and
`crates/ow-world/src/world/render_hooks.rs` (4 of 11 listed sites resolved or reclassified; 7 VM loader/setup guards
kept unchanged; runtime refusals remain on `main` awaiting implementation): (1) `Engine.SkeletalMeshComponent` bounds
update and local-to-world transform: `SLEEPING` unread check identified as `WorldInfo.bBegunPlay`
(`LayerAbsent(BOUNDS_LAYER)` when sleeping); `SKIP_POSE` reclassifies to `LayerAbsent(BOUNDS_LAYER)`; `DETAIL_MODE`
compares against the engine global detail-mode setting (default PC `DM_High` = 2); `HIDDEN_NO_MESH` dereferences
`SkeletalMesh` unchecked (`VmError::Script`); Source b `PARENT_ROOT` adds `ParentAnimComponent.RootBoneTranslation`;
full `WORLD_TRANSFORM` local-to-world and bounding-box transform maths read (`PrePivot`, `Absolute*`,
`M_comp * M_parent`, `bRemoveRootBoneScale`, `bForceRawOffset`, `SkeletalMesh.Origin`/`RotOrigin`); `PER_BONE` KDOP
union read (`LayerAbsent`); (2) `Engine.Pawn.IsPlayerPawn` 21-class census (2 native bodies: `WillowPlayerPawn` true,
all other 20 `Pawn` subclasses check non-null `Controller` with `bIsPlayer` true); (3)
`Engine.PlayerController.UsingFirstPersonCamera` 7-class census (2 native bodies: `WillowPlayerController` /
`WillowPendingLevelPlayerController`, and base checking `Engine.LocalPlayer` `Player` with null `PlayerCamera` or
`CameraStyle` `'FirstPerson'`); and (4) hook 3 `STATIC_LIGHTMAP` reclassified to
`LayerAbsent("a static mesh component's LOD lightmap data")`. No code changed, so no measured number moved. UNVERIFIED
in game. Decision `2026-12-05-42`.

**ANALYST-PLAYER-PAWN-TAIL-AND-PAWN-DATA-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-player-pawn-tail-and-pawn-data-gaps from main ef0b55b3):** AI-assisted (Antigravity).
NATIVE_PLAYER_PAWN_TAIL_AND_PAWN_DATA_GAPS.md supplies clean-room evidence for a follow-up Off implementation closing
the listed behavioural `NotRead` gaps across `crates/ow-world/src/world/player_pawn_tail.rs` (14 listed mentions, 5
runtime sites; 2 loader/residency `NOT_LOADED` guards kept) and `crates/ow-world/src/world/pawn_data.rs` (11 listed
mentions, 6 runtime sites; runtime refusals remain on `main` awaiting implementation): (1) complete 160-class
`ActorComponent` rigid-body census in `WillowGame.WillowPawn.InitializeRBPhysics` (137 exact no-ops across all 64
non-primitives, 4 `ApexComponentBase`, `InstancedStaticMeshComponent`, and 68 shape-less `PrimitiveComponent`s; 8
`SkeletalMeshComponent` subclasses sharing one skeletal rule; 15 body-creating primitive classes across
`StaticMeshComponent` 6, `NxForceFieldComponent` 6, `BrushComponent` 1 using `BlockRigidBody` and
`CachedPhysBrushData.CachedConvexElements`, `TerrainComponent` 1, `LandscapeHeightfieldCollisionComponent` 1 mapping to
exact no-op guards or `LayerAbsent`); (2) skeletal cloth step confirmed `SkeletalMesh.bClothMetal` and an exact no-op
inside `InitializeRBPhysics` because `ClothSim` is `None`, plus `Attachments` check (`bAttached` only, reclassifying
`UNRECORDED_ATTACHMENT` to `LayerAbsent`); (3) world initialization confirmed as `WillowGlobals` setup caller,
pending-kill flag confirmed as existing-manager filter (`Transient` outer and GC root set), and
`GetPlayerPawnDataManager()` confirmed as a plain field read returning `None` when unset (`NATIVE_PAWN_DATA.md` open
questions 1–2); (4) `FindAlreadyLoadedObject` (in-memory `Core.Object` lookup, null outer scope, subclass matching
enabled) and full `LoadPlayerPawnData` / `LoadDataPackage` family read (empty `""` returns `None`, single-segment
partial path matches `Outer == None` only, non-`Transient` dotted path skips outerless runtime objects, unloaded package hit maps to
`LayerAbsent` or `None`, closing open question 3). No code changed, so no measured number moved. UNVERIFIED in game.
Decision `2026-12-05-46`.

**ANALYST-MAPLOAD-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-mapload-gaps from main ef0b55b):**
AI-assisted (Antigravity). NATIVE_MAPLOAD_GAPS.md supplies clean-room evidence for a follow-up Off implementation
auditing the 30 listed `NotRead` / `not_read` mentions (23 runtime sites) across
`crates/ow-world/src/world/mapload/game_info.rs`, `player.rs`, `bringup.rs`, and `mapload.rs` (runtime refusals remain
on `main` awaiting implementation): covers world game-info setup (`NM_Client`/demo-client gate, `GAME=` and
`GameInfoClassAliases`, then `DefaultGameType`, then `DefaultGame`/`DefaultServerGame`, then `Engine.GameInfo`,
`SetGameType` receiver = candidate game class CDO, zero subclass overrides in cooked UPKs), game INI rules
(`BaseGame.ini`, then `DefaultGame.ini`, then `WillowGame.ini` override, quotes/escapes, `+`/`-`/`.`/`!` operators,
last-wins duplicates, `game-ini:` lookup), local-player and world play-actor spawn (`ROLE_SimulatedProxy`, `NM_Client`
branch, overwrite existing `Actor`, empty-error `Login == None`, scripted `Engine.LocalPlayer.GetUniqueNetId`), world
begin-play, actor play-initialization, and actor initialization routing (`bResetTime = true`, `bSkipStatic = false`,
`NM_Client` pass, `Engine.PhysXLevel` `bLoadIfPhysXLevel0/1/2` filter, pending-kill flag and `DefaultPhysicsVolume`,
`WillowGame.WillowGameInfo.PreBeginPlay` `Hardcore` no-op, level actor-list sort, and cooked `Engine.Level` tail order
through `NavListStart..PylonListEnd`), and reclassifies remaining engine-subsystem / loader pending items from `NotRead`
to `LayerAbsent`. No code changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-49`.

**ANALYST-INVENTORY-DEFINITION-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-inventory-definition-gaps from main 36afe7232):**
AI-assisted (Antigravity). NATIVE_INVENTORY_DEFINITION_GAPS.md settles all ten remaining `NotRead` sites in
`crates/ow-inventory/src/definition.rs` (zero `NotRead`s remaining in that module) from whole-package and
whole-executable class censuses (15 native `Engine.WillowInventory` classes, 12 native plus 3 script-only
`Engine.WillowInventoryDefinition` classes, zero script overrides across all 9 cooked script UPKs):
(1) `GetInventoryDefinition` and `GetManufacturer` dispatch by most-specific ancestor (`WillowWeapon` descendants
read `DefinitionData.WeaponTypeDefinition`/`ManufacturerDefinition`, `WillowItem` descendants read
`DefinitionData.ItemDefinition`/`ManufacturerDefinition`, and `Engine.WillowInventory`, `Engine.Weapon`, and any
other non-weapon/non-item descendant return null with no diagnostic in Off; missing weapon/item `DefinitionData`
layout is a schema data error); (2) `ComputeMonetaryValue` delegates definition lookup to `GetInventoryDefinition`
(null yields `0`), validates `Engine.WillowInventoryDefinition` and scalar `MonetaryValue`/`FormOfCurrency` schema
before hydration or evaluation, truncates via the PC x86-32 signed 32-bit float-to-int rule (NaN, infinities, and out-of-range
floats yield `-2,147,483,648`), and applies the fixed 13-entry currency cap directly to the raw `FormOfCurrency`
byte (`0` caps at `99,999,999`, `1` at `500`, `2` through `12` at `999`, and `13` including `CURRENCY_MAX` through
`255` return `0` unconditionally, shared with `GetCappedCurrencyAmount`); (3) `GetInventorySpaceRequirement` returns
`1` on null definition, `0` on `MissionItemDefinition` and descendants, `0` if `bPlayerUseItemOnPickup` or
`bAIUseItemOnPickup` is true else `1` on `UsableItemDefinition` (including `UsableCustomizationItemDefinition`,
hydrating unloaded definitions after scalar-bool preflight; `bUseCoopRange` not checked), and `1` on all other
`Engine.WillowInventoryDefinition` classes (shared with `Engine.WillowInventoryDefinition.GetInventorySpaceRequirement`).
Notes cooked base class path `Engine.WillowInventoryDefinition` (`Engine.WillowInventoryDefinition.ECurrencyType`).
No code changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-53`.

**ANALYST-VM-STATES-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-vm-states-gaps from main 36afe7232):**
AI-assisted (Antigravity). NATIVE_VM_STATES_GAPS.md retires all nine remaining `NotRead` call sites in
`crates/ow-vm/src/states.rs` (zero `NotRead`s remaining in that module): (1) confirms all 32 hardcoded probe names
(indices `300` through `331`) in `Borderlands2.exe` match the public UE3 table verbatim, with `Enable`/`Disable`
treating every id `300` through `331` uniformly as one mask position (`All` at `331` has no wildcard behavior);
(2) makes `GotoState('Auto')` total by removing the unreachable legacy branch and all four remaining `auto_state_off`
refusals (testing the class's own auto flag value `2` first to short-circuit to no state, walking each class's
`State` exports in engine `first_child` through `next_field` order — verified identical to descending export-index
order across 36 of 36 multi-state classes in `Engine.upk` and `WillowGame.upk` — falling back to no state when none
is found, returning `VmError::Decode` for unreadable class bodies, and treating synthetic classes without a package
export as having the own flag clear); (3) settles non-authority actor state code (`Engine.Actor.ProcessState` skips both
latent polling and state code as a silent no-op at step entry when `Role` is below `3` and the active state node
lacks `STATE_Simulated` value `4`; all 166 cooked states carry only flag values `0`, `2`, `4`, or `6`); and
(4) settles `PushState`, `bInitialized` gate clear, and latent calls inside `foreach` of state code (native
iterators and `DynArrayIterator` finish synchronously inside one top-level `ProcessState` statement without mid-loop
yields; at outermost `IteratorPop`, `StateStack[orig_stack_len].code` is patched to the post-loop statement if a
push occurred, `fr.code` commits to the post-loop statement if unmoved, and standard destroyed/gate/moved/latent
checks run once cleanly). No code changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-56`.

**ANALYST-PAWN-INTERFACE-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-pawn-interface-gaps from main
36afe7232):** AI-assisted (Antigravity). `NATIVE_PAWN_INTERFACE_GAPS.md` records a complete 193-class class-hierarchy
census across the nine cooked script packages and supplies clean-room `QueryInterface` behavioral contracts analyzing
all 16 listed `NotRead` stops in `crates/ow-combat/src/pawn_interface.rs` (8) and
`crates/ow-combat/src/pawn_interface/read_only.rs` (8) (docs-only; runtime refusals remain on `main` awaiting an
implementer PR), plus a read-only form for `Engine.ActorComponent` and the previously undiscovered
`WillowGame.WillowWeaponPawn` override: (1) all 160 `ActorComponent` classes share one read-only contract (retiring
`COMPONENT_RULE_CLASSES`; keeping the unattached-AI-component guard reclassified from `NotRead` to `NotPorted` across
the `AIComponent` subtree); (2) all 12 `Controller` classes are covered (`MyWillowPawn` on `WillowMind` and
`WillowPlayerController`, `Pawn` on the other 8 native classes; `WillowPlayerController` adds an exact
`WillowGame.IWeatherBehavior` fallback via `Controller.Pawn` or `Vehicle.Driver`; retiring `Engine.PlayerController`
`NotRead`, `OPEN_ANSWERS`, and `ClassPolicy`); (3) all 21 `Pawn` classes are covered (`WillowAIPawn` `PlayerMaster` for
exact `WillowGame.IPlayerMaster`; `WillowVehicle` `IAnimBehavior` via `Mesh` and AI-controlled `IAIInterface` via
`Controller` with `Pawn` fallback; `WillowWeaponPawn` exact `Engine.IBalancedActor` via `MyVehicle` without `Pawn`
fallback); and (4) unloaded handle and undefined/unresolved interface-layout refusals are reclassified from `NotRead` to
`NotPorted`. Zero code changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-57`.

**ANALYST-HOLDS-AND-FUNC-NAME-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-holds-and-func-name-gaps from main
36afe7232):** AI-assisted (Antigravity). `NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` supplies clean-room behavioral contracts
analyzing all 15 listed `NotRead` stops across `crates/ow-vm/src/func_name.rs` (3) and `crates/ow-combat/src/holds.rs`
(12) (docs-only; runtime refusals remain on `main` awaiting an implementer PR): (1) `Core.Object.GetFuncName()` returns
`'None'` (`NameId::NONE`) with no active script frame, returns the running state's leaf name inside state code, and
fails with a script error on an undeclared synthetic `FuncId`; (2) all native hold releases (`ReleaseMovement`,
`ReleaseDemigod`, `ReleaseGod`, `ReleaseDialog`, `ReleasePhaseLock`, `ReleaseHeadLook`, `ReleaseTarget`) preserve
relative order of all remaining entries while removing every matching `(HoldName, Tag)` pair; (3)
`AIComponent.HoldMovement`'s side effect on a newly appended pair checks `Owner` via `GetAController`
(`Engine.Controller`), reads base `Controller.Pawn`, and zeroes `Pawn.Velocity` and `Pawn.Acceleration` to
`(0.0, 0.0, 0.0)` after write-free preflight; (4) complete 9-UPK censuses prove all 5 `AIComponent` classes share
identical hold behaviors and resolve all 56 non-`Pawn` classes with `MyWillowMind` (documenting
`WillowGame.ActionSkill.QueryInterface`, which delegates to `MyWillowPawn` on `Engine.IWorldBody` or when `Actor`'s
plain answer declines); and (5) unloaded handle, class-default template-component, and direct non-`Off`
`apply_hold_behavior` guards are reclassified from `NotRead` to `NotPorted`. Zero code changed, so no measured number
moved. UNVERIFIED in game. Decision `2026-12-05-60`.

**ANALYST-ATTR-EVAL-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-attr-eval-gaps from main 36afe7232):**
AI-assisted (Antigravity). `NATIVE_ATTR_EVAL_GAPS.md` supplies clean-room behavioral contracts analyzing all 13 listed
`NotRead` stops in `crates/ow-attr/src/eval.rs` (docs-only; runtime refusals remain on `main` awaiting an implementer
PR): (1) every native read walk over `ValueResolverChain` (`GetValue`, `GetBaseValue`, `GetValueFromContext`,
`GetBaseValueFromContext`, `GetValues`, `GetBaseValues`) skips null entries and continues with the running value
unchanged (retiring all 4 read-path `None` `NotRead`s and keeping `walk_set_base_value` in lockstep with
`preflight_set_base_value`); (2) across all nine cooked script packages, `Engine.AttributeDefinitionMultiContext` extends
`AttributeDefinitionBase` (not `AttributeDefinition`, zero subclasses) and `Engine.AttributeMultiContextResolver` has
only two classes (`AttributeMultiContextResolver` no-op and `WeaponAttributeMultiContextResolver`, which resolves a
`Controller` via base `Controller.Pawn` or uses a `Pawn` directly and appends `Weapon` and, only when `Weapon` is set,
`OffHandWeapon`); `ResolveContexts` returns empty without running `ContextResolverChain` when `MultiContextResolver` is
absent and otherwise runs `ContextResolverChain` first, while passing an `AttributeDefinitionMultiContext` to
single-value `GetValue` / `GetBaseValue` returns `BadData`; and (3) `load_free_refusal`, `slotless_refusal`, `resident`,
and `refuse_unloaded` (`PREFLIGHT_UNLOADED`) are reclassified from `NotRead` to `NotPorted`. Zero code changed, so no
measured number moved. UNVERIFIED in game. Decision `2026-12-05-63`.

**ANALYST-CLASS-ROUTE-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-class-route-gaps from main 36afe7232):**
AI-assisted (Antigravity). `NATIVE_CLASS_ROUTE_GAPS.md` supplies clean-room rules addressing the 11 recorded runtime
`NotRead` call sites in `crates/ow-world/src/world/class_route.rs`: (1) `GBXDefinition.GetDefinition` uses
`IsA(DefinitionClass)` (non-exact class match) in both its in-memory any-package lookup and object-by-name loader
(admitting subclasses, skipping unrelated live objects, and returning `None` without loading unrelated exports via
`DefStore::holder_class`), resolves bare names in memory across all packages (newest-first hash order; `None` if absent
without disk load), and splits on fixed delimiter `"."` in Step 3 (package load + retry, returning `None` when
`DefStore` misses); (2) `WillowPlayerPawnDataManager.LoadPlayerPawnDataAsync` looks up bare paths in memory with a null
outer (matching only top-level objects with absent `Outer`, else exact no-op), queues asynchronous package loading
(with `"_SF"` under seek-free loading when the editor flag is false in shipping builds) on dotted-path misses
(reclassified from `NotRead` to `NotPorted`), dispatches callbacks via
`PlayerContext.QueryInterface(IStreamingDataEvent)` (clean no-op on `None`), and treats wrong `RunStreamingDataEvent`
parameter shapes as `VmError::Script`. Zero code changed, so no measured number moved. UNVERIFIED in game. Decision
`2026-12-05-65`.

**ANALYST-PARTICLE-ACTIVATION-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-particle-activation-gaps from
main 36afe7232):** AI-assisted (Antigravity). `NATIVE_PARTICLE_ACTIVATION_GAPS.md` analyzes the 14 listed `NotRead`
stops in `crates/ow-inventory/src/attach_mesh/particle_activation.rs` (docs-only; runtime refusals remain on `main`
until an implementer PR lands; `ParityMode::Reference` remains unbound): (1) `StopAudio` `LoopingAkPlayingInfo` playing
test requires both `SourceComponent != None` and `AkPlayingId != 0` before querying the audio component (retiring
`LOOPING_UNREAD`; either half alone is not playing, `StopLoopingAudioEvent` only posts when playing, and `destroyed`
skips reading `Template`); (2) `SetTemplate` PhysX swap calls single-hop `EffectiveParticleSystemAfterPhysXMutator()`
against `EngineObject.PhysXLevel` (0, 1, or 2, reusing `ow-world`'s `physx_level`; `LayerAbsent` when `EngineObject` is
absent); (3) `ConditionalUpdateComponent` (`bAttached && bNeedsReattach`), `BeginDeferredReattach` /
`BeginDeferredUpdateTransform` owned static/tick-disabled update (excluding `destroyed` and template/CDO owners),
ownerless `BeginDeferredReattach` (no-op when `!bAttached && !destroyed` even with non-zero `Scene`), and
`ParticleSystemComponent.UpdateTransform` (no-op when `!bIsActive`) are specified as behavioral contracts and
reclassified to `NotPorted` where unported; (4) unloaded/failed/stand-in residency guards reclassify to `NotPorted`, and
missing `ParticleEngineFlags` reclassifies to `LayerAbsent` (with all nine engine session/render settings and
`ParticleSystemLODMethod` / `EDetailMode` enum values verified); (5) `SetTemplate(None)` and `ActivateSystem` with
`Template == None` are specified in full. No code changed, so no measured number moved. UNVERIFIED in game. Decision
`2026-12-05-68`.

**ANALYST-PLACEMENT-AND-ENCROACHMENT-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-placement-and-encroachment-gaps from main 36afe723):**
AI-assisted (Antigravity). NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md closes the 16 listed runtime `NotRead` stops
across `crates/ow-world/src/placement.rs` (10) and `crates/ow-world/src/placement_encroachment.rs` (6): (1) confirms
only 3 `GetBoundingCylinder` implementations exist across all 322 `Engine.Actor` class tables (`NavigationPoint`
subtree 21, `Pawn` subtree 19, `Actor` default 282), closing full-hierarchy dispatch; (2) reads the world multi-line
sweep check's two-key unstable-sort comparator (ascending `Time`, then `bStartPenetrating` true before false, then `0`);
(3) reads `Engine.Terrain` / `Engine.LandscapeProxy` trace filtering (terrain trace flag `8192` only) and
`Volume`/`BlockingVolume`/`PhysicsVolume` `bPawnsOnly` (source is `Pawn`; `Volume` also checks `bBlockProjectiles` vs
`Projectile`); (4) identifies the `bNoCollisionFail` and `bCollideActors` branch as an actor touch-overlap scan
(`FindTouchingActors`) plus `bDeleteMe` check (not relocation); (5) identifies the pre-encroachment component loop as
component conditional begin-play (empty no-op on 143 of 155 component classes; 4 override families only); (6) settles
the encroachment `MOVE_STEP` gate (encroacher predicate: `bCollideActors` and
`PHYS_Interpolating`/`PHYS_RigidBody`/`bCollideAsEncroacher`), removes `LEVEL_PART` (no level BSP query in encroachment
checking), reads the actor encroachment query, overlap test (2 bodies), blocking test (5 bodies), encroacher push, and
`EncroachingOn`/`RanInto`/`UnTouchActors`/`BeginTouch`/`EncroachedBy` pipeline, and reclassifies the listed host
residency, stand-in, and unported spatial-collision boundaries to `NotPorted`. No code changed, so no measured number
moved. UNVERIFIED in game. Decision `2026-12-05-73`.

**ANALYST-VM-INTERP-EVAL-GAPS (2026-12-05, pc-hummer, docs only, on docs/native-vm-interp-eval-gaps from main 36afe723):**
AI-assisted (Antigravity). NATIVE_VM_INTERP_EVAL_GAPS.md closes all **14** remaining runtime `NotRead` stops in
`crates/ow-vm/src/interp/eval.rs` (0 `NotRead` remaining): (1) `Core.Object.GotoLabel` in a non-state function
(`eval.rs:596`) evaluates the label, updates only the receiver's `StateFrame` (no-op if absent, moves cursor on match,
clears cursor on miss), logs on miss, and continues the calling function at the next statement; (2)
`NEW_TEMPLATE_OTHER_CLASS` (`eval.rs:1274`) — property initialization has no shipping runtime class check and copies up
to the template class's property size before resetting transients from the new class default, so Off implements strict
superclass templates directly and marks strict subclass or unrelated templates `NotPorted` (avoiding native buffer
overflow UB); (3) `NEW_CONFIG` (`eval.rs:1306`) — post-constructor configuration and localization loading are pure
no-ops on `CLASS_PerObjectConfig` (bit 10) unless `CLASS_Config` (bit 2, with `CPF_Config` properties) or
`CLASS_Localized` (bit 5) is set, in which case reading external `.ini` / `.int` files is `NotPorted`; (4)
`NEW_COMPONENT_INSTANCING` (`eval.rs:1350`) — full component-template instancing, per-property-kind handlers (plain
`ObjectProperty` no-op; `CPF_Native` bit 12 skipped), and subobject instancing graph lookup read (non-owned external
components preserved unchanged, `DistributionFloat` / `DistributionVector` cleared to `None`, owned subobjects
instanced recursively with deduplication map; unported native component overrides or staged recursion are `NotPorted`);
and (5) all 4 engine-native stand-in class sites (`eval.rs:133`, `894`, `1559`, `1587`) and 6 unloaded/undecoded
residency sites (`eval.rs:1200`, `1206`, `1268`, `1271`, `1296`, `1347`) are host-boundary `NotPorted` stops, not
unread native rules. No code changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-76`.

**ANALYST-PHASELOCK-TARGET-AND-ACTOR-TRACE-GAPS (2026-12-05, pc-hummer, docs only, on
docs/native-phaselock-target-and-actor-trace-gaps from main 36afe723):** AI-assisted (Antigravity).
NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md documents the **19** recorded runtime `NotRead` stops across
`crates/ow-combat/src/phaselock_target.rs` (**10/10**) and `crates/ow-world/src/world/actor_trace.rs` (**9/9**): (1)
`phaselock_target.rs` — exhaustive 47-table `ITargetable` census (only `Pawn`, `WillowProjectile`, and
`WillowInteractiveObject` families); `IsAutoAimTarget` checks `bHidden`/`bAutoAimTarget` before `DrivenVehicle`, then
runs the exact `IsAttachedRiderSeat` (`WillowWeaponPawn`) and `DisplayHealthBarForPassenger` (`WillowVehicle` /
`WillowWeaponPawn`) checks across all 9 `Vehicle` subclasses; `WillowPawn.GetTargetableLocation` queries socket
`"SnapZoom"` on `Mesh`, immediately falling back to `Location + (0, 0, BaseEyeHeight)` when `Mesh.SkeletalMesh == None`
(with non-null `SkeletalMesh` socket lookup `NotPorted`); `WillowGame.BodyClassDefinition.GetCloakBody` has no cycle
guard in the binary, reclassifying cycle/missing-field/non-`Pawn` guards to `NotPorted`; (2) `actor_trace.rs` —
exhaustive 322-class `Engine.Actor` controller-lookup scan resolves T3 across all `Actor` classes (10 `Controller`
classes trace as `Pawn` when non-null, 312 other `Actor` classes trace as themselves); all 12 mapped `ExtraTraceFlags`
bits, inactive `BulletListenerSource` no-op, active bullet-listener dispatch, and `HitInfo` miss layout (`Item = -1`,
`LevelIndex = -1`, `PhysMaterial` falling back to the engine's `DefaultPhysMaterial`) resolve T2; BSP `WorldInfo` hit
identity and shortening scale resolve T6; `Terrain` bit `8192`, `Volume.bPawnsOnly`, and bidirectional `Owner`-chain
exclusion (`NATIVE_FLOOR_TRACE_FLAGS.md`) resolve T7; and residency, `BAD_QUERY`, `LEVEL_SWEEP`, `STAND_IN_PART`, and
`BAD_BOUNDS` reclassify to `NotPorted`. No code changed, so no measured number moved. UNVERIFIED in game. Decision
`2026-12-05-78`.

**ANALYST-ADD-HIT-LOCATION (2026-12-05, pc-hummer, docs only, on docs/native-add-hit-location from main ef0b55b3):**
AI-assisted (Antigravity). NATIVE_ADD_HIT_LOCATION.md supplies clean-room evidence for follow-up Off implementations on
the final tails of Links 3/5 and Link 14: (1) `WillowAIPawn.AddHitLocation(vector)` resolves the root
`BodyClassDefinition` unconditionally along `AnimationParentBody` (shared with `GetHitLocationBody`), checks
`WorldInfo` and `bShowDamageLocations`, and when `WorldInfo.TimeSeconds - DamageLocationInfo.Time >= DamageLocationTime`
commits `DamageLocationInfo.Location = HitLocation - Location`, `bNetDirty = true`, and `DamageLocationInfo.Time =
TimeSeconds` in order; (2) audits the remaining `WillowAIPawn.TakeDamage` tail and documents `WillowAIPawn.PlayHardFlinch`'s
five early-exit gates (absent `BodyClass`, absent pawn `GearboxPawn.SMComponent`, absent `MyWillowMind`, absent
`MyWillowMind.AIComponent`, or `bDeleteMe` / `bIsDead` -> exact no-op); (3) confirms `PlayerSkillTree.GetActionSkill()`
bounds-checks `FirstSkillTypeIndex[SKILL_TYPE_Action (1)]` against `Skills` and returns a null `SkillDefinition` object
reference (`Value::Object(None)`) write-free on any uninitialized tree (empty `Skills`); and (4) reconciles
`AIComponent.ForceRemoveTarget` (already partially bound on `origin/main` in `crates/ow-combat/src/l13_injured_tail.rs`,
PR `#881`, decision `2026-12-05-08`), giving parent delegation's `NotRead` precedence over local no-match and retaining
`NotRead` for active `CurrentTarget` teardown, transfer, and pooling. Zero Hub rulings needed. No code changed,
so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-32`.

**ANALYST-FULL-BODY-GIB-EXECUTION (2026-12-05, pc-hummer, docs only, addendum on docs/native-try-full-body-gib from
c6cc987a):** AI-assisted (Antigravity / Gemini 4 Neon). Adds §1.5 (`FullBodyGib` execution contract, superseding the
initial `THE_GIB` refusal recommendation below; on `origin/main` both `GIB_TEST` and `THE_GIB` remain in place in
`crates/ow-combat/src/bcyl_tail.rs` awaiting a follow-up implementation lane) to `NATIVE_TRY_FULL_BODY_GIB.md` and
updates decision `2026-12-05-19` (every rule UNVERIFIED in game; zero new Hub rulings needed): confirms `WillowAIPawn`,
`WillowAICranePawn`, and `DeployableTurretActor` inherit `WillowPawn::FullBodyGib` unchanged followed by one
`CheckGoToDyingState()` dispatch, while `WillowPlayerPawn` overrides `FullBodyGib` to never gib and dispatches
`CheckGoToDyingState()` twice in sequence (covering `WillowPlayerPawn.injured.CheckGoToDyingState` calling
`HandlePlayerDeathResurrection` with reason `Gibbed`); records the uncensored execution order (gore censorship via
`ShouldCensorContent()` and `bCensorGibs`, marking `bGibbed` true, `OnDeathGib` via `BehaviorKernel`,
`Actor.SetHidden(true)` under `HeadlessPresentation`, `TheTargetableList.UnRegisterTargetable` per `2026-12-05-07`, and
`GearboxPawn.DyingScream` `AkPlayingInfo` audio stop — confirming zero component/actor attachment teardown in
`FullBodyGib`, with empty `DyingScream` an exact no-op and active `DyingScream` staying a typed `LayerAbsent` /
`NotPorted` refusal in Off without extending `2026-12-04-05`), off-client `bDidServerGibPawn` / `bNetDirty` /
`bSkipHiddenReplication` (correcting the earlier `bForceNetUpdate` note), `PlayerStats.IncrementIntStat` per
`2026-12-05-06` R2, branch-scoped preflight, and `after_partial_writes` after any committed mutation. Slice outcomes for
Maya's FFYL hit and overkill enemy kills are recorded as UNVERIFIED predictions. No code, build, or runtime tests were
run (docs only); `leak_gate.py --range origin/main..HEAD` -> 0 error(s), 0 warning(s); `git diff --check` clean.

**ANALYST-TRY-FULL-BODY-GIB (2026-12-05, pc-hummer, docs only, on docs/native-try-full-body-gib from main ef0b55b3;
initial finding superseded by `ANALYST-FULL-BODY-GIB-EXECUTION` above):** AI-assisted (Antigravity / Gemini 4 Neon).
Initial clean-room analysis in `NATIVE_TRY_FULL_BODY_GIB.md` documenting `WillowPawn.TryFullBodyGib`'s eligibility rules
(damage fraction `Damage / MaxHealth` or `1.0` when `MaxHealth` is non-positive, liveness check, `MyDeathDef.GibTriggers`
`GoreTriggerData` threshold and damage-type/source matching, and same-frame `TimeSeconds` / `DeathTime` absolute
difference strictly below `0.0001`, predicted to return `false` write-free on Maya's link 13 FFYL hit and non-gibbing
enemy kills; every rule UNVERIFIED in game; current Rust refusals `GIB_TEST` and `THE_GIB` in
`crates/ow-combat/src/bcyl_tail.rs` remain in place on `origin/main` awaiting an implementation lane) and confirming
`GearboxEngineGlobals.GetGearboxEngineGlobals()` returns the same globals singleton as `GetGearboxGlobals()` and
`GetWillowGlobals()`. The initial note left `WillowPawn`/`WillowAIPawn` `FullBodyGib` execution at `THE_GIB`, which the
addendum row above supersedes with the full §1.5 execution contract. No code, build, or runtime tests were run (docs
only); `leak_gate.py --range origin/main..HEAD` and `git diff --check` passed cleanly.

**ANALYST-AI-CLEAR-STATE (2026-12-05, pc-hummer, docs only, on docs/native-ai-clear-state from main ef0b55b3):**
AI-assisted (Antigravity). NATIVE_AI_CLEAR_STATE.md closes the last L3/L5 (`AIComponent.ClearState` and
`WillowAIComponent.ClearState`, `crates/ow-combat/src/l3_death_tail.rs` lines 681 and 703) and L14
(`WillowPawn.IsSplitScreen`) native gaps: (1) base `AIComponent.ClearState` does not touch `CurrentTarget`, `Targets`,
or `Holds`; active-state teardown is a no-op unless `AI`, `CurrentState`, `CurrentState.Action`, and `AIDef` are all
non-null; when `AIDef != None`, releases any non-null `NodeList` `Resource` entries, resets `NodeList` runtime fields
(`AI`, `Action`, `NextTimedRun`, `NextTimedFail`) via `TheAIFactory`, and clears `AIDef = None` (with a total,
write-free-before-refusal `ParityMode::Off` contract); (2) `WillowAIComponent.ClearState` (shared by all 4 Willow
subclasses) gates its leader check on `RF_BeginDestroyed` and the GC/serialization re-entrancy global (both UNVERIFIED
inferences, assumed clear in Off only on the supported live script call path), compares root `TargetLeader` /
`FormationLeader` against `this.AI` (not `this`), and clears `TargetLeader` on both matches (from executable
inspection, UNVERIFIED in the running game); and (3) `WillowPawn.IsSplitScreen()` (shared by all 5 `WillowPawn`
subclasses) is identical to `Engine.IsSplitScreen()` (`GEngine.GamePlayers.len() > 1`, returning `false` in
`ParityMode::Off`). No code changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-40`.

**ANALYST-DESTROY-REENTRANT (2026-12-05, pc-hummer, docs only, on docs/native-actor-destroy-reentrant from main
ef0b55b3):** AI-assisted (Antigravity). NATIVE_ACTOR_DESTROY_REENTRANT.md supplies clean-room evidence for a proposed
follow-up Off implementation retiring the re-entrancy refusal in `destroy_preflight` (`crates/ow-world/src/actors.rs`,
`"Destroy of an actor whose destroy routine is running"` — still in place on `origin/main`; prerequisite: `SetBase(None)`
unbasing from `NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §4.2 / PR `#899`, which was present on the exploratory
branch where `bleed:50` hit this stop). Read behavior: `WillowPawn.DestroyInjuredInteraction` destroys
`InjuredInteractionProxy` (`PawnInteractionProxy`), whose `SetBase(None)` unbase dispatches
`InteractionProxy.BaseChange` (`Base` now `None` -> re-entrant `Destroy()`); neither `AActor::execDestroy` nor
`UWorld::DestroyActor` tests `bPendingDelete`; the inner destroy runs to completion and sets `bDeleteMe`, and the outer
destroy re-checks `bDeleteMe` (returning `true` immediately) at five checkpoints — after `EndState`, after receiver
`Base` unbasing, immediately after emptying `Attached` (before `Touching`/`SetOwner`/finalization), after each
reciprocal `EndTouch`, and after `SetOwner(None)` — and not immediately after `Destroyed()` or `PostScriptDestroyed()`.
Proposed Off contract relies on the VM's existing `Limits::max_call_depth` (`crates/ow-vm/src/api.rs`) to bound
bytecode re-entry cleanly with `VmError::Script` (no arbitrary 8-frame cap, zero Hub rulings needed); cross-referenced
from `NATIVE_ENGINE_CORE.md` and `NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §4.3. No code changed, so no measured
number moved. UNVERIFIED in game. Decision `2026-12-05-30`.

**ANALYST-GET-BOUNDING-CYLINDER-TEMPLATE (2026-12-05, pc-hummer, docs only, on
docs/native-get-bounding-cylinder-template from main ef0b55b3):** AI-assisted (Antigravity / Gemini 4 Neon).
NATIVE_IS_TEMPLATE_FLAGS.md (decision `2026-12-05-22`) supplies clean-room evidence for a follow-up implementation lane
targeting refusal **T** (`Actor.GetBoundingCylinder: whether the actor is a template` in
`crates/ow-world/src/world/bounding_cylinder.rs`) for links 3 and 5 — refusal **T** remains in the host on `main` (and
`crates/ow-package/src/tables.rs` still skips the 8 export flag bytes) awaiting implementation: `RF_ClassDefaultObject`
is bit 9 (`0x200`), `RF_ArchetypeObject` is bit 10 (`0x400`), `Pawn.GetBoundingCylinder` evaluates `UObject::IsTemplate`
with their union (`0x600`) across the receiver and its `Outer` chain, and `ULinkerLoad::CreateExport` preserves both
bits directly from the export table's 8-byte little-endian `ObjectFlags`. Checked against cooked-package structural
oracles (3,339/3,339 exact `Default__*` bit-9 match across 9 code UPKs / 102,676 exports; 574/574 local archetype
targets in `Engine.upk`/`WillowGame.upk`; 0/6,319 `PersistentLevel` exports in `Sanctuary_P.upk`; 19/19 `WillowAIPawn`
archetypes bit-10 set vs 10/10 placed instances clear in `Sanctuary_Dynamic.upk`). Zero Hub rulings needed. No live
confirmation was run (**UNVERIFIED** in the running game). No code changed; ctest, verify_packages, and cargo tests not
run. `leak_gate.py --range origin/main..HEAD`: 0 error(s), 0 warning(s); `git diff --check origin/main..HEAD`: clean.

**ANALYST-L3-L5-TAIL-NATIVES (2026-12-05, pc-hummer, docs only, on docs/native-l3-l5-tail-natives from main
ef0b55b3e):** AI-assisted (Antigravity / Gemini 4 Neon). [NATIVE_L3_L5_TAIL.md](NATIVE_L3_L5_TAIL.md) (with cross-note
in [NATIVE_SKILLS.md](NATIVE_SKILLS.md) §3) supplies clean-room evidence for future Off implementations of the next
stops identified by static analysis and exploratory probes beyond `ef0b55b3e`'s `Actor.Destroy` (L3) /
`SpecialMoveComponent.Play` (L13) stops: (1) `CombatMusicManager.EnemyTargetChanged(WillowMind, optional bool)`
(`WillowMind.PawnDied` — pure reflected `TargetedPlayerStates` and `ModifyThreat(-InitialThreat)` bookkeeping with
zero audio calls, requiring no headless stand-in); (2) `PlayerSkillTree.AllSkillsOfType`, `AllSkills`, and
`HasTrainedASkillOfType` on a freshly allocated uninitialized `PlayerSkillTree` (empty `Skills` yields 0 iterations +
`None` output / `false` across all `ESkillType` values including `Proficiency`, with `FirstSkillTypeIndex` scoped only
to `AllSkillsOfType` and `HasTrainedASkillOfType`); and (3) remaining L3/L5 death and ragdoll tail natives
(`WillowRadarManager.RemoveDynamicIcon`, `HitRegionHelper.GetHitRegionFromBoneName`,
`WillowObstacleUtility.UnRegisterObstacle`, `WillowDamageTypeDefinition` momentum getters,
`WillowAIPawn.SetVehicleRBActorEnabled` replacing its `death.rs` no-op, `PrimitiveComponent`/`SkeletalMeshComponent.AddImpulse`,
`WillowPawn.Uncharm`, `WillowAIDefinition.OnRevivedPlayerMaster`, `AIDefinition.OnKilledPawn`,
`GearboxEngineGlobals`/`WillowGlobals.NotifyActorDied`, `SeqAct_Latent.AbortFor`, `Actor.SetNetUpdateTime`, and
`WillowPlayerController.GetWillowPlayerPawn`), plus a full audit of the L5 `DropLootOnDeath` -> `WillowPickup` chain.
No code changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-13`.

**ANALYST-COMBAT-MUSIC-KILL-BOOKKEEPING-AND-OPINION (2026-12-05, pc-hummer, docs only, on
docs/native-combat-music-kill-bookkeeping-and-opinion from main 5ecc6d82, rebased onto ef0b55b3e):** AI-assisted
(Antigravity / Gemini 4 Neon). NATIVE_COMBAT_MUSIC_KILL_BOOKKEEPING_AND_OPINION.md supplies clean-room evidence and
contracts for all 12 remaining `NotRead` sites across four Phase 4 `crates/ow-combat` modules: (1) `combat_music.rs`
(`PAWN_QUERY` via `Actor.GetAPawn()`, `MATERIAL_SLOTS` via `WillowEffectCoordinator` + `Mesh.SetMaterial`,
`MANAGER_CLASS` and `DAMAGE_DEFAULT` residency/CDO boundaries, and the full `CombatMusicManager` `THREAT_MODEL`:
`CalculateThreat` with clamped `PopulationMaster.MaxActorCost * 0.01` and level-delta multipliers, `AddThreat`
clamping/moratorium, `Update` state machine, `GameReplicationInfo.MusicInfo`, and `WillowSeqEvent_CombatMusicStarted`);
(2) `links34_tail.rs` (`OTHER_BALANCE` across all 8 `BaseBalanceDefinition` subclasses, `NAME_FIXUP` via
`BalanceModifierDefinition.GetNewAIPawnNamesForThisPlayThrough()` + cached `FixupAIPawnNameIndex`, and
`KILL_BOOKKEEPING` in `WillowPlayerController.NotifyKilledEnemy`: action-skill kill stat + `AUT_ActionSkillKill`,
`RecentKillHistory` capped at 25 + `CurrKillingSpree` / `STAT_PLAYER_KILLS_HIGHEST_SPREE`, and `AUT_SpeedyKills`);
(3) `hit/opinion.rs` (complete `ITargetable` census across `Engine.Pawn`, `WillowInteractiveObject`, and
`WillowProjectile`, plus `Class` / non-targetable objects -> `OPINION_Neutral`); and (4) `pawn_interface.rs`
(`WillowAIPawn.QueryInterface(IPlayerMaster)` on `WillowAIPawn.PlayerMaster`, identified by layout fit, UNVERIFIED
(fitted), with reentrancy guard). Records approved Hub rulings R1 (`UpdatePlayThroughMaterial` headless presentation
no-op; `LayerAbsent` when stand-ins disabled) and R2 (`ClientUnlockAchievement` headless presentation sink;
`LayerAbsent` when stand-ins disabled), both extending `2026-12-04-05` (Off only, `Reference` unchanged). No code
changed, so no measured number moved. UNVERIFIED in game. Decision 2026-12-05-04.

**ANALYST-INVENTORY-EQUIP-AND-ANIM-TREE (2026-12-04, pc-hummer, docs only, on
docs/native-inventory-equip-and-anim-tree from main 0c70b77e, rebased onto ef0b55b3):** AI-assisted (Antigravity /
Gemini 4 Neon). NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md supplies clean-room evidence and contracts for the remaining
unread native rules behind `NotRead` guards in `crates/ow-inventory/`: (1) `InventoryActors` / `ItemActors`
(`BaseClass == None` resolves `Engine.Inventory` for both; 100-examined vs 100-skipped caps; no `bDeleteMe` check; FIFO
vs LIFO `AddInventory`); (2) `InitializeAttributeSlots` / `InitializeAttributeSlotsForNameParts` across all 15
`WillowInventory` classes (`(item, None)` eval context after silent `TempStatModifier` update, unpacked/duplicate slot
write and last-slot name-part seeding, 3-tier transient runtime `SkillDefinition` factory, unguarded null
definition and 32-bit wrap/indefinite); (3) `RecomputeNormalizedDamageValues` (unguarded null `WeaponTypeDefinition`,
zero notifications, single-accum / double-final stack combine); (4) `CacheWeaponCard` (`VISIT` retired, `REMAP_CONTEXT`
corrected to `WorldInfo.GRI`, single-precision modes 0-3 rounding and `1e-8f` cutoff, NaN left-cursor skip and filter
pass); and (5) `SkeletalMeshComponent.SetAnimTreeTemplate` (`AnimNodeSequence.StopCameraAnim`, pooled `AnimNodeSlot`
registry passes 1-2, no-op `GetAnimTree` hook, `bForceNonThreadedSkelUpdate` clear, `AnimTreePool`/duplication,
`InitAnimTree(true)` + `Owner.PostInitAnimTree` + `Owner.AnimTreeUpdated`). Records approved Hub rulings R1-R3. No code
changed, so no measured number moved. UNVERIFIED in game. Decision 2026-12-04-42.

**ANALYST-GUN-SHOTS-AND-DIALOG-GROUP (2026-12-04, pc-hummer, docs only, on docs/native-gun-shots-and-dialog-group from
main 8bda5b94, rebased onto ef0b55b3):** AI-assisted (Antigravity / Gemini 4 Neon). NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md
supplies evidence for future implementation of (1) multi-pellet weapon shots (`SharedFireAmmunition` spends `ShotCost`
once per pull; `AddProj` uses `Pawn.IsPlayerPawn()` to pick `GetMultiProjectileDamage()`, which splits only
`MT_PreAdd`/`MT_PostAdd` bonus damage by `ProjectilesPerShot` while leaving scaled base damage unsplit; AI,
single-pellet, and `HitScan` keep full `InstantHitDamage`); (2) no-firing-mode reconciliation (`InstantFire` returns
immediately when None), `GetFiringModeDefinition` priority (barrel, elemental, type), and
`GetDamageTypeDefinitionForFiringMode` pure override; (3) `ImpactResponses` (`WillowGame.IDamageSurface`,
`bDisableRegularBulletDamage`) and `RunBehaviorsForImpact` (`BehaviorParameters.Parameters` `"ImpactData"` +
`WillowGame.Behavior_Explode` override note, gameplay-capable); and (4) `WillowDialogManager.TriggerGroupEvent`
(inherits `GearboxDialogManager` unchanged; records approved Hub ruling extending `2026-12-04-05`, Off only, for void
`TriggerTemplateEvent` / `StaticTriggerTemplateEvent` chatter while keeping general `TriggerGroupEvent` strict). No code
changed, so no measured number moved. UNVERIFIED in game. Decision 2026-12-04-23.

**ANALYST-ACTOR-DESTROY-ENGINE-NOTIFICATION (2026-12-05, pc-hummer, docs only, on
docs/native-actor-destroy-engine-notification from main 0e7f48d1):** AI-assisted (Antigravity / Gemini 4 Neon).
NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md (with updates to NATIVE_ACTOR_DESTROY_CONTROLLER.md) resolves the analyst
evidence gaps for all three `WillowMind` / `Actor.Destroy` `NotRead` stops in `crates/ow-world/src/actors.rs` (runtime
stops await the follow-up implementation lane): (1) `NOTIFICATION_NOT_READ` (`AActor::PostScriptDestroyed` ->
`WillowGlobals` / `GearboxGlobals` / `GearboxEngineGlobals` `NotifyActorDestroyed` across `TheEffectsCoordinator`,
`ThePopulationMaster`, `TheGFxManager` for `IGFxActorMovie`, and `TheTargetableList` for `ITargetable` — exact no-op
when managers are absent/empty, including both `FullTargetableList` and `TargetableAllegianceMap` empty, or interfaces
do not match, resolving open question 6 uniformly across all actors, with approved Hub ruling R1 in `2026-12-05-07` for
live visual/GFx managers); (2) `LOOKUPS_NOT_READ` (`GearboxMind` calls `GetGearboxEngineGlobals` + `TheAIFactory` and
discards the return value — exact no-op); (3) `RULE_ENGINE_NOT_READ` (`RuleEngine` stops/clears `RunningRules`,
releases `CurRuleSet`/`RuleSetStack` to `TheAIFactory` when set, clears `MyRuleEngine`); plus world-drop class coverage
across all L3/L5 actor classes and `AActor::EndTouch` / `SetBase(None)` unbasing in `UWorld::DestroyActor`. No code
changed, so no measured number moved. UNVERIFIED in game. Decision `2026-12-05-07`.

**ANALYST-L13-INJURED-TAIL-NATIVES (2026-12-05, pc-hummer, docs only, on docs/native-l13-injured-tail-natives from
main 51358c50):** AI-assisted (Antigravity / Gemini 4 Neon). NATIVE_L13_INJURED_TAIL.md traces three distinct scopes
— link 13 injured entry (`PlayInjured` -> `injured.BeginState`), link 14 bleed progression (`SwitchToSidearm` ->
`GoToInjuredAndTargeted` / `SetupInjuredInteraction` / `ShowScreenParticle` inside `bleed_frame`), and controller
`PlayerTick` — inventories already-bound vs. already-documented-elsewhere vs. newly read natives, reads 13 newly
reached native groups (`WillowPlayerController.SetupPostProcessOverlay`, `UpdatePlayerPostProcessOverlay`,
`TickPostProcessChainModifiers`, `NotifyInstinctSkillAction`, `WillowWeapon.bZoomed`,
`WillowPawn.SetInstanceDataOwnerVisibility`, `WillowPlayerPawn.UpdateInjuredOverrideAnimNode`,
`PlayerEventProviderDefinition.OnPlayerEvent`, `WillowBaseStats.IncrementIntStat` via `WillowPlayerStats`,
`ActorComponent.SetTickGroup`, `PrimitiveComponent.SetAbsolute` / `SetOnlyOwnerSee` / `SetIgnoreOwnerHidden` /
`SetDepthPriorityGroup` / `SetInWorldForeground`, and `ParticleSystemComponent.SetMaterialParameter` /
`SetFloatParameter`), and records approved Hub rulings R1-R3 in `2026-12-05-06` (extending `2026-12-04-05`, Off only:
`HeadlessPresentation` gates R1 `TickPostProcessChainModifiers` non-empty chains and R3 `ShowScreenParticle` /
`SetBehindView` component setters, while R2 `WillowPlayerStats.IncrementIntStat` stays strict `NotRead` on non-None
`PlayerStats` under either setting). No code changed, so no measured number moved. UNVERIFIED in game. Decision
`2026-12-05-06`.

**ANALYST-ITEM-POOL-ROLL-GAPS (2026-12-04, pc-hummer, docs only, on docs/native-item-pool-roll-gaps from main
5ecc6d82, rebased onto ef0b55b3e, merged with main 7292d79c):** AI-assisted (Antigravity).
NATIVE_ITEM_POOL_ROLL_GAPS.md supplies evidence for future `ParityMode::Off` implementation of all seven remaining
`NotRead` loot-pool roll gaps in `crates/ow-items/src/pools.rs` (and maps how they relate to `ow-combat/src/loot.rs` and
`ow-inventory/src/spawn.rs`): (1) `KeyedItemPoolDefinition` runtime build via `WillowGlobals` (`PlayerClassIdentifiers`
+ `LegacyPlayerClassIdentifiers` `CharacterCustomizations` keyed by `Key`, empty fallback on unmatched keys); (2) class
mod pool runtime fill triggers (`WillowGlobals` init/teardown guarded by `bClassDropsInitialized`, loaded-object scan of
all installed Vault Hunter classes including DLC `*_SF.upk` Mechromancer/Psycho, and DLC mount/unmount refresh); (3)
`GetUncommonChestItemPoolWeightMultiplier` rules and cooked `BalanceMod_PT3` values (`1.0` PT1, `0.45` PT2,
`0.18`/`0.075`/`0.0375` PT3, unpopulated slot `3` on stock data, `1e-8` clamp); (4) `GetAmmoDropsPerPlayerMultiplier`
bounds (no clamp/wrap, unpopulated slot `3` on stock data, `3.0` from level 50 in PT3, no `1e-8` clamp); (5)
`WillowPawn.AddPoolItems` readied roll (`FRand()` drawn before `PoolProbability` evaluation, firing iff `chance > 0.0`
and `r <= chance`, no ammo multiplier); (6) single-precision reciprocal-multiply draw (`total * (float(rand) * (1.0 /
32767.0))`) and miss handling (returns `false`, skips spawn for that iteration, sets overall return `false`, no retry or
last-entry fallback); and (7) cooked class and `Core.ScriptStruct` defaults (`ItemPoolInfo.PoolProbability = 0.0`,
`BalancedInventoryData.Probability = 1.0`, `bDropOnDeath = true`, `Default__ItemPoolDefinition.Quantity = 1.0`). No Hub
rulings required; no code changed, so no measured number moved. UNVERIFIED in game. Decision 2026-12-04-49.

**ANALYST-SHIELD-PENETRATION-AND-SETLOCATION (2026-12-04, pc-hummer, docs only, on
docs/native-shield-penetration-and-setlocation from main fe092ee4, rebased onto ef0b55b3):** AI-assisted (Antigravity /
Gemini 4 Neon). NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md supplies the evidence for future Off implementations of
(1) the shield-penetration roll (`ShouldDamageSourcePenetrateShields`: `<= 0.001` no-RNG false guard, `rand() / 32767.0
* 100.0 <= chance` roll, stage 10 bypass calling `SetShieldStrength(S_before)`); (2) `Actor.SetLocation` (`FarMoveActor`
with shared `FindSpot`, `CheckEncroachment` `bTouch = false`, and `FindTouchingActors`, clarifying blocked,
world-only, touch-only, and no-geometry `None`/`NoLevel` behavior for link 14's `ResurrectAtLocation`); (3) all
remaining unread `Skill.NotifySkillEvent` switch cases (`11, 14, 17..=22, 27..=29, 32, 33, 35, 36, 40..=42`, constraint
filter, and `Pipeline` `LastKillExcessDamageDealt` prelude preserving `NotRead` per
`NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md` section 1.4 until confirmed past `MapProperty`); and (4)
`WillowPlayerController.PlayUIAkEvent` / `WillowPlayerPawn.PlayUIAkEvent` confirmed as pure Wwise audio presentation
with zero gameplay writes, and records both approved Hub rulings (extending `2026-12-04-05`, Off only). No code
changed, so no measured number moved. UNVERIFIED in game. Decision 2026-12-04-09.

**ANALYST-MISSION-KILL-CREDIT-AND-SECOND-WIND (2026-12-04, pc-hummer, docs only, on
docs/native-mission-kill-credit-and-second-wind from main 418bc967, rebased onto 75ea2cdd):** AI-assisted (Antigravity
/ Gemini 4 Neon). NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md supplies the evidence for future Off implementations of
(1) `MissionTracker.NotifyPawnDied` kill-stat multimap registration/unregistration and full `KillRestrictions`
(`DamageCauserType` classifier with swapped SMG/AssaultRifle table and Melee/minion overrides, plus `bMissionWeapon`);
(2) `ow-mission` `NotRead` closures (`CanStartMission` and `SetMissionStatus` for `Complete` missions with
`bRepeatable`, `SetActiveMission` plot-critical `PendingMissionKickoff` overwrite, `GetObjectivesProgress`
`bAllOrNothing` reset via `IsMissionObjectiveComplete`, `TranslateObjectiveCount` popcount,
`ShouldGrantAlternateReward`, and `GetItemRewardsForPlayer`'s max-level cap and Leviathan telemetry); and (3) FFYL
Second Wind exit and kill-skill trigger (`Actor.SetCanTarget`, `WillowPawn` / `WillowPlayerPawn` / `WillowAIPawn`
`SetRevivePct` and `GetRevivePct`, `WillowPlayerController.NotifyInstinctSkillAction(ISA_KilledEnemy)`,
`WillowPlayerStats.IncrementPlayerSecondWindStat`, and pure presentation hooks `DisplaySecondWind`,
`DisplayGenericRevive`, `SetInstanceDataOwnerVisibility`, and `UpdateInjuredOverrideAnimNode`). No code changed, so no
measured number moved. UNVERIFIED in game. Decision 2026-12-04-29.

**ANALYST-KILL-XP-AND-MAYA-RESOLVERS (2026-12-04, pc-hummer, docs only, on docs/native-kill-xp-and-maya-resolvers from
main 4995de80, rebased onto 75ea2cdd):** AI-assisted (Antigravity / Gemini 4 Neon). NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md
supplies evidence for future Off extensions of (1) kill XP deltas over `NATIVE_COMBAT_GROUNDWORK.md` §5,
`NATIVE_MISSION_SCRIPT_BRIDGE.md`, and `COMBAT_KILL_XP.md` (`CalculateExperiencePointsForKill` vehicle /
`DamageTypeExpModifiers`, `AwardCombatExperienceToParty` `IBalancedActor.GetExpLevel()` +
`PlayThroughBasedBalanceModifiers` at `PlaythroughToBalance - 1`, `ExpEarn(int, Source, optional ExpType)`,
`GetExpPointsRequiredForLevel`, `GetMaxExpLevel`, `GetExpPoints` (correcting `NATIVE_SAVE_LOAD.md:325`),
`ApplyExpPointsToExpLevel(optional bool bCheated)` with `WPC.PlayerClass`, `bSuppressCoopLevelUpDing`, and `Last*Value`
snapshot without `MaxValue` writes); (2) Maya's unread context resolvers (`SkillAttributeContextResolver` native C++
override with `AssociatedSkillPathName.PathComponentNames[5]`, `WillowMindAttributeContextResolver`,
`StatusEffectChanceModifierResolver`, `CurrentProficiencySkillAttributeContextResolver`, plus scripted
`DesignerAttributeContextResolver*` and `AIComponentAttributeContextResolver`); and (3) all remaining `NotRead`
branches in Maya's evaluators (`WeaponActionAvailableExpressionEvaluator`, `HealthStateExpressionEvaluator`,
`VehiclePassengerExpressionEvaluator`, `PostureStateExpressionEvaluator`, `SkillExpressionEvaluator`). No code changed,
so no measured number moved. UNVERIFIED in game (resulting XP for 7 on-foot lower-level kills `d = 1..4` already
verified in `COMBAT_KILL_XP.md`; getter identity and remaining deltas UNVERIFIED). Decision 2026-12-04-26.

**ANALYST-SKILL-EVENT-DISPATCH-AND-STATUS-CLEAR (2026-12-04, pc-hummer, on
docs/native-skill-event-dispatch-and-status-clear, base 8bda5b94f, rebased onto 876a303):** AI-assisted (Antigravity /
Gemini 4 Neon). Docs only: no code, no test and no measured number changed. Evidence for future Off implementation in
[NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md](NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md) (decision
2026-12-04-13): `SkillEffectManager.NotifySkillEvent` matching-skill loop, `bAllowSkillActivation` guard, and FIFO
empty-delegate `DeferredSkillActivationList` drain (plus `KillEvents` / `DamageEvents` filters),
`StatusEffectsComponent.ClearAllStatusEffects` non-empty teardown and `ClearDenStats`,
`WillowDialogManager.TriggerGroupEvent` (inherited from `GearboxDialogManager`), and `ActionSkillArchetype` expiry
handshake in `Skill.Refresh`, `StartActiveSkillCooldown`, and the `WillowHUDGFxMovie.UpdateActionSkill` caller of
`ActionSkillCooldownComplete`. UNVERIFIED in game.

**ANALYST-DIALOG-TEMPLATE-AND-LOOT-GAMESTAGE (2026-12-04, pc-hummer, on docs/native-dialog-template-and-loot-gamestage,
base 66356be9a, rebased onto 5ecc6d82):** AI-assisted (Antigravity / Gemini 4 Neon). Docs only: no code, no test and no
measured number changed. Evidence for future Off implementation in
[NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md](NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md) (decision 2026-12-04-11):
`WillowDialogGlobalsDefinition.TriggerTemplateEvent` and `StaticTriggerTemplateEvent` (exact no-op without
`EventTag`, `DefaultTemplateGroup`, or `WillowDialogManager`; native dispatches `WillowDialogManager.TriggerGroupEvent`
with a non-None `EventTag`, a non-None `DefaultTemplateGroup`, and a live `WillowDialogManager`, while Off returns
typed `NotRead` on that branch per settled Hub ruling `2026-12-04-11` until `TriggerGroupEvent` dispatch is ported),
`WillowPawn`/`WillowPlayerPawn`/`WillowAIPawn` `GetGameStageForSpawnedInventory` and
`SetGameStageForSpawnedInventory`, `AdjustDamage` stage 10 `ShieldVar` fallback (`SetShieldStrength` no-op without
pool), and `BehaviorKernel` open questions 1 to 3 (slot-number readers across the five examined paths, tick
`ProcessDeathList` drain into `Processes` LIFO free list, per-consumer unregister sweep, and `Providers`/
`ObjectVariables` allocators). UNVERIFIED in game.

**ANALYST-L5-LOOT-TOSS-AND-PICKUP-SPAWN (2026-12-04, pc-hummer, docs only, on
docs/native-l5-loot-toss-and-pickup-spawn from main 98e8f38a, rebased onto ee2fe65c):** AI-assisted (Antigravity /
Gemini 4 Neon). NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md closes `NATIVE_LOOT_SPAWN.md` open question 3
(`WillowPawn.GetItemTossVelocity` reads `IWorldBody.GetWorldBodyRotation()`: `Actor.Rotation` on
`Actor`/`Pawn`/`WillowPawn`/`WillowAIPawn`, horizontal `Controller.Rotation.Yaw` or `RemoteViewYaw * 256` on
`WillowPlayerPawn`; `WillowAIPawn.GetItemTossVelocity` reads `ItemTossSpeed` (identified by layout fit, UNVERIFIED
(fitted)) and returns the read-only zero vector `(0, 0, 0)` when flight time is below `0.0001`), traces the full L5
`DropLootOnDeath` -> `DropFrom` -> `CreatePickup` -> `WillowPickup` setup path, reads 13 newly reached natives
(`RecordItemSpawnedEventForAllPlayers`/`ForPlayer`, `GetUniqueID`, `RecentDropList.Add`/`Contains`,
`GetSocketWorldLocationAndRotation`, `SetCylinderSize`, `Actor.DetachComponent`, `ActorComponent.DetachFromAny`,
`SkeletalMeshComponent.DetachComponent`, `PreRemoveNotify`, `NotifyWeaponBoneControl`,
`SetViewDistanceScaleWeaponZoomFactor`, `WillowPickup.InitializeRBPhysics`, `DestroyPickupParticles`), and records
approved Hub rulings R1-R3 (extending `2026-12-04-05`, Off only). No code changed, so no measured number moved.
UNVERIFIED in game. Decision 2026-12-04-32.

**ANALYST-STATUS-EFFECTS-APPLY-AND-PHASELOCK-GAPS (2026-12-04, pc-hummer, docs only, on
docs/native-status-effects-apply-and-phaselock-gaps from main 8bda5b94, rebased onto 0c70b77e):** AI-assisted
(Antigravity / Gemini 4 Neon). NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md supplies evidence for future implementation
of (1) `StatusEffectsComponent` application, stacking, ticking, and expiration (`RollChanceForStatusEffect`,
`IsAffectedWithStatusEffectType`, `IsRegionAffectedWithStatusEffect`, script `ApplyStatusEffect` + `UpdateRegionData`,
and native `StatusEffectsComponent::Tick` including `OngoingEffects`, natural-expiration event 41, and tail-entry
`LastPrimaryStatusEffect`); (2) Phaselock targeting unread items (`Pawn.IsAliveAndWell` shared across `Pawn` through
`WillowAIPawn`, plus `ITargetable` `IsAutoAimTarget`, `IsTargetable`, auto-aim center, radius, and LOS aim point); and
(3) `WillowAIComponent` subclass hold virtuals (read from native analysis: `WillowAIBlackboardComponent`,
`WillowAIDenComponent`, and script-only `WillowAIEncounterComponent` inherit every hold virtual unchanged). No code
changed, so no measured number moved. UNVERIFIED in game. Decision 2026-12-04-17.

**ANALYST-SKILL-EFFECTS-AND-CONSTRAINTS (2026-12-04, pc-hummer, docs only, on docs/native-skill-effects-and-constraints
from main 8bda5b94, rebased onto 418bc967):** AI-assisted (Antigravity / Gemini 4 Neon).
NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md supplies evidence for future implementation of (1) `Skill.Refresh` non-empty
`SkillEffects` context-refresh tail (`#844`: `AdjustModifiers(2, true)`, `GetEffectInstigator`,
`SkillAttributeContextResolver` shortcut and `GatherEffectTargets`, in-place `Modifier.Value` recompute,
`AdjustModifiers(1, false)`); (2) `Skill.CalculateStateBasedOnConstraints` precedence and
`CompoundExpressionEvaluator` (`Or = 0`, `And = 1` short-circuit); (3) `Skill` and `SkillEffectManager` script/native
lifecycle order; and (4) Maya's Motion/Harmony/Cataclysm skill-tree class-name and count census (31 tree skills, 50
effect rows, 34 constraints, 12 resolver classes, 51 `BehaviorBase` subclasses). No code changed, so no measured number
moved. UNVERIFIED in game. Decision 2026-12-04-24.

**ANALYST-RESET-AI-AND-SHIELD-DEPLETED (2026-12-04, pc-hummer, docs only, on docs/native-reset-ai-and-shield-depleted
from main fe092ee4, rebased onto 4995de80):** AI-assisted (Antigravity / Gemini 4 Neon).
NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md supplies the evidence for future Off implementations of (1)
`WillowGameInfo.ResetAI`'s per-entry loop over `TargetableList.FullTargetableList` (`IHealable`,
`bBossesRegenHealthOnReset`/`IsBoss`, `AIDef.bHealOnReset`,
`FullyReplenishLife`/`FullyReplenishShields`/`RemoveAllStatusEffects`, `AIDefinition.OnReset`); (2) stage 10 shield
depletion (`SetShieldStrength`, `ShieldResourcePool` `WillowShield.bPrimed` update, `WillowPawn.OnShieldDepleted` /
`WillowAIPawn.OnShieldDepleted`: skill events 10 and 31, combat-music shield-down threat, `CanCloak`/`Uncloak`, AI
`LostShieldAnim`), supplying the evidence to clear `#822`'s `DEPLETED` refusal; and (3)
`StatusEffectsComponent.ClearDenStats`'s per-type `RemoveDenStat` path through `WillowAIPawn` and
`PopulationOpportunityDen.RemoveStat`. No code changed, so no measured number moved. UNVERIFIED in game. Decision
2026-12-04-07.

**ANALYST-STAGE15-ARM-AND-TECH-DEATH (2026-12-04, pc-hummer, docs only, on docs/native-stage15-arm-and-tech-death from
main 8bda5b94):** AI-assisted (Antigravity / Gemini 4 Neon). NATIVE_STAGE15_ARM_AND_TECH_DEATH.md supplies evidence for
future implementation of (1) `WillowDamagePipeline.AdjustDamage` stage 15 protection-timer exact arming (`cutoff > 1.0`,
pre-hit `health >= cutoff`, `health - working < cutoff`, `Vehicle` AI bypass) and clamping (unblocking PR #837's
post-expiry re-arm fix); (2) `WillowPawn.GetTechDeathIndexForDamageType` status-effect branch
(`IsAffectedWithStatusEffectFromDamageType`, mapping `DamageType` 1 to 1, 2 to 3, 4 to 2, 7 to 4); (3)
`WillowPlayerPawn.SetShadowCasting` (`PrimitiveComponent` cast, `CastShadow` bit 20, `bCastDynamicShadow` bit 22,
`BeginDeferredReattach`); and (4) `WillowAIPawn.SetDefaultStance` override (priority `bIsCrouched`, `bIsCharging`,
`bInjured`, `bIsPatrolling`, else `RunStance`, calling `WillowAIPawn`'s overridden `SetStance`). No code changed, so
no measured number moved. UNVERIFIED in game. Decision 2026-12-04-19.

**ANALYST-RECENT-DAMAGE-AND-LINK14-BLEED (2026-12-04, pc-hummer, docs only, on docs/native-recent-damage-and-link14 from
main 665e14e5):** AI-assisted (Antigravity / Gemini 4 Neon). NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md settles (1)
`Engine.DamageTypeDefinition.RecordRecentDamage` and `RecentDamageTracker` (`TotalDamage`, `HealthDamage`,
`ShieldDamage` floats; direct shield-stage call on `DamagedPawn.RecentDamage` when `WillowDamageTypeDef` is non-None;
`Controller.NotifyRecentDamage` across `Controller`, `WillowMind`, `WillowPlayerController`), supplying the evidence
for a future implementation to replace `#822`'s shield-absorption `TRACKER` refusal in Off; and (2) the remaining
unread/unresolved natives of link 13's tail and link 14 (`ClearAllStatusEffects` empty path, `NotifySkillEvent` events
30/34/38/39, `ClearPostProcessOverlayQueue`, `PlayCameraAnim`/`StopCameraAnim`, `IsLocalController`, `StopSounds`,
`SetCollision`, `IsUsingVehicleEx`, `TermRagdoll`, `SetLocation`/`NoFailSetPawnLocation`, `SetRotation`, `ResetAI`,
`MarkDLEsForUpdate`, `RefreshPawnGearLikenessComponents`, `SetHidden`). No code changed, so no measured number moved.
UNVERIFIED in game. Decision 2026-12-04-05.

**IMPL-LINKS-5-13-14-TAIL (2026-12-04, pc-hummer, on fix/rust-links-5-13-14-tail, branched from
origin/fix/rust-links-3-4-tail cbadaac6):** AI-assisted (Antigravity / Claude Opus 5.5 and Gemini 4 Neon). #821's
sections 3, 4, 6, 7 and 8 in Off (section 5's `MountDeathNotify` tripwire left untouched for lane D): read-only
`WorldController` and `ControllerPool` engine queries in the combat world (`pools::existing_pool_in`, never writing
`ResourcePoolManager`), `StatusEffectsComponent.ClearDenStats()`, `AdjustDamage` stage 3 instigator factors gated on
resident `DamageInstigatorWPC` (`FloatAttribute`/`Float`), `WillowMind` interface-table resolution at combat set-up
(19 entries resolved, 0 left unresolved, logged), `GetBalancedActorTypeIdentifier()` (dispatched by receiver class),
`WillowLeviathanService.RecordCharacterDownEventForPlayer` as an Off-only logged no-op stand-in (hub ruling
2026-12-04), `SkillEffectManager.NotifySkillEvent` preflight before the dirty-bit write, and combat-world
`AttributeDefinitionBase.ResolveContext` with #518's counter-decided partial-writes prefix. `cargo build --workspace`
ok; `cargo test --workspace` 4,132 passed / 0 failed / 59 ignored; `crate_edges_test.py` 19/19 OK. Installed Off
strict `--slice-gate` (release build, under the machine lock, on 8a3c12eb): **9 ok / 5 notyet / 0 error,
10.250/14 = 73.2%** (base cbadaac6: 8 ok / 6 notyet / 0 error, 9.000/14 = 64.3%). **Link 3 (`kill_enemy`) moves past
the death roll's engine queries and `ClearDenStats()`** and stops at section 5's `MountDeathNotify` order tripwire
(1/2); **link 4 (`enemy_attacks_maya`) now passes (2/2, ok)**; link 5 is blocked by 3; **link 13 (`go_down`) passes
`cash:3000` (1/4) and moves past `AdjustDamage` stage 3 on its first melee swing**, stopping at #822's stage 15
`EnableProtectionTimer` `NotRead` before Maya goes down; link 14 is blocked by 13; link 7 stays at the decoy line
check (branch is based on #822 before #818); 1, 2, 4, 6 and 8 to 12 ok. UNVERIFIED in game. Decision 2026-12-04-02.

**IMPL-LINKS-3-4-TAIL (2026-11-26, pc-hummer, on fix/rust-links-3-4-tail, stacked on #815, rebased onto its landing head
7b50b95):** AI-assisted
(Claude Code, Opus 5.5). #812's rows for links 3 and 4, Off: the plain reads, `IsFriendlyFire`'s interface argument by
option (B) (pending the hub's ruling), `AdjustDamage`'s hit-region cap with `HitRegionCapReduction` fed back,
`GetDisplayNameAtGrade`, `NotifyKilledEnemy`'s gates, `IsActionSkillRunning`, the dialog globals' `Get` with a logged
set-up preload of `Dialog`, the shield stage and protection timer as a plan, and `DoForceFeedbackWaveform`'s waveform
residency past the gates (row 6). `cargo test --workspace` 4,118 passed / 0 failed / 59 ignored; `crate_edges_test.py` OK. Installed Off strict `--slice-gate` (release build, under the
machine lock, on 5606844d): 8 ok / 6 not ok, 9.000/14 = 64.3% (#815: 67.9%). **Link 3 runs through the hit-region cap,
`GetDisplayNameAtGrade`, `NotifyKilledEnemy`, `IsActionSkillRunning` and the dialog globals** and stops later in its hit
at "engine query WorldController { index: 0 }" (an attribute context resolver needs the world's controller list; by fit
`AddKillStreakScore`'s attribute reads, which #812 did not read), a `NotYet` after partial writes. That sticky stop of
the shared combat run also stops link 4 at its spawn step (0/2; on #815 the unbound-native error left that step ok),
which is the half step lost; link 4's own next stop (the shield stage's plan) is not measured. Link 5 is blocked by 3;
13 and 14 behind 4; link 7 at the decoy line check; 1, 2, 6 and 8 to 12 ok. UNVERIFIED in game. Decision 2026-11-26-77.

**IMPL-SPAWN-SETBASEVALUE (2026-11-26, pc-hummer, on fix/rust-spawn-setbasevalue, rebased onto main f80b68e, which has
#808 and #810):** AI-assisted (Claude Code, Opus 5.5). The combat world's set-up preload of the attribute starting
values' definitions, Off, in the note's three phases (#811 as landed): discovery (each spawn kind's archetype copied
once, logged, freed; its AI class chain loaded before its fields are read; a looping chain stops), the closure
`SetBaseValue`'s preflight walks (one walk shared with the preflight, `ow-attr` `walk_set_base_value`), and the loads
(logged; a failed one left). `cargo test --workspace` 4,090 passed / 0 failed / 59 ignored; `crate_edges_test.py` OK.
Installed Off strict `--slice-gate` (release build, under the machine lock, on 01035e1a): 8 ok / 6 not ok, 9.500/14 =
67.9% (main: 60.7%). The set-up made 4 copies and loaded 16 objects, none failed, each logged. **Links 3, 4, 5, 13 and
14 move past `SetBaseValue`, and both spawns now complete**: link 3 (`kill_enemy`) passes its spawn step (1/2) and
stops at its hit, link 4 (`enemy_attacks_maya`) passes its spawn step (1/2) and stops at its first swing, both at the
unbound `DamagePipeline.GetBarrelSourceTime()` (the note's section 5, first item). Link 5 is blocked by link 3; link 13
is blocked by link 4's stop in strict mode (0/4 steps; it does not reach the native itself), and link 14 by 13. Link 7
is at the line check's decoy `NotRead` (ruling 4); 1, 2, 6 and 8 to 12 ok, 8 ok as before. UNVERIFIED in game.
Decision 2026-11-26-72. Review of #815, r1: the walk stops at the depth bound and follows a definition once;
discovery reads each archetype through the store's own load (logged; its references stay handles), so no copy is made
or left; data errors are `VmError::Script`; `AttributeStartingValuesNew` must be an array. `cargo test -p ow-attr -p
ow-combat -p ow-cli` 892 passed / 0 failed / 12 ignored; `crate_edges_test.py` OK. Gate rerun on 867057a0: the same
rows and 9.500/14 = 67.9%; the set-up logged 4 archetypes and loaded 20 objects (the AI classes the copy used to load
unlogged now load in the walk, each logged), none failed. Review of #815, r2: each definition is checked once per call
with its nesting height, by the preload and the native preflight alike (the same answers, linear work); the archetype
is the named package's own copy (its handle, then `DefStore::load_export_of_file`); a slotless stand-in is skipped,
logged; a skipped `AttributeStartingValuesNew` tag is a data error. `cargo test -p ow-defs -p ow-attr -p ow-combat -p
ow-cli -p ow-world` 1,779 passed / 0 failed / 23 ignored; gate rerun on cdd6a70e: the same rows, 9.500/14 = 67.9%, 20 objects preloaded
from the named packages' copies, none failed.

**ANALYST-LINK3-CONTROLLER-LIST-AND-NSE (2026-12-04, pc-hummer, docs only, on docs/native-link3-controller-list from
main 3afdfe61):** AI-assisted (Antigravity / Claude Opus 5.5, Gemini 4 Neon). NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md
closes NATIVE_LINKS_5_13_14_TAIL.md open question 5: every controller class joins the head of `WorldInfo.ControllerList`
in its shared post-begin-play step after `PostBeginPlay`, `SetInitialState` and the base search unless `bDeleteMe` (the
combat world's list is empty because its harness makers bypass spawn); and `SkillEffectManager.NotifySkillEvent`'s
trailing step switches `bAllowSkillActivation` on and drains `DeferredSkillActivationList` through script
`ActivateSkill` (with an empty delegate), while event 37 fires `OnDownStateBegin`. No code changed, so no measured
number moved. UNVERIFIED in game. Decision 2026-12-04-01.

**IMPL-LINK7-LINE-CHECK (2026-11-26, pc-hummer, on fix/rust-link7-line-check, stacked on #816, on main c876a397):**
AI-assisted (Claude Code, Opus 5.5). NATIVE_LINK7_LINE_CHECK.md section 5 in Off (the hub's ruling in decision 2026-11-26-71): the HUD
targeting's line check from the view point with the HUD as the source, every primitive through the point-line filter,
the target and its `Base` kept, the bounds step with well-formed values. `cargo test --workspace -j 8 --no-fail-fast`
4,089 passed / 0 failed / 59 ignored; `crate_edges_test.py` OK. Installed Off strict `--slice-gate` (release build, under
the machine lock), base #816's head 056260f1 against this change: **9 ok / 14, X = 9.0/14 = 64.3%** (base 8 ok, 60.7%). Link 7
passes; link 6 still passes; every other row as on main. UNVERIFIED in game. Decision 2026-11-26-75.

**IMPL-SPAWN-SETBASEVALUE (2026-11-26, pc-hummer, on fix/rust-spawn-setbasevalue, rebased onto main f80b68e, which has
#808 and #810):** AI-assisted (Claude Code, Opus 5.5). The combat world's set-up preload of the attribute starting
values' definitions, Off, in the note's three phases (#811 as landed): discovery (each spawn kind's archetype copied
once, logged, freed; its AI class chain loaded before its fields are read; a looping chain stops), the closure
`SetBaseValue`'s preflight walks (one walk shared with the preflight, `ow-attr` `walk_set_base_value`), and the loads
(logged; a failed one left). `cargo test --workspace` 4,090 passed / 0 failed / 59 ignored; `crate_edges_test.py` OK.
Installed Off strict `--slice-gate` (release build, under the machine lock, on 01035e1a): 8 ok / 6 not ok, 9.500/14 =
67.9% (main: 60.7%). The set-up made 4 copies and loaded 16 objects, none failed, each logged. **Links 3, 4, 5, 13 and
14 move past `SetBaseValue`, and both spawns now complete**: link 3 (`kill_enemy`) passes its spawn step (1/2) and
stops at its hit, link 4 (`enemy_attacks_maya`) passes its spawn step (1/2) and stops at its first swing, both at the
unbound `DamagePipeline.GetBarrelSourceTime()` (the note's section 5, first item). Link 5 is blocked by link 3; link 13
is blocked by link 4's stop in strict mode (0/4 steps; it does not reach the native itself), and link 14 by 13. Link 7
is at the line check's decoy `NotRead` (ruling 4); 1, 2, 6 and 8 to 12 ok, 8 ok as before. UNVERIFIED in game.
Decision 2026-11-26-72. Review of #815, r1: the walk stops at the depth bound and follows a definition once;
discovery reads each archetype through the store's own load (logged; its references stay handles), so no copy is made
or left; data errors are `VmError::Script`; `AttributeStartingValuesNew` must be an array. `cargo test -p ow-attr -p
ow-combat -p ow-cli` 892 passed / 0 failed / 12 ignored; `crate_edges_test.py` OK. Gate rerun on 867057a0: the same
rows and 9.500/14 = 67.9%; the set-up logged 4 archetypes and loaded 20 objects (the AI classes the copy used to load
unlogged now load in the walk, each logged), none failed. Review of #815, r2: each definition is checked once per call
with its nesting height, by the preload and the native preflight alike (the same answers, linear work); the archetype
is the named package's own copy (its handle, then `DefStore::load_export_of_file`); a slotless stand-in is skipped,
logged; a skipped `AttributeStartingValuesNew` tag is a data error. `cargo test -p ow-defs -p ow-attr -p ow-combat -p
ow-cli -p ow-world` 1,779 passed / 0 failed / 23 ignored; gate rerun on cdd6a70e: the same rows, 9.500/14 = 67.9%, 20 objects preloaded
from the named packages' copies, none failed.

**ANALYST-LINKS-5-13-14-TAIL (2026-11-26, pc-hummer, docs only, on docs/native-links-5-13-14-tail from main
f80b68e7, rebased onto c876a397):** AI-assisted (Claude Code, Opus 5.5). NATIVE_LINKS_5_13_14_TAIL.md reads links
5, 13 and 14 past the
spawn. A local probe (installed Off strict `--slice-gate` runs under the machine lock, lane D's
`fix/rust-spawn-setbasevalue` and `fix/rust-floor-trace-rulings` merged locally, each stop stood in by its rule,
reverted and not committed) gives: link 4 passes; links 3 and 5 meet the death roll's drop weights (read: only player
controllers count), `ClearDenStats` (read: nothing for an empty list) and the port's `MountDeathNotify` order
tripwire; link 13 meets `AttackInjuredMeleeDamageModifier` (read: from `DamageInstigatorWPC`, 1 for an AI), Maya goes
down, then `PlayInjured`'s interface table, `GetBalancedActorTypeIdentifier` (read) and the telemetry call, and the
injured state's `NotifySkillEvent` and `ResolveContext` (read, unbound in the combat world). Link 14 is not reached.
No code changed, so no measured number moved. UNVERIFIED in game.

**FOLLOW-UP-HOOK (2026-11-26, pc-hummer, on fix/hook-rust-sensitive from main d90df41):** AI-assisted (Claude Code,
Fable 5.2). The guard hook's sensitive list gains the Rust ports and the workspace files that AGENTS.md lists
(`crates/ow-container/`, `crates/ow-package/`, the workspace's `Cargo.toml` and `rust-toolchain.toml`), with a shorter
reminder (290 characters for `src/package.cpp`, 402 before). New `tests/sensitive_guard_test.py`: 6 tests OK, and as
ctest `py-sensitive_guard` 1 of 1 passed (`ctest -N` in a fresh configure on this machine lists 167 entries, this one
among them). The full ctest, `verify_packages` and the cargo build and tests were not run: no C++, Rust or reader file
changed. The standing ctest figure of 173 should therefore read 174 on the next full run; that is UNVERIFIED.
Review of #819: the path is read in one spelling on every platform (the long-path prefix off, the separators turned,
then `..` resolved, then made relative to the root), only the root `CMakeLists.txt`, `Cargo.toml` and
`rust-toolchain.toml` count (so `tests/CMakeLists.txt` no longer gets the reminder), and input the hook cannot read
gets no decision and exit 0. `tests/sensitive_guard_test.py` 10 tests OK, as ctest `py-sensitive_guard` 1 of 1; four of
the ten fail on the hook as it stood before this round.

**IMPL-FLOOR-TRACE-RULINGS (2026-11-26, pc-hummer, on fix/rust-floor-trace-rulings, on main f80b68e7):** AI-assisted
(Claude Code, Opus 5.5). NATIVE_FLOOR_TRACE_FLAGS.md section 6.1 in Off: the floor trace's primitive walk with the read
flags, the swept-box test (well-formed values only) and the `Owner` chains both ways; the touch trace's `Owner`-chain
correction; the `holds_no_geometry` guard kept. `cargo test --workspace -j 8 --no-fail-fast` 4,083 passed / 0 failed /
59 ignored; `crate_edges_test.py` OK. Installed Off strict `--slice-gate` (release build, under the machine lock), base
f80b68e7 against this head: both **8 ok / 14, X = 8.5/14 = 60.7%**, every row's stop the same. Links 6 and 7 have the
same steps. Links 3, 4, 5, 13 and 14 stay past the floor trace and stop at the spawn's `SetBaseValue`. UNVERIFIED in
game. Decision 2026-11-26-73.

**ANALYST-LINK7-LINE-CHECK (2026-11-26, pc-hummer, docs only, on docs/native-link7-line-check from main c1058de6,
rebased onto f80b68e7):**
AI-assisted (Claude Code, Opus 5.5). NATIVE_LINK7_LINE_CHECK.md reads the HUD targeting's line check: a point line
from the view to 25 units short of the pickup (correcting NATIVE_PICKUP_TARGETING.md's direction), flags 134357638
(movers, the BSP, world geometry, stop at the first hit, terrain, complex collision, the game bit; no pawns, volumes or
other actors), the HUD as source. With those flags the owner filters never test a pawn or a pickup (`WillowPickup`
keeps `Actor`'s body, `bWorldGeometry` false), so the decoy whose bounds meet the line is passed over by the game's
rule. The hub ruled (decision 2026-11-26-71) that section 5's rule replaces ruling 4's three-actor list under
`NoLevelLineCheck`. Review r1 of #814: the candidates include `Components` with each owner resolved, the real HUD as
source and the view point as start, well-formed bounds only, and the refusal order (an intersecting mover:
`HASH_ADMISSION`). No probe; no code changed, so no measured number moved. UNVERIFIED in game.

**IMPL-LINK7-HUD-TARGETING (2026-11-26, pc-hummer, on fix/rust-link7-hud from main d118d2b, which has the note
#806):** AI-assisted (Claude Code, Opus 5.5). The hub's four rulings on #806
as Off harness inputs (the harness HUD, the `AddPickup` registration, the eye-point view, the no-hit line check under
`NoLevel`) and the shrink step's rule, Off. `cargo test --workspace` 4,049 passed / 0 failed / 59 ignored;
`crate_edges_test.py` OK (rebuilt on d118d2b: `cargo test -p ow-inventory -p ow-cli -p ow-world` 1,645 passed / 0
failed / 15 ignored). Installed Off strict `--slice-gate` on d118d2b (release build, under the machine lock): 8 ok / 6
not ok, 8.500/14 = 60.7% (no change in count). **Link 7 passes `make` and `touch` and stops in `look` at the line check's
`NotRead`**: the decoy `WillowPickup`, whose collision is its `SkeletalMeshComponent`, has bounds by the
bounding-cylinder rule of (0, 45, 0) ± (118.5, 118.5, 32.7), which meets the line's box from (127.6, 0, 11.2) to (0, 0,
75), so ruling 4's geometric clearance does not clear it. Link 6 ok, 3/3 (the registration on). Links 3, 4, 5, 13 and
14 are at `AttributeInitializationDefinition.SetBaseValue` (as on main); 1, 2 and 8 to 12 are ok. **Begun play (ruling 2's
first form) was measured** and broke link 6: its `make` stopped at the spawn's "the base search after PostBeginPlay"
(7 ok / 14, 50.0%), so the registration fallback is used. Before the review rulings, with the line check answered no
hit outright, link 7 passed (9 ok / 14, 64.3%). UNVERIFIED in game. Decision 2026-11-26-66.
Review of #810, r2: `Vm::check_call` checks a script's decode without filling the decode cache, the globals
definition class is looked up read-only (no package opened, no reflection index), the pickup default and the
`LifeSpan`s are read only once shrinking is on, and a pawn `Location` missing an axis is `VmError::Script`. `cargo test
--workspace` 4,064 passed / 0 failed / 59 ignored; `crate_edges_test.py` OK. The gate was not rerun (lint and the
touched crates' tests, as the hub asked).

**IMPL-PLAYER-PAWN-FLAG (2026-11-26, pc-hummer, on fix/rust-player-pawn-on, on main c1058de6):** AI-assisted (Claude
Code, Opus 5.5). In Off, the slice's combat set-up turns on the player set-up's `Pawn` (logged), and #805's
nothing-touched stand-in also applies to a collision service with no geometry (its own line). `cargo test --workspace -j
8 --no-fail-fast` 4,051 passed / 0 failed / 59 ignored; `crate_edges_test.py` OK. Installed Off strict `--slice-gate`
(release build, under the machine lock), base c1058de6 against this head: both **8 ok / 14, X = 8.5/14 = 60.7%**, every
row the same. Links 1 and 6 pass, link 1 with the `Pawn` set. Links 3, 4, 5, 13 and 14 stop at the spawn's
`SetBaseValue`. UNVERIFIED in game. Decision 2026-11-26-70.

**IMPL-COMBAT-MUSIC-AND-AFTER (2026-11-26, pc-hummer, on fix/rust-combat-music, moved onto main 74b06d8, which has
#804):** AI-assisted (Claude Code, Opus 5.5). `ApplyGradeCustomizations`, `UpdatePlayThroughMaterial`,
`GetCombatMusicManager`'s lazy creation and `PlayerDamagedByEnemy`'s gates, with the threat model's Off no-op stand-in
(hub ruling on review of #801), Off. `cargo test -p ow-combat -p ow-cli` 572 passed / 0 failed / 10 ignored (the
workspace 4,023 / 0 / 59 before the move); `crate_edges_test.py` OK. Installed Off strict `--slice-gate` (release build,
under the machine lock): 8 ok / 6 not ok, 8.500/14 = 60.7%, as on main: links 3, 4, 5, 13 and 14 at the spawn's
`AttributeInitializationDefinition.SetBaseValue` ("a definition it names is not loaded"), so these natives are still
not reached; link 7 at the HUD's pickup targeting; 1, 2, 6 and 8 to 12 ok. UNVERIFIED in game. Decision
2026-11-26-65.
Review of #808, r1: the spawn customisations through a write-aware runner, both reference types checked before the
manager is made, the no-op gates first, the definition classes from the class table only. r2: the combat set-up sets
the globals' `TheGlobalsDefinition` when the route left it unset and preloads it and its `CombatMusicProperties`
(logged harness inputs, UNVERIFIED); the counted runner's preflight looks methods up read-only (cold code is NotRead)
and recomputes the partial-writes prefix from the counters; a manager class without a defined layout is NotRead;
`OnSpawnCustomizations` must be an array of objects.

**ANALYST-COMBAT-TAIL-LINKS-3-4 (2026-11-26, pc-hummer, docs only, on docs/native-links-3-4-tail from main
d118d2bb, rebased onto c1058de6):** AI-assisted (Claude Code, Opus 5.5). NATIVE_LINKS_3_4_TAIL.md reads links 3
and 4 past the spawn's
`SetBaseValue` (lane E's). A local probe (installed Off strict `--slice-gate` runs under the machine lock, lane E's
`fix/rust-combat-music` and `fix/rust-links-13-14` merged locally, each stop stood in, reverted and not committed)
gives both chains. Link 3: the pipeline getters (read, unbound), `IsFriendlyFire`'s interface value (a port gap),
the hit-region cap (`AddDamageToHitRegion`, read here: no cap on the slice), `GetDisplayNameAtGrade`,
`NotifyKilledEnemy` and `IsActionSkillRunning` (read here), then the combat world's unbound dialog globals getter.
Link 4: the getters and `IsPlayingAny`, the shield stage and the protection timer (read, not ported), the resistance
(#796's ruling), then `DoForceFeedbackWaveform`'s residency check before its gates (an order fix). No code changed, so
no measured number moved. UNVERIFIED in game.

**ANALYST-SPAWN-SETBASEVALUE (2026-11-26, pc-hummer, on docs/native-spawn-setbasevalue, on main d118d2bb):**
AI-assisted (Claude Code, Opus 5.5). Docs only: NATIVE_SPAWN_SETBASEVALUE.md, the index rows and decision 2026-11-26-68;
no code, so no test numbers change. The installed Off strict `--slice-gate` on #807's head 0a9cfdaf (the base of the
note): **8 ok / 14, X = 8.5/14 = 60.7%**. Links 3, 4, 5, 13 and 14 stop at the spawn's `SetBaseValue`, a starting
value's unloaded attribute. A local probe (temporary, reverted) under the machine lock, with IMPL-COMBAT-MUSIC's and
#805's commits laid over it and each later stop stubbed in turn (note section 6), reached **9 ok / 14, X = 10.75/14 =
76.8%**: link 4 passes, link 3 stops at the unbound `NotifyKilledEnemy`, and link 13 at the AI mind's
`AttackInjuredMeleeDamageModifier`. The predicted stop after the note's preload alone is `ApplyGradeCustomizations`
(section 8). UNVERIFIED in game.

**ANALYST-FLOOR-TRACE-FLAGS (2026-11-26, pc-hummer, docs only, on docs/native-floor-trace-flags from main
153ac950, rebased onto c1058de6):** AI-assisted (Claude Code, Opus 5.5). NATIVE_FLOOR_TRACE_FLAGS.md reads the
base search's floor trace:
the flags (8415: pawns, movers, the BSP, volumes, other actors, blocking only, world geometry, terrain; one result
added, no stop at the first hit), a box swept with the actor's collision cylinder (not a line), the actor as source.
It reads what it can hit (world geometry always; pawns, movers, volumes and other actors through the source's
blocked-by test) and the source's exclusion: its own primitives, its `Owner` chain and the actors it owns. That
confirms #798's R2 and corrects the walkers' "base chain" to the `Owner` chain (NATIVE_SPAWN_TRACE_FILTER.md,
NATIVE_TOUCH_PICKUP_TRACE.md, `trace_filter::chain_of`). Lane E's geometric clearance is right in order but too
narrow in region; a box test is proposed. No probe; no code changed, so no measured number moved. UNVERIFIED in game.

**IMPL-PAWN-INTERACTION-PROXY (2026-11-26, pc-hummer, on fix/rust-pawn-interaction-proxy from main 50114dc):**
AI-assisted (Claude Code, Opus 5.5). `SetCollisionSize` with the touch update's nothing-touched stand-in (hub ruling on
review of #802), `SetHardAttach` for four classes, and `SetBase`'s eighth class and identity case, Off. `cargo test
--workspace` 4,020 passed / 0 failed / 59 ignored; `crate_edges_test.py` OK. Installed Off strict `--slice-gate`
(release build, under the machine lock): 8 ok / 6 not ok, 8.500/14 = 60.7%, as on main. Links 3, 4, 5, 13 and 14 are
at "the base search's floor trace", link 7 at the HUD's pickup targeting, and 1, 2, 6 and 8 to 12 are ok. **Local probe**
(never pushed): this branch merged with #803 (fix/rust-links-13-14 @ dc0e9ef), with lane E's deferred
`PlayerPawnDuringSetUp` forced on in the combat set-up. It also gave 8 ok / 14, 60.7%, with **link 1 spawn_maya ok,
steps 2/2**. The stand-in's line was logged once on link 1, so the trade proxy's `SetCollisionSize`, `SetHardAttach`
and `SetBase` ran. Every other row was as above. UNVERIFIED in game. Decision 2026-11-26-62.

**ANALYST-LINK7-HUD-TARGETING (2026-11-26, pc-hummer, docs only, on docs/native-link7-hud-targeting, probed on main 21a668a7,
rebased onto eef4f83e):**
AI-assisted (Claude Code, Opus 5.5). NATIVE_LINK7_HUD_TARGETING.md finds the HUD's pickup targeting a pure query that
needs no Flash; its inputs are what a headless run lacks. The HUD's data come from script whose presentation steps
reach movie natives, the pickups never register because the pickup world has not begun play, and the view point
needs the camera layer. It reads the pass's shrink step (not split-screen, `MaxNumPickups` by fit). A local probe (an
installed Off strict `--slice-gate`, the inputs stood in, reverted and not committed) shows link 7's `look` passing
with the aimed gun reported; rerun on main eef4f83 (SetBase bound), link 7 passes all four steps under those
stand-ins. No code changed, so no measured number moved. UNVERIFIED in game.

**IMPL-COMBAT-WORLD-COLLISION (2026-11-26, pc-hummer, on fix/rust-combat-world-collision, stacked on #804 153ac950,
on main baa414fd):** AI-assisted (Claude Code, Opus 5.5). In Off, the slice's combat world without
`--map` gets three settings, each logged as a set-up harness input: link 9's `NoLevel` collision service, #798's
base-search setting, and the combat run's spawn positions (the n-th spawn at (1000 n, 0, 0); hub ruling). The base
search now clears another actor's collision cylinder by geometry (the 8-unit line wholly outside it), and keeps the
trace flags' `NotRead` for any other component. `cargo test --workspace -j 8 --no-fail-fast` 4,043 passed / 0 failed /
59 ignored; `crate_edges_test.py` OK. Installed Off strict `--slice-gate` (release build, under the machine lock) on
this head: **8 ok / 14, X = 8.5/14 = 60.7%**, main's score with #800. Links 3, 4, 5, 13 and 14 get past the floor trace (the spawns at 1000 and 2000, the
stand-in logged) and stop at the spawn's `AttributeInitializationDefinition.SetBaseValue` ("a definition it names is
not loaded"); link 7 at the pickup targeting's HUD pass. Before the rebase onto main (base 7b9daea9 against c5734abe):
7 ok both, the same rows but link 6, which #800 passes. UNVERIFIED in game. Decision 2026-11-26-64.

## Older rows

History; no gate needs it. The rows that stood below these until 2026-11-26 are in `docs/verification/gates-archive/`
(`grep -rn "<lane name>" docs/verification/gates-archive/` finds one). A row another document cites by name is there
too: `ROADMAP.md`, for one, cites FIX-FIRE-TO-HIT, PHASE-0R-READER-CHECK, SLICE-GATE-READING and "Ambient gate". Its
`README.md` says when and how rows move there; about ten stay here.

## When the Rust host changes

### Host (Rust, H1): proposed by lane H1, 2026-11-16
The host's first checks (decision `docs/decisions/2026-11/2026-11-16-44-engine-crates-wgpu-and-winit-in-ow-host-host-skeleton-h1.md`).
CI already runs most of them: the "Windows / Rust workspace" job runs the build, the tests and the refusal check, and
the Windows / MSVC LZO=ON job runs ctest, which includes `crate_edges_test.py` (`py-crate_edges`). The one new CI step
proposed here is `--headless-probe`, which waits for the maintainer's yes on a workflow change
(`.github/workflows/ci.yml` has not gained it; "CI legs" below says how the jobs split the suite).
- **CI, and every change to `ow-host`, `Cargo.lock` or `tests/crate_edges_test.py`:** `cargo build --workspace
  --locked`, `cargo test --workspace --locked` (the `ow-host` unit tests among them), `python tests/crate_edges_test.py`
  (also ctest `py-crate_edges`), and the existing refusal check (`ow-host --game <not an install>` must exit non-zero).
  Proposed, not yet in CI: `ow-host --headless-probe`: exit 0 prints the adapter; exit 4 means no adapter on that machine and counts as
  "not run", not as a failure; any other exit fails. With the engine crates, the build downloads them from crates.io
  (or restores them from the cargo cache); the CI job's comment says so since 2026-11-19.
- **A machine with a GPU and a screen** (the zuhu desktop, pc-hummer), after a change to the window, device or frame
  loop: a release build, then `ow-host --game <install> --frames 300`, and again with `--no-vsync`, timed. Pass is
  exit 0 with 300 frames presented. Record the adapter, the backend, the median frame time and the wall time. The
  vsync median should be close to the monitor's refresh interval; the `--no-vsync` median is the loop's throughput.
  A `--frames N` run fails by itself after 60 s plus 1 s per frame (`--time-limit S` sets another limit), also with
  the window minimised (runs below).
- **One run per machine:** every window run (`--window`, `--frames`) is a heavy run. Take the machine-wide lock first
  and release it after the process has exited: `. ./tools/ue_lock.ps1; Enter-OwUeLock -Owner <lane>; try { ... }
  finally { Exit-OwUeLock }`. `--headless-probe` and the install check open no window and need no lock. The
  maintainer works on the desktop's screen, so keep runs short.

**Baseline (2026-11-16, zuhu desktop, i9-9900K, RTX 4070, driver 621.01, release build, lane H1):** probe "NVIDIA
GeForce RTX 4070", Vulkan, exit 0. `--frames 300 --no-vsync`: 300 presented, 0 skipped, median 0.171 ms (min 0.164,
max 0.508) over 299 intervals, 642 ms wall. `--frames 300` with vsync: 300 presented, exit 0, median 252 ms. Dx12 gave
the same. The screen had been idle for about 18 hours, so the displays were very likely asleep; the vsync figure is
`UNVERIFIED` until it is repeated with the screen on (165 Hz monitor, 6.1 ms expected). `crate_edges_test.py` 19
tests OK.

**Minimised-window runs (2026-11-16, same desktop and build, after review r1 of PR #344, under the lock).** The
window was minimised and restored with `ShowWindow` on the window of the process the script had started. Wall times
are from process start to exit.
- `ow-host --game <install> --frames 300`: exit 0, 300 presented, 0 skipped, median 252.371 ms, 76.8 s wall.
- `ow-host --game <install> --frames 48`, minimised at 2.0 s, restored at 6.1 s: exit 0, 48 presented, 319 skipped,
  13.8 s wall.
- `ow-host --game <install> --frames 100000 --time-limit 15`, minimised at 2.0 s and kept minimised: exit 1 with
  "15 of 100000 frames presented within the 15 s limit", 15 presented, 1176 skipped, 15.8 s wall.
- In these runs the minimised window still got redraws (the skips), so the case of a minimised window that gets no
  redraw at all did not happen. That the deadline's own wake-up ends such a run is `UNVERIFIED`: the code covers it
  (the deadline is checked on every wake-up, and the loop always waits on it), but no run showed it.

### Host movement (Rust, H4): lane H4, 2026-11-16
Movement and collision (decision `docs/decisions/2026-11/2026-11-16-52-host-movement-and-collision-h4.md`).
- **Every change to `ow-host/src/movement*` or `ow-assets/src/collision.rs`:** the workspace build and tests above
  (the synthetic movement and body tests are among them).
- **On a machine with the game installed**, after a change to the mover, the sweep or the collision build: a release
  build, then `ow-host --game <install> --walk`. It opens no window, but it loads the whole scene (40-52 s on the
  desktop), so it is a heavy run: take the machine-wide lock first, as for window runs (`. ./tools/ue_lock.ps1;
  Enter-OwUeLock -Owner <lane>; try { ... } finally { Exit-OwUeLock }`). `--walk` does not take it itself (H1 has
  no Rust lock helper). Pass is exit 0 with `result: PASS`, and the collision counts unchanged unless the change
  explains them. A stall at a wall is reported by name and is not a failure; a stall with nothing in the way is.

**Baseline (2026-11-16, zuhu desktop, release build, lane H4):** placements 4,446; blocking 3,855, of them 3,124
with hulls; 299 meshes with a body (494 hulls); 4,219 brushes, 0 refused. Walk: PASS, 1,050 ticks, 3,562.2 uu
travelled, no start-solid tick; two named wall stalls. Segment 4's (a `Sanctuary_P` chain-link fence, taller than
the jump) is expected. Segment 5's, on `Sanctuary_Outer` `InterpActor_34`, is an **open question**, not settled
expected output: `prepare_level.py` drops that box's collision (decision 2026-09-23-03), and whether it blocks in
landed play is not observed (decision 2026-11-16-52). Workspace tests 1,505 passed, 0 failed, 17
ignored (on main 54880df plus this lane and its review r1); the walk run under the lock.

### Host play mode (Rust, H4-PLAY): lane H4-PLAY, 2026-11-16
Walking a map in the window (decision `docs/decisions/2026-11/2026-11-16-57-host-play-mode-walk-sanctuary-in-the-window-h4-play.md`).
- **Every change to `ow-host/src/play*`, the input or step code in `app.rs`, or `movement/walk.rs`:** the workspace build
  and tests (the `play` tests check one script's path against `walk::run` at three frame-time patterns).
- **On a machine with the game installed**, under the machine lock (every run below loads the whole scene), with a
  60 s script whose first nine segments are `--walk`'s (`local/p2/h4-play/walk60.txt` on the desktop):
  `ow-host --game <install> --walk`, then `--map Sanctuary --play-script <file>` (headless), then `--map Sanctuary
  --play --play-script <file> --size 1280x720 --screenshot <png> --no-vsync` (the window). Pass is exit 0 for all
  three, the headless run's first nine `play segment` digests equal to `--walk`'s, and the window run's twenty digests
  and end digest equal to the headless run's. Report the window's frame times and look at both screenshots. A
  run with vsync on a sleeping display shows about 252 ms frames (H1); its path must not change.

**Baseline (2026-11-16, zuhu desktop, RTX 4070, Vulkan, release build, lane H4-PLAY):** `--walk` digest
`fd6551c9598c8ec7` (1,050 ticks); headless 3,600 steps, end digest `d7b95ebfe14df774`; the window with vsync (display
asleep: median 252 ms) and with `--no-vsync` (87,516 frames in 60.3 s, median 0.680 ms, p95 0.711 ms) both gave that
digest and all twenty segment digests. After review r1 of PR #355: a scripted window run of exactly the `--walk` path
(17.5 s, `--no-vsync`, median 0.688 ms) gave `--walk`'s nine segment digests and its end digest `fd6551c9598c8ec7`;
workspace tests 1,607 passed, 0 failed, 21 ignored. Workspace tests 1,603 passed, 0 failed, 21 ignored (main 7f73940 plus this
lane; the installed-game runs were made on main e126214 plus this lane).

### Host held weapon (Rust, H4-WEAPON): lane H4-WEAPON, 2026-11-16
Firing in the play mode (decision `docs/decisions/2026-11/2026-11-16-61-host-held-weapon-fire-in-the-play-mode-h4-weapon.md`).
- **Every change to `ow-host/src/weapon*`, `overlay.rs`, or the play mode's trigger:** the workspace build and tests
  (the `weapon`, `overlay` and `play` tests).
- **On a machine with the game installed**, under the machine lock, with a firing script (`local/p2/h4-weapon/fire20.txt`
  on the desktop) and a weapon file under ignored `local/`: `--map Sanctuary --play-script <script>` without and with
  `--weapon <file>` (headless), then `--play --play-script <script> --weapon <file> --size 1280x720 --screenshot
  <png> --no-vsync` (the window). Pass is exit 0 for all three; the same path digest for all three (firing moves
  nothing); and the window's shot count and shot digest equal to the headless weapon run's. Look at the screenshots
  for the crosshair, the placeholder and, on a frame within 2 s of a hit, the impact marker.

**Baseline (2026-11-16, zuhu desktop, release build, lane H4-WEAPON, the Tediore pistol of the firing coverage
recipes):** weapon damage 34.24, fire interval 0.2100 s, range 16384 uu; path digest `3413832365d19721`; no weapon 2
shots, with the weapon 53 shots and shot digest `797e931e95ce7bb6`, headless and in the window (median frame
0.780 ms). Workspace tests 1,712 passed, 0 failed, 25 ignored (main e002de5 plus this lane with review r1 of PR #366; the installed-game
runs on main f5cd6a4 plus this lane).

### Host play mode on the loaded world (Rust, H-WORLD): lane H-WORLD, 2026-11-19
The play mode's world (decision `docs/decisions/2026-11/2026-11-19-01-host-play-mode-on-the-loaded-world-h-world.md`).
- **Every change to `ow-host/src/world*`, the play mode's world tick, or `anim/pawns.rs`' world placement:** the
  workspace build and tests (the `world`, `play` and `args` tests).
- **On a machine with the game installed**, under the machine lock, with H4-PLAY's 60 s script: `--map Sanctuary
  --play-script <file>` twice and once with `--no-world` (headless), then `--play --play-script <file> --size 1280x720
  --screenshot <png> --no-vsync --world-pawns <dir>...` (the window; the folders are UModel `-export -psk -notex
  -nostat` exports of Sanctuary's level packages under ignored `local/`). Pass is exit 0 for all four; the same path
  digest and segment digests for all four; the same world digest for both headless runs and the window. Report the
  world's load line, its halt line and how many pawns were drawn.

**Baseline (2026-11-19, zuhu desktop, RTX 4070, Vulkan, release, lane H-WORLD):** world Sanctuary_P (Off) 2,363
actors, 0 refused, 11 pawns; halted at tick 1 (`NotYet`: the host's `PHYS_Interpolating` physics for a placed
`Engine.InterpActor`), `TimeSeconds` 0.016667; path digest `d7b95ebfe14df774`, world digest `c233c6faac880f05`; the
window drew 1 of 11 pawns (median frame 1.724 ms).

**After H-PHYSICS-MODES (2026-11-19, same machine; decision `2026-11-19-22`):** the same path and world digests; still
halted at tick 1, now on the Matinee playback of a bound interpolating `WillowGame.WillowSpectatorPoint`. A change to
the physics step reruns the census (`world::tests::sanctuary_physics_census`, ignored, `OW_BL2_ROOT`) and reports its
first stop and outcome counts (today 57 pass, 23 at the world's `Base` guard, 66 at Matinee playback, 13 at the
walking, nav-mesh walking and rotating modes).

**After H-MATINEE (2026-11-19, same machine; decision `2026-11-19-53`):** the same path and world digests; still halted
at tick 1, now on the level-load event that starts the Matinee op binding a `WillowSpectatorPoint`. A change to the
Matinee scan or tracks reruns `world::tests::sanctuary_matinee_census` (ignored, `OW_BL2_ROOT`) and reports the ops by
start (today, with a complete graph: 20 at load, 53 from outside the graph, 8 with an unknown startup) and the movement tracks read (today 168 of 169,
every one ending within its op's `InterpLength`), with the physics census (today 57 pass, all unbound; no op is answered "not started at load").

The retired UE5 host's suites and their baselines are in `git show 08bcf3e:docs/verification/GATES.md`.

## Tests outside ctest
Since 2026-11-11 every `tests/*_test.py` that passes in a clean export (no `local/`, no build, no installed game, no network) under
a Python with no third-party packages, with none of its cases skipped, runs in ctest as `py-<name>` (the list in `tests/CMakeLists.txt`, which `CMakeLists.txt` includes). CI also runs
`level_test.py` and `viewer_test.py` directly (in the LZO=ON leg). The rest run only by hand (`python tests/<name>` or `node tests/<name>`); run those
that cover what you touched. Times are serial on the zuhu desktop, 2026-11-11. The list of what stays out, each with its reason, is `OW_OUTSIDE_CTEST` in `tests/CMakeLists.txt`;
`tests/realgame_registration_test.py` (ctest `py-realgame_registration`, since 2026-11-13) fails when a test of the real-game tools (one
that imports `tests/realgame_test_env.py` or names a `tools/real_game/` path) is neither registered nor in that list with a reason.

Since 2026-11-11 (lane ci-test-deps) CI also installs Node 26.4.0 and numpy 2.5.4 for tests only. The 18 `tests/*_test.js` run in
ctest as `js-<name>` (`OW_NODE_TESTS`) and the 9 Python tests that need numpy as `py-<name>` (`OW_NUMPY_PY_TESTS`: `ambient_transform`,
`creature_zone`, `listen_report_fit` (added by PR #221), `lootable_tracks`, `phaselock_target_attachments`, `prepare_phaselock_target`, `slice_npc_assets`, `weapon_reload_anims`,
`weapon_reload_library`). Each group is registered only when configure finds Node, or a `${Python3_EXECUTABLE}` that imports numpy;
otherwise configure prints which group it left out, and everything else still runs. CI configures with
`-DOW_REQUIRE_TEST_TOOLS=ON`, which turns a group left out into a configure error. CI's step "Case counts of the tests labelled
needs-*" prints each such entry's case count and fails the job if any of them skipped a case.

**CI legs (since 2026-11-19, decision `docs/decisions/2026-11/2026-11-19-100-ci-parallel-ctest-split-lzo-legs-cargo-cache-docs-only-skip.md`):**
ctest runs in parallel (`--parallel` at the runner's core count). The LZO=ON job runs every entry; the LZO=OFF job runs only the
entries labelled `cxx-binary` (`ctest -L cxx-binary`): those whose command runs `ow-package`, `ow-weapongen` or
`ow-weapon-firing-test`, found by `tests/CMakeLists.txt` from its own `add_test` calls. The `needs-*` case-count step checks the
`needs-*` entries of its job's share, so all of them in LZO=ON. CI creates the ignored `local/` folder before ctest, as a working
checkout has it. A pull request whose every changed path is under `docs/` (except `docs/TOOLING.md`, which
`real_game_migration_test.py` reads) or is a top-level `*.md` skips the three Windows jobs; the leak gate always runs. Locally,
`ctest -j 8` is the same suite as serial ctest.

Pillow (commit 2 of that lane, landed only with the maintainer's yes): CI installs `pillow==12.2.0`, and the 8 tests in
`OW_PILLOW_PY_TESTS` (`gfx_to_swf`, `prepare_map_screen`, `prepare_minimap`, `prepare_mission_log`, `prepare_mission_screen`,
`sanctuary_pillar`, `weapon_paint`, `weapon_part_census`) run as `py-<name>` where Pillow and numpy both import (`sanctuary_pillar`
needs both). `prepare_mission_log` skips one of its 4 cases where file symlinks need a privilege (this PC).

| Tests | Why not in ctest | Status on 2026-11-12 |
|---|---|---|
| `cash_capture` (236-237 s), `realgame_snapshot` (147-148 s), `skills_live_probe` (60-61 s) | over the budget: a file may add about 90 s and all additions together about 3 minutes (lane C, 2026-11-13). The three registered real-game files take that 3 minutes. `cash_capture` could be split (its 74 cases outside `DenDownReplacementTest` and `LoadWaitTest` take about 85 s), but that subset would not fit beside them, and a subset named by class would leave out any class added later | pass, also in the sanitised shell (2026-11-13) |
| `check_hud_minimap` (30 s), `provision_worktree` (36 s) | too slow for every PR (2026-11-11 times, not re-measured) | pass |

Notes (as of 2026-11-12; `lootables_editor` and `run_limit` left with the UE5 host on 2026-11-14): a test that skips cases there, or skips all of them, does not count as passing. Four registered tests skipped cases off Windows
(`check_overlay_data`, `lootables_editor`, `private_sync`, `run_limit`: junctions, PowerShell launchers); CI runs
on Windows, so they run there. `serve_paths` skips nothing: it makes a directory symlink, and on Windows falls back to a junction when that is refused. `private_sync` also skips its UNC alias case without an administrative share. `game_colours` and
`prepare_hud_strings` create `local/` in a clean checkout (the second leaves it empty); it is git-ignored and harmless. The slowest registered entry
that started processes then, `run_limit` (about 40 PowerShell runs), took 11.2 s on CI (PR #219, run 43062806521) and 15.4 s here, well under
its 120 s timeout. On that CI run (Python 3.12) the new entries took 66 s of 172 s with LZO on. `weapon_reload_library`
skips its junction case when `mklink /J` fails; on CI that skip fails the job.
