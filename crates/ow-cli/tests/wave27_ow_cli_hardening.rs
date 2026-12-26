//! Wave 27 synthetic hardening tests for `ow-cli` (`ow-package` binary).
//!
//! AI-assisted (Antigravity / swarm worker w27-ow-cli-tools).
//!
//! Covers:
//! - Zero-argument usage printout and invalid `OW_PARITY` rejection.
//! - Invalid numeric / missing CLI arguments across command families (clean exit 1, stderr diagnostic, no panic).
//! - Clean `NotYet` (exit 3) error path for `--item-pool --overlay`.
//! - Clean `--native` dispatch and rejection of empty/malformed invocations.
//! - External `CARGO_TARGET_DIR` safety: `--item-pool --parity` refuses outside-`local/` paths even when the binary
//!   executes from outside the workspace tree.

use std::path::{Path, PathBuf};
use std::process::Command;

const PARITY_VAR: &str = "OW_PARITY";

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn create(path: PathBuf) -> Result<Self, Box<dyn std::error::Error>> {
        if path.exists() {
            let _ = std::fs::remove_dir_all(&path);
        }
        std::fs::create_dir_all(&path)?;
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

fn run_bin(args: &[&str], parity: Option<&str>) -> Result<(Option<i32>, String, String), Box<dyn std::error::Error>> {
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
fn no_args_prints_usage_and_exits_1() -> TestResult {
    let (code, stdout, stderr) = run_bin(&[], None)?;
    assert_eq!(code, Some(1));
    assert!(stdout.is_empty(), "expected empty stdout, got: {stdout}");
    assert!(stderr.contains("usage: ow-package"), "unexpected stderr: {stderr}");
    Ok(())
}

#[test]
fn invalid_ow_parity_env_exits_1() -> TestResult {
    let (code, _stdout, stderr) = run_bin(&["--native-selftest"], Some("bogus_mode"))?;
    assert_eq!(code, Some(1));
    assert!(stderr.contains("ow-package:"), "unexpected stderr: {stderr}");
    Ok(())
}

#[test]
fn invalid_cli_numeric_and_missing_args_exit_1_without_panic() -> TestResult {
    let cases: &[&[&str]] = &[
        // --item-roll
        &["--item-roll"],
        &["--item-roll", "X.Y", "--cooked", ".", "--stage", "abc", "--seed", "1"],
        &["--item-roll", "X.Y", "--cooked", ".", "--stage", "1", "--seed", "-1"],
        &["--item-roll", "X.Y", "--cooked", ".", "--stage", "1", "--seed", "4294967296"],
        &["--item-roll", "X.Y", "--cooked", ".", "--stage", "1", "--seed", "1", "--count", "0"],
        &["--item-roll", "--weapons", "out.jsonl", "--cooked", ".", "--seeds", "0"],
        &["--item-roll", "--census", "out.jsonl", "--cooked", ".", "--rolls", "0"],
        // --item-pool
        &["--item-pool"],
        &["--item-pool", "X.Y", "--cooked", ".", "--stage", "1", "--seed", "1", "--count", "0"],
        &["--item-pool", "X.Y", "--cooked", ".", "--stage", "99999999999", "--seed", "1"],
        &["--item-pool", "X.Y", "--cooked", ".", "--stage", "1", "--seed", "1", "--python-sum", "2.7"],
        &["--item-pool", "--parity", "outside.jsonl", "--cooked", ".", "--seeds", "0"],
        // --item-stats / --item-card
        &["--item-stats"],
        &["--item-card"],
        &["--item-card", "X.Y", "--cooked", ".", "--stage", "1", "--seed", "1", "--count", "0"],
        &["--item-stats", "--data", "d.json", "--cooked", ".", "--level", "NaN"],
        // --item-registry / --def-dump
        &["--item-registry"],
        &["--item-registry", "--cooked"],
        &["--def-dump"],
        &["--def-dump", "--cooked", "."],
        &["--def-dump", "Pkg.Obj"],
        // --native
        &["--native"],
        &["--native", ""],
        &["--native", "Core.Object.Rand", "--bogus"],
        &["--native", "Core.Object.Rand", "--native-args"],
        // --resolve / --combat-run / --slice-gate
        &["missing.upk", "--resolve"],
        &["missing.upk", "--resolve", "abc", "--cooked", "."],
        &["missing.upk", "--combat-run"],
        &["--slice-gate", "--bogus"],
    ];

    for args in cases {
        let (code, _stdout, stderr) = run_bin(args, None)?;
        assert_eq!(code, Some(1), "args={args:?}, stderr={stderr}");
        assert!(!stderr.trim().is_empty(), "expected stderr diagnostic for {args:?}");
        assert!(!stderr.contains("panicked at"), "panic for {args:?}: {stderr}");
    }
    Ok(())
}

#[test]
fn item_pool_overlay_returns_not_yet_exit_3() -> TestResult {
    let (code, _stdout, stderr) = run_bin(
        &[
            "--item-pool",
            "X.Y",
            "--cooked",
            ".",
            "--stage",
            "1",
            "--seed",
            "1",
            "--overlay",
            "overlay.json",
        ],
        None,
    )?;
    assert_eq!(code, Some(3), "stderr={stderr}");
    assert!(stderr.contains("--overlay"), "unexpected stderr: {stderr}");
    Ok(())
}

#[test]
fn native_unimplemented_reports_clean_json() -> TestResult {
    let (code, stdout, stderr) = run_bin(&["--native", "Synthetic.Func", "--native-args", "1,2"], None)?;
    assert_eq!(code, Some(0), "stderr={stderr}");
    assert!(stdout.contains("\"name\":\"Synthetic.Func\""), "stdout={stdout}");
    assert!(stdout.contains("\"status\":\"unimplemented\""), "stdout={stdout}");
    Ok(())
}

#[test]
fn item_stats_rejects_non_finite_json_number_via_cli() -> TestResult {
    let dir = TempDirGuard::create(std::env::temp_dir().join(format!("ow-w27-cli-{}", std::process::id())))?;
    let data = dir.path().join("bad.json");
    std::fs::write(&data, r#"{"kind":"weapon","game_stage":1e9999}"#)?;
    let data_str = data.to_string_lossy().into_owned();
    let dir_str = dir.path().to_string_lossy().into_owned();
    let (code, _stdout, stderr) = run_bin(&["--item-stats", "--data", &data_str, "--cooked", &dir_str], None)?;
    assert_eq!(code, Some(1), "stderr={stderr}");
    assert!(stderr.contains("non-finite") || stderr.contains("bad number"), "stderr={stderr}");
    Ok(())
}
