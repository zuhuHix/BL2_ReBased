## 2026-12-09: Sanctuary central pillar monolith native decode, surface bake, and play collision

AI-assisted (Antigravity / Gemini 4 Neon). Lane `F7` (`lane/f7-sanctuary-central-pillar`).

### Scope

Renders the authentic Sanctuary central plaza pillar / monolith (`Sanctuary_Dynamic` `SkeletalMeshActor_2` /
`SkeletalMeshComponent_345` using `Prop_SancBuildings_02.Meshes.Skel_SanctuaryCentralPillar`) directly inside the
central plaza plinth hole in landed Sanctuary (`ow-host --map Sanctuary_P` and `ow-host --play`), and adds solid
world-space triangle collision in `--play` so the player cannot fall into the plinth shaft.

No edits were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`,
`crates/ow-package/`, `src/`, `crates/ow-host/src/app.rs`, `crates/ow-host/src/anim/arms.rs`,
`crates/ow-host/src/viewmodel.rs`, `crates/ow-assets/src/anim_seq.rs`, or `ParityMode::Reference` behaviour.

References:
- `docs/decisions/2026-09/2026-09-23-01-sanctuary-central-pillar-shell-hierarchy.md` (17-bone hierarchy and frame-0 bind agreement).
- `docs/decisions/2026-09/2026-09-23-02-landed-sanctuary-centre-pillar-with-its-pre-takeoff-surface.md` (`Master_SancSpire` surface approximation, channel mapping, and open placement/pose check).
- `tools/prepare_sanctuary_pillar.py` (earlier UModel MD5 pipeline replaced here by pure-Rust native `.upk` decoders).

### Installed-Package Inspection (`Sanctuary_Dynamic.upk` & `Sanctuary_P.upk`)

Direct native inspection via `ow_defs::DefStore`, `ow_assets::skeletal_lods`, `ow_assets::anim_seq`, and
`ow_assets::texture` against the installed `Sanctuary_Dynamic.upk`:

1. **Serialized actor and component placement (`SkeletalMeshActor_2` / `SkeletalMeshComponent_345`):**
   - `SkeletalMeshActor_2`: `Location = (8424.0, 632.0, 543.99976)`, `Rotation = (0, 0, 0)`, `DrawScale = 0.67`,
     `DrawScale3D = (1.0, 1.0, 1.0)`, `PrePivot = (0.0, 0.0, 0.0)`, `Physics = PHYS_Interpolating (7)`,
     `bHidden = false`, `bCollideActors = true`, `bBlockActors = true`.
   - `SkeletalMeshComponent_345`: `Translation = (0.0, 0.0, 0.0)`, `Rotation = (0, 0, 0)`, `Scale = 1.0`,
     `Scale3D = (1.0, 1.0, 1.0)`, `SkeletalMesh = Prop_SancBuildings_02.Meshes.Skel_SanctuaryCentralPillar`,
     `Animations = AnimNodeSequence_892` (`AnimSeqName = "Open"`, `bPlaying = false`, `bLooping = false`,
     `CurrentTime = 0.0`), `Materials[0] = Mati_SancSpire_Top`, `Materials[1] = Mati_SancSpire_Topinner` (overriding
     the mesh's `None` slot 1; slots 2 and 3 inherit `Mati_SancSpire_Base` and `Mati_SancSpire_Tile` from the mesh).
2. **Episode 8 Matinee tracks (`Episode_8.InterpData_*`):**
   - `InterpData_0.InterpGroup_20` (`GroupName = "Spire"`): `PosTrack` key 0 at `t = 0.0` is `(8424.0, 632.0, 543.99976)`
     (`MoveFrame = IMF_World`), matching `SkeletalMeshActor_2`'s serialized `Location` exactly before rising to
     `(8379.996, 631.99976, 3583.9993)` at `t = 29.73 s` during takeoff.
   - `InterpData_2.InterpGroup_1` (`GroupName = "SanctuaryPillar"`): holds the post-takeoff raised state at
     `(8383.997, 640.00055, 3599.9988)` playing `Open_Idle` and driving `p_emissive` (`0.5..1.0`).
3. **Native LOD 0 mesh & `Anim_Sanctuary.Anim_CentralPillar` sequences:**
   - `Skel_SanctuaryCentralPillar` LOD 0 decodes cleanly: `17` bones, `5,811` vertices, `5,280` triangles, `4` sections
     (`Top`: 1,096 tris; `Topinner`: 2,162 tris; `Base`: 1,500 tris; `Tile`: 522 tris).
   - `Anim_Sanctuary.Anim_CentralPillar` contains `2` sequences (`17` track bones):
     - `Open` (`241` frames @ `30.0 fps`): frame `0` matches the reference bind pose across all 17 joints within
       `< 0.15 uu` (`local AABB = [-1181.09, -519.32, 0.0] .. [1181.09, 519.31, 5870.99]`; `Top` section local Z
       `[4576.25, 5870.99]`). Frames `120..240` fold the outer top shell panels outward (`local Y` widens to
       `+-852.20 uu`) and raise the satellite dish to `5984.71 uu`.
     - `Open_Idle` (`321` frames @ `30.0 fps`): post-takeoff open idle (`local Z max = 5984.68 uu`, `Top` section
       folded at `5445.27 uu`).
4. **Measured world AABB vs. plaza plinth geometry:**
   - In `Sanctuary_Dynamic`, the circular central plinth rings sit around `(8384.0, 640.0)` with
     `SanctuaryPlatformInner` spanning world Z `[3645.1, 3702.9]`, `SanctuaryPlatformMiddle` `[3577.6, 3671.2]`, and
     `SanctuaryPlatformOuter` `[3494.8, 3626.1]`.
   - Placed at `SkeletalMeshActor_2`'s serialized transform (`Location = (8424.0, 632.0, 543.99976)`, `DrawScale = 0.67`)
     in `Open` frame `0`:
     - Whole pillar world AABB: `min = (7632.67, 284.06, 544.00)`, `max = (9215.33, 979.94, 4477.56)`.
     - `Top` section (`Mati_SancSpire_Top`, carrying the `"SANCTUARY"` lettering and grated panels) world AABB:
       `min = (8094.43, 383.43, 3610.09)`, `max = (8893.32, 880.57, 4477.56)`.
   - The angular monolith protrudes `~775 uu` cleanly above the `SanctuaryPlatformInner` plinth rim (`z = 3702.9 uu`)
     and plugs the central shaft completely.
5. **Materials and native textures (`Master_SancSpire`):**
   - `Master_SancSpire` is opaque (`BlendMode = 0`, `TwoSided = false`) with no normal-map texture parameters.
   - `Color_UV_Scale & Offset` verified directly on the 4 `MaterialInstanceConstant` exports:
     - Slot 0 (`Mati_SancSpire_Top`): `(0.34, 1.0, 0.33, 0.0)`, `SancSpire_Col` + `SancSpire_Lum` channel `G (1)` -> baked `2048x2048` (`10` mips).
     - Slot 1 (`Mati_SancSpire_Topinner`): `(1.0, 1.0, 0.0, 0.0)`, `SancPillarTopInner_Dif` passthrough (`StubWhite_Gray` luminosity) -> `1024x1024` (`11` mips).
     - Slot 2 (`Mati_SancSpire_Base`): `(0.33, 1.0, 0.67, 0.0)`, `SancSpire_Col` + `SancSpire_Lum` channel `B (2)` -> baked `2048x2048` (`10` mips).
     - Slot 3 (`Mati_SancSpire_Tile`): `(0.33, 1.0, 0.0, 0.0)`, `SancSpire_Col` + `SancSpire_Lum` channel `R (0)` -> baked `2048x2048` (`10` mips).
   - Native UV V orientation in `skeletal_lods::lod0_to_skeletal_mesh` and `ow_assets::texture::read_texture` is top-down
     (`v = 0` at top row), matching `wgpu` / `SceneRenderer` directly without an OBJ bottom-up flip.
   - Native triangle winding matches UE3 `SceneRenderer` (`neg_dot = 5,263`, `pos_dot = 11` against unpacked outward normals).

### What Changed

- **New self-contained module `crates/ow-host/src/sanctuary_pillar.rs` (exported from `crates/ow-host/src/lib.rs`):**
  - `load_if_sanctuary` / `load_from_package`: detects `Sanctuary_Dynamic` + `Skel_SanctuaryCentralPillar`, reads
    `SkeletalMeshActor_2` and `SkeletalMeshComponent_345` transforms via `DefStore` + `component_to_world`, reads
    per-instance `Color_UV_Scale & Offset` overrides, decodes LOD 0 and `Anim_CentralPillar` (`Open` frame `0`)
    natively without UModel or external files, verifies frame-0 bind agreement, and bakes the 4 `Master_SancSpire`
    diffuse textures (`clamp(2 * lum[ch] * col_strip, 0, 255)` in sRGB with no takeoff emissive glow) with box-filtered
    mip chains.
  - `SanctuaryPillar::append_to_draw_plan`: appends 1 skinned `MeshData`, 4 opaque `MaterialSlot`s, and 4 `Batch`es to
    the end of `DrawPlan` (preserving all existing `dynamic_placements` batch indices), rendering through `SceneRenderer`
    with full scene sun/sky/dynamic lights, reverse-Z depth testing, and Borderlands 2 comic ink outlines.
  - `SanctuaryPillar::collision_brushes`: builds world-space `Brush::from_triangle` solids from all non-degenerate
    skinned triangles tagged with `SkeletalMeshActor_2.SkeletalMeshComponent_345`.
- **Minimal wiring in `crates/ow-host/src/main.rs`:**
  - `scene_window` (`--map Sanctuary_P`): loads the pillar when present, appends it to `DrawPlan`, and serves its baked
    textures from the texture closure.
  - `play` (`--play` / `--play-script`): loads the pillar when present, adds its collision brushes to `CollisionWorld`
    (before cloning to `GameplayWorld` and moving into `PlayWorld`) with its component path in `labels`, and appends it
    to `DrawPlan` + texture closure for windowed `--play`. `ow-host --walk` and `--slice-gate` are completely untouched.

### Verification

- **Static & record checks:**
  - `python tests/crate_edges_test.py`: `21/21 OK`.
  - `python tools/decisions_index.py --check --baseline origin/main --at HEAD`: `OK`.
  - `python tools/leak_gate.py --strict --range origin/main..HEAD`: `0 errors, 0 warnings`.
- **Automated unit tests (`ow-host`):**
  - `cargo test -p ow-host --locked -j 8`: `426 passed; 0 failed; 46 ignored` (0 compiler warnings), including 5 new
    unit tests covering `Master_SancSpire` sRGB channel/strip baking, input rejection, box mip downsampling, world
    transform & AABB calculation, `append_to_draw_plan`, and synthetic collision brushes.
- **Real-install Sanctuary pillar decode & plinth collision verification:**
  - `cargo test --release -p ow-host --locked -j 8 --lib sanctuary_pillar::tests::real_install_decodes_sanctuary_central_pillar_at_plinth -- --ignored --nocapture`:
    `1 passed; 0 failed` (17.61 s): verified `17` bones, `4` sections, `5,811` verts, `5,280` tris, 4 baked RGBA
    textures (`2048x2048` / `1024x1024`), whole world AABB `(7632.67, 284.06, 544.00) .. (9215.33, 979.94, 4477.56)`,
    `Top` section world AABB `(8094.43, 383.43, 3610.09) .. (8893.32, 880.57, 4477.56)`, center drop blocked at
    `z = 4562.59 uu`, and `613/613` points across the `700 uu` diameter plinth zone centered on `(8384, 640)` stayed
    above the plinth (`fell_below_3550 = 0`, `min_landing_z = 3781.63 uu`).
- **Installed-game regression gates (release build under `tools/ue_lock.ps1`):**
  - `ow-host --walk`: `PASS (fell through: false, stuck: false); travelled 3562.2 uu, ticks 1050, digest fd6551c9598c8ec7` (exact baseline).
  - `ow-host --slice-gate`: `links ok 14/14 (notyet 0, error 0)`, `step share X = 14.000/14 = 100.0%`.
- **Visual / in-game parity:** Not run in the original game on this lane (no new `bl-sdk` session).

### UNVERIFIED Items

- `Master_SancSpire` diffuse combine formula (`clamp(2 * lum[ch] * col_strip, 0, 255)` in sRGB with no emissive glow)
  remains **UNVERIFIED** because the cook strips non-parameter material graph nodes (`2026-09-23-02`).
- Rendering the pillar two-sided (`two_sided: true`) in `DrawPlan` and using per-triangle skinned brushes instead of
  `Phat_SanctuaryCentralPillar` (`RB_BodySetup_0`) are host approximations (**UNVERIFIED** in the running game).
- Static frozen pre-takeoff pose (`Open` frame `0` at `SkeletalMeshActor_2`'s serialized transform) does not yet play
  Episode 8's takeoff Matinee animation, and visual comparison against a paired in-game camera remains **UNVERIFIED**
  (see the open tilted-top observation in `2026-09-23-02`).
