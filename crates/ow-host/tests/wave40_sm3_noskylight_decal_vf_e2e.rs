//! Wave 40 (`w40-sm3-nosky`) — `*NoSkyLight` BasePass PS fallback, `FLocalDecalVertexFactory`
//! decal VF fallback, and exact per-reason `Sm3FallbackBreakdown` accounting E2E tests:
//!   1. Pure-CPU synthetic CI tests (zero `wgpu`, zero raw trig, zero N6 formatters):
//!      - `*SkyLight -> *NoSkyLight` fallback order across all 4 `Sm3LightPolicy` arms.
//!      - `FLocalDecalVertexFactory` fallback for `Sm3VertexFactoryKind::LocalDecal` (`is_decal`)
//!        vs strict rejection for non-decal `Sm3VertexFactoryKind::Local`.
//!      - `Sm3FallbackBreakdown` exact per-slot accounting (`total() == fallback_materials`) and
//!        `Sm3BindStats::log_line()` formatting.
//!   2. `#[ignore = "requires local BL2 install"]` 3-map real-install SM3 bind-rate + `wgpu`
//!      validation audit (`Glacial_P`, `SouthernShelf_P`, `Sanctuary_P`, serialized with
//!      `GPU_LOCK` + poison recovery) printing BEFORE/AFTER bound/fallback counts and exact
//!      `Sm3FallbackBreakdown` per map.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Synthetic CI fixtures only (`AGENTS.md` Rule 9).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ow_host::draw::ShadowMode;
use ow_host::sm3_runtime::{
    Sm3BindStats, Sm3FallbackBreakdown, Sm3FallbackReason, Sm3LightPolicy, Sm3VertexFactoryKind,
    compute_fallback_breakdown, select_additive_sun_ps_ref_for_vf, select_basepass_ps_ref,
    select_basepass_ps_ref_for_vf,
};
use ow_host::sm3_wgsl::{
    MaterialShaderMapEntry, MaterialShaderRef, MeshMaterialShaderMapEntry, Sm3UniformExpressionSet,
};

fn synth_shader_ref(shader_type: &str, id_byte: u8) -> MaterialShaderRef {
    MaterialShaderRef {
        shader_type: shader_type.to_string(),
        shader_id: [id_byte; 16],
    }
}

fn synth_shader_map(meshes: Vec<(&str, Vec<(&str, u8)>)>) -> MaterialShaderMapEntry {
    MaterialShaderMapEntry {
        material_id: [0x11; 16],
        base_material_id: [0x11; 16],
        static_params: Default::default(),
        friendly_name: "SynthMat".to_string(),
        uniform_expressions: Sm3UniformExpressionSet::default(),
        material_shaders: Vec::new(),
        mesh_shader_maps: meshes
            .into_iter()
            .map(|(vf, shaders)| MeshMaterialShaderMapEntry {
                vertex_factory_type: vf.to_string(),
                shaders: shaders
                    .into_iter()
                    .map(|(ty, id)| synth_shader_ref(ty, id))
                    .collect(),
            })
            .collect(),
    }
}

#[test]
fn select_basepass_ps_ref_prefers_skylight_and_falls_back_to_noskylight_all_four_policies() {
    // 1. When both *SkyLight and *NoSkyLight exist, *SkyLight ALWAYS wins across all 4 policies.
    let both = synth_shader_map(vec![(
        "FLocalVertexFactory",
        vec![
            (
                "TBasePassPixelShaderFDirectionalLightMapTexturePolicyNoSkyLight",
                0x10,
            ),
            (
                "TBasePassPixelShaderFDirectionalLightMapTexturePolicySkyLight",
                0x11,
            ),
            (
                "TBasePassPixelShaderFDirectionalVertexLightMapPolicyNoSkyLight",
                0x20,
            ),
            (
                "TBasePassPixelShaderFDirectionalVertexLightMapPolicySkyLight",
                0x21,
            ),
            (
                "TBasePassPixelShaderFDirectionalLightLightMapPolicyNoSkyLight",
                0x30,
            ),
            (
                "TBasePassPixelShaderFDirectionalLightLightMapPolicySkyLight",
                0x31,
            ),
            ("TBasePassPixelShaderFNoLightMapPolicyNoSkyLight", 0x40),
            ("TBasePassPixelShaderFNoLightMapPolicySkyLight", 0x41),
        ],
    )]);

    for (policy, expected_id) in [
        (Sm3LightPolicy::DirectionalTextureLm, 0x11),
        (Sm3LightPolicy::DirectionalVertexLm, 0x21),
        (Sm3LightPolicy::DirectionalLit, 0x31),
        (Sm3LightPolicy::NoLightMap, 0x41),
    ] {
        let (sh, eff) =
            select_basepass_ps_ref(&both, policy).expect("SkyLight shader must be selected");
        assert_eq!(sh.shader_id, [expected_id; 16]);
        assert_eq!(eff, policy);
    }

    // 2. When ONLY *NoSkyLight exists, all 4 policies recover cleanly.
    let nosky_only = synth_shader_map(vec![(
        "FLocalVertexFactory",
        vec![
            (
                "TBasePassPixelShaderFDirectionalLightMapTexturePolicyNoSkyLight",
                0x51,
            ),
            (
                "TBasePassPixelShaderFDirectionalVertexLightMapPolicyNoSkyLight",
                0x52,
            ),
            (
                "TBasePassPixelShaderFDirectionalLightLightMapPolicyNoSkyLight",
                0x53,
            ),
            ("TBasePassPixelShaderFNoLightMapPolicyNoSkyLight", 0x54),
        ],
    )]);
    for (policy, expected_id) in [
        (Sm3LightPolicy::DirectionalTextureLm, 0x51),
        (Sm3LightPolicy::DirectionalVertexLm, 0x52),
        (Sm3LightPolicy::DirectionalLit, 0x53),
        (Sm3LightPolicy::NoLightMap, 0x54),
    ] {
        let (sh, eff) = select_basepass_ps_ref(&nosky_only, policy)
            .expect("NoSkyLight fallback must recover primary policy");
        assert_eq!(sh.shader_id, [expected_id; 16]);
        assert_eq!(eff, policy);
    }

    // 3. Simple*NoSkyLight fallback for TextureLm and VertexLm when Directional* is absent.
    let simple_nosky = synth_shader_map(vec![(
        "FLocalVertexFactory",
        vec![
            (
                "TBasePassPixelShaderFSimpleLightMapTexturePolicyNoSkyLight",
                0x61,
            ),
            (
                "TBasePassPixelShaderFSimpleVertexLightMapPolicyNoSkyLight",
                0x62,
            ),
        ],
    )]);
    let (s_tex, eff_tex) =
        select_basepass_ps_ref(&simple_nosky, Sm3LightPolicy::DirectionalTextureLm)
            .expect("SimpleLightMapTexturePolicyNoSkyLight must recover");
    assert_eq!(s_tex.shader_id, [0x61; 16]);
    assert_eq!(eff_tex, Sm3LightPolicy::DirectionalTextureLm);

    let (s_vert, eff_vert) =
        select_basepass_ps_ref(&simple_nosky, Sm3LightPolicy::DirectionalVertexLm)
            .expect("SimpleVertexLightMapPolicyNoSkyLight must recover");
    assert_eq!(s_vert.shader_id, [0x62; 16]);
    assert_eq!(eff_vert, Sm3LightPolicy::DirectionalVertexLm);

    // 4. Unlit/emissive material with ONLY FNoLightMapPolicyNoSkyLight recovers across all 4 arms
    //    with effective_policy == Sm3LightPolicy::NoLightMap.
    let unlit_nosky = synth_shader_map(vec![(
        "FLocalVertexFactory",
        vec![("TBasePassPixelShaderFNoLightMapPolicyNoSkyLight", 0x77)],
    )]);
    for policy in [
        Sm3LightPolicy::DirectionalTextureLm,
        Sm3LightPolicy::DirectionalVertexLm,
        Sm3LightPolicy::DirectionalLit,
        Sm3LightPolicy::NoLightMap,
    ] {
        let (sh, eff) = select_basepass_ps_ref(&unlit_nosky, policy)
            .expect("FNoLightMapPolicyNoSkyLight must recover for every policy");
        assert_eq!(sh.shader_id, [0x77; 16]);
        assert_eq!(eff, Sm3LightPolicy::NoLightMap);
    }

    // 5. Empty shader map returns None.
    let empty = synth_shader_map(vec![("FLocalVertexFactory", vec![])]);
    assert!(select_basepass_ps_ref(&empty, Sm3LightPolicy::NoLightMap).is_none());
}

#[test]
fn select_basepass_and_sun_ps_ref_decal_vf_fallback_vs_non_decal() {
    // 1. Decal-only MaterialShaderMap (ONLY FLocalDecalVertexFactory).
    let decal_only = synth_shader_map(vec![(
        "FLocalDecalVertexFactory",
        vec![
            ("TBasePassPixelShaderFNoLightMapPolicyNoSkyLight", 0xA1),
            (
                "TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy",
                0xA2,
            ),
        ],
    )]);

    // Non-decal Local batches MUST NOT bind FLocalDecalVertexFactory.
    assert!(
        select_basepass_ps_ref_for_vf(
            &decal_only,
            Sm3VertexFactoryKind::Local,
            Sm3LightPolicy::NoLightMap,
        )
        .is_none()
    );
    assert!(
        select_additive_sun_ps_ref_for_vf(
            &decal_only,
            Sm3VertexFactoryKind::Local,
            ShadowMode::None,
            false,
        )
        .is_none()
    );

    // Decal batches (LocalDecal) recover BOTH BasePass PS and AdditiveSun PS.
    let (bp, eff) = select_basepass_ps_ref_for_vf(
        &decal_only,
        Sm3VertexFactoryKind::LocalDecal,
        Sm3LightPolicy::NoLightMap,
    )
    .expect("LocalDecal must fall back to FLocalDecalVertexFactory");
    assert_eq!(bp.shader_id, [0xA1; 16]);
    assert_eq!(eff, Sm3LightPolicy::NoLightMap);

    let sun = select_additive_sun_ps_ref_for_vf(
        &decal_only,
        Sm3VertexFactoryKind::LocalDecal,
        ShadowMode::None,
        false,
    )
    .expect("LocalDecal must resolve AdditiveSun from FLocalDecalVertexFactory");
    assert_eq!(sun.shader_id, [0xA2; 16]);

    // 2. When FLocalVertexFactory has a BasePass PS AND FLocalDecalVertexFactory also exists,
    //    LocalDecal prefers FLocalVertexFactory (preserving existing behavior).
    let both_vf = synth_shader_map(vec![
        (
            "FLocalVertexFactory",
            vec![("TBasePassPixelShaderFNoLightMapPolicySkyLight", 0xB1)],
        ),
        (
            "FLocalDecalVertexFactory",
            vec![("TBasePassPixelShaderFNoLightMapPolicyNoSkyLight", 0xB2)],
        ),
    ]);
    let (bp_pref, _) = select_basepass_ps_ref_for_vf(
        &both_vf,
        Sm3VertexFactoryKind::LocalDecal,
        Sm3LightPolicy::NoLightMap,
    )
    .expect("LocalDecal must select FLocalVertexFactory when present");
    assert_eq!(bp_pref.shader_id, [0xB1; 16]);

    // 3. When FLocalVertexFactory exists with NO BasePass PS (e.g., depth-only entry),
    //    LocalDecal still falls through to FLocalDecalVertexFactory.
    let empty_local_plus_decal = synth_shader_map(vec![
        (
            "FLocalVertexFactory",
            vec![("TDepthOnlyPixelShader", 0xC0)],
        ),
        (
            "FLocalDecalVertexFactory",
            vec![("TBasePassPixelShaderFNoLightMapPolicyNoSkyLight", 0xC1)],
        ),
    ]);
    let (bp_fallthrough, _) = select_basepass_ps_ref_for_vf(
        &empty_local_plus_decal,
        Sm3VertexFactoryKind::LocalDecal,
        Sm3LightPolicy::NoLightMap,
    )
    .expect("LocalDecal must fall through empty FLocalVertexFactory to FLocalDecalVertexFactory");
    assert_eq!(bp_fallthrough.shader_id, [0xC1; 16]);
}

#[test]
fn fallback_breakdown_accounting_and_log_line_formatting() {
    // 10 total material slots:
    //   0, 1, 2 -> bound (slot 2 also had one failed batch, must NOT count as fallback)
    //   3 -> NoSm3Data
    //   4 -> NoShaderMap
    //   5 -> NoVfOrBasepassPs
    //   6 -> IncompatiblePs
    //   7 -> PipelineOrSamplerErr
    //   8, 9 -> unreferenced (no batch referenced them)
    //   99 -> out of range (must be ignored)
    let bound: BTreeSet<u32> = [0, 1, 2].into_iter().collect();
    let mut reasons: BTreeMap<u32, Sm3FallbackReason> = BTreeMap::new();
    reasons.insert(2, Sm3FallbackReason::PipelineOrSamplerErr);
    reasons.insert(3, Sm3FallbackReason::NoSm3Data);
    reasons.insert(4, Sm3FallbackReason::NoShaderMap);
    reasons.insert(5, Sm3FallbackReason::NoVfOrBasepassPs);
    reasons.insert(6, Sm3FallbackReason::IncompatiblePs);
    reasons.insert(7, Sm3FallbackReason::PipelineOrSamplerErr);
    reasons.insert(99, Sm3FallbackReason::NoSm3Data);

    // Verify monotonic ordering of fallback stages.
    assert!(Sm3FallbackReason::NoSm3Data < Sm3FallbackReason::NoShaderMap);
    assert!(Sm3FallbackReason::NoShaderMap < Sm3FallbackReason::NoVfOrBasepassPs);
    assert!(Sm3FallbackReason::NoVfOrBasepassPs < Sm3FallbackReason::IncompatiblePs);
    assert!(Sm3FallbackReason::IncompatiblePs < Sm3FallbackReason::PipelineOrSamplerErr);

    let bd = compute_fallback_breakdown(10, &bound, &reasons);
    assert_eq!(
        bd,
        Sm3FallbackBreakdown {
            no_sm3_data: 1,
            no_shader_map: 1,
            no_vf_or_basepass_ps: 1,
            incompatible_ps: 1,
            pipeline_or_sampler_err: 1,
            unreferenced_slots: 2,
        }
    );
    assert_eq!(bd.total(), 7);

    let stats = Sm3BindStats {
        bound_materials: 3,
        total_materials: 10,
        bound_batches: 5,
        total_batches: 12,
        additive_sun_batches: 2,
        scene_copy_batches: 1,
        bound_cube_textures: 1,
        real_cube_sampler_binds: 2,
        unique_pipelines: 4,
        disk_cached_shaders: 3,
        fresh_compiled_shaders: 1,
        fallback_materials: 7,
        fallback_breakdown: bd,
        elapsed_ms: 42,
    };
    let line = stats.log_line();
    assert!(line.contains("bound 3/10 materials"), "unexpected line: {line}");
    assert!(
        line.contains("fallback=7 [no_sm3=1, no_map=1, no_vf_ps=1, incompat=1, pipe_err=1, unref=2]"),
        "log_line missing breakdown: {line}"
    );
}

static GPU_LOCK: Mutex<()> = Mutex::new(());

fn discover_bl2_install() -> Option<ow_host::Install> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for env_key in ["OPENWILLOW_BL2", "BL2_GAME_DIR", "OW_GAME_DIR"] {
        if let Some(val) = std::env::var_os(env_key)
            && !val.is_empty()
        {
            candidates.push(PathBuf::from(val));
        }
    }
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"D:\SteamLibrary\steamapps\common\Borderlands 2",
    ));
    for root in &candidates {
        if let Ok(install) = ow_host::find_install(root) {
            return Some(install);
        }
    }
    None
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_three_map_sm3_bind_rate_and_fallback_breakdown_audit() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(install) = discover_bl2_install() else {
        panic!("Borderlands 2 install not found (set OPENWILLOW_BL2 / BL2_GAME_DIR)");
    };

    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = ow_host::executor::block_on(instance.request_adapter(
        &wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        },
    ))
    .ok()
    .or_else(|| {
        ow_host::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            force_fallback_adapter: true,
            ..Default::default()
        }))
        .ok()
    })
    .expect("headless wgpu adapter must be available");

    let mut required_features = wgpu::Features::empty();
    if adapter
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    {
        required_features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
    }
    let (device, queue) = ow_host::executor::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("wave40-sm3-nosky-3map-audit"),
            required_features,
            required_limits: adapter.limits(),
            ..Default::default()
        },
    ))
    .expect("headless wgpu device must be created");

    let gpu_errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&gpu_errors);
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        let mut list = sink.lock().unwrap_or_else(|p| p.into_inner());
        list.push(e.to_string());
    }));

    println!("\n=== Wave 40 SM3 *NoSkyLight + FLocalDecalVertexFactory 3-Map Audit ===");
    let baselines: [(&str, usize, usize); 3] = [
        ("Glacial_P", 8, 221),
        ("SouthernShelf_P", 28, 407),
        ("Sanctuary_P", 10, 355),
    ];

    for (map_name, before_fb, before_total) in baselines {
        let (map_pkg_name, map_path) =
            ow_host::movement::sanctuary::resolve_map(&install.cooked, map_name)
                .expect("resolve map package");
        let mut defs = ow_defs::DefStore::open(
            install.cooked.clone(),
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        )
        .expect("open DefStore");
        let mut space = ow_object::heap::ObjectSpace::new();
        let assets = ow_assets::scene::SceneAssets::new(install.cooked.clone());
        let pkg_name = ow_core::PackageName::parse(&map_pkg_name).expect("valid pkg name");
        let scene = ow_assets::scene::Scene::load_at(
            &mut defs,
            &mut space,
            &assets,
            &pkg_name,
            map_path.as_deref(),
        )
        .expect("load map scene");
        let excluded_levels = ow_host::movement::sanctuary::landed_excluded_levels(map_name);
        let library = ow_host::material::MaterialLibrary::read(&mut defs, &mut space, &scene);
        let lights = ow_host::lighting::SceneLights::read(&mut defs, &mut space, &scene);
        let baked = ow_host::lightmap::SceneLighting::read(
            &mut defs,
            &scene,
            lights.sun.as_ref().and_then(|s| s.light_guid),
        );
        let plan = ow_host::draw::DrawPlan::build_lit_excluding(
            &scene,
            Some(&library),
            Some(&baked),
            &excluded_levels,
        );
        let lighting = ow_host::render::Lighting::from_scene(&lights);

        let mut gpu_source = |path: &str| -> Result<ow_assets::texture::GpuTexture, String> {
            if path.starts_with(ow_host::lightmap::KEY_PREFIX) {
                let (_, holder) = baked
                    .textures
                    .get(path)
                    .ok_or_else(|| format!("{path} is not a lighting texture"))?;
                return ow_assets::texture::read_lighting_texture_for_gpu(
                    defs.packages().get(holder.package),
                    holder.export,
                    ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                    &ow_package::props::NoArrayTypes,
                    &scene.assets.tfc_root,
                )
                .map_err(|e| e.to_string());
            }
            let texture = scene
                .textures
                .get(path)
                .or_else(|| library.textures.get(path))
                .ok_or_else(|| format!("texture {path} not in scene or library"))?;
            let holder = texture
                .holder
                .as_ref()
                .ok_or_else(|| format!("no installed package holds {path}"))?;
            ow_assets::texture::read_texture_for_gpu(
                defs.packages().get(holder.package),
                holder.export,
                ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                &ow_package::props::NoArrayTypes,
                &scene.assets.tfc_root,
            )
            .map_err(|e| e.to_string())
        };

        let renderer = ow_host::render::SceneRenderer::new_with_gpu_textures(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            lighting,
            &mut gpu_source,
        )
        .expect("build SceneRenderer");

        let stats = renderer
            .sm3_runtime_stats()
            .expect("SM3 runtime must be active")
            .clone();
        println!(
            "  [{map_name}] BEFORE: fallback={before_fb}/{before_total} -> AFTER: {}",
            stats.log_line()
        );
        assert!(
            stats.bound_materials > 0,
            "{map_name}: expected >0 bound SM3 materials"
        );
        assert_eq!(
            stats.fallback_breakdown.total(),
            stats.fallback_materials,
            "{map_name}: Sm3FallbackBreakdown::total() must equal fallback_materials"
        );
    }

    let errs = gpu_errors
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    assert!(
        errs.is_empty(),
        "expected ZERO wgpu validation errors across all 3 maps, got: {errs:?}"
    );
}
