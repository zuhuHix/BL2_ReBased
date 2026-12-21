//! End-to-end synthetic tests for Phase 4C: Clean Modding SDK (`ow_host::mod_sdk`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Uses invented synthetic files only (`AGENTS.md`
//! Rule 9); zero Gearbox payloads or game-derived strings.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ow_host::mod_sdk::{
    EnemyBalanceOverlay, MAX_CYLINDER_HALF_HEIGHT_UU, MAX_DIR_SCAN_ENTRIES, MAX_ENEMY_HP_MULT,
    MAX_ENEMY_SPEED_UU_S, MAX_MANIFEST_BYTES, MAX_MOD_DIRS, MAX_MOD_ENTRIES_PER_MOD,
    MAX_MODS_PER_DIR, MAX_SHADER_BYTES, MAX_TOTAL_SHADER_BYTES_PER_MOD, MAX_WEAPON_DAMAGE,
    MAX_WEAPON_DAMAGE_MULT, MAX_WEAPON_FIRE_RATE_RPS, MAX_WEAPON_MAG_SIZE, MAX_WEAPON_RELOAD_SECS,
    MIN_CYLINDER_RADIUS_UU, ModMediaKind, ModRegistry, ModSdkError, ModShaderKind, ModShaderStage,
    WeaponBalanceOverlay,
};
use ow_host::{Install, REQUIRED_PACKAGES};

static E2E_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// RAII temp-directory guard so scratch folders never leak even if an assertion panics.
struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let seq = E2E_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ow-mod-sdk-e2e-{}-{}-{}",
            std::process::id(),
            label,
            seq
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

const VALID_MATERIAL_WGSL_A: &str = r#"
@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(uv.x, uv.y, 0.25, 1.0);
}
"#;

const VALID_MATERIAL_WGSL_B: &str = r#"
@fragment
fn fs_override(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(1.0 - uv.x, 0.5, uv.y, 1.0);
}
"#;

const VALID_VFX_WGSL: &str = r#"
@compute @workgroup_size(64)
fn cs_particles(@builtin(global_invocation_id) gid: vec3<u32>) {
    let _idx = gid.x;
}
"#;

#[test]
fn deterministic_load_order_precedence_maps_loading_cards_shaders_media_and_balance() {
    let root = TempDirGuard::new("precedence");
    let mods_root = root.path().join("mods");
    let install_root = root.path().join("base_bl2");
    let cooked = install_root.join("WillowGame").join("CookedPCConsole");
    fs::create_dir_all(&cooked).unwrap();
    for pkg in REQUIRED_PACKAGES {
        fs::write(cooked.join(pkg), b"").unwrap();
    }
    let install = Install {
        root: install_root,
        cooked,
    };

    // Mod 1: load_order 10, id "alpha_base"
    let mod_a = mods_root.join("alpha_base");
    write_file(&mod_a.join("maps/CustomArena_P.upk"), b"SYNTH_UPK_V1");
    write_file(&mod_a.join("cards/arena.png"), b"SYNTH_PNG_V1");
    write_file(&mod_a.join("shaders/ice_mat.wgsl"), VALID_MATERIAL_WGSL_A.as_bytes());
    write_file(&mod_a.join("vfx/nova.wgsl"), VALID_VFX_WGSL.as_bytes());
    write_file(&mod_a.join("media/intro.mp4"), b"SYNTH_MP4_V1");
    write_file(&mod_a.join("media/theme.ogg"), b"SYNTH_OGG_V1");
    write_file(
        &mod_a.join("balance/tuned.json"),
        br#"{
            "enemies": {
                "SynthRaider": {
                    "display_name": "Base Raider",
                    "hp_multiplier": 1.5,
                    "max_speed_uu_s": 500.0,
                    "cylinder_radius_uu": 38.0,
                    "cylinder_half_height_uu": 84.0
                }
            },
            "weapons": {
                "SynthRepeater": {
                    "damage": 45.0,
                    "fire_rate_rps": 6.5,
                    "magazine_size": 18,
                    "reload_seconds": 1.6
                }
            }
        }"#,
    );
    write_file(
        &mod_a.join("mod.json"),
        br#"{
            "schema_version": 1,
            "id": "alpha_base",
            "name": "Alpha Base Pack",
            "version": "1.0.0",
            "load_order": 10,
            "maps": [
                {
                    "map_id": "CustomArena_P",
                    "title": "Custom Arena V1",
                    "package": "maps/CustomArena_P.upk",
                    "loading_image": "cards/arena.png",
                    "tips": ["Tip from alpha"]
                }
            ],
            "shaders": [
                {
                    "target_material": "M_IceFloor",
                    "kind": "material",
                    "wgsl": "shaders/ice_mat.wgsl"
                }
            ],
            "vfx": [
                {
                    "vfx_id": "VFX_NovaBurst",
                    "wgsl": "vfx/nova.wgsl"
                }
            ],
            "media": [
                { "cue": "MegaIntro", "path": "media/intro.mp4" },
                { "cue": "ArenaTheme", "path": "media/theme.ogg" }
            ],
            "balance": ["balance/tuned.json"]
        }"#,
    );

    // Mod 2: same load_order 10, id "zeta_tiebreak" -> lexicographically AFTER "alpha_base"
    let mod_z = mods_root.join("zeta_tiebreak");
    write_file(&mod_z.join("shaders/ice_override.wgsl"), VALID_MATERIAL_WGSL_B.as_bytes());
    write_file(&mod_z.join("media/intro_hd.webm"), b"SYNTH_WEBM_V2");
    write_file(
        &mod_z.join("mod.json"),
        br#"{
            "schema_version": 1,
            "id": "zeta_tiebreak",
            "name": "Zeta Override",
            "version": "1.1.0",
            "load_order": 10,
            "shaders": [
                {
                    "target_material": "m_icefloor",
                    "kind": "material",
                    "wgsl": "shaders/ice_override.wgsl"
                }
            ],
            "media": [
                { "cue": "megaintro", "path": "media/intro_hd.webm" }
            ],
            "balance": {
                "enemies": {
                    "synthraider": {
                        "hp_multiplier": 3.0
                    }
                }
            }
        }"#,
    );

    // Mod 3: load_order -5 -> loads FIRST despite directory name "zz_early"
    let mod_early = mods_root.join("zz_early");
    write_file(&mod_early.join("cards/early_card.jpg"), b"SYNTH_JPG_EARLY");
    write_file(
        &mod_early.join("mod.json"),
        br#"{
            "schema_version": 1,
            "id": "zz_early",
            "name": "Early Load Pack",
            "version": "0.1.0",
            "load_order": -5,
            "loading_cards": [
                {
                    "map_id": "CustomArena_P",
                    "image": "cards/early_card.jpg",
                    "title": "Early Title",
                    "tips": ["Early tip"]
                }
            ]
        }"#,
    );

    let registry = ModRegistry::discover_for_install(&install, &[mods_root.clone()])
        .expect("discover_for_install must succeed");

    // Verify deterministic order: zz_early (-5), alpha_base (10), zeta_tiebreak (10)
    let ids: Vec<&str> = registry
        .mods()
        .iter()
        .map(|m| m.manifest.id.as_str())
        .collect();
    assert_eq!(ids, vec!["zz_early", "alpha_base", "zeta_tiebreak"]);

    // Custom map & loading card resolution (alpha_base overrode zz_early's loading card!)
    let map = registry.resolve_map("customarena_p").expect("custom map");
    assert_eq!(map.title, "Custom Arena V1");
    assert_eq!(map.source_mod_id, "alpha_base");
    assert!(map.package_path.ends_with("CustomArena_P.upk"));
    let card = registry
        .resolve_loading_card("CUSTOMARENA_P")
        .expect("loading card");
    assert_eq!(card.source_mod_id, "alpha_base");
    assert!(card.image_path.ends_with("arena.png"));
    assert_eq!(card.tips, vec!["Tip from alpha".to_string()]);

    // Shader override precedence: zeta_tiebreak won over alpha_base on M_IceFloor
    let mat_shader = registry
        .resolve_material_shader("M_IceFloor")
        .expect("material shader");
    assert_eq!(mat_shader.source_mod_id, "zeta_tiebreak");
    assert_eq!(mat_shader.kind, ModShaderKind::Material);
    assert_eq!(
        mat_shader.entry_points,
        vec![("fs_override".to_string(), ModShaderStage::Fragment)]
    );

    // VFX compute shader validated by Naga
    let vfx = registry
        .resolve_vfx_shader("vfx_novaburst")
        .expect("vfx shader");
    assert_eq!(vfx.kind, ModShaderKind::Vfx);
    assert_eq!(
        vfx.entry_points,
        vec![("cs_particles".to_string(), ModShaderStage::Compute)]
    );

    // Open media overrides: zeta_tiebreak overrode MegaIntro with .webm; ArenaTheme .ogg preserved
    let intro = registry.resolve_media("MegaIntro").expect("intro media");
    assert_eq!(intro.source_mod_id, "zeta_tiebreak");
    assert_eq!(intro.kind, ModMediaKind::Video);
    assert_eq!(intro.extension, "webm");
    let theme = registry.resolve_media("arenatheme").expect("audio media");
    assert_eq!(theme.kind, ModMediaKind::Audio);
    assert_eq!(theme.extension, "ogg");

    // Balance overlay merge: zeta_tiebreak updated hp_multiplier=3.0 while preserving alpha_base speed/cylinder!
    let raider = registry
        .resolve_enemy_balance("SynthRaider")
        .expect("enemy balance");
    assert_eq!(raider.hp_multiplier, Some(3.0));
    assert_eq!(raider.max_speed_uu_s, Some(500.0));
    assert_eq!(raider.cylinder_radius_uu, Some(38.0));
    assert_eq!(raider.source_mod_id, "zeta_tiebreak");

    let weapon = registry
        .resolve_weapon_balance("synthrepeater")
        .expect("weapon balance");
    assert_eq!(weapon.damage, Some(45.0));
    assert_eq!(weapon.fire_rate_rps, Some(6.5));
    assert_eq!(weapon.magazine_size, Some(18));
}

#[test]
fn rejects_path_traversal_windows_hazards_ads_unc_device_names_and_symlink_escapes() {
    let root = TempDirGuard::new("traversal");
    let outside_secret = root.path().join("secret.upk");
    write_file(&outside_secret, b"OUTSIDE_SECRET");

    let cases: [(&str, &str); 14] = [
        ("parent_dotdot", "../secret.upk"),
        ("nested_dotdot", "maps/../../secret.upk"),
        ("absolute_unix", "/etc/secret.upk"),
        ("nul_byte", "maps/bad\\u0000.upk"),
        ("unc_path", "\\\\\\\\server\\\\share\\\\evil.upk"),
        ("drive_abs", "C:\\\\Windows\\\\evil.upk"),
        ("drive_rel", "C:evil.upk"),
        ("ads_stream", "maps/foo.upk:hidden"),
        ("trailing_dot", "maps/foo.upk."),
        ("trailing_space", "maps/foo.upk "),
        ("dotdot_space", ".. /secret.upk"),
        ("reserved_nul", "NUL.upk"),
        ("reserved_con", "maps/con.upk"),
        ("reserved_com1", "maps/COM1.upk"),
    ];

    for (name, bad_path) in cases {
        let mod_dir = root.path().join(format!("mod_{name}"));
        // Also place a benign file inside mod_dir so rejections are proven to be path-rule hits, not missing-file errors.
        write_file(&mod_dir.join("maps/foo.upk"), b"SYNTH_UPK");
        let manifest = format!(
            r#"{{
                "schema_version": 1,
                "id": "mod_{name}",
                "name": "Bad Path Mod",
                "version": "1.0.0",
                "maps": [{{ "map_id": "Evil_P", "package": "{bad_path}" }}]
            }}"#
        );
        write_file(&mod_dir.join("mod.json"), manifest.as_bytes());
        let err = ModRegistry::discover(&[mod_dir]).unwrap_err();
        assert!(
            matches!(err, ModSdkError::InvalidAssetPath { .. }),
            "case {name} ({bad_path}) must fail with InvalidAssetPath, got {err:?}"
        );
    }

    // Reserved Windows device names on shader/balance paths too (`NUL.wgsl`, `CON.json`, `LPT9.wgsl`)
    let dev_shader_mod = root.path().join("mod_nul_wgsl");
    write_file(
        &dev_shader_mod.join("mod.json"),
        br#"{
            "schema_version": 1,
            "id": "mod_nul_wgsl",
            "name": "Reserved WGSL",
            "version": "1.0.0",
            "shaders": [{ "target_material": "M_Nul", "wgsl": "shaders/NUL.wgsl" }]
        }"#,
    );
    assert!(matches!(
        ModRegistry::discover(&[dev_shader_mod]),
        Err(ModSdkError::InvalidAssetPath { .. })
    ));

    let dev_bal_mod = root.path().join("mod_con_json");
    write_file(
        &dev_bal_mod.join("mod.json"),
        br#"{
            "schema_version": 1,
            "id": "mod_con_json",
            "name": "Reserved JSON",
            "version": "1.0.0",
            "balance": ["CON.json"]
        }"#,
    );
    assert!(matches!(
        ModRegistry::discover(&[dev_bal_mod]),
        Err(ModSdkError::InvalidAssetPath { .. })
    ));

    // Symlink escape test (create a file symlink pointing outside mod root when OS permits).
    let sym_mod = root.path().join("mod_symlink");
    fs::create_dir_all(sym_mod.join("maps")).unwrap();
    let link_path = sym_mod.join("maps/escaped.upk");
    let symlink_created = {
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(&outside_secret, &link_path).is_ok()
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside_secret, &link_path).is_ok()
        }
    };
    if symlink_created {
        write_file(
            &sym_mod.join("mod.json"),
            br#"{
                "schema_version": 1,
                "id": "mod_symlink",
                "name": "Symlink Escape",
                "version": "1.0.0",
                "maps": [{ "map_id": "Sym_P", "package": "maps/escaped.upk" }]
            }"#,
        );
        let err = ModRegistry::discover(&[sym_mod]).unwrap_err();
        assert!(
            matches!(err, ModSdkError::InvalidAssetPath { .. }),
            "symlink escaping mod root must fail with InvalidAssetPath, got {err:?}"
        );
    }
}

#[test]
fn enforces_manifest_shader_dir_scan_and_entry_caps() {
    let root = TempDirGuard::new("caps");

    // 1. Oversized manifest (> MAX_MANIFEST_BYTES)
    let big_manifest_mod = root.path().join("oversized_manifest");
    let padding = "a".repeat(MAX_MANIFEST_BYTES + 64);
    let oversized_json = format!(
        r#"{{"schema_version":1,"id":"big","name":"Big","version":"1","description":"{padding}"}}"#
    );
    write_file(&big_manifest_mod.join("mod.json"), oversized_json.as_bytes());
    let err = ModRegistry::discover(&[big_manifest_mod]).unwrap_err();
    assert!(matches!(err, ModSdkError::FileTooLarge { .. }), "got {err:?}");

    // 2. Oversized single WGSL shader (> MAX_SHADER_BYTES)
    let big_shader_mod = root.path().join("oversized_shader");
    let mut big_wgsl = String::with_capacity(MAX_SHADER_BYTES + 128);
    big_wgsl.push_str("// ");
    big_wgsl.push_str(&"x".repeat(MAX_SHADER_BYTES + 32));
    big_wgsl.push('\n');
    big_wgsl.push_str(VALID_MATERIAL_WGSL_A);
    write_file(&big_shader_mod.join("shaders/huge.wgsl"), big_wgsl.as_bytes());
    write_file(
        &big_shader_mod.join("mod.json"),
        br#"{
            "schema_version": 1,
            "id": "big_shader",
            "name": "Huge Shader",
            "version": "1.0.0",
            "shaders": [{ "target_material": "M_Big", "wgsl": "shaders/huge.wgsl" }]
        }"#,
    );
    let err = ModRegistry::discover(&[big_shader_mod]).unwrap_err();
    assert!(matches!(err, ModSdkError::FileTooLarge { .. }), "got {err:?}");

    // 3. > MAX_MODS_PER_DIR mods inside one --mod-dir root (fails fast)
    let crowded = root.path().join("crowded_dir");
    for i in 0..=MAX_MODS_PER_DIR {
        let m = crowded.join(format!("mod_{i:03}"));
        let manifest = format!(
            r#"{{"schema_version":1,"id":"m_{i:03}","name":"M{i}","version":"1.0.0"}}"#
        );
        write_file(&m.join("mod.json"), manifest.as_bytes());
    }
    let err = ModRegistry::discover(&[crowded]).unwrap_err();
    assert!(
        matches!(
            err,
            ModSdkError::TooManyModsInDir {
                limit: MAX_MODS_PER_DIR,
                ..
            }
        ),
        "got {err:?}"
    );

    // 4. > MAX_DIR_SCAN_ENTRIES junk entries in one --mod-dir root (fails fast)
    let noisy = root.path().join("noisy_dir");
    fs::create_dir_all(&noisy).unwrap();
    for i in 0..=MAX_DIR_SCAN_ENTRIES {
        fs::write(noisy.join(format!("junk_{i:04}.txt")), b"").unwrap();
    }
    let err = ModRegistry::discover(&[noisy]).unwrap_err();
    assert!(
        matches!(
            err,
            ModSdkError::TooManyDirEntries {
                limit: MAX_DIR_SCAN_ENTRIES,
                ..
            }
        ),
        "got {err:?}"
    );

    // 5. > MAX_MOD_DIRS roots
    let too_many_dirs: Vec<PathBuf> = (0..=MAX_MOD_DIRS)
        .map(|i| root.path().join(format!("dir_{i}")))
        .collect();
    let err = ModRegistry::discover(&too_many_dirs).unwrap_err();
    assert!(
        matches!(
            err,
            ModSdkError::TooManyModDirs {
                limit: MAX_MOD_DIRS,
                ..
            }
        ),
        "got {err:?}"
    );

    // 6. > MAX_MOD_ENTRIES_PER_MOD entries in one mod
    let bloated = root.path().join("bloated_mod");
    let mut media_entries = Vec::new();
    for i in 0..=MAX_MOD_ENTRIES_PER_MOD {
        media_entries.push(format!(r#"{{"cue":"cue_{i}","path":"a.ogg"}}"#));
    }
    write_file(&bloated.join("a.ogg"), b"SYNTH_OGG");
    let bloated_manifest = format!(
        r#"{{"schema_version":1,"id":"bloated","name":"Bloated","version":"1.0.0","media":[{}]}}"#,
        media_entries.join(",")
    );
    write_file(&bloated.join("mod.json"), bloated_manifest.as_bytes());
    let err = ModRegistry::discover(&[bloated]).unwrap_err();
    assert!(
        matches!(
            err,
            ModSdkError::TooManyEntriesInMod {
                limit: MAX_MOD_ENTRIES_PER_MOD,
                ..
            }
        ),
        "got {err:?}"
    );
}

#[test]
fn shader_dedup_shares_arc_and_cumulative_byte_budget_caps_distinct_shaders() {
    let root = TempDirGuard::new("shader-budget");

    // Helper: generate a valid ~450 KiB WGSL shader (well under MAX_SHADER_BYTES = 512 KiB).
    let make_padded_wgsl = |tag: usize| -> String {
        let mut s = String::with_capacity(460 * 1024);
        s.push_str("// ");
        s.push_str(&format!("shader_{tag}_"));
        s.push_str(&"p".repeat(450 * 1024));
        s.push('\n');
        s.push_str(VALID_MATERIAL_WGSL_A);
        s
    };

    // 1. Reusing ONE 450 KiB canonical .wgsl across 12 material keys deduplicates onto one Arc<str>
    //    (12 * 450 KiB = 5.4 MiB would exceed the 4 MiB cap if not deduplicated!).
    let dedup_mod = root.path().join("dedup_mod");
    write_file(
        &dedup_mod.join("shaders/shared.wgsl"),
        make_padded_wgsl(0).as_bytes(),
    );
    let mut shader_specs = Vec::new();
    for i in 0..12 {
        shader_specs.push(format!(
            r#"{{"target_material":"M_Shared_{i}","kind":"material","wgsl":"shaders/shared.wgsl"}}"#
        ));
    }
    write_file(
        &dedup_mod.join("mod.json"),
        format!(
            r#"{{"schema_version":1,"id":"dedup_mod","name":"Dedup","version":"1.0.0","shaders":[{}]}}"#,
            shader_specs.join(",")
        )
        .as_bytes(),
    );
    let reg = ModRegistry::discover(&[dedup_mod]).expect("deduped shader reuse must fit budget");
    let first = reg.resolve_material_shader("m_shared_0").unwrap();
    let last = reg.resolve_material_shader("m_shared_11").unwrap();
    assert!(
        Arc::ptr_eq(&first.wgsl_source, &last.wgsl_source),
        "duplicate references to same canonical .wgsl must share one Arc<str>"
    );

    // 2. 10 DISTINCT 450 KiB .wgsl files (~4.5 MiB > MAX_TOTAL_SHADER_BYTES_PER_MOD = 4 MiB) MUST fail!
    let over_budget_mod = root.path().join("over_budget_mod");
    let mut distinct_specs = Vec::new();
    for i in 0..10 {
        let rel = format!("shaders/distinct_{i}.wgsl");
        write_file(&over_budget_mod.join(&rel), make_padded_wgsl(i).as_bytes());
        distinct_specs.push(format!(
            r#"{{"target_material":"M_Dist_{i}","kind":"material","wgsl":"{rel}"}}"#
        ));
    }
    write_file(
        &over_budget_mod.join("mod.json"),
        format!(
            r#"{{"schema_version":1,"id":"over_budget_mod","name":"Over","version":"1.0.0","shaders":[{}]}}"#,
            distinct_specs.join(",")
        )
        .as_bytes(),
    );
    let err = ModRegistry::discover(&[over_budget_mod]).unwrap_err();
    assert!(
        matches!(
            err,
            ModSdkError::ShaderBudgetExceeded {
                limit_bytes: MAX_TOTAL_SHADER_BYTES_PER_MOD,
                ..
            }
        ),
        "expected ShaderBudgetExceeded, got {err:?}"
    );
}

#[test]
fn naga_wgsl_validation_accepts_valid_and_rejects_broken_shaders_with_diagnostics() {
    let root = TempDirGuard::new("naga-wgsl");

    // Syntax error
    let mod_syn = root.path().join("bad_syntax");
    write_file(
        &mod_syn.join("shaders/broken.wgsl"),
        b"@fragment fn fs_main( -> vec4<f32> { return vec4<f32>(1.0); }",
    );
    write_file(
        &mod_syn.join("mod.json"),
        br#"{
            "schema_version": 1,
            "id": "bad_syntax",
            "name": "Bad Syntax",
            "version": "1.0.0",
            "shaders": [{ "target_material": "M_Broken", "wgsl": "shaders/broken.wgsl" }]
        }"#,
    );
    let err = ModRegistry::discover(&[mod_syn]).unwrap_err();
    match err {
        ModSdkError::InvalidWgslShader {
            mod_id,
            key,
            diagnostic,
            ..
        } => {
            assert_eq!(mod_id, "bad_syntax");
            assert_eq!(key, "m_broken");
            assert!(!diagnostic.is_empty(), "diagnostic must explain parse error");
        }
        other => panic!("expected InvalidWgslShader, got {other:?}"),
    }

    // Type / semantic validation error
    let mod_type = root.path().join("bad_type");
    write_file(
        &mod_type.join("vfx/bad_vfx.wgsl"),
        br#"
        @fragment
        fn fs_main() -> @location(0) vec4<f32> {
            let wrong: u32 = vec2<f32>(1.0, 2.0);
            return vec4<f32>(f32(wrong), 0.0, 0.0, 1.0);
        }
        "#,
    );
    write_file(
        &mod_type.join("mod.json"),
        br#"{
            "schema_version": 1,
            "id": "bad_type",
            "name": "Bad Type",
            "version": "1.0.0",
            "vfx": [{ "vfx_id": "VFX_Broken", "wgsl": "vfx/bad_vfx.wgsl" }]
        }"#,
    );
    let err2 = ModRegistry::discover(&[mod_type]).unwrap_err();
    match err2 {
        ModSdkError::InvalidWgslShader {
            mod_id,
            key,
            diagnostic,
            ..
        } => {
            assert_eq!(mod_id, "bad_type");
            assert_eq!(key, "vfx_broken");
            assert!(!diagnostic.is_empty(), "diagnostic must explain type error");
        }
        other => panic!("expected InvalidWgslShader, got {other:?}"),
    }
}

#[test]
fn balance_overlays_reject_case_collisions_nan_inf_negative_and_clamp_all_fields() {
    let root = TempDirGuard::new("balance-reject");

    // 1. Case-colliding enemy balance keys inside a single balance overlay -> explicit error
    let mod_enemy_dup = root.path().join("mod_enemy_case_dup");
    write_file(
        &mod_enemy_dup.join("mod.json"),
        br#"{
            "schema_version": 1,
            "id": "mod_enemy_case_dup",
            "name": "Enemy Case Dup",
            "version": "1.0.0",
            "balance": {
                "enemies": {
                    "SynthRaider": { "hp_multiplier": 1.5 },
                    "synthraider": { "hp_multiplier": 2.0 }
                }
            }
        }"#,
    );
    let err_dup = ModRegistry::discover(&[mod_enemy_dup]).unwrap_err();
    assert!(
        matches!(err_dup, ModSdkError::InvalidManifest { ref reason, .. } if reason.contains("case-insensitive collision")),
        "expected case-insensitive collision error, got {err_dup:?}"
    );

    // 2. Case-colliding weapon balance keys inside a single balance overlay -> explicit error
    let mod_weapon_dup = root.path().join("mod_weapon_case_dup");
    write_file(
        &mod_weapon_dup.join("mod.json"),
        br#"{
            "schema_version": 1,
            "id": "mod_weapon_case_dup",
            "name": "Weapon Case Dup",
            "version": "1.0.0",
            "balance": {
                "weapons": {
                    "SynthGun": { "damage": 40.0 },
                    "synthgun": { "damage": 80.0 }
                }
            }
        }"#,
    );
    let err_wdup = ModRegistry::discover(&[mod_weapon_dup]).unwrap_err();
    assert!(
        matches!(err_wdup, ModSdkError::InvalidManifest { ref reason, .. } if reason.contains("case-insensitive collision")),
        "expected case-insensitive collision error, got {err_wdup:?}"
    );

    // 3. JSON overflow to Inf (`1e400`) -> rejected cleanly
    let mod_inf = root.path().join("mod_inf");
    write_file(
        &mod_inf.join("mod.json"),
        br#"{
            "schema_version": 1,
            "id": "mod_inf",
            "name": "Inf Balance",
            "version": "1.0.0",
            "balance": {
                "enemies": { "SynthMob": { "hp_multiplier": 1e400 } }
            }
        }"#,
    );
    assert!(ModRegistry::discover(&[mod_inf]).is_err());

    // 4. Speed > 2500.0 -> rejected cleanly with InvalidBalanceValue
    let mod_fast = root.path().join("mod_fast");
    write_file(
        &mod_fast.join("mod.json"),
        br#"{
            "schema_version": 1,
            "id": "mod_fast",
            "name": "Too Fast",
            "version": "1.0.0",
            "balance": {
                "enemies": { "SynthMob": { "max_speed_uu_s": 2500.5 } }
            }
        }"#,
    );
    let err = ModRegistry::discover(&[mod_fast]).unwrap_err();
    assert!(
        matches!(err, ModSdkError::InvalidBalanceValue { ref field, .. } if field == "max_speed_uu_s"),
        "got {err:?}"
    );

    // 5. Negative weapon damage -> rejected cleanly
    let mod_neg = root.path().join("mod_neg");
    write_file(
        &mod_neg.join("mod.json"),
        br#"{
            "schema_version": 1,
            "id": "mod_neg",
            "name": "Neg Weapon",
            "version": "1.0.0",
            "balance": {
                "weapons": { "SynthGun": { "damage": -5.0 } }
            }
        }"#,
    );
    let err = ModRegistry::discover(&[mod_neg]).unwrap_err();
    assert!(
        matches!(err, ModSdkError::InvalidBalanceValue { ref field, .. } if field == "damage"),
        "got {err:?}"
    );

    // 6. Rust API clamping & NaN/Inf rejection across ALL 4 enemy fields and ALL 5 weapon fields
    let enemy = EnemyBalanceOverlay {
        archetype_id: "synth_mob".to_string(),
        display_name: None,
        hp_multiplier: Some(500.0),
        max_speed_uu_s: Some(9000.0),
        cylinder_radius_uu: Some(0.1),
        cylinder_half_height_uu: Some(4000.0),
        source_mod_id: "test".to_string(),
    };
    let clamped_e = enemy.sanitized_clamped().unwrap();
    assert_eq!(clamped_e.hp_multiplier, Some(MAX_ENEMY_HP_MULT));
    assert_eq!(clamped_e.max_speed_uu_s, Some(MAX_ENEMY_SPEED_UU_S));
    assert_eq!(clamped_e.cylinder_radius_uu, Some(MIN_CYLINDER_RADIUS_UU));
    assert_eq!(
        clamped_e.cylinder_half_height_uu,
        Some(MAX_CYLINDER_HALF_HEIGHT_UU)
    );

    let mut bad_weapon = WeaponBalanceOverlay {
        weapon_id: "synth_gun".to_string(),
        display_name: None,
        damage: Some(f32::NAN),
        damage_multiplier: Some(500.0),
        fire_rate_rps: Some(500.0),
        magazine_size: Some(9999),
        reload_seconds: Some(999.0),
        source_mod_id: "test".to_string(),
    };
    assert!(bad_weapon.validate().is_err());
    assert!(bad_weapon.sanitized_clamped().is_err());

    bad_weapon.damage = Some(9_000_000.0);
    let clamped_w = bad_weapon.sanitized_clamped().unwrap();
    assert_eq!(clamped_w.damage, Some(MAX_WEAPON_DAMAGE));
    assert_eq!(clamped_w.damage_multiplier, Some(MAX_WEAPON_DAMAGE_MULT));
    assert_eq!(clamped_w.fire_rate_rps, Some(MAX_WEAPON_FIRE_RATE_RPS));
    assert_eq!(clamped_w.magazine_size, Some(MAX_WEAPON_MAG_SIZE));
    assert_eq!(clamped_w.reload_seconds, Some(MAX_WEAPON_RELOAD_SECS));
}
