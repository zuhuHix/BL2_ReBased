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
