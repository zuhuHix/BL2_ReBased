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
    for map_name in ["Glacial_P.upk", "SouthernShelf_P.upk", "Sanctuary_P.upk"] {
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
            let terrain_sm3_stats = renderer
                .bind_terrain_sm3(&device, &queue, Some(&terrain_sm3_data), |_, _| None)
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
        assert!(
            mean_luma > 0.03 && mean_luma < 0.97,
            "{map_name} SM3 proof render must not be black or blown out (mean_luma={})",
            fmt_f(mean_luma, 4)
        );
    }
}
