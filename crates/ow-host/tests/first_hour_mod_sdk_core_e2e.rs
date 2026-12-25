//! Wave 7 end-to-end edge-case tests for `ow-core` numerics/formatting and `ow-host::mod_sdk`.
//!
//! AI-assisted (Antigravity / Gemini Helium Medium).
//!
//! Synthetic fixtures only (`AGENTS.md` Rule 9). Verifies zero-panic handling of `NaN`/`Inf`/extreme
//! floats, empty and multi-byte Unicode strings, malformed UTF-8 / JSON / WGSL payloads, and
//! bounded registry caps in `mod_sdk`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ow_core::fmt::{
    fmt_f, fmt_g, fmt_ostream, fmt_py_repr, fmt_shortest_cpp, fmt_to_string_f32, json_quote,
    json_quote_bytes, json_quote_py,
};
use ow_core::num::{
    RoundingMode, acos_f64, asin_f64, atan_f64, atan2_f64, card_round, card_round_f64, cos_f64,
    exp_f64, f32r, ln_f64, pow_f32, pow_f64, round_half_away_f32, round_half_even, round_mode,
    sin_f64, sqrt_f64, strtod_prefix, tan_f64, trunc_i32, trunc_i32_f64, trunc_i64_wrap_i32,
};
use ow_host::mod_sdk::{
    EnemyBalanceOverlay, MAX_MOD_DIRS, MAX_MODS_PER_DIR, MAX_SHADER_BYTES, MOD_MANIFEST_FILENAME,
    ModRegistry, ModSdkError, WeaponBalanceOverlay, resolve_mod_asset_path, validate_wgsl_shader,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let id = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ow-w7-cli-core-e2e-{}-{}-{}",
        std::process::id(),
        tag,
        id
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

#[test]
fn ow_core_math_helpers_handle_nan_inf_and_extreme_values_without_panicking() {
    let extremes_f64 = [
        0.0_f64,
        -0.0,
        1.0,
        -1.0,
        f64::NAN,
        f64::from_bits(0xfff8_0000_0000_0000), // negative quiet NaN
        f64::from_bits(0x7ff0_0000_0000_0001), // signalling NaN
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::MAX,
        f64::MIN,
        f64::MIN_POSITIVE,
        f64::from_bits(1), // smallest positive subnormal (5e-324)
        1e200,
        -1e200,
    ];

    for x in extremes_f64 {
        let _ = sin_f64(x);
        let _ = cos_f64(x);
        let _ = tan_f64(x);
        let _ = asin_f64(x);
        let _ = acos_f64(x);
        let _ = atan_f64(x);
        let _ = exp_f64(x);
        let _ = ln_f64(x);
        let _ = sqrt_f64(x);
        let _ = f32r(x);
        let _ = round_half_even(x);
        let _ = trunc_i32_f64(x);
        let _ = trunc_i64_wrap_i32(x);
        let _ = pow_f64(x, 2.0);
        let _ = pow_f64(2.0, x);
        let _ = atan2_f64(x, -x);
    }

    assert!(sin_f64(f64::NAN).is_nan());
    assert!(cos_f64(f64::INFINITY).is_nan());
    assert!(tan_f64(f64::NEG_INFINITY).is_nan());
    assert!(sin_f64(f64::INFINITY).is_nan());
    assert!(asin_f64(2.0).is_nan());
    assert!(acos_f64(-2.0).is_nan());
    assert!(ln_f64(-1.0).is_nan());
    assert!(sqrt_f64(-1.0).is_nan());
    assert_eq!(trunc_i32_f64(f64::NAN), i32::MIN);
    assert_eq!(trunc_i32_f64(f64::INFINITY), i32::MIN);
    assert_eq!(trunc_i32_f64(f64::NEG_INFINITY), i32::MIN);
    assert_eq!(trunc_i64_wrap_i32(f64::NAN), 0);
    assert_eq!(trunc_i64_wrap_i32(f64::INFINITY), 0);
    assert_eq!(trunc_i64_wrap_i32(f64::NEG_INFINITY), 0);

    let extremes_f32 = [
        0.0_f32,
        -0.0,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        f32::MIN,
        f32::MIN_POSITIVE,
    ];
    for x in extremes_f32 {
        let _ = pow_f32(x, 2.0);
        let _ = trunc_i32(x);
        let _ = round_half_away_f32(x);
        for mode in [
            RoundingMode::Float,
            RoundingMode::HalfUp,
            RoundingMode::Floor,
            RoundingMode::Ceiling,
        ] {
            let _ = round_mode(x, mode);
        }
        for digits in [i32::MIN, -10, 0, 1, 10, i32::MAX] {
            let _ = card_round_f64(x, digits);
            let _ = card_round(x, digits);
        }
    }
    assert_eq!(trunc_i32(f32::NAN), i32::MIN);
    assert_eq!(trunc_i32(f32::INFINITY), i32::MIN);
    assert_eq!(trunc_i32(f32::NEG_INFINITY), i32::MIN);
}

#[test]
fn ow_core_fmt_and_strtod_handle_empty_unicode_and_non_finite_values() {
    for x in [
        0.0_f64,
        -0.0,
        f64::NAN,
        f64::from_bits(0xfff8_0000_0000_0000),
        f64::from_bits(0x7ff0_0000_0000_0001),
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::MAX,
        f64::from_bits(1),
    ] {
        assert!(!fmt_g(x, 0).is_empty());
        assert!(!fmt_g(x, 9).is_empty());
        assert!(!fmt_ostream(x).is_empty());
        assert!(!fmt_f(x, 6).is_empty());
        assert!(!fmt_shortest_cpp(x).is_empty());
        assert!(!fmt_py_repr(x).is_empty());
    }
    assert_eq!(fmt_to_string_f32(f32::NAN), "nan");
    assert_eq!(fmt_to_string_f32(f32::INFINITY), "inf");
    assert_eq!(fmt_to_string_f32(f32::NEG_INFINITY), "-inf");

    // Empty and Unicode strings for json quoting.
    for s in ["", "plain", "a\"b\\c\n\r\t\0\u{1f}", "héllo 世界 🚀", "\u{7f}\u{2028}"] {
        let q = json_quote(s);
        assert_eq!(q.as_bytes(), json_quote_bytes(s.as_bytes()).as_slice());
        assert!(q.starts_with('"') && q.ends_with('"'));
        let qp = json_quote_py(s);
        assert!(qp.starts_with('"') && qp.ends_with('"'));
    }
    // Raw invalid UTF-8 bytes pass through json_quote_bytes cleanly.
    assert_eq!(json_quote_bytes(b"\xff\xfe\x00"), b"\"\xff\xfe\\u0000\"".to_vec());

    // strtod_prefix with empty, whitespace, and leading/trailing Unicode.
    assert_eq!(strtod_prefix(""), None);
    assert_eq!(strtod_prefix("   \t\r\n"), None);
    assert_eq!(strtod_prefix("🚀123"), None);
    assert_eq!(strtod_prefix("+🚀"), None);
    assert_eq!(strtod_prefix("-世界"), None);
    let p = strtod_prefix("  -12.5世界").expect("numeric prefix before Unicode");
    assert_eq!(&"  -12.5世界"[p.start..p.end], "-12.5");
    assert!(!p.hexadecimal);
}

#[test]
fn mod_sdk_enforces_registry_bounds_and_handles_unicode_and_malformed_inputs() {
    // 1. MAX_MOD_DIRS bound.
    let too_many_dirs: Vec<PathBuf> = (0..=MAX_MOD_DIRS)
        .map(|i| PathBuf::from(format!("nonexistent-mod-dir-{i}")))
        .collect();
    assert!(matches!(
        ModRegistry::discover(&too_many_dirs),
        Err(ModSdkError::TooManyModDirs { limit, found })
            if limit == MAX_MOD_DIRS && found == MAX_MOD_DIRS + 1
    ));

    // 2. MAX_MODS_PER_DIR bound.
    let parent = temp_dir("max-mods");
    for i in 0..=MAX_MODS_PER_DIR {
        let mod_dir = parent.join(format!("mod_{i:03}"));
        fs::create_dir_all(&mod_dir).expect("create mod subdir");
        fs::write(
            mod_dir.join(MOD_MANIFEST_FILENAME),
            format!(r#"{{"id":"mod_{i:03}","name":"Synth {i}","version":"1.0.0"}}"#),
        )
        .expect("write manifest");
    }
    assert!(matches!(
        ModRegistry::discover(std::slice::from_ref(&parent)),
        Err(ModSdkError::TooManyModsInDir { limit, .. }) if limit == MAX_MODS_PER_DIR
    ));
    let _ = fs::remove_dir_all(&parent);

    // 3. Unicode manifest fields + case-insensitive & Unicode lookup safety.
    let uni_root = temp_dir("unicode-mod");
    fs::write(
        uni_root.join(MOD_MANIFEST_FILENAME),
        r#"{
            "schema_version": 1,
            "id": "synth.unicode_mod",
            "name": "Über Mod 日本語 🚀",
            "version": "1.0.0",
            "author": "テスト作者",
            "description": "",
            "loading_cards": []
        }"#,
    )
    .expect("write unicode manifest");
    let reg = ModRegistry::discover(std::slice::from_ref(&uni_root)).expect("load unicode mod");
    assert_eq!(reg.mods().len(), 1);
    assert_eq!(reg.mods()[0].manifest.name, "Über Mod 日本語 🚀");
    assert_eq!(reg.mods()[0].manifest.description, None);
    assert!(reg.resolve_map("").is_none());
    assert!(reg.resolve_map("マップ🚀").is_none());
    assert!(reg.resolve_material_shader("マテリアル").is_none());
    assert!(reg.resolve_vfx_shader("").is_none());
    assert!(reg.resolve_media("🎵").is_none());
    assert!(reg.resolve_enemy_balance("敵").is_none());
    assert!(reg.resolve_weapon_balance("").is_none());
    let _ = fs::remove_dir_all(&uni_root);

    // 4. Malformed JSON (unpaired UTF-16 surrogate, invalid UTF-8 bytes).
    let bad_root = temp_dir("bad-manifest");
    fs::write(
        bad_root.join(MOD_MANIFEST_FILENAME),
        br#"{"id":"bad","name":"\uD800","version":"1.0"}"#,
    )
    .expect("write bad surrogate");
    assert!(matches!(
        ModRegistry::discover(std::slice::from_ref(&bad_root)),
        Err(ModSdkError::InvalidManifest { .. })
    ));
    fs::write(bad_root.join(MOD_MANIFEST_FILENAME), [0xFF, 0xFE, 0xFD])
        .expect("write invalid utf8");
    assert!(matches!(
        ModRegistry::discover(std::slice::from_ref(&bad_root)),
        Err(ModSdkError::InvalidManifest { .. })
    ));
    let _ = fs::remove_dir_all(&bad_root);

    // 5. WGSL validator handles empty, whitespace, invalid syntax, and oversized inputs.
    assert!(matches!(
        validate_wgsl_shader("m", "k", Path::new("e.wgsl"), ""),
        Err(ModSdkError::InvalidWgslShader { .. })
    ));
    assert!(matches!(
        validate_wgsl_shader("m", "k", Path::new("w.wgsl"), "   \n\t "),
        Err(ModSdkError::InvalidWgslShader { .. })
    ));
    let huge_wgsl = "a".repeat(MAX_SHADER_BYTES + 1);
    assert!(matches!(
        validate_wgsl_shader("m", "k", Path::new("big.wgsl"), &huge_wgsl),
        Err(ModSdkError::FileTooLarge { .. })
    ));

    // 6. Path resolver handles Unicode & traversal cleanly.
    let path_root = temp_dir("path-uni");
    fs::write(path_root.join("ok.wgsl"), b"// synth").expect("write ok.wgsl");
    assert!(resolve_mod_asset_path("m", &path_root, "存在しない🚀.wgsl", &["wgsl"], None).is_err());
    assert!(resolve_mod_asset_path("m", &path_root, "../ok.wgsl", &["wgsl"], None).is_err());
    let _ = fs::remove_dir_all(&path_root);

    // 7. Balance overlays reject NaN, Inf, -Inf, and negative values.
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.1] {
        let enemy = EnemyBalanceOverlay {
            archetype_id: "synth_enemy".to_string(),
            display_name: None,
            hp_multiplier: Some(bad),
            max_speed_uu_s: None,
            cylinder_radius_uu: None,
            cylinder_half_height_uu: None,
            source_mod_id: "m".to_string(),
        };
        assert!(enemy.validate().is_err());
        assert!(enemy.sanitized_clamped().is_err());

        let weapon = WeaponBalanceOverlay {
            weapon_id: "synth_weapon".to_string(),
            display_name: None,
            damage: Some(bad),
            damage_multiplier: None,
            fire_rate_rps: None,
            magazine_size: None,
            reload_seconds: None,
            source_mod_id: "m".to_string(),
        };
        assert!(weapon.validate().is_err());
        assert!(weapon.sanitized_clamped().is_err());
    }
}
