//! Wave 21 synthetic end-to-end tests for `ow-cli` (`ow-package` binary) and `ow-core`.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Covers:
//! - `ow-package --item-pool --parity` resolving the workspace `local/` directory even when the binary lives outside
//!   the repository tree (e.g. external `CARGO_TARGET_DIR`), while strictly refusing paths outside `local/`.
//! - Synthetic UPK package inspection commands (`summary`, `--exports`, `--imports`, `--names`, `--census`).
//! - `ow_core::num`, `ow_core::fmt`, `ow_core::sim`, `ow_core::ident`, `ow_core::ordmap`, `ow_core::rand`, and
//!   `ow_core::install` edge-case behavior using invented values only.

use std::path::{Path, PathBuf};
use std::process::Command;

use ow_core::fmt::{
    fmt_f, fmt_g, fmt_py_repr, fmt_shortest_cpp, fmt_to_string_f32, json_quote, json_quote_py,
};
use ow_core::ident::{IdentError, ObjectPath, PackageName};
use ow_core::install::{
    cooked_folder, dlc_content_roots, dlc_tfc_roots, ends_with, select_tail,
    uhd_remaster_startup_upks,
};
use ow_core::num::{
    RoundingMode, card_round, card_round_f64, round_half_away_f32, round_half_even, round_mode,
    strtod_prefix, trunc_i32, trunc_i32_f64, trunc_i64_wrap_i32,
};
use ow_core::ordmap::OrderedMap;
use ow_core::rand::{CrtRand, Rand15, ScriptRng, VmLcg};
use ow_core::sim::{ClockError, SimClock, TickGroup};
use ow_core::{DetMap, Missing, NotYet, ParityMode, mode_from_value};

const PARITY_VAR: &str = "OW_PARITY";

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(path: PathBuf) -> TestResult {
        if path.exists() {
            let _ = std::fs::remove_dir_all(&path);
        }
        std::fs::create_dir_all(&path)?;
        Ok(())
    }

    fn create(path: PathBuf) -> Result<Self, Box<dyn std::error::Error>> {
        Self::new(path.clone())?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn repo_root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| manifest.to_path_buf())
}

fn run_ow_package(args: &[&str], parity: Option<&str>) -> Result<(Option<i32>, String, String), Box<dyn std::error::Error>> {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ow-package"));
    cmd.args(args).env_remove(PARITY_VAR);
    if let Some(value) = parity {
        cmd.env(PARITY_VAR, value);
    }
    let out = cmd.output()?;
    Ok((
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

#[test]
fn item_pool_parity_enforces_local_boundary_from_binary() -> TestResult {
    let pid = std::process::id();
    let local = repo_root().join("local");
    let temp_root = std::env::temp_dir().join(format!("ow-w21-e2e-pool-{}", pid));
    let cooked_guard = TempDirGuard::create(temp_root.clone())?;
    let cooked = cooked_guard.path().to_string_lossy().into_owned();

    // Outside local/ (temp dir, relative path, parent traversal, sibling prefix, local itself) must be refused.
    let outside_temp = temp_root.join("outside.jsonl");
    let escape_parent = local.join("..").join("escape.jsonl");
    let sibling_prefix = repo_root().join("local_other").join("x.jsonl");
    let refused_paths = [
        outside_temp.to_string_lossy().into_owned(),
        "outside_rel.jsonl".to_string(),
        escape_parent.to_string_lossy().into_owned(),
        sibling_prefix.to_string_lossy().into_owned(),
        local.to_string_lossy().into_owned(),
    ];
    for target in &refused_paths {
        let (code, stdout, stderr) = run_ow_package(
            &["--item-pool", "--parity", target, "--cooked", &cooked],
            Some("reference"),
        )?;
        assert_eq!(code, Some(1), "expected exit 1 for {target}");
        assert!(stdout.is_empty(), "expected empty stdout for {target}");
        assert!(
            stderr.contains("must stay under"),
            "unexpected stderr for {target}: {stderr}"
        );
    }

    // Valid path under workspace local/ must succeed even when ow-package.exe is outside the repo tree.
    let out_guard = TempDirGuard::create(local.join(format!("ow-w21-e2e-{}", pid)))?;
    let parity_file = out_guard.path().join("parity.jsonl");
    let parity_arg = parity_file.to_string_lossy().into_owned();
    let (code, stdout, stderr) = run_ow_package(
        &["--item-pool", "--parity", &parity_arg, "--cooked", &cooked],
        Some("reference"),
    )?;
    assert_eq!(code, Some(0), "stderr: {stderr}");
    assert!(stdout.is_empty());
    assert_eq!(std::fs::read_to_string(&parity_file)?, "");

    // Overlay flag on --item-pool must return NotYet (exit code 3).
    let (code, stdout, stderr) = run_ow_package(
        &[
            "--item-pool",
            "Toy.Pool",
            "--cooked",
            &cooked,
            "--stage",
            "8",
            "--seed",
            "1",
            "--overlay",
            "toy.json",
        ],
        None,
    )?;
    assert_eq!(code, Some(3), "stderr: {stderr}");
    assert!(stdout.is_empty());
    assert!(stderr.contains("--overlay"));

    // Invalid --python-sum is rejected with exit 1; valid versions proceed to missing-pool error (exit 1, different message).
    let (code, _, stderr) = run_ow_package(
        &[
            "--item-pool",
            "Toy.Pool",
            "--cooked",
            &cooked,
            "--stage",
            "8",
            "--seed",
            "1",
            "--python-sum",
            "3.9",
        ],
        Some("reference"),
    )?;
    assert_eq!(code, Some(1));
    assert!(stderr.contains("3.12, 3.13 or 3.14"), "{stderr}");

    for rule in ["3.12", "3.13", "3.14"] {
        let (code, stdout, stderr) = run_ow_package(
            &[
                "--item-pool",
                "Toy.Pool",
                "--cooked",
                &cooked,
                "--stage",
                "8",
                "--seed",
                "1",
                "--python-sum",
                rule,
            ],
            Some("reference"),
        )?;
        assert_eq!(code, Some(1));
        assert!(stdout.is_empty());
        assert!(stderr.contains("not an export"), "{stderr}");
    }

    Ok(())
}

#[test]
fn synthetic_upk_cli_table_commands_succeed() -> TestResult {
    use ow_package::testkit::{PackageBuilder, ints};

    let pid = std::process::id();
    let dir_guard = TempDirGuard::create(std::env::temp_dir().join(format!("ow-w21-upk-{}", pid)))?;
    let pkg_path = dir_guard.path().join("Synthetic.upk");

    let mut b = PackageBuilder::new_empty();
    let none = b.none();
    let core = b.add_import("Core", "Package", 0, "Core");
    let cls_obj = b.add_import("Core", "Class", core, "Object");
    let mut body = ints(&[0]);
    body.extend_from_slice(&none);
    b.add_export(cls_obj, "ToyObject", body);
    std::fs::write(&pkg_path, b.build())?;

    let pkg_arg = pkg_path.to_string_lossy().into_owned();

    // Header summary
    let (code, stdout, stderr) = run_ow_package(&[&pkg_arg], None)?;
    assert_eq!(code, Some(0), "stderr: {stderr}");
    assert!(stdout.contains("\"version\":832"), "{stdout}");
    assert!(stdout.contains("\"exports\":1"), "{stdout}");

    // Exports / imports / names / census
    for (flag, needle) in [
        ("--exports", "ToyObject"),
        ("--imports", "Object"),
        ("--names", "ToyObject"),
        ("--census", "\"exports\""),
    ] {
        let (code, stdout, stderr) = run_ow_package(&[&pkg_arg, flag], None)?;
        assert_eq!(code, Some(0), "{flag} stderr: {stderr}");
        assert!(stdout.contains(needle), "{flag} stdout: {stdout}");
    }

    Ok(())
}

#[test]
fn ow_core_num_finite_and_edge_cases() {
    // trunc_i32 / trunc_i32_f64 / trunc_i64_wrap_i32 on non-finite and boundary values
    for non_finite in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(trunc_i32(non_finite), i32::MIN);
    }
    assert_eq!(trunc_i32(-0.0), 0);
    assert_eq!(trunc_i32(f32::MIN_POSITIVE), 0);
    assert_eq!(trunc_i32(-2_147_483_648.0), i32::MIN);
    assert_eq!(trunc_i32(2_147_483_648.0), i32::MIN);

    for non_finite in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(trunc_i32_f64(non_finite), i32::MIN);
        assert_eq!(trunc_i64_wrap_i32(non_finite), 0);
    }
    assert_eq!(trunc_i32_f64(2_147_483_647.9), i32::MAX);
    assert_eq!(trunc_i32_f64(-2_147_483_648.9), i32::MIN);
    assert_eq!(trunc_i32_f64(-2_147_483_649.0), i32::MIN);
    assert_eq!(trunc_i64_wrap_i32(4_294_967_299.25), 3);

    // Rounding differences on negative halves and -0.0 preservation
    assert_eq!(round_mode(-2.5, RoundingMode::HalfUp), -2.0);
    assert_eq!(round_half_away_f32(-2.5), -3.0);
    assert_eq!(round_half_even(-2.5), -2.0);
    assert_eq!(round_half_even(-0.5).to_bits(), (-0.0f64).to_bits());
    assert!(round_half_even(f64::NAN).is_nan());
    assert_eq!(round_half_even(f64::INFINITY), f64::INFINITY);
    assert_eq!(RoundingMode::from_value(9), None);
    assert_eq!(RoundingMode::from_name("UNKNOWN"), None);
    assert_eq!(card_round(33.35, 1), 33.4);
    assert_eq!(card_round_f64(0.0, 0), 0.0);

    // strtod_prefix edge cases including non-ASCII trailing bytes and malformed nan(...)
    assert_eq!(
        strtod_prefix("  +1.25e-2rest").map(|p| (p.start, p.end, p.hexadecimal)),
        Some((2, 10, false))
    );
    assert_eq!(
        strtod_prefix("1.5\u{00e9}").map(|p| (p.start, p.end, p.hexadecimal)),
        Some((0, 3, false))
    );
    assert_eq!(
        strtod_prefix("nan\u{00e9}").map(|p| (p.start, p.end, p.hexadecimal)),
        Some((0, 3, false))
    );
    assert_eq!(
        strtod_prefix("nan(\u{00e9})").map(|p| (p.start, p.end, p.hexadecimal)),
        Some((0, 3, false))
    );
    assert_eq!(
        strtod_prefix("nan(ok_1)z").map(|p| (p.start, p.end, p.hexadecimal)),
        Some((0, 9, false))
    );
    assert_eq!(
        strtod_prefix("0x1.8p2").map(|p| (p.start, p.end, p.hexadecimal)),
        Some((0, 0, true))
    );
    assert_eq!(strtod_prefix(""), None);
    assert_eq!(strtod_prefix("   +-."), None);
}

#[test]
fn ow_core_fmt_sim_ident_maps_rand_and_install_edge_cases() -> TestResult {
    // fmt edge cases
    assert_eq!(fmt_g(0.0, 0), "0");
    assert_eq!(fmt_g(-0.0, 4), "-0");
    assert_eq!(fmt_g(f64::INFINITY, 6), "inf");
    assert_eq!(fmt_g(f64::NEG_INFINITY, 6), "-inf");
    assert_eq!(fmt_f(-1e-9, 6), "-0.000000");
    assert_eq!(fmt_to_string_f32(f32::from_bits(0x7f80_0001)), "nan");
    assert_eq!(fmt_shortest_cpp(0.0001), "1e-04");
    assert_eq!(fmt_py_repr(f64::NAN), "NaN");
    assert_eq!(fmt_py_repr(f64::NEG_INFINITY), "-Infinity");
    assert_eq!(json_quote("a\tb\"\\"), "\"a\\u0009b\\\"\\\\\"");
    assert_eq!(json_quote_py("a\tb\n"), "\"a\\tb\\n\"");

    // SimClock & TickGroup
    let mut clock = SimClock::new_empty();
    assert!(clock.set_time_dilation(0.5).is_ok());
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0] {
        let err = clock.set_time_dilation(bad);
        assert!(matches!(err, Err(ClockError::BadTimeDilation(d)) if d.to_bits() == bad.to_bits()));
        assert_eq!(clock.time_dilation(), 0.5);
    }
    let step = clock.advance(0.2);
    assert_eq!(step.tick, 1);
    assert_eq!(step.real_dt.to_bits(), 0.2f32.to_bits());
    assert_eq!(step.dt.to_bits(), (0.2f32 * 0.5f32).to_bits());
    assert_eq!(TickGroup::from_index(5), None);
    for g in TickGroup::ALL {
        assert_eq!(TickGroup::from_index(g.index()), Some(g));
    }

    // ObjectPath / PackageName / DetMap / OrderedMap
    let a = ObjectPath::parse("Pkg.Grp:Item")?;
    let b = ObjectPath::parse("pkg.grp.item")?;
    assert_eq!(a, b);
    assert_eq!(a.package(), "Pkg");
    assert_eq!(a.name(), "Item");
    assert_eq!(ObjectPath::parse("A..B"), Err(IdentError::EmptyComponent { at: 2 }));
    assert_eq!(PackageName::parse("A/B"), Err(IdentError::Separator { at: 1 }));
    let mut det: DetMap<ObjectPath, i32> = DetMap::new();
    det.insert(a, 1);
    det.insert(b, 2);
    assert_eq!(det.len(), 1);
    assert_eq!(det.values().copied().collect::<Vec<_>>(), [2]);

    let mut ord = OrderedMap::new();
    ord.insert("b", 1);
    ord.insert("a", 2);
    ord.insert("b", 3);
    assert_eq!(ord.keys().copied().collect::<Vec<_>>(), ["b", "a"]);
    assert_eq!(ord.shift_remove("b"), Some(3));
    ord.insert("b", 4);
    assert_eq!(ord.iter().collect::<Vec<_>>(), [(&"a", &2), (&"b", &4)]);

    // Parity & NotYet
    assert_eq!(mode_from_value(None), Ok(ParityMode::Off));
    assert_eq!(mode_from_value(Some("reference")), Ok(ParityMode::Reference));
    assert!(mode_from_value(Some("bad")).is_err());
    let ny = NotYet::layer_absent("toy", "ow-world", "TEST_RECORD");
    assert_eq!(ny.missing, Missing::LayerAbsent("ow-world"));
    assert!(ny.to_string().contains("ow-world"));

    // RNG determinism and non-positive limit stepping
    let mut lcg_a = VmLcg::new(42);
    let mut lcg_b = VmLcg::new(42);
    assert_eq!(lcg_a.rand_limit(0), 0);
    assert_eq!(lcg_a.rand_limit(-5), 0);
    let _ = lcg_b.rand_limit(10);
    let _ = lcg_b.rand_limit(10);
    assert_eq!(lcg_a.rand_limit(100), lcg_b.rand_limit(100));

    let mut r1 = CrtRand::new(12345);
    let mut r2 = CrtRand::new(12345);
    assert_eq!((0..8).map(|_| r1.rand15()).collect::<Vec<_>>(), (0..8).map(|_| r2.rand15()).collect::<Vec<_>>());

    // install discovery with synthetic layout
    let pid = std::process::id();
    let tree = TempDirGuard::create(std::env::temp_dir().join(format!("ow-w21-inst-{}", pid)))?;
    for rel in [
        "WillowGame/CookedPCConsole/Startup.upk",
        "DLC/Mancana/Compat/Content/Patch/Mancana_StartupRemaster_Patch0.upk",
        "DLC/Mancana/Lic/Content/Remaster/Mancana_StartupRemaster.upk",
        "DLC/Mancana/Lic/Textures/Textures0_mancana.tfc",
    ] {
        let full = tree.path().join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&full, b"")?;
    }
    let cooked = cooked_folder(tree.path())?.ok_or("expected cooked folder")?;
    assert_eq!(dlc_content_roots(&cooked).len(), 4);
    let tfcs = dlc_tfc_roots(&cooked);
    assert_eq!(tfcs.len(), 2, "{tfcs:?}");
    assert!(ends_with(&tfcs[0], "DLC/Mancana/Compat/Content/Patch"));
    assert!(ends_with(&tfcs[1], "DLC/Mancana/Lic/Textures"));
    let uhd = uhd_remaster_startup_upks(&cooked);
    assert_eq!(uhd.len(), 2);
    assert!(ends_with(&uhd[0], "Mancana_StartupRemaster_Patch0.upk"));
    assert!(select_tail(&uhd, "Remaster/Mancana_StartupRemaster.upk")?.is_some());

    Ok(())
}
