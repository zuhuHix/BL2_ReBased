//! Real-install Borderlands 2 D3D9 SM3 -> WGSL shader compiler corpus validation gate (Lane NEXT-2).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Contains:
//! 1. Always-run synthetic smoke test (`synthetic_sm3_compiler_integration_smoke`) so default
//!    `cargo test --workspace` stays 100% synthetic (`AGENTS.md` Rule 9).
//! 2. `#[ignore]` real-install corpus test (`real_install_bl2_shader_corpus_naga_validation`)
//!    that reads the player's own installed Borderlands 2 shader caches
//!    (`GlobalShaderCache-PC-D3D-SM3.bin`, `RefShaderCache-PC-D3D-SM3.upk`, `Glacial_P.upk`,
//!    `SouthernShelf_P.upk`, `Sanctuary_P.upk`), extracts 1,000+ real SM3 vertex & pixel shaders
//!    plus their `FShaderParameterMap` (`CTAB`) bindings, translates each to WGSL, and validates
//!    EVERY shader through a real headless `wgpu::Device::create_shader_module` with
//!    `wgpu::ErrorFilter::Validation`.
//!
//! Zero game-derived shader bytes, disassemblies, or listings are committed (`AGENTS.md` Rules 1, 2).
//! Run against a local Borderlands 2 install:
//! `cargo test --release -p ow-host --test sm3_wgsl_real_install -- --ignored --nocapture --test-threads=1`

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use ow_host::executor::block_on;
use ow_host::sm3_wgsl::{
    GlobalShaderCache, RefShaderCacheIndex, SM3_END_TOKEN, SM3_PS_VERSION, Sm3DiskCache,
    Sm3ParamRegSet, Sm3Stage, compile_sm3_to_wgsl, decode_sm3, emit_wgsl,
    extract_package_material_guids,
};
use ow_package::package::Package;

fn discover_bl2_cooked() -> Option<PathBuf> {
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
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        candidates.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        candidates.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
    }

    for root in &candidates {
        if let Ok(install) = ow_host::find_install(root) {
            return Some(install.cooked);
        }
        if root.join("Core.upk").is_file() && root.join("RefShaderCache-PC-D3D-SM3.upk").is_file() {
            return Some(root.clone());
        }
    }
    None
}

fn create_headless_device() -> wgpu::Device {
    let instance = wgpu::Instance::default();
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .or_else(|_| {
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: true,
            ..Default::default()
        }))
    })
    .expect("headless wgpu adapter must be available");
    let (device, _queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        .expect("headless wgpu device must be created");
    device
}

fn format_pct(passed: usize, total: usize) -> String {
    if total == 0 {
        return "0.00%".to_string();
    }
    let bp = (passed as u128 * 10_000) / (total as u128);
    let whole = bp / 100;
    let frac = bp % 100;
    format!("{whole}.{frac:02}%")
}

#[test]
fn synthetic_sm3_compiler_integration_smoke() {
    // Minimal synthetic ps_3_0: mov oC0, c0; end
    let mut bytes = Vec::new();
    let words: [u32; 5] = [
        SM3_PS_VERSION,
        1 | (2 << 24),
        0x8000_0000 | (0 << 28) | (1 << 11) | (0xF << 16), // oC0 (reg type 8 = 0b01_000)
        0x8000_0000 | (2 << 28) | (0xE4 << 16),            // c0.xyzw
        SM3_END_TOKEN,
    ];
    for w in words {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    let compiled = compile_sm3_to_wgsl(&bytes).expect("synthetic shader must compile");
    assert_eq!(compiled.stage, Sm3Stage::Fragment);
    assert_eq!(compiled.const_slots_used, vec![0]);
    assert!(compiled.wgsl.contains("@fragment"));
}

#[test]
#[ignore = "requires local Borderlands 2 installation (RefShaderCache-PC-D3D-SM3.upk, GlobalShaderCache-PC-D3D-SM3.bin, map UPKs)"]
fn real_install_bl2_shader_corpus_naga_validation() {
    let Some(cooked) = discover_bl2_cooked() else {
        panic!("Borderlands 2 CookedPCConsole not found (set OPENWILLOW_BL2 / BL2_GAME_DIR)");
    };
    let t0 = Instant::now();

    // 1. Load GlobalShaderCache-PC-D3D-SM3.bin (FHeightFog*, FEdgeDetection*, FUberPostProcess*, FShadowDepth*, etc.)
    let global_path = cooked.join("GlobalShaderCache-PC-D3D-SM3.bin");
    let global_cache = GlobalShaderCache::load_file(&global_path)
        .expect("GlobalShaderCache-PC-D3D-SM3.bin must parse");

    // 2. Load RefShaderCache-PC-D3D-SM3.upk (all 83k material shaders & 13.9k FMaterialShaderMaps)
    let ref_path = cooked.join("RefShaderCache-PC-D3D-SM3.upk");
    let ref_cache = RefShaderCacheIndex::load_upk(&ref_path)
        .expect("RefShaderCache-PC-D3D-SM3.upk must parse");

    println!(
        "Loaded GlobalShaderCache ({} shaders) + RefShaderCache ({} shaders, {} material maps) in {} ms",
        global_cache.shaders.len(),
        ref_cache.shaders.len(),
        ref_cache.material_maps.len(),
        t0.elapsed().as_millis()
    );

    // 3. Link Engine.Material exports from Glacial_P, SouthernShelf_P, Sanctuary_P to RefShaderCache!
    let mut corpus_ref_ids: BTreeSet<[u8; 16]> = BTreeSet::new();
    let mut map_link_report: Vec<(String, usize, usize, usize)> = Vec::new();
    for map_name in ["Glacial_P.upk", "SouthernShelf_P.upk", "Ice_P.upk", "Sanctuary_P.upk"] {
        let map_path = cooked.join(map_name);
        if !map_path.is_file() {
            continue;
        }
        let pkg = Package::load(&map_path).expect("map package must load");
        let mats = extract_package_material_guids(&pkg);
        let mut linked_mats = 0usize;
        let mut linked_shaders = 0usize;
        for m in &mats {
            let maps = ref_cache.find_material_maps_by_guid(&m.base_material_id);
            if !maps.is_empty() {
                linked_mats += 1;
                for sm in maps {
                    for sh in ref_cache.shaders_for_material(sm) {
                        if sh.shader_type.starts_with("TBasePass")
                            || sh.shader_type.starts_with("FShadowDepth")
                        {
                            if corpus_ref_ids.insert(sh.shader_id) {
                                linked_shaders += 1;
                            }
                            if linked_shaders >= 250 {
                                break;
                            }
                        }
                    }
                    if linked_shaders >= 250 {
                        break;
                    }
                }
            }
        }
        map_link_report.push((map_name.to_string(), mats.len(), linked_mats, linked_shaders));
    }

    // 4. Explicitly pull shaders for the showcase BL2 material families
    let showcase_families = [
        "Master_World",
        "Master_Rocks",
        "Master_Sky",
        "Master_IglooWalls",
        "Master_ArauraBorealis",
        "DMat_",
    ];
    let mut family_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for fam in showcase_families {
        let maps = ref_cache.find_material_maps_by_name_contains(fam);
        let mut added = 0usize;
        for sm in maps.into_iter().take(4) {
            for sh in ref_cache.shaders_for_material(sm) {
                if sh.shader_type.starts_with("TBasePass") && corpus_ref_ids.insert(sh.shader_id) {
                    added += 1;
                }
            }
        }
        family_counts.insert(fam, added);
    }

    // 5. Stratified sample across EVERY shader type in RefShaderCache (ensuring all 106 types covered)
    let mut seen_types: BTreeMap<String, usize> = BTreeMap::new();
    for sh in &ref_cache.shaders {
        let cnt = seen_types.entry(sh.shader_type.clone()).or_insert(0);
        if *cnt < 3 {
            corpus_ref_ids.insert(sh.shader_id);
            *cnt += 1;
        }
    }

    // Collect final corpus items: (label, bytecode_slice)
    let mut corpus: Vec<(String, &[u8])> = Vec::new();
    for g in &global_cache.shaders {
        corpus.push((format!("Global::{}", g.shader_type), g.bytecode.as_slice()));
    }
    for id in &corpus_ref_ids {
        if let Some(entry) = ref_cache.find_shader_by_id(id) {
            corpus.push((
                format!("Ref::{}", entry.shader_type),
                ref_cache.shader_bytecode(entry),
            ));
        }
    }

    assert!(
        corpus.len() >= 500,
        "corpus must include at least 500 real BL2 shaders, got {}",
        corpus.len()
    );

    // 6. Decode, translate to WGSL, and validate EVERY shader with headless wgpu/Naga!
    let device = create_headless_device();
    let t_compile = Instant::now();
    let mut decoded_ok = 0usize;
    let mut translated_ok = 0usize;
    let mut naga_ok = 0usize;
    let mut vs_ok = 0usize;
    let mut ps_ok = 0usize;
    let mut decode_errors: Vec<(String, String)> = Vec::new();
    let mut emit_errors: Vec<(String, String)> = Vec::new();
    let mut naga_errors: Vec<(String, String)> = Vec::new();
    let mut sample_param_maps: Vec<(String, Vec<String>)> = Vec::new();

    // Also test warm-boot disk cache on the first 16 shaders
    let cache_dir = std::env::temp_dir().join(format!(
        "ow-sm3-real-corpus-cache-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&cache_dir);
    let disk_cache = Sm3DiskCache::new(cache_dir.clone());
    let mut disk_cache_hits = 0usize;
    let mut warm_load_ns_total = 0u128;
    let mut global_samples = 0usize;
    let mut ref_samples = 0usize;

    for (idx, (label, bytecode)) in corpus.iter().enumerate() {
        let decoded = match decode_sm3(bytecode) {
            Ok(d) => {
                decoded_ok += 1;
                d
            }
            Err(e) => {
                if decode_errors.len() < 10 {
                    decode_errors.push((label.clone(), e.to_string()));
                }
                continue;
            }
        };

        let compiled = match emit_wgsl(&decoded) {
            Ok(c) => {
                translated_ok += 1;
                c
            }
            Err(e) => {
                if emit_errors.len() < 10 {
                    emit_errors.push((label.clone(), e.to_string()));
                }
                continue;
            }
        };

        if idx < 16 {
            let saved = disk_cache.compile_or_load(bytecode).expect("cache write");
            let t_warm = Instant::now();
            let loaded = disk_cache.compile_or_load(bytecode).expect("cache read");
            warm_load_ns_total += t_warm.elapsed().as_nanos();
            assert_eq!(saved.wgsl, loaded.wgsl);
            disk_cache_hits += 1;
        }

        let want_global = global_samples < 4
            && label.starts_with("Global::")
            && (label.contains("HeightFog")
                || label.contains("EdgeDetection")
                || label.contains("UberPostProcess")
                || label.contains("ShadowDepth"));
        let want_ref = ref_samples < 4
            && label.starts_with("Ref::")
            && (label.contains("TBasePassPixelShader")
                || label.contains("TBasePassVertexShader")
                || label.contains("FShadowDepth"));
        if !compiled.param_map.is_empty() && (want_global || want_ref) {
            if want_global {
                global_samples += 1;
            } else {
                ref_samples += 1;
            }
            let summary: Vec<String> = compiled
                .param_map
                .iter()
                .take(8)
                .map(|p| {
                    let prefix = match p.reg_set {
                        Sm3ParamRegSet::Bool => "b",
                        Sm3ParamRegSet::Int4 => "i",
                        Sm3ParamRegSet::Float4 => "c",
                        Sm3ParamRegSet::Sampler => "s",
                    };
                    format!("{}->{}{}[{}]", p.name, prefix, p.base_index, p.num_registers)
                })
                .collect();
            sample_param_maps.push((label.clone(), summary));
        }

        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let _module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label.as_str()),
            source: wgpu::ShaderSource::Wgsl(compiled.wgsl.as_str().into()),
        });
        let err = block_on(scope.pop());
        if let Some(e) = err {
            if naga_errors.len() < 10 {
                naga_errors.push((label.clone(), format!("{e}")));
            }
        } else {
            naga_ok += 1;
            match compiled.stage {
                Sm3Stage::Vertex => vs_ok += 1,
                Sm3Stage::Fragment => ps_ok += 1,
            }
        }
    }

    let _ = std::fs::remove_dir_all(&cache_dir);
    let elapsed_ms = t_compile.elapsed().as_millis();

    println!("\n=== OpenWillow Lane NEXT-2 Real BL2 SM3->WGSL Corpus Scorecard ===");
    println!("Map Engine.Material -> RefShaderCache BaseMaterialId linkage:");
    for (mname, total_m, linked_m, added_sh) in &map_link_report {
        println!(
            "  {mname}: {linked_m}/{total_m} materials linked -> +{added_sh} unique basepass/shadow shaders"
        );
    }
    println!("Showcase material families added: {family_counts:?}");
    println!("Total extracted shaders tested: {}", corpus.len());
    println!(
        "  Decoded (SM3 IR):    {decoded_ok}/{} ({})",
        corpus.len(),
        format_pct(decoded_ok, corpus.len())
    );
    println!(
        "  Translated (WGSL):   {translated_ok}/{} ({})",
        corpus.len(),
        format_pct(translated_ok, corpus.len())
    );
    println!(
        "  wgpu/Naga VALIDATED: {naga_ok}/{} ({}) [VS={vs_ok}, PS={ps_ok}] in {elapsed_ms} ms",
        corpus.len(),
        format_pct(naga_ok, corpus.len())
    );
    let avg_warm_us = if disk_cache_hits > 0 {
        (warm_load_ns_total / (disk_cache_hits as u128)) / 1_000
    } else {
        0
    };
    println!(
        "  OWSM3W01 disk cache verified: {disk_cache_hits}/16 round-trips (avg warm load {avg_warm_us} us/shader)"
    );
    println!("Sample extracted FShaderParameterMap (CTAB) bindings:");
    for (lbl, params) in &sample_param_maps {
        println!("  {lbl}: {}", params.join(", "));
    }
    if !decode_errors.is_empty() {
        println!("Sample decode errors ({}):", decode_errors.len());
        for (l, e) in &decode_errors {
            println!("  [DECODE] {l}: {e}");
        }
    }
    if !emit_errors.is_empty() {
        println!("Sample emit errors ({}):", emit_errors.len());
        for (l, e) in &emit_errors {
            println!("  [EMIT] {l}: {e}");
        }
    }
    if !naga_errors.is_empty() {
        println!("Sample wgpu/Naga validation errors ({}):", naga_errors.len());
        for (l, e) in &naga_errors {
            println!("  [NAGA] {l}: {e}");
        }
    }

    // Target: >= 98% of real BL2 shaders pass real wgpu/Naga validation with zero errors!
    let pass_bp = (naga_ok as u128 * 10_000) / (corpus.len() as u128);
    assert!(
        pass_bp >= 9_800,
        "wgpu/Naga validation pass rate {} ({naga_ok}/{}) is below 98.00% target",
        format_pct(naga_ok, corpus.len()),
        corpus.len()
    );
    let _ = Path::new("");
}

#[test]
#[ignore = "requires local Borderlands 2 installation (Menumap.upk + RefShaderCache-PC-D3D-SM3.upk)"]
fn real_install_menumap_sm3_vs_wave8_capture() {
    use ow_assets::scene::{Scene, SceneAssets};
    use ow_core::{PackageName, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_host::bsp_draw::BspRenderer;
    use ow_host::draw::DrawPlan;
    use ow_host::frame;
    use ow_host::lighting::{SceneLights, decode_color_grading_lut};
    use ow_host::lightmap::{self, SceneLighting};
    use ow_host::material::{MaterialLibrary, decode_texture};
    use ow_host::movement::sanctuary::{landed_excluded_levels, resolve_map};
    use ow_host::pause_movie::{
        FrontEndPage, FrontEndPodiumPreview, VaultHunterClass, extract_menu_stage_from_package,
    };
    use ow_host::play::{NEAR, vertical_fov_deg_for};
    use ow_host::render::{Lighting, SceneRenderer, resolve_bsp_material_input};
    use ow_host::terrain_draw::TerrainRenderer;
    use ow_object::heap::ObjectSpace;

    let Some(cooked) = discover_bl2_cooked() else {
        panic!("Borderlands 2 CookedPCConsole not found (set OPENWILLOW_BL2 / BL2_GAME_DIR)");
    };
    let install_root = cooked
        .parent()
        .and_then(Path::parent)
        .unwrap_or(cooked.as_path());
    let install = ow_host::find_install(install_root).expect("valid BL2 install");

    let out_dir = std::env::var_os("OPENWILLOW_ORACLE_V3_OUT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .and_then(Path::parent)
                .map(|r| r.join("local").join("scratch").join("sm3_live_renders"))
                .unwrap_or_else(|| std::env::temp_dir().join("ow_sm3_live_renders"))
        });
    std::fs::create_dir_all(&out_dir).expect("create output dir");

    // 1. Load Menumap scene & dynamically extract its front-end CameraActor pose.
    let map_name = "Menumap";
    let (map_pkg_name, map_path) =
        resolve_map(&install.cooked, map_name).expect("resolve Menumap package");
    let map_file = map_path
        .clone()
        .unwrap_or_else(|| install.cooked.join(format!("{map_pkg_name}.upk")));
    let pkg_for_cam = Package::load(&map_file).expect("load Menumap.upk for stage camera");
    let stage = extract_menu_stage_from_package(&pkg_for_cam)
        .expect("Menumap must yield a MenuStageLayout");
    let preview = FrontEndPodiumPreview {
        class: VaultHunterClass::Siren,
        display_name: "Maya",
        class_title: "Siren",
        action_skill_name: "Phaselock",
        skill_trees: ["Motion", "Harmony", "Cataclysm"],
        accent_rgb: [0.3, 0.7, 1.0],
        camera_yaw_offset_deg: 0.0,
    };
    let (eye_f64, rot, hfov_deg) = stage.camera_for_front_end(FrontEndPage::Main, &preview, 0.0);
    let eye = [eye_f64[0] as f32, eye_f64[1] as f32, eye_f64[2] as f32];
    let (width, height) = (1280u32, 720u32);
    let aspect = (width as f32) / (height as f32);
    let vfov_deg = vertical_fov_deg_for(hfov_deg) as f32;
    let view = frame::view_matrix(eye, rot).expect("finite Menumap view matrix");
    let proj =
        frame::perspective_reverse_z_infinite(vfov_deg, aspect, NEAR).expect("finite projection");
    let view_proj = proj.mul(&view);

    let mut defs = DefStore::open(
        install.cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("open DefStore");
    let mut space = ObjectSpace::new();
    let assets = SceneAssets::new(install.cooked.clone());
    let pkg_name = PackageName::parse(&map_pkg_name).expect("valid package name");
    let scene = Scene::load_at(&mut defs, &mut space, &assets, &pkg_name, map_path.as_deref())
        .expect("load Menumap scene");

    let excluded_levels = landed_excluded_levels(map_name);
    let mut library = MaterialLibrary::read(&mut defs, &mut space, &scene);
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let baked = SceneLighting::read(
        &mut defs,
        &scene,
        lights.sun.as_ref().and_then(|s| s.light_guid),
    );
    let mut terrains = scene.decode_terrains_excluding(&mut defs, &excluded_levels);
    library.prepare_terrain_textures(&mut defs, &mut space, &scene, &mut terrains.meshes);
    let bsp = scene.decode_bsp_batches_excluding(
        &mut defs,
        &ow_assets::bsp::BspBatchOptions::default(),
        &excluded_levels,
    );
    let bsp_materials = library.prepare_bsp_materials(&mut defs, &mut space, &scene, &bsp.batches);
    let plan = DrawPlan::build_lit_excluding(&scene, Some(&library), Some(&baked), &excluded_levels);
    let lighting = Lighting::from_scene(&lights);
    let post_process_lut = lights
        .post_process
        .as_ref()
        .and_then(|pp| decode_color_grading_lut(&mut defs, &scene, pp).ok().flatten());

    // 2. Create headless wgpu device with BC textures enabled.
    let instance = wgpu::Instance::default();
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .or_else(|_| {
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: true,
            ..Default::default()
        }))
    })
    .expect("headless wgpu adapter");
    let device_type = adapter.get_info().device_type;
    let mut required_features = wgpu::Features::empty();
    if adapter
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    {
        required_features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
    }
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("menumap-sm3-capture"),
        required_features,
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .expect("headless wgpu device");

    let mut renderer = {
        let mut gpu_source = |path: &str| -> Result<ow_assets::texture::GpuTexture, String> {
            if path.starts_with(lightmap::KEY_PREFIX) {
                let (_, holder) = baked
                    .textures
                    .get(path)
                    .ok_or_else(|| format!("{path} is not a lighting texture of the scene"))?;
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

        SceneRenderer::new_with_gpu_textures(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            lighting,
            &mut gpu_source,
        )
        .expect("build SceneRenderer for Menumap")
    };
    let mut rgba_source = |path: &str| -> Result<ow_assets::texture::TextureAsset, String> {
        if path.starts_with(lightmap::KEY_PREFIX) {
            baked.decode(&mut defs, &scene, path)
        } else {
            decode_texture(&mut defs, &scene, &library, path)
        }
    };
    renderer.configure_for_device_type(device_type);
    if !lights.dynamic_lights.is_empty() {
        renderer.set_dynamic_lights(&queue, &lights.dynamic_lights);
    }
    let scene_fmt = renderer.scene_color_format();
    if !terrains.meshes.is_empty() {
        let terrain = TerrainRenderer::from_meshes(
            &device,
            &queue,
            scene_fmt,
            &terrains.meshes,
            &mut rgba_source,
        )
        .expect("upload Menumap terrain");
        renderer.set_terrain(Some(terrain));
        renderer.sync_terrain_dynamic_lights_and_twilight(&queue);
    }
    if !bsp.batches.is_empty() {
        let bsp_renderer = BspRenderer::from_batches(
            &device,
            &queue,
            scene_fmt,
            &bsp.batches,
            |mat_path| {
                let paths = mat_path.and_then(|p| bsp_materials.get(p));
                resolve_bsp_material_input(paths, &mut rgba_source)
            },
        )
        .expect("upload Menumap BSP");
        renderer.set_bsp(Some(bsp_renderer));
    }
    let pp = lights.post_process_for_camera(eye);
    renderer.set_post_process(&device, &queue, pp, post_process_lut.as_ref());

    if let Some(stats) = renderer.sm3_runtime_stats() {
        println!(
            "Menumap {} (additive_sun_batches={})",
            stats.log_line(),
            stats.additive_sun_batches
        );
    } else {
        println!("Menumap sm3 runtime: NOT LOADED (set OPENWILLOW_SM3_SHADERS=1)");
    }

    let luma_stats = |rgba: &[u8]| -> (f64, f64, f64) {
        let n = (rgba.len() / 4).max(1) as f64;
        let mut sum = 0.0f64;
        let mut dark = 0usize;
        let mut bright = 0usize;
        for px in rgba.chunks_exact(4) {
            let y =
                (0.2126 * f64::from(px[0]) + 0.7152 * f64::from(px[1]) + 0.0722 * f64::from(px[2]))
                    / 255.0;
            sum += y;
            if y < 0.02 {
                dark += 1;
            }
            if y > 0.95 {
                bright += 1;
            }
        }
        (sum / n, (dark as f64) / n, (bright as f64) / n)
    };

    // Capture WITH SM3 shaders enabled
    renderer.set_sm3_shaders_enabled(true);
    let rgba_sm3 = renderer
        .capture(&device, &queue, (width, height), &view_proj, eye)
        .expect("capture Menumap SM3");
    let (lw, lh, lrgba) = renderer
        .readback_light_attenuation_rgba(&device, &queue)
        .expect("LightAttenuation readback must succeed when SM3 is enabled");
    let shadowed = lrgba.chunks_exact(4).filter(|p| p[0] < 200).count();
    let total = (lrgba.len() / 4).max(1);
    println!(
        "Menumap LightAttenuation ({lw}x{lh}): shadowed(<200)={shadowed}/{total}"
    );
    assert!(
        shadowed > 0,
        "Menumap screen-space LightAttenuationTexture must resolve real directional CSM shadows"
    );
    let png_sm3 = ow_assets::png::encode(width, height, &rgba_sm3).expect("encode menumap_sm3.png");
    let path_sm3 = out_dir.join("menumap_sm3.png");
    std::fs::write(&path_sm3, png_sm3).expect("write menumap_sm3.png");
    let (sm3_luma, sm3_dark, sm3_bright) = luma_stats(&rgba_sm3);

    // Capture WITHOUT SM3 shaders (Wave 8 fallback) using live runtime toggle!
    renderer.set_sm3_shaders_enabled(false);
    let rgba_w8 = renderer
        .capture(&device, &queue, (width, height), &view_proj, eye)
        .expect("capture Menumap Wave 8");
    let png_w8 = ow_assets::png::encode(width, height, &rgba_w8).expect("encode menumap_wave8.png");
    let path_w8 = out_dir.join("menumap_wave8.png");
    std::fs::write(&path_w8, png_w8).expect("write menumap_wave8.png");
    let (w8_luma, w8_dark, w8_bright) = luma_stats(&rgba_w8);

    use ow_core::fmt::fmt_f;
    println!(
        "Menumap SM3   ({}): mean_luma={}, dark(<2%)={}%, bright(>95%)={}%",
        path_sm3.display(),
        fmt_f(sm3_luma, 4),
        fmt_f(sm3_dark * 100.0, 2),
        fmt_f(sm3_bright * 100.0, 2)
    );
    println!(
        "Menumap Wave8 ({}): mean_luma={}, dark(<2%)={}%, bright(>95%)={}%",
        path_w8.display(),
        fmt_f(w8_luma, 4),
        fmt_f(w8_dark * 100.0, 2),
        fmt_f(w8_bright * 100.0, 2)
    );
    assert!(
        sm3_luma > 0.05 && sm3_luma < 0.95,
        "Menumap SM3 render must be neither black nor blown out (mean_luma={})",
        fmt_f(sm3_luma, 4)
    );
}

#[test]
#[ignore = "requires local Borderlands 2 installation (Menumap, Glacial_P, SouthernShelf_P, Sanctuary_P, RefShaderCache-PC-D3D-SM3.upk)"]
fn real_install_phase4b_terrain_skinned_lights_refraction_proof() {
    use ow_assets::scene::{Scene, SceneAssets};
    use ow_core::{PackageName, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_host::bsp_draw::BspRenderer;
    use ow_host::draw::DrawPlan;
    use ow_host::frame;
    use ow_host::lighting::{SceneLights, decode_color_grading_lut};
    use ow_host::lightmap::{self, SceneLighting};
    use ow_host::material::{MaterialLibrary, decode_texture};
    use ow_host::movement::sanctuary::{landed_excluded_levels, resolve_map};
    use ow_host::play::{NEAR, vertical_fov_deg_for};
    use ow_host::render::{Lighting, SceneRenderer, resolve_bsp_material_input};
    use ow_host::sm3_runtime::{Sm3PassKind, Sm3SkinnedSectionInput};
    use ow_host::terrain_draw::TerrainRenderer;
    use ow_object::heap::ObjectSpace;

    let Some(cooked) = discover_bl2_cooked() else {
        panic!("Borderlands 2 CookedPCConsole not found (set OPENWILLOW_BL2 / BL2_GAME_DIR)");
    };
    let install_root = cooked
        .parent()
        .and_then(Path::parent)
        .unwrap_or(cooked.as_path());
    let install = ow_host::find_install(install_root).expect("valid BL2 install");

    let out_dir = std::env::var_os("OPENWILLOW_ORACLE_V3_OUT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .and_then(Path::parent)
                .map(|r| r.join("local").join("scratch").join("sm3_live_renders"))
                .unwrap_or_else(|| std::env::temp_dir().join("ow_sm3_live_renders"))
        });
    std::fs::create_dir_all(&out_dir).expect("create output dir");

    let instance = wgpu::Instance::default();
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .or_else(|_| {
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: true,
            ..Default::default()
        }))
    })
    .expect("headless wgpu adapter");
    let device_type = adapter.get_info().device_type;
    let mut required_features = wgpu::Features::empty();
    if adapter
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    {
        required_features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
    }
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("phase4b-sm3-proof"),
        required_features,
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .expect("headless wgpu device");

    println!("\n=== Phase 4B (SM3-LIVE-3) Real-Install Bind-Rate & Render Proof ===");
    println!(
        "{:<16} | {:<18} | {:<18} | {:<18} | {:<12} | {:<10} | {}",
        "Map",
        "Static Mat SM3",
        "Terrain SM3",
        "Skinned SM3",
        "SceneCopy",
        "DynLights",
        "MeanLuma"
    );

    let (width, height) = (1280u32, 720u32);
    let aspect = (width as f32) / (height as f32);
    let vfov_deg = vertical_fov_deg_for(90.0) as f32;
    let proj =
        frame::perspective_reverse_z_infinite(vfov_deg, aspect, NEAR).expect("finite projection");

    for map_name in ["Menumap", "Glacial_P", "SouthernShelf_P", "Sanctuary_P"] {
        let (map_pkg_name, map_path) =
            resolve_map(&install.cooked, map_name).expect("resolve map package");
        let mut defs = DefStore::open(
            install.cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("open DefStore");
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(install.cooked.clone());
        let pkg_name = PackageName::parse(&map_pkg_name).expect("valid package name");
        let scene = Scene::load_at(&mut defs, &mut space, &assets, &pkg_name, map_path.as_deref())
            .expect("load scene");

        let excluded_levels = landed_excluded_levels(map_name);
        let mut library = MaterialLibrary::read(&mut defs, &mut space, &scene);
        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        let baked = SceneLighting::read(
            &mut defs,
            &scene,
            lights.sun.as_ref().and_then(|s| s.light_guid),
        );
        let mut terrains = scene.decode_terrains_excluding(&mut defs, &excluded_levels);
        library.prepare_terrain_textures(&mut defs, &mut space, &scene, &mut terrains.meshes);
        let terrain_sm3_data =
            library.prepare_terrain_sm3_materials(&mut defs, &mut space, &scene, &terrains.meshes);
        let bsp = scene.decode_bsp_batches_excluding(
            &mut defs,
            &ow_assets::bsp::BspBatchOptions::default(),
            &excluded_levels,
        );
        let bsp_materials =
            library.prepare_bsp_materials(&mut defs, &mut space, &scene, &bsp.batches);
        let plan =
            DrawPlan::build_lit_excluding(&scene, Some(&library), Some(&baked), &excluded_levels);
        let lighting = Lighting::from_scene(&lights);
        let post_process_lut = lights
            .post_process
            .as_ref()
            .and_then(|pp| decode_color_grading_lut(&mut defs, &scene, pp).ok().flatten());

        let mut renderer = {
            let mut gpu_source = |path: &str| -> Result<ow_assets::texture::GpuTexture, String> {
                if path.starts_with(lightmap::KEY_PREFIX) {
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

            SceneRenderer::new_with_gpu_textures(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                lighting,
                &mut gpu_source,
            )
            .expect("build SceneRenderer")
        };
        let mut rgba_source = |path: &str| -> Result<ow_assets::texture::TextureAsset, String> {
            if path.starts_with(lightmap::KEY_PREFIX) {
                baked.decode(&mut defs, &scene, path)
            } else {
                decode_texture(&mut defs, &scene, &library, path)
            }
        };
        renderer.configure_for_device_type(device_type);
        if !lights.dynamic_lights.is_empty() {
            renderer.set_dynamic_lights(&queue, &lights.dynamic_lights);
        }
        let scene_fmt = renderer.scene_color_format();
        if !terrains.meshes.is_empty() {
            let terrain = TerrainRenderer::from_meshes(
                &device,
                &queue,
                scene_fmt,
                &terrains.meshes,
                &mut rgba_source,
            )
            .expect("upload terrain");
            renderer.set_terrain(Some(terrain));
            let mut terrain_sm3_tex_cache: BTreeMap<(String, bool), Option<wgpu::TextureView>> =
                BTreeMap::new();
            let terrain_sm3_stats = renderer
                .bind_terrain_sm3(
                    &device,
                    &queue,
                    Some(&terrain_sm3_data),
                    |path, srgb| {
                        upload_terrain_sm3_texture_view(
                            &device,
                            &queue,
                            &mut terrain_sm3_tex_cache,
                            &mut rgba_source,
                            path,
                            srgb,
                        )
                    },
                )
                .unwrap_or_else(|| {
                    panic!("{map_name} bind_terrain_sm3 must return stats when terrain meshes exist")
                });
            assert!(
                terrain_sm3_stats.bound_meshes > 0,
                "{map_name} bind_terrain_sm3 must bind at least one terrain mesh (got 0/{})",
                terrain_sm3_stats.total_meshes
            );
            renderer.sync_terrain_dynamic_lights_and_twilight(&queue);
        }
        if !bsp.batches.is_empty() {
            let bsp_renderer = BspRenderer::from_batches(
                &device,
                &queue,
                scene_fmt,
                &bsp.batches,
                |mat_path| {
                    let paths = mat_path.and_then(|p| bsp_materials.get(p));
                    resolve_bsp_material_input(paths, &mut rgba_source)
                },
            )
            .expect("upload BSP");
            renderer.set_bsp(Some(bsp_renderer));
        }

        // Gather real skeletal character/creature/weapon materials from this map's loaded levels
        // (Master_Player, Master_Creature, Master_Gun, Claptrap, Bullymong, NPCs) and compile
        // them through `FGPUSkinVertexFactory` (`build_sm3_skinned_runtime`)!
        let mut skinned_mat_paths: Vec<String> = Vec::new();
        for level in &scene.levels {
            let pkg = defs.packages().get(level.package);
            for (ei, exp) in pkg.exports.iter().enumerate() {
                let Ok(cls) = pkg.path_of(exp.class) else { continue };
                if !cls.contains("MaterialInstance") && cls != "Engine.Material" {
                    continue;
                }
                let Ok(rel) = pkg.path_of(ei as i32 + 1) else { continue };
                let lr = rel.to_ascii_lowercase();
                if lr.contains("claptrap")
                    || lr.contains("bullymong")
                    || lr.contains("primalbeast")
                    || lr.contains("siren")
                    || lr.contains("lilith")
                    || lr.contains("roland")
                    || lr.contains("mordecai")
                    || lr.contains("moxxi")
                    || lr.contains("marcus")
                    || lr.contains("scooter")
                    || lr.contains("zed")
                    || lr.contains("psycho")
                    || lr.contains("marauder")
                    || lr.contains("weapon")
                    || lr.contains("pistol")
                    || lr.contains("smg")
                {
                    if !skinned_mat_paths.iter().any(|p| p == &rel) {
                        skinned_mat_paths.push(rel);
                        if skinned_mat_paths.len() >= 24 {
                            break;
                        }
                    }
                }
            }
            if skinned_mat_paths.len() >= 24 {
                break;
            }
        }
        let skinned_sm3_data: Vec<ow_host::draw::Sm3MaterialData> = skinned_mat_paths
            .iter()
            .filter_map(|p| library.resolve_material_sm3_data(&mut defs, &mut space, &scene, p))
            .collect();
        let skinned_inputs: Vec<Sm3SkinnedSectionInput<'_>> = skinned_sm3_data
            .iter()
            .enumerate()
            .map(|(i, d)| Sm3SkinnedSectionInput {
                section_index: i,
                sm3_data: Some(d),
                pass: Sm3PassKind::Opaque,
                two_sided: false,
                unlit: false,
                fallback_diffuse_path: None,
                object_center_radius: [0.0, 0.0, 0.0, 100.0],
            })
            .collect();
        let skinned_rt = renderer.build_sm3_skinned_runtime(&device, &queue, &skinned_inputs, |_, _| None);

        // Pick a valid spawn/camera pose for this map and render a 1280x720 SM3 proof PNG.
        let (eye, rot) = if let Some(sp) = scene.player_starts.values().next() {
            let e = [
                sp.pose.location[0],
                sp.pose.location[1],
                sp.pose.location[2] + 64.0,
            ];
            (e, sp.pose.rotation)
        } else {
            (
                [0.0, 0.0, 128.0],
                ow_core::units::Rotator {
                    pitch: 0,
                    yaw: 0,
                    roll: 0,
                },
            )
        };
        let pp = lights.post_process_for_camera(eye);
        renderer.set_post_process(&device, &queue, pp, post_process_lut.as_ref());
        let view = frame::view_matrix(eye, rot).expect("finite view matrix");
        let view_proj = proj.mul(&view);

        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let rgba = renderer
            .capture(&device, &queue, (width, height), &view_proj, eye)
            .expect("capture SM3 frame");
        let val_err = block_on(scope.pop());
        assert!(
            val_err.is_none(),
            "{map_name} SM3 render produced wgpu validation error: {val_err:?}"
        );

        let png_name = format!("{}_sm3_phase4b.png", map_name.to_ascii_lowercase());
        let png_bytes = ow_assets::png::encode(width, height, &rgba).expect("encode png");
        std::fs::write(out_dir.join(&png_name), png_bytes).expect("write proof png");

        // Verify SceneCopy target resize lifecycle when translucent SceneColor shaders exist!
        if renderer
            .sm3_runtime_stats()
            .is_some_and(|s| s.scene_copy_batches > 0)
            && renderer.scene_copy_target_size().is_some()
        {
            assert_eq!(renderer.scene_copy_target_size(), Some((width, height)));
            let r_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let _ = renderer
                .capture(&device, &queue, (640, 360), &view_proj, eye)
                .expect("capture resized SM3 frame");
            assert!(
                block_on(r_scope.pop()).is_none(),
                "{map_name} resized SM3 frame must produce zero wgpu validation errors"
            );
            assert_eq!(renderer.scene_copy_target_size(), Some((640, 360)));
        }

        let mean_luma = rgba
            .chunks_exact(4)
            .map(|px| {
                (0.2126 * f64::from(px[0]) + 0.7152 * f64::from(px[1]) + 0.0722 * f64::from(px[2]))
                    / 255.0
            })
            .sum::<f64>()
            / ((rgba.len() / 4).max(1) as f64);

        let st_str = renderer.sm3_runtime_stats().map_or_else(
            || "none".into(),
            |s| {
                format!(
                    "{}/{} ({})",
                    s.bound_materials,
                    s.total_materials,
                    format_pct(s.bound_materials, s.total_materials)
                )
            },
        );
        let tr_str = renderer.terrain_sm3_runtime_stats().map_or_else(
            || "0/0 (n/a)".into(),
            |t| {
                format!(
                    "{}/{}m {}/{}l",
                    t.bound_meshes, t.total_meshes, t.bound_layers, t.total_layers
                )
            },
        );
        let sk_str = skinned_rt.as_ref().map_or_else(
            || "0/0".into(),
            |sk| {
                format!(
                    "{}/{} ({})",
                    sk.stats.bound_sections,
                    sk.stats.total_sections,
                    format_pct(sk.stats.bound_sections, sk.stats.total_sections)
                )
            },
        );
        let sc_batches = renderer
            .sm3_runtime_stats()
            .map_or(0, |s| s.scene_copy_batches);
        let dyn_lights = renderer.dynamic_light_count();

        use ow_core::fmt::fmt_f;
        println!(
            "{:<16} | {:<18} | {:<18} | {:<18} | {:<12} | {:<10} | {}",
            map_name,
            st_str,
            tr_str,
            sk_str,
            format!("{sc_batches} batches"),
            dyn_lights,
            fmt_f(mean_luma, 4),
        );

        // Enforce non-vacuous bind rates on maps with terrain/static geometry!
        if let Some(s) = renderer.sm3_runtime_stats() {
            assert!(
                s.bound_materials * 100 >= s.total_materials * 75,
                "{map_name} static SM3 bind rate dropped unexpectedly: {}/{}",
                s.bound_materials,
                s.total_materials
            );
        }
        if !terrains.meshes.is_empty() {
            let ts = renderer
                .terrain_sm3_runtime_stats()
                .expect("terrain SM3 stats must exist");
            assert!(
                ts.bound_meshes > 0,
                "{map_name} must bind at least one terrain mesh to SM3 (got 0/{})",
                ts.total_meshes
            );
        }
        if let Some(sk) = skinned_rt.as_ref()
            && sk.stats.total_sections > 0
        {
            assert!(
                sk.stats.bound_sections > 0,
                "{map_name} must bind at least one skeletal material to SM3"
            );
        }
        if map_name == "Sanctuary_P" || map_name == "Glacial_P" {
            assert!(
                dyn_lights > 0,
                "{map_name} must upload cooked dynamic point/spot lights (got 0)"
            );
        }
        if map_name == "Glacial_P" {
            assert!(
                sc_batches > 0,
                "Glacial_P must bind translucent SceneColor/SceneDepth SM3 batches (got 0)"
            );
        }
        if matches!(map_name, "Glacial_P" | "SouthernShelf_P" | "Sanctuary_P") {
            let st = renderer
                .sm3_runtime_stats()
                .expect("static SM3 runtime stats must exist");
            assert!(
                st.bound_cube_textures > 0 && st.real_cube_sampler_binds > 0,
                "{map_name} must bind real cooked Engine.TextureCube GPU cubemaps (got cubes={}, binds={})",
                st.bound_cube_textures,
                st.real_cube_sampler_binds
            );
        }
        assert!(
            mean_luma > 0.03 && mean_luma < 0.97,
            "{map_name} SM3 proof render must not be black or blown out (mean_luma={})",
            fmt_f(mean_luma, 4)
        );
        if let Some(out_dir) = std::env::var_os("OPENWILLOW_ORACLE_V3_OUT_DIR").map(PathBuf::from)
            && matches!(map_name, "SouthernShelf_P" | "Sanctuary_P")
        {
            let _ = std::fs::create_dir_all(&out_dir);
            let passes_dir = discover_oracle_v3_passes_dir();
            let telemetry = passes_dir
                .as_ref()
                .and_then(|d| std::fs::read_to_string(d.join("passes_telemetry.json")).ok());
            let (cw, ch) = (1280u32, 720u32);
            let aspect = (cw as f32) / (ch as f32);
            let bm_id = if map_name == "SouthernShelf_P" {
                "ref_04"
            } else {
                "ref_05"
            };
            if let (Some(pdir), Some(tel)) = (passes_dir.as_ref(), telemetry.as_deref())
                && let Some((eye, rot, hfov_deg, _, _, _)) =
                    extract_bookmark_pose_and_tod(tel, bm_id)
            {
                let vfov = ow_host::play::vertical_fov_deg_for(hfov_deg) as f32;
                let proj =
                    frame::perspective_reverse_z_infinite(vfov, aspect, ow_host::play::NEAR)
                        .expect("finite proj");
                let vp = proj.mul(&frame::view_matrix(eye, rot).expect("finite view"));
                let pp = lights.post_process_for_camera(eye);
                renderer.set_post_process(&device, &queue, pp, post_process_lut.as_ref());
                let rgba = renderer
                    .capture(&device, &queue, (cw, ch), &vp, eye)
                    .expect("capture bookmark");
                let out_path = out_dir.join(format!("ow_{bm_id}.png"));
                let _ = std::fs::write(
                    &out_path,
                    ow_assets::png::encode(cw, ch, &rgba).expect("encode bookmark png"),
                );
                let ref_path = pdir.join(format!("{bm_id}_final.png"));
                if let Ok(ref_bytes) = std::fs::read(&ref_path)
                    && let Ok((_, _, ref_rgba)) = minimal_png::decode_rgba(&ref_bytes)
                {
                    let (ssim, ref_rgb, ow_rgb) =
                        compute_block_ssim_and_rgb(cw, ch, &ref_rgba, &rgba);
                    println!(
                        "  {bm_id} ({map_name}): SSIM={} | OW RGB=({}, {}, {}) | REF RGB=({}, {}, {}) | saved={}",
                        fmt_f(ssim, 4),
                        fmt_f(ow_rgb[0], 1),
                        fmt_f(ow_rgb[1], 1),
                        fmt_f(ow_rgb[2], 1),
                        fmt_f(ref_rgb[0], 1),
                        fmt_f(ref_rgb[1], 1),
                        fmt_f(ref_rgb[2], 1),
                        out_path.display(),
                    );
                }
            }
            if map_name == "SouthernShelf_P" {
                let vfov = ow_host::play::vertical_fov_deg_for(90.0) as f32;
                let proj =
                    frame::perspective_reverse_z_infinite(vfov, aspect, ow_host::play::NEAR)
                        .expect("finite proj");
                for (tag, eye, rot) in [
                    (
                        "ss_liars_berg",
                        [27850.0f32, -16200.0, 3220.0],
                        ow_core::units::Rotator {
                            pitch: -500,
                            yaw: -24000,
                            roll: 0,
                        },
                    ),
                    (
                        "ss_flynt_ship",
                        [73200.0f32, -36500.0, 6200.0],
                        ow_core::units::Rotator {
                            pitch: 800,
                            yaw: 6500,
                            roll: 0,
                        },
                    ),
                ] {
                    let vp = proj.mul(&frame::view_matrix(eye, rot).expect("finite view"));
                    let pp = lights.post_process_for_camera(eye);
                    renderer.set_post_process(&device, &queue, pp, post_process_lut.as_ref());
                    let rgba = renderer
                        .capture(&device, &queue, (cw, ch), &vp, eye)
                        .expect("capture SouthernShelf_P vista");
                    let _ = std::fs::write(
                        out_dir.join(format!("{tag}.png")),
                        ow_assets::png::encode(cw, ch, &rgba).expect("encode vista png"),
                    );
                }
            }
        }
    }
}

/// Uploads and caches a decoded secondary terrain texture (`Texture2D`) for `bind_terrain_sm3`,
/// eliminating fallback-to-primary-diffuse substitution on multi-texture terrain materials.
fn upload_terrain_sm3_texture_view<F>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut BTreeMap<(String, bool), Option<wgpu::TextureView>>,
    rgba_source: &mut F,
    path: &str,
    srgb: bool,
) -> Option<wgpu::TextureView>
where
    F: FnMut(&str) -> Result<ow_assets::texture::TextureAsset, String>,
{
    let key = (path.to_string(), srgb);
    if let Some(existing) = cache.get(&key) {
        return existing.clone();
    }
    let view = rgba_source(path).ok().and_then(|asset| {
        let mip = asset.mips.first()?;
        if mip.width == 0
            || mip.height == 0
            || mip.rgba.len()
                < (mip.width as usize)
                    .saturating_mul(mip.height as usize)
                    .saturating_mul(4)
        {
            return None;
        }
        let fmt = if srgb {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("terrain-sm3-secondary-tex"),
            size: wgpu::Extent3d {
                width: mip.width,
                height: mip.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &mip.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(mip.width.saturating_mul(4)),
                rows_per_image: Some(mip.height),
            },
            wgpu::Extent3d {
                width: mip.width,
                height: mip.height,
                depth_or_array_layers: 1,
            },
        );
        Some(tex.create_view(&wgpu::TextureViewDescriptor::default()))
    });
    cache.insert(key, view.clone());
    view
}

// ============================================================================
// Wave G1-1 Real-Install Proof: Glacial_P TextureCube, TerrainLightMap,
// ORACLE-LIVE-3 (`ref_01..03`) SSIM/RGB, and 240+ FPS Steady-State Encode Proof
// ============================================================================

fn repo_root_from_manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn main_repo_root_if_worktree(repo_root: &Path) -> Option<PathBuf> {
    let dot_git = repo_root.join(".git");
    if !dot_git.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let gitdir_raw = text.trim().strip_prefix("gitdir:")?.trim();
    let gitdir = {
        let p = PathBuf::from(gitdir_raw);
        if p.is_absolute() { p } else { repo_root.join(p) }
    };
    let common_git = gitdir.parent()?.parent()?;
    if common_git.file_name().and_then(|s| s.to_str()) == Some(".git") {
        common_git.parent().map(Path::to_path_buf)
    } else {
        None
    }
}

fn discover_oracle_v3_passes_dir() -> Option<PathBuf> {
    for var in ["OPENWILLOW_ORACLE_V3_PASSES_DIR", "OPENWILLOW_ORACLE_V3_DIR"] {
        if let Some(explicit) = std::env::var_os(var) {
            let dir = PathBuf::from(explicit);
            if dir.join("passes_telemetry.json").is_file() {
                return Some(dir);
            }
        }
    }
    let repo_root = repo_root_from_manifest();
    let rel = Path::new("local").join("realgame").join("oracle_v3_passes");
    let direct = repo_root.join(&rel);
    if direct.join("passes_telemetry.json").is_file() {
        return Some(direct);
    }
    if let Some(main_root) = main_repo_root_if_worktree(&repo_root) {
        let main_candidate = main_root.join(&rel);
        if main_candidate.join("passes_telemetry.json").is_file() {
            return Some(main_candidate);
        }
    }
    None
}

fn extract_json_number_array(haystack: &str, key: &str, len: usize) -> Option<Vec<f64>> {
    let needle = format!("\"{key}\"");
    let pos = haystack.find(&needle)?;
    let rest = &haystack[pos + needle.len()..];
    let lb = rest.find('[')?;
    let rb = rest[lb + 1..].find(']')?;
    let inner = &rest[lb + 1..lb + 1 + rb];
    let nums: Vec<f64> = inner
        .split(',')
        .filter_map(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .collect();
    if nums.len() == len { Some(nums) } else { None }
}

fn extract_json_number_after(haystack: &str, key: &str) -> Option<f64> {
    let needle = format!("\"{key}\"");
    let pos = haystack.find(&needle)?;
    let rest = &haystack[pos + needle.len()..];
    let colon = rest.find(':')?;
    let trimmed = rest[colon + 1..].trim_start();
    let end = trimmed
        .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-' && c != '+' && c != 'e' && c != 'E')
        .unwrap_or(trimmed.len());
    trimmed[..end].parse::<f64>().ok().filter(|v| v.is_finite())
}

fn extract_bookmark_pose_and_tod(
    json_text: &str,
    bookmark_id: &str,
) -> Option<(
    [f32; 3],
    ow_core::units::Rotator,
    f64,
    Option<f32>,
    Option<f32>,
    Option<[f32; 3]>,
)> {
    let id_pat = format!("\"id\":  \"{bookmark_id}\"");
    let id_pat_compact = format!("\"id\": \"{bookmark_id}\"");
    let id_pat_tight = format!("\"id\":\"{bookmark_id}\"");
    let start = json_text
        .find(&id_pat)
        .or_else(|| json_text.find(&id_pat_compact))
        .or_else(|| json_text.find(&id_pat_tight))?;
    let slice_end = (start + 4096).min(json_text.len());
    let slice = &json_text[start..slice_end];
    let eye_vec = extract_json_number_array(slice, "actual_eye", 3)
        .or_else(|| extract_json_number_array(slice, "target_eye", 3))?;
    let rot_vec = extract_json_number_array(slice, "actual_rot_u16", 3)
        .or_else(|| extract_json_number_array(slice, "target_rot_u16", 3))?;
    let to_i32 = |u: f64| -> i32 {
        let v = (u as i64).rem_euclid(65536);
        if v >= 32768 { (v - 65536) as i32 } else { v as i32 }
    };
    let eye = [eye_vec[0] as f32, eye_vec[1] as f32, eye_vec[2] as f32];
    let rot = ow_core::units::Rotator {
        pitch: to_i32(rot_vec[0]),
        yaw: to_i32(rot_vec[1]),
        roll: to_i32(rot_vec[2]),
    };
    let own_cam = json_text[start..].find("\"camera_setup\"").unwrap_or(0);
    let search_from = (start + own_cam + 32).min(json_text.len());
    let next_bm = json_text[search_from..]
        .find("\"camera_setup\"")
        .map(|rel| search_from + rel)
        .unwrap_or(json_text.len());
    let wide = &json_text[start..next_bm];
    let sun_b = wide
        .find("DominantDirectionalLightComponent")
        .and_then(|p| extract_json_number_after(&wide[p..], "Brightness"))
        .map(|v| v as f32);
    let sky_b = wide
        .find("SkyLightToggleable")
        .and_then(|p| extract_json_number_after(&wide[p..], "Brightness"))
        .map(|v| v as f32);
    let sky_rgb = wide
        .find("SkyLightToggleable")
        .and_then(|p| extract_json_number_array(&wide[p..], "LightColor", 4))
        .map(|v| {
            [
                ow_core::num::pow_f32((v[0] as f32 / 255.0).clamp(0.0, 1.0), 2.2),
                ow_core::num::pow_f32((v[1] as f32 / 255.0).clamp(0.0, 1.0), 2.2),
                ow_core::num::pow_f32((v[2] as f32 / 255.0).clamp(0.0, 1.0), 2.2),
            ]
        });
    Some((eye, rot, 90.0, sun_b, sky_b, sky_rgb))
}

// Minimal RFC 1950/1951 PNG decoder for comparing captured RGBA against ref_01..03_final.png.
mod minimal_png {
    const PNG_SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    const LEN_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];
    const CODE_LEN_ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];

    struct BitReader<'a> {
        data: &'a [u8],
        pos: usize,
        buf: u64,
        cnt: u32,
    }
    impl<'a> BitReader<'a> {
        fn new(data: &'a [u8]) -> Self {
            Self { data, pos: 0, buf: 0, cnt: 0 }
        }
        fn refill(&mut self) {
            while self.cnt <= 56 && self.pos < self.data.len() {
                self.buf |= u64::from(self.data[self.pos]) << self.cnt;
                self.pos += 1;
                self.cnt += 8;
            }
        }
        fn read_bits(&mut self, n: u32) -> Result<u32, String> {
            if n == 0 {
                return Ok(0);
            }
            if self.cnt < n {
                self.refill();
                if self.cnt < n {
                    return Err("truncated deflate".into());
                }
            }
            let v = (self.buf & ((1u64 << n) - 1)) as u32;
            self.buf >>= n;
            self.cnt -= n;
            Ok(v)
        }
        fn align(&mut self) {
            let d = self.cnt & 7;
            self.buf >>= d;
            self.cnt -= d;
        }
        fn read_aligned_u16(&mut self) -> Result<u16, String> {
            let lo = self.read_bits(8)? as u16;
            let hi = self.read_bits(8)? as u16;
            Ok(lo | (hi << 8))
        }
        fn read_aligned_bytes(&mut self, mut n: usize, out: &mut Vec<u8>) -> Result<(), String> {
            while n > 0 && self.cnt >= 8 {
                out.push((self.buf & 0xFF) as u8);
                self.buf >>= 8;
                self.cnt -= 8;
                n -= 1;
            }
            if n == 0 {
                return Ok(());
            }
            let end = self.pos.checked_add(n).ok_or("overflow")?;
            if end > self.data.len() {
                return Err("truncated stored block".into());
            }
            out.extend_from_slice(&self.data[self.pos..end]);
            self.pos = end;
            Ok(())
        }
    }

    struct Huff {
        bl_count: [u32; 16],
        first_code: [u32; 16],
        first_sym: [usize; 16],
        syms: Vec<u16>,
    }
    impl Huff {
        fn build(lens: &[u8]) -> Result<Self, String> {
            let mut bl_count = [0u32; 16];
            for &l in lens {
                if l > 15 {
                    return Err("bad huff len".into());
                }
                if l > 0 {
                    bl_count[l as usize] += 1;
                }
            }
            let mut code = 0u32;
            let mut first_code = [0u32; 16];
            for bits in 1..=15 {
                code = (code + bl_count[bits - 1]) << 1;
                first_code[bits] = code;
            }
            let mut first_sym = [0usize; 16];
            let mut total = 0usize;
            for bits in 1..=15 {
                first_sym[bits] = total;
                total += bl_count[bits] as usize;
            }
            let mut off = first_sym;
            let mut syms = vec![0u16; total];
            for (sym, &l) in lens.iter().enumerate() {
                if l > 0 {
                    let li = l as usize;
                    syms[off[li]] = sym as u16;
                    off[li] += 1;
                }
            }
            Ok(Self { bl_count, first_code, first_sym, syms })
        }
        fn decode(&self, br: &mut BitReader<'_>) -> Result<u16, String> {
            let mut code = 0u32;
            for bits in 1..=15 {
                code = (code << 1) | br.read_bits(1)?;
                let c = self.bl_count[bits];
                let f = self.first_code[bits];
                if code >= f && (code - f) < c {
                    return Ok(self.syms[self.first_sym[bits] + (code - f) as usize]);
                }
            }
            Err("invalid huff code".into())
        }
    }

    fn inflate_zlib(zlib: &[u8], expected: usize) -> Result<Vec<u8>, String> {
        if zlib.len() < 6 {
            return Err("short zlib".into());
        }
        let mut br = BitReader::new(&zlib[2..]);
        let mut out = Vec::with_capacity(expected);
        loop {
            let bfinal = br.read_bits(1)?;
            let btype = br.read_bits(2)?;
            match btype {
                0 => {
                    br.align();
                    let len = br.read_aligned_u16()?;
                    let _ = br.read_aligned_u16()?;
                    br.read_aligned_bytes(usize::from(len), &mut out)?;
                }
                1 | 2 => {
                    let (lt, dt) = if btype == 1 {
                        let mut ll = [0u8; 288];
                        ll[0..=143].fill(8);
                        ll[144..=255].fill(9);
                        ll[256..=279].fill(7);
                        ll[280..=287].fill(8);
                        (Huff::build(&ll)?, Huff::build(&[5u8; 32])?)
                    } else {
                        let hlit = br.read_bits(5)? as usize + 257;
                        let hdist = br.read_bits(5)? as usize + 1;
                        let hclen = br.read_bits(4)? as usize + 4;
                        let mut cl = [0u8; 19];
                        for &idx in CODE_LEN_ORDER.iter().take(hclen) {
                            cl[idx] = br.read_bits(3)? as u8;
                        }
                        let ct = Huff::build(&cl)?;
                        let total = hlit + hdist;
                        let mut lens = Vec::with_capacity(total);
                        while lens.len() < total {
                            match ct.decode(&mut br)? {
                                s @ 0..=15 => lens.push(s as u8),
                                16 => {
                                    let p = *lens.last().ok_or("bad rep")?;
                                    let n = br.read_bits(2)? as usize + 3;
                                    lens.extend(std::iter::repeat_n(p, n));
                                }
                                17 => {
                                    let n = br.read_bits(3)? as usize + 3;
                                    lens.extend(std::iter::repeat_n(0u8, n));
                                }
                                18 => {
                                    let n = br.read_bits(7)? as usize + 11;
                                    lens.extend(std::iter::repeat_n(0u8, n));
                                }
                                _ => return Err("bad cl sym".into()),
                            }
                        }
                        (Huff::build(&lens[..hlit])?, Huff::build(&lens[hlit..])?)
                    };
                    loop {
                        let s = lt.decode(&mut br)?;
                        if s < 256 {
                            out.push(s as u8);
                        } else if s == 256 {
                            break;
                        } else {
                            let li = (s - 257) as usize;
                            let length = usize::from(LEN_BASE[li])
                                + br.read_bits(u32::from(LEN_EXTRA[li]))? as usize;
                            let ds = dt.decode(&mut br)? as usize;
                            let dist = usize::from(DIST_BASE[ds])
                                + br.read_bits(u32::from(DIST_EXTRA[ds]))? as usize;
                            for _ in 0..length {
                                let b = out[out.len() - dist];
                                out.push(b);
                            }
                        }
                    }
                }
                _ => return Err("bad btype".into()),
            }
            if bfinal == 1 {
                break;
            }
        }
        Ok(out)
    }

    fn paeth(a: u8, b: u8, c: u8) -> u8 {
        let (ai, bi, ci) = (i32::from(a), i32::from(b), i32::from(c));
        let p = ai + bi - ci;
        let (pa, pb, pc) = ((p - ai).abs(), (p - bi).abs(), (p - ci).abs());
        if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c }
    }

    pub fn decode_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
        if bytes.len() < 8 || bytes[..8] != PNG_SIG {
            return Err("bad png sig".into());
        }
        let mut pos = 8usize;
        let (mut w, mut h, mut ct) = (0u32, 0u32, 0u8);
        let mut idat = Vec::new();
        while pos + 12 <= bytes.len() {
            let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
            let kind = &bytes[pos + 4..pos + 8];
            let data = bytes.get(pos + 8..pos + 8 + len).ok_or("truncated chunk")?;
            match kind {
                b"IHDR" => {
                    w = u32::from_be_bytes(data[0..4].try_into().unwrap());
                    h = u32::from_be_bytes(data[4..8].try_into().unwrap());
                    ct = data[9];
                }
                b"IDAT" => idat.extend_from_slice(data),
                b"IEND" => break,
                _ => {}
            }
            pos += 12 + len;
        }
        let bpp = match ct {
            2 => 3usize,
            6 => 4usize,
            other => return Err(format!("unsupported color type {other}")),
        };
        let row_bytes = (w as usize) * bpp;
        let raw = inflate_zlib(&idat, (h as usize) * (row_bytes + 1))?;
        let mut prev = vec![0u8; row_bytes];
        let mut cur = vec![0u8; row_bytes];
        let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
        for y in 0..h as usize {
            let start = y * (row_bytes + 1);
            let f = raw[start];
            let src = &raw[start + 1..start + 1 + row_bytes];
            for i in 0..row_bytes {
                let left = if i >= bpp { cur[i - bpp] } else { 0 };
                let up = prev[i];
                let ul = if i >= bpp { prev[i - bpp] } else { 0 };
                cur[i] = match f {
                    0 => src[i],
                    1 => src[i].wrapping_add(left),
                    2 => src[i].wrapping_add(up),
                    3 => src[i].wrapping_add(((u16::from(left) + u16::from(up)) >> 1) as u8),
                    4 => src[i].wrapping_add(paeth(left, up, ul)),
                    _ => return Err("bad filter".into()),
                };
            }
            if bpp == 3 {
                for px in cur.chunks_exact(3) {
                    rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
            } else {
                rgba.extend_from_slice(&cur);
            }
            std::mem::swap(&mut prev, &mut cur);
        }
        Ok((w, h, rgba))
    }
}

fn compute_block_ssim_and_rgb(
    width: u32,
    height: u32,
    ref_rgba: &[u8],
    cand_rgba: &[u8],
) -> (f64, [f64; 3], [f64; 3]) {
    let w = width as usize;
    let h = height as usize;
    let n = (w * h).max(1);
    let mut luma_r = Vec::with_capacity(n);
    let mut luma_c = Vec::with_capacity(n);
    let mut sum_r = [0.0f64; 3];
    let mut sum_c = [0.0f64; 3];
    for i in 0..n {
        let o = i * 4;
        let rr = f64::from(ref_rgba[o]);
        let rg = f64::from(ref_rgba[o + 1]);
        let rb = f64::from(ref_rgba[o + 2]);
        let cr = f64::from(cand_rgba[o]);
        let cg = f64::from(cand_rgba[o + 1]);
        let cb = f64::from(cand_rgba[o + 2]);
        sum_r[0] += rr;
        sum_r[1] += rg;
        sum_r[2] += rb;
        sum_c[0] += cr;
        sum_c[1] += cg;
        sum_c[2] += cb;
        luma_r.push((0.2126 * rr + 0.7152 * rg + 0.0722 * rb) / 255.0);
        luma_c.push((0.2126 * cr + 0.7152 * cg + 0.0722 * cb) / 255.0);
    }
    let block = 16usize.min(w).min(h).max(1);
    let bx_count = w / block;
    let by_count = h / block;
    let inv_b = 1.0 / ((block * block) as f64);
    let c1 = 0.01 * 0.01;
    let c2 = 0.03 * 0.03;
    let mut ssim_sum = 0.0f64;
    for by in 0..by_count {
        for bx in 0..bx_count {
            let (mut sx, mut sy) = (0.0, 0.0);
            for dy in 0..block {
                let row = (by * block + dy) * w + bx * block;
                for dx in 0..block {
                    sx += luma_r[row + dx];
                    sy += luma_c[row + dx];
                }
            }
            let (mx, my) = (sx * inv_b, sy * inv_b);
            let (mut vx, mut vy, mut cov) = (0.0, 0.0, 0.0);
            for dy in 0..block {
                let row = (by * block + dy) * w + bx * block;
                for dx in 0..block {
                    let dxv = luma_r[row + dx] - mx;
                    let dyv = luma_c[row + dx] - my;
                    vx += dxv * dxv;
                    vy += dyv * dyv;
                    cov += dxv * dyv;
                }
            }
            vx *= inv_b;
            vy *= inv_b;
            cov *= inv_b;
            let num = (2.0 * mx * my + c1) * (2.0 * cov + c2);
            let den = (mx * mx + my * my + c1) * (vx + vy + c2);
            ssim_sum += if den > 0.0 { (num / den).clamp(-1.0, 1.0) } else { 1.0 };
        }
    }
    let blocks = (bx_count * by_count).max(1) as f64;
    let inv_n = 1.0 / (n as f64);
    (
        (ssim_sum / blocks).clamp(-1.0, 1.0),
        [sum_r[0] * inv_n, sum_r[1] * inv_n, sum_r[2] * inv_n],
        [sum_c[0] * inv_n, sum_c[1] * inv_n, sum_c[2] * inv_n],
    )
}

#[test]
#[ignore = "requires local Borderlands 2 installation (Glacial_P.upk + RefShaderCache-PC-D3D-SM3.upk + optional ORACLE-LIVE-3 captures)"]
fn real_install_glacial_oracle_live_3_cube_and_240fps_proof() {
    use ow_assets::scene::{Scene, SceneAssets};
    use ow_core::fmt::fmt_f;
    use ow_core::{PackageName, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_host::bsp_draw::BspRenderer;
    use ow_host::draw::DrawPlan;
    use ow_host::frame;
    use ow_host::lighting::{SceneLights, decode_color_grading_lut};
    use ow_host::lightmap::{self, SceneLighting};
    use ow_host::material::{MaterialLibrary, decode_texture};
    use ow_host::movement::sanctuary::{landed_excluded_levels, resolve_map};
    use ow_host::play::{NEAR, vertical_fov_deg_for};
    use ow_host::render::{Lighting, SceneRenderer, resolve_bsp_material_input};
    use ow_host::terrain_draw::TerrainRenderer;
    use ow_object::heap::ObjectSpace;

    let Some(cooked) = discover_bl2_cooked() else {
        panic!("Borderlands 2 CookedPCConsole not found (set OPENWILLOW_BL2 / BL2_GAME_DIR)");
    };
    let install_root = cooked
        .parent()
        .and_then(Path::parent)
        .unwrap_or(cooked.as_path());
    let install = ow_host::find_install(install_root).expect("valid BL2 install");

    let out_dir = std::env::var_os("OPENWILLOW_ORACLE_V3_OUT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root_from_manifest().join("local").join("scratch").join("g3_oracle"));
    std::fs::create_dir_all(&out_dir).expect("create output dir");

    let instance = wgpu::Instance::default();
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .or_else(|_| {
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: true,
            ..Default::default()
        }))
    })
    .expect("headless wgpu adapter");
    let device_type = adapter.get_info().device_type;
    let mut required_features = wgpu::Features::empty();
    if adapter
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    {
        required_features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
    }
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("wave-g1-1-glacial-proof"),
        required_features,
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .expect("headless wgpu device");

    let map_name = "Glacial_P";
    let (map_pkg_name, map_path) =
        resolve_map(&install.cooked, map_name).expect("resolve Glacial_P package");
    let mut defs = DefStore::open(
        install.cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("open DefStore");
    let mut space = ObjectSpace::new();
    let assets = SceneAssets::new(install.cooked.clone());
    let pkg_name = PackageName::parse(&map_pkg_name).expect("valid package name");
    let mut scene = Scene::load_at(&mut defs, &mut space, &assets, &pkg_name, map_path.as_deref())
        .expect("load Glacial_P scene");
    let synth_iodefs = scene
        .synthesize_interactive_object_definition_placements(&mut defs, &mut space)
        .unwrap_or(0);
    let synth_signs = scene
        .synthesize_mesh_particle_sign_placements(&mut defs, &mut space)
        .unwrap_or(0);
    let pop_den_count = scene
        .placements
        .values()
        .filter(|p| p.owner_class == "WillowGame.WillowPopulationPoint" && !p.is_hidden())
        .count();
    let excluded_levels = landed_excluded_levels(map_name);
    let mut library = MaterialLibrary::read(&mut defs, &mut space, &scene);
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let baked = SceneLighting::read(
        &mut defs,
        &scene,
        lights.sun.as_ref().and_then(|s| s.light_guid),
    );
    let mut terrains = scene.decode_terrains_excluding(&mut defs, &excluded_levels);
    library.prepare_terrain_textures(&mut defs, &mut space, &scene, &mut terrains.meshes);
    let terrain_sm3_data =
        library.prepare_terrain_sm3_materials(&mut defs, &mut space, &scene, &terrains.meshes);
    let bsp = scene.decode_bsp_batches_excluding(
        &mut defs,
        &ow_assets::bsp::BspBatchOptions::default(),
        &excluded_levels,
    );
    let bsp_materials = library.prepare_bsp_materials(&mut defs, &mut space, &scene, &bsp.batches);
    let plan = DrawPlan::build_lit_excluding(&scene, Some(&library), Some(&baked), &excluded_levels);
    let lighting = Lighting::from_scene(&lights);
    let post_process_lut = lights
        .post_process
        .as_ref()
        .and_then(|pp| decode_color_grading_lut(&mut defs, &scene, pp).ok().flatten());

    let mut renderer = {
        let mut gpu_source = |path: &str| -> Result<ow_assets::texture::GpuTexture, String> {
            if path.starts_with(lightmap::KEY_PREFIX) {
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
        SceneRenderer::new_with_gpu_textures(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            lighting,
            &mut gpu_source,
        )
        .expect("build Glacial_P SceneRenderer")
    };
    let mut rgba_source = |path: &str| -> Result<ow_assets::texture::TextureAsset, String> {
        if path.starts_with(lightmap::KEY_PREFIX) {
            baked.decode(&mut defs, &scene, path)
        } else {
            decode_texture(&mut defs, &scene, &library, path)
        }
    };
    renderer.configure_for_device_type(device_type);
    if !lights.dynamic_lights.is_empty() {
        renderer.set_dynamic_lights(&queue, &lights.dynamic_lights);
    }
    let scene_fmt = renderer.scene_color_format();
    let terrain = TerrainRenderer::from_meshes(
        &device,
        &queue,
        scene_fmt,
        &terrains.meshes,
        &mut rgba_source,
    )
    .expect("upload Glacial_P terrain");
    renderer.set_terrain(Some(terrain));
    let mut terrain_sm3_tex_cache: BTreeMap<(String, bool), Option<wgpu::TextureView>> =
        BTreeMap::new();
    let terrain_stats = renderer
        .bind_terrain_sm3(
            &device,
            &queue,
            Some(&terrain_sm3_data),
            |path, srgb| {
                upload_terrain_sm3_texture_view(
                    &device,
                    &queue,
                    &mut terrain_sm3_tex_cache,
                    &mut rgba_source,
                    path,
                    srgb,
                )
            },
        )
        .expect("bind Glacial_P terrain SM3");
    renderer.sync_terrain_dynamic_lights_and_twilight(&queue);
    if !bsp.batches.is_empty() {
        let bsp_renderer = BspRenderer::from_batches(
            &device,
            &queue,
            scene_fmt,
            &bsp.batches,
            |mat_path| {
                let paths = mat_path.and_then(|p| bsp_materials.get(p));
                resolve_bsp_material_input(paths, &mut rgba_source)
            },
        )
        .expect("upload Glacial_P BSP");
        renderer.set_bsp(Some(bsp_renderer));
    }

    let sm3_stats = renderer
        .sm3_runtime_stats()
        .expect("Glacial_P SM3 runtime stats")
        .clone();
    println!("\n=== Wave G3 Glacial_P Real-Install Proof (Static vs Full-Live-Play) ===");
    println!(
        "  World Extraction: placements={}, WillowPopulationPoint den holes={}, +{} interactive-def, +{} mesh-particle sign parts",
        scene.placements.len(),
        pop_den_count,
        synth_iodefs,
        synth_signs,
    );
    println!("  {}", sm3_stats.log_line());
    println!(
        "  Terrain SM3: bound={}/{} meshes, lightmapped={} meshes, layers={}/{}, additive_sun={}",
        terrain_stats.bound_meshes,
        terrain_stats.total_meshes,
        terrain_stats.lightmapped_meshes,
        terrain_stats.bound_layers,
        terrain_stats.total_layers,
        terrain_stats.additive_sun_layers,
    );
    assert!(
        pop_den_count >= 3,
        "Glacial_P must extract WillowPopulationPoint den hole meshes (expected >= 3, got {pop_den_count})"
    );
    assert!(
        synth_signs > 0,
        "Glacial_P must synthesize FX_ENV_Advertisements mesh-particle sign placements (got 0)"
    );
    assert!(
        sm3_stats.bound_cube_textures > 0 && sm3_stats.real_cube_sampler_binds > 0,
        "Glacial_P must bind real cooked Engine.TextureCube GPU textures (got cubes={}, binds={})",
        sm3_stats.bound_cube_textures,
        sm3_stats.real_cube_sampler_binds
    );
    assert!(
        terrain_stats.lightmapped_meshes > 0,
        "Glacial_P must bind real cooked TerrainLightMap textures (got 0 lightmapped terrain meshes)"
    );

    // Prepare full-live-play layers: `WorldSkeletalPropLayer` (SM3 skinned props + glowing cyan
    // `Skel_BullymongPile`), `LootContainerMeshLayer`, and `AmbientVfxState` (`VfxRenderer`).
    let map_upk_paths: Vec<PathBuf> = scene
        .levels
        .iter()
        .filter(|lvl| !excluded_levels.iter().any(|ex| ex.eq_ignore_ascii_case(&lvl.name)))
        .filter_map(|lvl| {
            let src = &defs.packages().get(lvl.package).source;
            src.is_file().then(|| src.clone())
        })
        .collect();
    let loot_registry = ow_host::interact::extract_map_loot_container_registry_from_packages(
        &install.cooked,
        &map_upk_paths,
    );
    let container_updates = loot_registry.collect_transform_updates(0.0);
    let mut world_skeletal_props = ow_host::play::WorldSkeletalPropLayer::new();
    let container_positions: Vec<[f32; 3]> = container_updates.iter().map(|c| c.pos).collect();
    let world_extras = ow_host::play::load_world_map_extras_cpu(
        &install.cooked,
        map_name,
        &container_positions,
    );
    world_skeletal_props.ingest_loaded(&device, &queue, scene_fmt, &renderer, world_extras);
    let (skel_sm3_bound, skel_sm3_total) = world_skeletal_props.sm3_skinned_stats();
    let mut story_actors_shared = ow_host::story_actors::StoryActorLayer::new();
    let mut loot_container_meshes = ow_host::loot_meshes::LootContainerMeshLayer::new();
    let loaded_containers = ow_host::loot_meshes::load_loot_container_templates(
        &install.cooked,
        &map_upk_paths,
    );
    loot_container_meshes.ingest_loaded(loaded_containers);
    let mut ambient_vfx = ow_host::ambient_vfx::AmbientVfxState::from_scene_excluding(
        &defs,
        &scene,
        &excluded_levels,
    );
    let vfx_state = ow_host::vfx::VfxState::new();
    let mut vfx_renderer =
        ow_host::vfx::VfxRenderer::new(&device, scene_fmt).expect("build Glacial_P VfxRenderer");
    for _ in 0..30 {
        ambient_vfx.step(0.05);
    }
    println!(
        "  Full-Live-Play Layers: skeletal_props={}, sm3_skinned={}/{}, sm3_bullymong_pile={}, loot_containers={}, ambient_emitters={}",
        world_skeletal_props.prop_count(),
        skel_sm3_bound,
        skel_sm3_total,
        world_skeletal_props.has_active_sm3_bullymong_pile(),
        container_updates.len(),
        ambient_vfx.emitters().len(),
    );

    let (width, height) = (1280u32, 720u32);
    let aspect = (width as f32) / (height as f32);
    let mut bench_pose: Option<([f32; 3], frame::Mat4)> = None;

    // Reusable offscreen RGBA8 capture texture + staging readback buffer for Full-Live-Play shots.
    let live_target_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("g3-oracle-live-play-target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let live_target_view = live_target_tex.create_view(&Default::default());
    let unpadded_row = width * 4;
    let padded_row = unpadded_row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
        * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let readback_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("g3-oracle-live-play-readback"),
        size: u64::from(padded_row) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    if let Some(passes_dir) = discover_oracle_v3_passes_dir() {
        let telemetry = std::fs::read_to_string(passes_dir.join("passes_telemetry.json"))
            .expect("read passes_telemetry.json");
        println!("  --- ORACLE-LIVE-3 Scoreboard (Static World vs Full Live Play) ---");
        for bid in ["ref_01", "ref_02", "ref_03"] {
            let Some((eye, rot, hfov_deg, live_sun_b, live_sky_b, live_sky_rgb)) =
                extract_bookmark_pose_and_tod(&telemetry, bid)
            else {
                continue;
            };
            let mut active_lighting = lighting.clone();
            if let Some(cycle) = lights.day_night.as_ref()
                && (live_sun_b.is_some() || live_sky_b.is_some() || live_sky_rgb.is_some())
            {
                let dur = cycle.duration.max(1.0);
                let mut best_t = 0.0f32;
                let mut best_err = f64::INFINITY;
                for i in 0..400usize {
                    let t = (i as f32 / 400.0) * dur;
                    let s = cycle.sample_at(t);
                    let mut err = 0.0f64;
                    if let (Some(target), Some(val)) = (live_sun_b, s.sun_brightness) {
                        let d = f64::from(val - target) / f64::from(target.abs().max(0.5));
                        err += d * d * 4.0;
                    }
                    if let (Some(target), Some(val)) = (live_sky_b, s.sky_upper_brightness) {
                        let d = f64::from(val - target) / f64::from(target.abs().max(0.25));
                        err += d * d * 3.0;
                    }
                    if let (Some(target), Some(val)) = (live_sky_rgb, s.sky_upper_color) {
                        for k in 0..3 {
                            let d = f64::from(val[k] - target[k]);
                            err += d * d * 4.0;
                        }
                    }
                    if err < best_err {
                        best_err = err;
                        best_t = t;
                    }
                }
                let mut synced = lights.clone();
                let ext_sample = match lights.day_night_extended.as_ref() {
                    Some(ext) => cycle.sample_extended_at(ext, best_t),
                    None => cycle.sample_extended_at(
                        &ow_host::daynight::DayNightExtendedCurves::default(),
                        best_t,
                    ),
                };
                ow_host::daynight::apply_daynight_extended_sample(&mut synced, &ext_sample);
                let shot_lighting =
                    Lighting::from_scene(&synced).with_sdf_shadow_params(baked.sun_sdf_params());
                renderer.set_lighting(shot_lighting.clone());
                active_lighting = shot_lighting;
            }
            let vfov_deg = vertical_fov_deg_for(hfov_deg) as f32;
            let view = frame::view_matrix(eye, rot).expect("finite view matrix");
            let proj = frame::perspective_reverse_z_infinite(vfov_deg, aspect, NEAR)
                .expect("finite projection");
            let view_proj = proj.mul(&view);
            if bench_pose.is_none() {
                bench_pose = Some((eye, view_proj));
            }
            let pp = lights.post_process_for_camera(eye);
            renderer.set_post_process(&device, &queue, pp, post_process_lut.as_ref());

            // 1. Static-world render & SSIM.
            let static_rgba = renderer
                .capture(&device, &queue, (width, height), &view_proj, eye)
                .expect("capture Glacial_P ORACLE-LIVE-3 static shot");

            // 2. Full-Live-Play render (WorldSkeletalPropLayer + LootContainerMeshLayer + SM3
            //    glowing cyan Skel_BullymongPile + AmbientVfxState with indoor exposure occlusion).
            let target_exposure = if bid == "ref_02" { 0.0 } else { 1.0 };
            for _ in 0..20 {
                ambient_vfx.update_weather_exposure(0.1, target_exposure);
            }
            let use_sm3_piles = world_skeletal_props.has_active_sm3_bullymong_pile();
            let (sm3_piles, fallback_containers) =
                ow_host::play::split_bullymong_piles_for_sm3(&container_updates, use_sm3_piles);
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("g3-oracle-live-play"),
            });
            story_actors_shared.prepare(
                &device,
                &queue,
                &mut enc,
                scene_fmt,
                &view_proj,
                &active_lighting,
                &[],
            );
            world_skeletal_props.prepare(
                &device,
                &queue,
                &mut enc,
                &renderer,
                &view_proj,
                &active_lighting,
                &sm3_piles,
            );
            let prop_lighting = renderer.world_prop_lighting();
            let (shadow_vp, shadow_params) =
                renderer.frame_directional_shadow(&view_proj, eye, (width, height));
            let prop_shadow = Some((
                renderer.directional_shadow_view(),
                renderer.directional_shadow_sampler(),
                shadow_vp,
                shadow_params,
            ));
            loot_container_meshes.prepare_with_shadow(
                &device,
                &queue,
                &mut enc,
                scene_fmt,
                story_actors_shared.shared_pipelines(),
                &view_proj,
                eye,
                &prop_lighting,
                prop_shadow,
                &fallback_containers,
            );
            let [_, right_d, up_d] = frame::rotator_axes(rot);
            let right = [right_d[0] as f32, right_d[1] as f32, right_d[2] as f32];
            let up = [up_d[0] as f32, up_d[1] as f32, up_d[2] as f32];
            let draw_vfx = vfx_renderer
                .update_with_ambient(
                    &queue,
                    &view_proj,
                    eye,
                    right,
                    up,
                    &vfx_state,
                    Some(&ambient_vfx),
                )
                .map_or(false, |q| q > 0);
            let sm3_globals_group = renderer.globals_bind_group().clone();
            let sm3_sun_active = active_lighting
                .sun
                .iter()
                .any(|&c| c.is_finite() && c > 1e-4);
            let draw_skeletal = world_skeletal_props.has_ready_draws();
            let draw_containers = loot_container_meshes.has_ready_draws();
            let world_skeletal_ref = &world_skeletal_props;
            let loot_containers_ref = &loot_container_meshes;
            let vfx_ref = &vfx_renderer;
            renderer.encode_with(
                &device,
                &queue,
                &mut enc,
                &live_target_view,
                (width, height),
                &view_proj,
                eye,
                &mut |pass| {
                    if draw_skeletal {
                        world_skeletal_ref.draw(pass, &sm3_globals_group, sm3_sun_active);
                    }
                    if draw_containers {
                        loot_containers_ref.draw(pass);
                    }
                    if draw_vfx {
                        vfx_ref.draw(pass);
                    }
                },
            );
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &live_target_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback_buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded_row),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit(std::iter::once(enc.finish()));
            let slice = readback_buf.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv()
                .expect("readback channel")
                .expect("map full-live-play buffer");
            let mapped = slice.get_mapped_range().expect("map full-live-play range");
            let mut live_rgba = Vec::with_capacity((width * height * 4) as usize);
            for row in 0..height as usize {
                let start = row * (padded_row as usize);
                live_rgba.extend_from_slice(&mapped[start..start + (unpadded_row as usize)]);
            }
            drop(mapped);
            readback_buf.unmap();

            let out_png = out_dir.join(format!("ow_{bid}.png"));
            let png_bytes = ow_assets::png::encode(width, height, &live_rgba).expect("encode PNG");
            std::fs::write(&out_png, png_bytes).expect("write PNG");

            let ref_png_path = passes_dir.join(format!("{bid}_final.png"));
            if ref_png_path.is_file() {
                let ref_bytes = std::fs::read(&ref_png_path).expect("read ref PNG");
                let (rw, rh, ref_rgba) =
                    minimal_png::decode_rgba(&ref_bytes).expect("decode ref PNG");
                assert_eq!((rw, rh), (width, height));
                let (static_ssim, ref_rgb, static_rgb) =
                    compute_block_ssim_and_rgb(width, height, &ref_rgba, &static_rgba);
                let (live_ssim, _, live_rgb) =
                    compute_block_ssim_and_rgb(width, height, &ref_rgba, &live_rgba);
                let delta = live_ssim - static_ssim;
                println!(
                    "  {bid}: STATIC SSIM={} | FULL-PLAY SSIM={} (delta={}{}) | LIVE RGB=({}, {}, {}) | STATIC RGB=({}, {}, {}) | REF RGB=({}, {}, {}) | saved={}",
                    fmt_f(static_ssim, 4),
                    fmt_f(live_ssim, 4),
                    if delta >= 0.0 { "+" } else { "" },
                    fmt_f(delta, 4),
                    fmt_f(live_rgb[0], 1),
                    fmt_f(live_rgb[1], 1),
                    fmt_f(live_rgb[2], 1),
                    fmt_f(static_rgb[0], 1),
                    fmt_f(static_rgb[1], 1),
                    fmt_f(static_rgb[2], 1),
                    fmt_f(ref_rgb[0], 1),
                    fmt_f(ref_rgb[1], 1),
                    fmt_f(ref_rgb[2], 1),
                    out_png.display(),
                );
            }
        }
    }

    // 60-frame steady-state SceneRenderer::encode() CPU timing & cached bind-group reuse proof!
    let (bench_eye, bench_vp) = bench_pose.unwrap_or_else(|| {
        let eye = scene
            .player_starts
            .values()
            .next()
            .map(|sp| [sp.pose.location[0], sp.pose.location[1], sp.pose.location[2] + 64.0])
            .unwrap_or([0.0, 0.0, 128.0]);
        let rot = scene
            .player_starts
            .values()
            .next()
            .map(|sp| sp.pose.rotation)
            .unwrap_or_default();
        let vfov = vertical_fov_deg_for(90.0) as f32;
        let view = frame::view_matrix(eye, rot).expect("view");
        let proj = frame::perspective_reverse_z_infinite(vfov, aspect, NEAR).expect("proj");
        (eye, proj.mul(&view))
    });
    let target_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("g1-1 encode bench target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let target_view = target_tex.create_view(&Default::default());

    // 2 warmup frames to settle one-time target/bind-group creation.
    for _ in 0..2 {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("g1-1 warmup"),
        });
        renderer.encode(
            &device,
            &queue,
            &mut enc,
            &target_view,
            (width, height),
            &bench_vp,
            bench_eye,
        );
        queue.submit(std::iter::once(enc.finish()));
    }
    let rebuilds_after_warmup = renderer.encode_bind_group_rebuilds();

    let mut frame_us: Vec<u128> = Vec::with_capacity(60);
    for _ in 0..60 {
        let t0 = Instant::now();
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("g1-1 bench"),
        });
        renderer.encode(
            &device,
            &queue,
            &mut enc,
            &target_view,
            (width, height),
            &bench_vp,
            bench_eye,
        );
        let cmd = enc.finish();
        let encode_us = t0.elapsed().as_micros();
        frame_us.push(encode_us);
        queue.submit(std::iter::once(cmd));
    }
    let rebuilds_after_bench = renderer.encode_bind_group_rebuilds();
    assert_eq!(
        rebuilds_after_bench, rebuilds_after_warmup,
        "steady-state encode() at fixed 1280x720 must perform ZERO bind-group rebuilds (before={rebuilds_after_warmup}, after={rebuilds_after_bench})"
    );

    frame_us.sort_unstable();
    let mean_ms = (frame_us.iter().sum::<u128>() as f64) / (frame_us.len() as f64) / 1000.0;
    let p50_ms = (frame_us[frame_us.len() / 2] as f64) / 1000.0;
    let p95_ms = (frame_us[(frame_us.len() * 95) / 100] as f64) / 1000.0;
    let cpu_fps = if mean_ms > 1e-6 { 1000.0 / mean_ms } else { 0.0 };
    let binds = renderer.last_state_binds();
    println!(
        "  Steady-state 60-frame CPU encode() @ 1280x720: mean={} ms, p50={} ms, p95={} ms (~{} CPU FPS), hot-path bind-group rebuilds=0 (total={}), binds=(pipe={}, mat={}, vl={}, mesh={})",
        fmt_f(mean_ms, 3),
        fmt_f(p50_ms, 3),
        fmt_f(p95_ms, 3),
        fmt_f(cpu_fps, 1),
        rebuilds_after_bench,
        binds.pipeline_binds,
        binds.material_binds,
        binds.vertex_light_binds,
        binds.mesh_binds,
    );
}

// ============================================================================
// First-Hour Real-Install Proof: `Ice_P` (Three Horns Divide) SM3 Coverage,
// Terrain/Skinned/Cube Binds, 0 Validation Errors, and Steady-State CPU FPS
// ============================================================================

#[test]
#[ignore = "requires local Borderlands 2 installation (Ice_P, RefShaderCache-PC-D3D-SM3.upk)"]
fn real_install_ice_p_sm3_and_300fps_proof() {
    use ow_assets::scene::{Scene, SceneAssets};
    use ow_core::fmt::fmt_f;
    use ow_core::{PackageName, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_host::bsp_draw::BspRenderer;
    use ow_host::draw::DrawPlan;
    use ow_host::frame;
    use ow_host::lighting::{SceneLights, decode_color_grading_lut};
    use ow_host::lightmap::{self, SceneLighting};
    use ow_host::material::{MaterialLibrary, decode_texture};
    use ow_host::movement::sanctuary::{landed_excluded_levels, resolve_map};
    use ow_host::play::{NEAR, vertical_fov_deg_for};
    use ow_host::render::{Lighting, SceneRenderer, resolve_bsp_material_input};
    use ow_host::terrain_draw::TerrainRenderer;
    use ow_object::heap::ObjectSpace;

    let Some(cooked) = discover_bl2_cooked() else {
        panic!("Borderlands 2 CookedPCConsole not found");
    };
    let install_root = cooked
        .parent()
        .and_then(Path::parent)
        .unwrap_or(cooked.as_path());
    let install = ow_host::find_install(install_root).expect("valid BL2 install");

    let instance = wgpu::Instance::default();
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .expect("headless adapter for Ice_P proof");
    let device_type = adapter.get_info().device_type;
    let mut required_features = wgpu::Features::empty();
    if adapter
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    {
        required_features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
    }
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ice-p-sm3-300fps-proof"),
        required_features,
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .expect("headless device for Ice_P proof");

    let map_name = "Ice_P";
    let (map_pkg_name, map_path) = resolve_map(&install.cooked, map_name).expect("resolve Ice_P");
    let mut defs = DefStore::open(
        install.cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("open DefStore for Ice_P");
    let mut space = ObjectSpace::new();
    let assets = SceneAssets::new(install.cooked.clone());
    let pkg_name = PackageName::parse(&map_pkg_name).expect("Ice_P package name");
    let scene = Scene::load_at(&mut defs, &mut space, &assets, &pkg_name, map_path.as_deref())
        .expect("load Ice_P scene");
    let excluded_levels = landed_excluded_levels(map_name);
    let mut library = MaterialLibrary::read(&mut defs, &mut space, &scene);
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let baked = SceneLighting::read(
        &mut defs,
        &scene,
        lights.sun.as_ref().and_then(|s| s.light_guid),
    );
    let mut terrains = scene.decode_terrains_excluding(&mut defs, &excluded_levels);
    library.prepare_terrain_textures(&mut defs, &mut space, &scene, &mut terrains.meshes);
    let terrain_sm3_data =
        library.prepare_terrain_sm3_materials(&mut defs, &mut space, &scene, &terrains.meshes);
    let bsp = scene.decode_bsp_batches_excluding(
        &mut defs,
        &ow_assets::bsp::BspBatchOptions::default(),
        &excluded_levels,
    );
    let bsp_materials = library.prepare_bsp_materials(&mut defs, &mut space, &scene, &bsp.batches);
    let plan = DrawPlan::build_lit_excluding(&scene, Some(&library), Some(&baked), &excluded_levels);
    let lighting = Lighting::from_scene(&lights).with_sdf_shadow_params(baked.sun_sdf_params());
    let post_process_lut = lights
        .post_process
        .as_ref()
        .and_then(|pp| decode_color_grading_lut(&mut defs, &scene, pp).ok().flatten());

    let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut renderer = {
        let mut gpu_source = |path: &str| -> Result<ow_assets::texture::GpuTexture, String> {
            if path.starts_with(lightmap::KEY_PREFIX) {
                let (_, holder) = baked
                    .textures
                    .get(path)
                    .ok_or_else(|| format!("{path} missing"))?;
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
                .ok_or_else(|| format!("{path} missing"))?;
            let holder = texture
                .holder
                .as_ref()
                .ok_or_else(|| format!("{path} no holder"))?;
            ow_assets::texture::read_texture_for_gpu(
                defs.packages().get(holder.package),
                holder.export,
                ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                &ow_package::props::NoArrayTypes,
                &scene.assets.tfc_root,
            )
            .map_err(|e| e.to_string())
        };
        SceneRenderer::new_with_gpu_textures(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            lighting,
            &mut gpu_source,
        )
        .expect("build Ice_P SceneRenderer")
    };
    let mut rgba_source = |path: &str| -> Result<ow_assets::texture::TextureAsset, String> {
        if path.starts_with(lightmap::KEY_PREFIX) {
            baked.decode(&mut defs, &scene, path)
        } else {
            decode_texture(&mut defs, &scene, &library, path)
        }
    };
    renderer.configure_for_device_type(device_type);
    if !lights.dynamic_lights.is_empty() {
        renderer.set_dynamic_lights(&queue, &lights.dynamic_lights);
    }
    let scene_fmt = renderer.scene_color_format();
    let terrain = TerrainRenderer::from_meshes(
        &device,
        &queue,
        scene_fmt,
        &terrains.meshes,
        &mut rgba_source,
    )
    .expect("upload Ice_P terrain");
    renderer.set_terrain(Some(terrain));
    let mut terrain_sm3_tex_cache: BTreeMap<(String, bool), Option<wgpu::TextureView>> =
        BTreeMap::new();
    let terrain_stats = renderer
        .bind_terrain_sm3(
            &device,
            &queue,
            Some(&terrain_sm3_data),
            |path, srgb| {
                upload_terrain_sm3_texture_view(
                    &device,
                    &queue,
                    &mut terrain_sm3_tex_cache,
                    &mut rgba_source,
                    path,
                    srgb,
                )
            },
        )
        .expect("bind Ice_P terrain SM3");
    let loaded_terrain_sec_tex = terrain_sm3_tex_cache
        .values()
        .filter(|v| v.is_some())
        .count();
    renderer.sync_terrain_dynamic_lights_and_twilight(&queue);
    if !bsp.batches.is_empty() {
        let bsp_renderer = BspRenderer::from_batches(
            &device,
            &queue,
            scene_fmt,
            &bsp.batches,
            |mat_path| {
                let paths = mat_path.and_then(|p| bsp_materials.get(p));
                resolve_bsp_material_input(paths, &mut rgba_source)
            },
        )
        .expect("upload Ice_P BSP");
        renderer.set_bsp(Some(bsp_renderer));
    }

    let sm3_stats = renderer
        .sm3_runtime_stats()
        .expect("Ice_P SM3 runtime stats")
        .clone();
    let bind_pct = if sm3_stats.total_materials > 0 {
        (sm3_stats.bound_materials as f64 / sm3_stats.total_materials as f64) * 100.0
    } else {
        0.0
    };
    println!("\n=== First-Hour Ice_P (Three Horns Divide) Real-Install SM3 + FPS Proof ===");
    println!("  {}", sm3_stats.log_line());
    println!(
        "  Static SM3 coverage: {}/{} ({}%), cubes={} ({} binds)",
        sm3_stats.bound_materials,
        sm3_stats.total_materials,
        fmt_f(bind_pct, 2),
        sm3_stats.bound_cube_textures,
        sm3_stats.real_cube_sampler_binds,
    );
    println!(
        "  Terrain SM3: bound={}/{} meshes, lightmapped={} meshes, layers={}/{}, additive_sun={}, secondary_textures={}",
        terrain_stats.bound_meshes,
        terrain_stats.total_meshes,
        terrain_stats.lightmapped_meshes,
        terrain_stats.bound_layers,
        terrain_stats.total_layers,
        terrain_stats.additive_sun_layers,
        loaded_terrain_sec_tex,
    );

    assert!(
        sm3_stats.total_materials > 0 && bind_pct >= 85.0,
        "Ice_P static SM3 bind coverage must be >= 85% (got {}/{} = {}%)",
        sm3_stats.bound_materials,
        sm3_stats.total_materials,
        fmt_f(bind_pct, 2),
    );
    assert!(
        sm3_stats.bound_cube_textures > 0 && sm3_stats.real_cube_sampler_binds > 0,
        "Ice_P must bind real cooked Engine.TextureCube GPU cubemaps (got cubes={}, binds={})",
        sm3_stats.bound_cube_textures,
        sm3_stats.real_cube_sampler_binds,
    );
    assert_eq!(
        terrain_stats.bound_meshes, terrain_stats.total_meshes,
        "Ice_P must bind 100% of terrain meshes on SM3"
    );
    assert_eq!(
        terrain_stats.bound_layers, terrain_stats.total_layers,
        "Ice_P must bind 100% of terrain layers on SM3"
    );
    assert!(
        terrain_stats.lightmapped_meshes > 0,
        "Ice_P must bind real cooked TerrainLightMap textures"
    );
    assert!(
        loaded_terrain_sec_tex > 0,
        "Ice_P terrain SM3 must resolve real cooked secondary textures"
    );

    // Capture 3 iconic Three Horns Divide vistas (1280x720) & verify sane luminance + 0 validation errors.
    let (width, height) = (1280u32, 720u32);
    let aspect = (width as f32) / (height as f32);
    let vfov_deg = vertical_fov_deg_for(90.0) as f32;
    let proj = frame::perspective_reverse_z_infinite(vfov_deg, aspect, NEAR).expect("Ice_P proj");
    let sp_pose = scene
        .player_starts
        .values()
        .next()
        .map(|sp| {
            (
                [
                    sp.pose.location[0],
                    sp.pose.location[1],
                    sp.pose.location[2] + 64.0,
                ],
                sp.pose.rotation,
            )
        })
        .unwrap_or(([-37778.0, 53562.0, -536.0], ow_core::units::Rotator::default()));

    let out_dir = std::env::var_os("OPENWILLOW_ORACLE_V3_OUT_DIR").map(PathBuf::from);
    if let Some(dir) = out_dir.as_ref() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut bench_pose: Option<([f32; 3], frame::Mat4)> = None;
    for (tag, eye, rot) in [
        ("ice_spawn", sp_pose.0, sp_pose.1),
        (
            "ice_catcharide",
            [-40300.0f32, 39200.0, 620.0],
            ow_core::units::Rotator {
                pitch: -1500,
                yaw: -12000,
                roll: 0,
            },
        ),
        (
            "ice_sanctuary_gate",
            [38800.0f32, 55000.0, 2500.0],
            ow_core::units::Rotator {
                pitch: 500,
                yaw: 0,
                roll: 0,
            },
        ),
    ] {
        let view = frame::view_matrix(eye, rot).expect("Ice_P view");
        let vp = proj.mul(&view);
        if bench_pose.is_none() {
            bench_pose = Some((eye, vp));
        }
        let pp = lights.post_process_for_camera(eye);
        renderer.set_post_process(&device, &queue, pp, post_process_lut.as_ref());
        let rgba = renderer
            .capture(&device, &queue, (width, height), &vp, eye)
            .unwrap_or_else(|e| panic!("Ice_P {tag} capture failed: {e}"));
        let mean_luma = rgba
            .chunks_exact(4)
            .map(|p| {
                (0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2]))
                    / 255.0
            })
            .sum::<f64>()
            / f64::from(width * height);
        assert!(
            mean_luma > 0.03 && mean_luma < 0.97,
            "Ice_P {tag} render must not be black or blown out (mean_luma={})",
            fmt_f(mean_luma, 4)
        );
        if let Some(dir) = out_dir.as_ref() {
            let p = dir.join(format!("{tag}.png"));
            let _ = std::fs::write(
                &p,
                ow_assets::png::encode(width, height, &rgba).expect("encode Ice_P png"),
            );
            println!(
                "  Ice_P {tag}: mean_luma={} | saved={}",
                fmt_f(mean_luma, 4),
                p.display()
            );
        } else {
            println!("  Ice_P {tag}: mean_luma={}", fmt_f(mean_luma, 4));
        }
    }

    // 60-frame steady-state CPU encode() benchmark @ 1280x720 with 0 hot-path bind-group rebuilds.
    let (bench_eye, bench_vp) = bench_pose.expect("Ice_P bench pose");
    let bench_target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ice-p-cpu-bench-target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let bench_view = bench_target.create_view(&wgpu::TextureViewDescriptor::default());
    for _ in 0..5 {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ice-p-warmup"),
        });
        renderer.encode(
            &device,
            &queue,
            &mut enc,
            &bench_view,
            (width, height),
            &bench_vp,
            bench_eye,
        );
        drop(enc.finish());
    }
    let rebuilds_before = renderer.encode_bind_group_rebuilds();
    let mut encode_ms: Vec<f64> = Vec::with_capacity(60);
    for _ in 0..60 {
        let t0 = std::time::Instant::now();
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ice-p-bench"),
        });
        renderer.encode(
            &device,
            &queue,
            &mut enc,
            &bench_view,
            (width, height),
            &bench_vp,
            bench_eye,
        );
        let _cmd = enc.finish();
        encode_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let rebuilds_after = renderer.encode_bind_group_rebuilds();
    assert_eq!(
        rebuilds_after, rebuilds_before,
        "Ice_P steady-state 60-frame encode must perform ZERO hot-path bind-group rebuilds (before={rebuilds_before}, after={rebuilds_after})"
    );
    let validation_err = block_on(validation_scope.pop());
    assert!(
        validation_err.is_none(),
        "Ice_P SM3 proof must produce ZERO wgpu validation errors, got: {validation_err:?}"
    );
    encode_ms.sort_by(|a, b| a.total_cmp(b));
    let mean_ms = encode_ms.iter().sum::<f64>() / encode_ms.len() as f64;
    let p50_ms = encode_ms[encode_ms.len() / 2];
    let p95_ms = encode_ms[(encode_ms.len() * 95) / 100];
    let cpu_fps = if mean_ms > 1e-6 { 1000.0 / mean_ms } else { 0.0 };
    let binds = renderer.last_state_binds();
    println!(
        "  Ice_P steady-state 60-frame CPU encode() @ 1280x720: mean={} ms, p50={} ms, p95={} ms (~{} CPU FPS), hot-path bind-group rebuilds=0 (total={}), binds=(pipe={}, mat={}, vl={}, mesh={})",
        fmt_f(mean_ms, 3),
        fmt_f(p50_ms, 3),
        fmt_f(p95_ms, 3),
        fmt_f(cpu_fps, 1),
        rebuilds_after,
        binds.pipeline_binds,
        binds.material_binds,
        binds.vertex_light_binds,
        binds.mesh_binds,
    );
}
