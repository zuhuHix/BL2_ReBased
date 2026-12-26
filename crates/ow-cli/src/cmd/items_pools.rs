//! Owner: lane W4-POOLS. Commands: `--item-pool` (Rust-only).
//!
//! ```text
//! ow-package --item-pool <pool path> --cooked <install folder> --stage <n> --seed <n> [--count <n>]
//!     [--playthrough <index>] [--op-level <n>] [--package <file>] [--python-sum 3.12|3.14]
//! ow-package --item-pool --parity <file> --cooked <install folder> [--seeds <n>] [--package <file>]
//!     [--python-sum 3.12|3.14]
//! ```
//!
//! `<pool path>` is an `ItemPoolDefinition`, an `ItemPoolListDefinition` or an `AIPawnBalanceDefinition`. The pool
//! data is read from one package, `--package` (relative to the install folder, default
//! `WillowGame/CookedPCConsole/Startup.upk`), as `tools/loot_pools.py` reads one package.
//!
//! The first form prints one JSON line per seed (`--seed`, then the next `--count - 1` seeds), each the roll of
//! `ow_items::pools::roll_pool` from one `CrtRand(seed)`. In `OW_PARITY=reference` it is `loot_pools.py`'s CrtRand
//! path, printed as the C++ batch header prints a pool roll: `{"drops":[<balance>...],"pool":...,"seed":...,
//! "stage":...}`. In Off mode the roll is the death roll of NATIVE_LOOT.md and each drop is an object (balance, chain,
//! the pool-level candidate's manufacturer, definition, stage, level, grade-or-level word and weight, and the
//! drop-on-death flag, `null` while unknown). A roll that answers `NotYet` ends the first form with exit code 3; in
//! the batch form it is the line `{..., "not_yet":"<what is missing>"}` and the batch goes on.
//!
//! `--parity <file>` writes the rolls of `tools/weapon_gen_parity.py`'s pool requests: every pool below
//! `.WeaponPools.` and every `ItemPoolListDefinition` of the package (sorted), at stages 1, 8, 15, 30, 50 and 80,
//! seeds 1 to `--seeds` (default 20), so that lane W4-POOLS's comparison script can compare them with
//! `loot_pools.roll_crt` / `roll_pool_crt`. Run it with `OW_PARITY=reference` for that comparison. Output is game
//! data, so `<file>` must lie under the workspace's ignored `local/` (docs/LEGAL.md), as the Python tools refuse any
//! other `--output`: the workspace is the folder holding `Cargo.toml` and `crates/` above this binary (or above
//! `CARGO_MANIFEST_DIR` when built with an external `CARGO_TARGET_DIR`).
//!
//! `--python-sum` names the interpreter the oracle runs on (default 3.14; 3.12 and 3.13 share the 3.12 rule), because
//! CPython 3.12 and 3.14 add an int into a float sum differently and a pool's total depends on it (Reference mode;
//! `ow_items::pools::PySum`).
//!
//! The player state is one player in the given playthrough (default 0) and OP level (default 0), every level-cap
//! pack licensed. `--overlay` is refused: the roll reads tag streams, which overlays do not patch (as `--item-roll`).
//! Exit codes: 0 success, 1 a bad command line or a failed roll, 3 a layer not there yet (`NotYet`).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, AttrWorld, EvalCx, GlobalSlots, NumForms, WorldParts};
use ow_balance::offline::{
    GAME_REPLICATION_INFO_CLASS, GLOBALS_CLASS, OfflineWorld, PLAYER_CONTROLLER_CLASS,
    REPLICATION_INFO_CLASS,
};
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    Playthrough,
};
use ow_core::rand::{CrtRand, CrtStream, Rand15};
use ow_core::{NotYet, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_items::ItemError;
use ow_items::merge::RollData;
use ow_items::pools::{
    PARITY_PACKAGE, PARITY_STAGES, PoolData, PoolRequest, PySum, off_drop_json, parity_line,
    roll_pool,
};
use ow_items::registry::{CensusInput, Pv, Registry, build_from_census, python_path_text};
use ow_items::roll::{RollCx, RollWorld};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropId};

use super::NOT_PORTED;
use crate::args::Command;

const USAGE: &str = "usage: ow-package --item-pool <pool path> --cooked <install folder> --stage <n> --seed <n> \
[--count <n>] [--playthrough <index>] [--op-level <n>] [--package <file>] [--python-sum 3.12|3.14] | --item-pool \
--parity <file under local/> --cooked <install folder> [--seeds <n>] [--package <file>] [--python-sum 3.12|3.14]";

#[derive(Default)]
struct Line {
    pool: Option<String>,
    cooked: Option<String>,
    stage: Option<i32>,
    seed: Option<u32>,
    count: u32,
    playthrough: i32,
    op: i32,
    package: Option<String>,
    parity: Option<String>,
    seeds: u32,
    overlay: Option<String>,
    python_sum: Option<PySum>,
}

fn parse(command: &Command, args: &[String]) -> Result<Line, String> {
    let mut line = Line {
        count: 1,
        seeds: 20,
        ..Line::default()
    };
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == command.flag {
            // The pool path follows the flag unless another option does.
            if let Some(next) = args.get(i + 1).filter(|a| !a.starts_with("--")) {
                line.pool = Some(next.clone());
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        let value = || {
            args.get(i + 1)
                .cloned()
                .ok_or_else(|| format!("missing value for {arg}"))
        };
        let number = |v: String| -> Result<i64, String> {
            v.parse::<i64>()
                .map_err(|_| format!("{arg}: not a number: {v}"))
        };
        match arg {
            "--cooked" => line.cooked = Some(value()?),
            "--parity" => line.parity = Some(value()?),
            "--package" => line.package = Some(value()?),
            "--stage" => line.stage = Some(to_i32(number(value()?)?, arg)?),
            "--seed" => {
                let n = number(value()?)?;
                line.seed =
                    Some(u32::try_from(n).map_err(|_| format!("{arg}: out of range: {n}"))?);
            }
            "--count" => line.count = to_count(number(value()?)?, arg)?,
            "--seeds" => line.seeds = to_count(number(value()?)?, arg)?,
            "--playthrough" => line.playthrough = to_i32(number(value()?)?, arg)?,
            "--op-level" => line.op = to_i32(number(value()?)?, arg)?,
            "--overlay" => line.overlay = Some(value()?),
            "--python-sum" => {
                line.python_sum = Some(match value()?.as_str() {
                    "3.12" | "3.13" => PySum::Py312,
                    "3.14" => PySum::Py314,
                    other => return Err(format!("{arg}: 3.12, 3.13 or 3.14, not {other}")),
                })
            }
            _ => return Err(USAGE.to_string()),
        }
        i += 2;
    }
    Ok(line)
}

fn to_i32(n: i64, what: &str) -> Result<i32, String> {
    i32::try_from(n).map_err(|_| format!("{what}: out of range: {n}"))
}

fn to_count(n: i64, what: &str) -> Result<u32, String> {
    u32::try_from(n)
        .ok()
        .filter(|c| *c >= 1)
        .ok_or_else(|| format!("{what}: must be at least 1: {n}"))
}

pub fn run(command: &Command, args: &[String], mode: ParityMode) -> ExitCode {
    let line = match parse(command, args) {
        Ok(line) => line,
        Err(message) => return fail(&message),
    };
    if line.overlay.is_some() {
        // Architecture section 4: a layer not there yet is NotYet (exit 3), not a bad command line.
        let e = NotYet::not_ported(
            "--overlay on --item-pool: the pool roll reads tag streams, which overlays do not patch",
            ow_items::pools::RECORD,
        );
        eprintln!("ow-package (Rust): --item-pool: {e}");
        return ExitCode::from(NOT_PORTED);
    }
    let Some(cooked) = line.cooked.clone() else {
        return fail(USAGE);
    };
    let single = line.pool.is_some();
    if single == line.parity.is_some() || (single && (line.stage.is_none() || line.seed.is_none()))
    {
        return fail(USAGE);
    }
    if let Some(file) = &line.parity
        && let Err(message) = check_local(Path::new(file))
    {
        return fail(&message);
    }
    match execute(&line, Path::new(&cooked), mode) {
        Ok(()) => ExitCode::SUCCESS,
        Err(ItemError::NotYet(e)) => {
            eprintln!("ow-package (Rust): --item-pool: {e}");
            ExitCode::from(NOT_PORTED)
        }
        Err(e) => fail(&super::properties::error_text(&e)),
    }
}

/// The workspace's `local/` above `start`: the nearest folder that holds `Cargo.toml` and `crates/`, joined with
/// `local`.
fn find_workspace_local(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|d| d.join("Cargo.toml").is_file() && d.join("crates").is_dir())
        .map(|d| d.join("local"))
}

/// The workspace's `local/`: searches above this binary first, then falls back to `CARGO_MANIFEST_DIR` so builds with
/// an external `CARGO_TARGET_DIR` (or fresh worktrees without binaries under `target/`) still find the workspace root.
/// Fails closed with `None` if neither location lies inside a workspace holding `Cargo.toml` and `crates/`.
fn workspace_local() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(local) = find_workspace_local(&exe)
    {
        return Some(local);
    }
    find_workspace_local(Path::new(env!("CARGO_MANIFEST_DIR")))
}

/// A path's components with `.` dropped and `..` applied (lexically, as `Path.resolve` gives for a path whose
/// folders are not links), compared case-blind on Windows.
fn normal(path: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in path.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => {
                let text = other.as_os_str().to_string_lossy().into_owned();
                out.push(if cfg!(windows) {
                    text.to_ascii_lowercase()
                } else {
                    text
                });
            }
        }
    }
    out
}

/// Checks that `file` lies strictly inside `local` (never `local` itself, never via `..` escape, never a sibling with
/// the same prefix such as `local_other`).
fn check_local_against(file: &Path, local: &Path) -> Result<(), String> {
    let absolute =
        std::path::absolute(file).map_err(|e| format!("--parity: {}: {e}", file.display()))?;
    let (file_parts, local_parts) = (normal(&absolute), normal(local));
    if file_parts.len() > local_parts.len() && file_parts.starts_with(&local_parts) {
        Ok(())
    } else {
        Err(format!(
            "--parity must stay under {} (the output is game data)",
            local.display()
        ))
    }
}

/// `--parity <file>` writes game data: refuse a file outside the workspace's `local/` (as the Python tools refuse an
/// `--output` outside it).
fn check_local(file: &Path) -> Result<(), String> {
    let Some(local) = workspace_local() else {
        return Err(
            "--parity: no workspace (Cargo.toml) above this binary to hold local/".to_string(),
        );
    };
    check_local_against(file, &local)
}

fn fail(message: &str) -> ExitCode {
    eprintln!("ow-package: {message}");
    ExitCode::from(1)
}

/// A world with no engine objects: the store only (as `--item-roll`'s). Every evaluation that needs a world object
/// answers `NotYet`.
struct BareWorld {
    space: ObjectSpace,
    defs: DefStore,
    slots: GlobalSlots,
}

impl AttrWorld for BareWorld {
    fn parts(&mut self) -> WorldParts<'_> {
        WorldParts::new(&mut self.space, Some(&mut self.defs))
    }
    fn globals(&mut self) -> Result<ObjRef, AttrError> {
        Err(NotYet::layer_absent(
            "the engine globals (the offline world's classes are not laid out in this space)",
            "ow-object reflection of the WillowGame classes",
            ow_items::pools::RECORD,
        )
        .into())
    }
    fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
        Ok(None)
    }
    fn global_slots(&mut self) -> &mut GlobalSlots {
        &mut self.slots
    }
    fn attribute_changed(&mut self, _: ObjRef, _: PropId, _: NumForms) -> Result<(), AttrError> {
        Err(NotYet::layer_absent(
            "a change notification offline",
            "ow-world",
            ow_items::pools::RECORD,
        )
        .into())
    }
    fn rng(&mut self, s: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
        Err(NotYet::layer_absent(
            format!("a random source for {s:?}"),
            "ow-world",
            ow_items::pools::RECORD,
        )
        .into())
    }
}

fn snapshot(line: &Line, stage: i32) -> Result<BalanceSnapshot, ItemError> {
    Ok(BalanceSnapshot::new(
        Playthrough::from_index(line.playthrough)?,
        OpLevel::new(line.op)?,
        PlayerCount::SINGLE,
        ExpLevel::new(stage.clamp(1, 80)),
        GameStage(stage),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )?)
}

/// The offline world when its classes lay out from the store, else a bare one over the store.
fn world(defs: DefStore, base: BalanceSnapshot) -> Result<Box<dyn AttrWorld>, ItemError> {
    let mut defs = defs;
    let mut space = ObjectSpace::new();
    let laid_out = [
        PLAYER_CONTROLLER_CLASS,
        REPLICATION_INFO_CLASS,
        GAME_REPLICATION_INFO_CLASS,
        GLOBALS_CLASS,
    ]
    .iter()
    .all(|c| defs.class_id(&mut space, c).is_ok());
    if laid_out {
        return Ok(Box::new(OfflineWorld::new(space, Some(defs), base)?));
    }
    Ok(Box::new(BareWorld {
        space,
        defs,
        slots: GlobalSlots::default(),
    }))
}

struct Session {
    pools: PoolData,
    /// Off mode only: the registry and the values the balance expansion reads.
    reg: Option<Registry>,
    data: RollData,
    sys: AttributeSystem,
    world: Box<dyn AttrWorld>,
    mode: ParityMode,
}

impl Session {
    fn open(cooked: &Path, line: &Line, mode: ParityMode) -> Result<Session, ItemError> {
        let mut defs = DefStore::open(
            PathBuf::from(cooked),
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .map_err(ItemError::from)?;
        let census = defs.census().map_err(ItemError::from)?;
        let root = defs.packages().root().to_path_buf();
        let package = line.package.as_deref().unwrap_or(PARITY_PACKAGE);
        let pools = if mode == ParityMode::Reference {
            PoolData::new(PoolData::one_file(&census, &root, package))?
        } else {
            let mut p =
                PoolData::new(PoolData::from_files_and_startups(&census, &root, &[package]))?;
            p.initialize_class_drops(None)?;
            p
        };
        let (reg, data) = if mode == ParityMode::Reference {
            // The oracle reads no registry and no balance values.
            (None, RollData::new(&CensusInput::new(root.clone()))?)
        } else {
            let input = CensusInput::from_store(census, &root);
            let data = RollData::new(&input)?;
            let reg = build_from_census(input, &python_path_text(&root.to_string_lossy()));
            (Some(reg), data)
        };
        let sys = AttributeSystem::standard()?;
        let world = world(defs, snapshot(line, 1)?)?;
        Ok(Session {
            pools,
            reg,
            data,
            sys,
            world,
            mode,
        })
    }

    fn line(
        &mut self,
        line: &Line,
        pool: &str,
        stage: i32,
        seed: u32,
    ) -> Result<String, ItemError> {
        let snap = snapshot(line, stage)?;
        let path =
            ObjectPath::parse(pool).map_err(|e| ItemError::BadData(format!("{pool}: {e}")))?;
        let mut rng = CrtRand::new(seed);
        let mut rw = RollWorld::new(self.world.as_mut(), &mut rng, false);
        let mut cx = RollCx::new(
            &snap,
            EvalCx::new(&mut rw),
            &self.sys,
            &self.data,
            self.mode,
        );
        let mut request = PoolRequest::for_mode(self.mode);
        if let Some(rule) = line.python_sum {
            request = request.with_python_sum(rule);
        }
        if self.mode != ParityMode::Reference
            && let Some(class_drops) = self
                .pools
                .default_class_drop_context(usize::from(snap.players.get()))
        {
            request = request.with_class_drops(class_drops);
        }
        let drops = roll_pool(&self.pools, self.reg.as_ref(), &path, &request, &mut cx)?;
        if self.mode == ParityMode::Reference {
            return Ok(parity_line(pool, stage, seed, &drops));
        }
        let mut tree = ow_core::DetMap::new();
        tree.insert("pool".to_string(), Pv::Str(pool.to_string()));
        tree.insert("stage".to_string(), Pv::Int(i64::from(stage)));
        tree.insert("seed".to_string(), Pv::Int(i64::from(seed)));
        tree.insert(
            "drops".to_string(),
            Pv::List(drops.iter().map(off_drop_json).collect()),
        );
        Ok(Pv::Map(tree).to_json())
    }
}

/// `{"pool":...,"seed":...,"stage":...,"not_yet":"<missing>"}`.
fn not_yet_line(pool: &str, stage: i32, seed: u32, missing: &str) -> String {
    let mut out = String::from("{\"not_yet\":");
    out.push_str(&ow_core::fmt::json_quote_py(missing));
    out.push_str(",\"pool\":");
    out.push_str(&ow_core::fmt::json_quote_py(pool));
    out.push_str(&format!(",\"seed\":{seed},\"stage\":{stage}}}"));
    out
}

fn execute(line: &Line, cooked: &Path, mode: ParityMode) -> Result<(), ItemError> {
    let mut session = Session::open(cooked, line, mode)?;
    if let Some(pool) = &line.pool {
        let (Some(stage), Some(seed)) = (line.stage, line.seed) else {
            return Err(ItemError::BadData(USAGE.to_string()));
        };
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        for k in 0..line.count {
            let text = session.line(line, pool, stage, seed.wrapping_add(k))?;
            // Ignore a failed write (a closed pipe), as the other commands do.
            let _ = writeln!(out, "{text}");
        }
        let _ = out.flush();
        return Ok(());
    }
    let Some(file) = &line.parity else {
        return Err(ItemError::BadData(USAGE.to_string()));
    };
    let mut text = String::new();
    for pool in session.pools.parity_pools() {
        for stage in PARITY_STAGES {
            for seed in 1..=line.seeds {
                // A roll that answers NotYet is a line of its own, so one gap does not stop the batch.
                let roll = match session.line(line, &pool, stage, seed) {
                    Err(ItemError::NotYet(n)) => not_yet_line(&pool, stage, seed, &n.to_string()),
                    other => other?,
                };
                text.push_str(&roll);
                text.push('\n');
            }
        }
    }
    std::fs::write(file, text).map_err(|e| ItemError::BadData(format!("{file}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{Dispatch, dispatch};

    fn command() -> &'static Command {
        let args = vec!["--item-pool".to_string()];
        match dispatch(&args) {
            Dispatch::Run(c) => c,
            Dispatch::Usage => panic!("--item-pool is a command"),
        }
    }

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn bad_command_lines_fail_with_code_1() {
        let c = command();
        for line in [
            &["--item-pool"][..],
            &["--item-pool", "X.Y", "--cooked"],
            &["--item-pool", "X.Y", "--cooked", ".", "--stage", "8"],
            &[
                "--item-pool",
                "X.Y",
                "--cooked",
                ".",
                "--stage",
                "x",
                "--seed",
                "1",
            ],
            &[
                "--item-pool",
                "X.Y",
                "--cooked",
                ".",
                "--stage",
                "8",
                "--seed",
                "-1",
            ],
            &[
                "--item-pool",
                "X.Y",
                "--cooked",
                ".",
                "--stage",
                "8",
                "--seed",
                "1",
                "--count",
                "0",
            ],
            &[
                "--item-pool",
                "X.Y",
                "--cooked",
                ".",
                "--stage",
                "8",
                "--seed",
                "1",
                "--parity",
                "p.jsonl",
            ],
            &[
                "--item-pool",
                "--parity",
                "p.jsonl",
                "--cooked",
                ".",
                "--seeds",
                "0",
            ],
            &["--item-pool", "--bogus"],
        ] {
            assert_eq!(
                run(c, &args(line), ParityMode::Off),
                ExitCode::from(1),
                "{line:?}"
            );
        }
    }

    #[test]
    fn an_overlay_is_not_there_yet() {
        let line = args(&[
            "--item-pool",
            "X.Y",
            "--cooked",
            ".",
            "--stage",
            "8",
            "--seed",
            "1",
            "--overlay",
            "o.json",
        ]);
        assert_eq!(
            run(command(), &line, ParityMode::Off),
            ExitCode::from(NOT_PORTED)
        );
    }

    #[test]
    fn find_workspace_local_requires_cargo_toml_and_crates_dir() {
        let base = std::env::temp_dir().join(format!(
            "ow-cli-items-pools-ws-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let deep = base.join("a").join("b").join("c");
        std::fs::create_dir_all(&deep).unwrap();
        // Neither Cargo.toml nor crates/ exists above `deep`.
        assert_eq!(find_workspace_local(&deep), None);

        // Cargo.toml alone is not enough.
        std::fs::write(base.join("Cargo.toml"), "[workspace]\n").unwrap();
        assert_eq!(find_workspace_local(&deep), None);

        // Adding crates/ identifies `base` as the workspace root.
        std::fs::create_dir_all(base.join("crates")).unwrap();
        assert_eq!(find_workspace_local(&deep), Some(base.join("local")));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn check_local_against_rejects_escapes_and_sibling_prefixes() {
        let root = std::env::temp_dir().join(format!(
            "ow-cli-items-pools-guard-{}",
            std::process::id()
        ));
        let local = root.join("local");
        assert!(check_local_against(&local.join("sub").join("out.jsonl"), &local).is_ok());
        assert!(check_local_against(&local.join("a").join("..").join("out.jsonl"), &local).is_ok());
        assert!(check_local_against(&local, &local).is_err());
        assert!(check_local_against(&local.join("a").join(".."), &local).is_err());
        assert!(check_local_against(&local.join("..").join("out.jsonl"), &local).is_err());
        assert!(check_local_against(&local.join("sub").join("..").join("..").join("out.jsonl"), &local).is_err());
        assert!(check_local_against(&root.join("local_other").join("out.jsonl"), &local).is_err());
    }

    #[test]
    fn the_parity_file_stays_under_local() {
        let local = workspace_local().unwrap();
        assert!(check_local(&local.join("p2").join("x.jsonl")).is_ok());
        assert!(check_local(&local.join("..").join("x.jsonl")).is_err());
        assert!(check_local(&local).is_err());
        assert!(check_local(&std::env::temp_dir().join("x.jsonl")).is_err());
        let refused = args(&["--item-pool", "--parity", "x.jsonl", "--cooked", "."]);
        assert_eq!(
            run(command(), &refused, ParityMode::Reference),
            ExitCode::from(1)
        );
        let bad_rule = args(&[
            "--item-pool",
            "X.Y",
            "--cooked",
            ".",
            "--stage",
            "8",
            "--seed",
            "1",
            "--python-sum",
            "2.7",
        ]);
        assert_eq!(
            run(command(), &bad_rule, ParityMode::Reference),
            ExitCode::from(1)
        );
    }

    #[test]
    fn an_empty_install_has_no_pool() {
        // No package holds the pool: a failed roll (exit 1); the parity batch has no pool and writes no line.
        let dir = std::env::temp_dir().join(format!("ow-cli-items-pools-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.to_string_lossy().to_string();
        let single = args(&[
            "--item-pool",
            "X.Y",
            "--cooked",
            &d,
            "--stage",
            "8",
            "--seed",
            "1",
        ]);
        assert_eq!(
            run(command(), &single, ParityMode::Reference),
            ExitCode::from(1)
        );
        let out = workspace_local()
            .unwrap()
            .join(format!("ow-cli-items-pools-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        let file = out.join("parity.jsonl");
        let f = file.to_string_lossy().to_string();
        let batch = args(&["--item-pool", "--parity", &f, "--cooked", &d]);
        assert_eq!(
            run(command(), &batch, ParityMode::Reference),
            ExitCode::SUCCESS
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
        let _ = std::fs::remove_dir_all(&out);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Sol r1 Finding #1: `Session::open` initializes runtime class drops in Off mode (and `Session::line` supplies
    /// `ClassDropContext`) so a stock-shaped empty global class mod pool drops items in Off while Reference stays empty.
    #[test]
    fn off_session_initializes_class_drops_and_rolls_stock_empty_class_mod_pool() {
        use ow_package::testkit::{Export, PackageBuilder, ints};

        let dir = std::env::temp_dir().join(format!("ow-cli-items-pools-cm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cooked = dir.join("WillowGame/CookedPCConsole");
        std::fs::create_dir_all(&cooked).unwrap();

        // Build a minimal Startup.upk with an empty global CommonClassMods pool, a Siren PlayerClassIdentifierDefinition,
        // a GlobalsDefinition referencing all 6 base class mod pools, and a rollable Shield balance inside Siren's pool.
        let mut p = PackageBuilder::new_empty();
        let none = p.none();
        let core = p.add_import("Core", "Package", 0, "Core");
        let wg_pkg = p.add_import("Core", "Package", 0, "WillowGame");
        let cls_mfr = p.add_import("Core", "Class", wg_pkg, "ManufacturerDefinition");
        let cls_def = p.add_import("Core", "Class", wg_pkg, "ShieldDefinition");
        let cls_bal = p.add_import("Core", "Class", wg_pkg, "InventoryBalanceDefinition");
        let cls_ip = p.add_import("Core", "Class", wg_pkg, "ItemPoolDefinition");
        let cls_gd = p.add_import("Core", "Class", wg_pkg, "GlobalsDefinition");
        let cls_pc = p.add_import("Core", "Class", wg_pkg, "PlayerClassIdentifierDefinition");
        let _ = core;

        let empty_body = || {
            let mut b = ints(&[0]);
            b.extend_from_slice(&none);
            b
        };
        let init_struct = |p: &mut PackageBuilder, c: f32| -> Vec<u8> {
            let mut b = Vec::new();
            b.extend(p.float_tag("BaseValueConstant", c));
            b.extend(p.float_tag("BaseValueScaleConstant", 1.0));
            b.extend_from_slice(&none);
            b
        };
        let mfr = p.add_export(cls_mfr, "ToyMfr", empty_body());
        let def = p.add_export(cls_def, "ToyShieldDef", empty_body());
        let bal = {
            let mut need = Vec::new();
            need.extend(p.int_tag("MinGameStage", 1));
            need.extend(p.int_tag("MaxGameStage", 50));
            need.extend_from_slice(&none);
            let mut grade = Vec::new();
            grade.extend(p.struct_tag("GameStageRequirement", "GameStageRequirement", &need));
            let sp = init_struct(&mut p, 1.0);
            grade.extend(p.struct_tag("MinSpawnProbabilityModifier", "AttributeInitializationData", &sp));
            grade.extend(p.struct_tag("MaxSpawnProbabilityModifier", "AttributeInitializationData", &sp));
            grade.extend_from_slice(&none);
            let mut mgd = Vec::new();
            mgd.extend(p.object_tag("Manufacturer", mfr));
            mgd.extend(p.array_tag("Grades", 1, &grade));
            mgd.extend_from_slice(&none);
            let mut body = ints(&[0]);
            body.extend(p.object_tag("InventoryDefinition", def));
            body.extend(p.array_tag("Manufacturers", 1, &mgd));
            body.extend_from_slice(&none);
            p.add_export(cls_bal, "ToyCMBal", body)
        };
        let cm_fields = [
            ("CommonClassMods", "Siren_01", "Pool_ClassMod_01_Common"),
            ("UncommonClassMods", "Siren_02", "Pool_ClassMod_02_Uncommon"),
            ("RareClassMods", "Siren_03", "Pool_ClassMod_04_Rare"),
            ("VeryRareClassMods", "Siren_04", "Pool_ClassMod_05_VeryRare"),
            ("LegendaryClassMods", "Siren_05", "Pool_ClassMod_06_Legendary"),
            ("SlayerOfTerramorphousClassMods", "Siren_06", "Pool_ClassMod_06_SlayerOfTerramorphous"),
        ];
        let mut gd_body = ints(&[0]);
        let mut pc_body = ints(&[0]);
        for (field, per_name, glob_name) in cm_fields {
            let mut bid = Vec::new();
            bid.extend(p.object_tag("InvBalanceDefinition", bal));
            let pr = init_struct(&mut p, 1.0);
            bid.extend(p.struct_tag("Probability", "AttributeInitializationData", &pr));
            bid.extend(p.bool_tag("bDropOnDeath", true));
            bid.extend_from_slice(&none);
            let mut sub_body = ints(&[0]);
            let qty = init_struct(&mut p, 1.0);
            sub_body.extend(p.struct_tag("Quantity", "AttributeInitializationData", &qty));
            sub_body.extend(p.array_tag("BalancedItems", 1, &bid));
            sub_body.extend_from_slice(&none);
            let sub = p.add_export(cls_ip, per_name, sub_body);
            // Stock global pool is EMPTY (no BalancedItems in package).
            let mut g_body = ints(&[0]);
            let qty2 = init_struct(&mut p, 1.0);
            g_body.extend(p.struct_tag("Quantity", "AttributeInitializationData", &qty2));
            g_body.extend_from_slice(&none);
            let glob = p.add_export(cls_ip, glob_name, g_body);
            gd_body.extend(p.object_tag(field, glob));
            pc_body.extend(p.object_tag(field, sub));
        }
        gd_body.extend_from_slice(&none);
        pc_body.extend_from_slice(&none);
        p.add_export_with(Export::new(cls_gd, "Globals", gd_body));
        p.add_export_with(Export::new(cls_pc, "Siren", pc_body));
        std::fs::write(cooked.join("Startup.upk"), p.build()).unwrap();

        let line = Line {
            count: 1,
            seeds: 1,
            ..Line::default()
        };
        let mut off = Session::open(&dir, &line, ParityMode::Off).unwrap();
        assert!(off.pools.class_drops_initialized());
        let out_off = off.line(&line, "Pool_ClassMod_01_Common", 8, 1).unwrap();
        assert!(
            out_off.contains("ToyCMBal"),
            "Off CLI session must populate and roll stock empty class mod pool: {out_off}"
        );

        let mut ref_sess = Session::open(&dir, &line, ParityMode::Reference).unwrap();
        assert!(!ref_sess.pools.class_drops_initialized());
        let out_ref = ref_sess.line(&line, "Pool_ClassMod_01_Common", 8, 1).unwrap();
        assert!(
            out_ref.contains("\"drops\":[]"),
            "Reference CLI session must stay unchanged on raw empty package pool: {out_ref}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Sol r2 Finding #2: CLI `Session::open(..., Off)` loads `Startup.upk` and installed DLC `*_Startup_SF.upk`
    /// packages together so an Aster sub-pool in `Aster_Startup_SF.upk` associates onto a
    /// `PlayerClassIdentifierDefinition` exported from `Startup.upk`.
    #[test]
    fn off_session_associates_aster_subpool_across_startup_and_dlc_packages() {
        use ow_package::testkit::{PackageBuilder, ints};

        let dir = std::env::temp_dir().join(format!("ow-cli-items-pools-aster-xpkg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let base_dir = dir.join("WillowGame/CookedPCConsole");
        let dlc_dir = dir.join("DLC/Aster/Compat/Content");
        std::fs::create_dir_all(&base_dir).unwrap();
        std::fs::create_dir_all(&dlc_dir).unwrap();

        // Package 1 (Startup.upk): exports GD_PlayerClassId.Siren only.
        let startup_bytes = {
            let mut p = PackageBuilder::new_empty();
            let none = p.none();
            let wg = p.add_import("Core", "Package", 0, "WillowGame");
            let cls_pc = p.add_import("Core", "Class", wg, "PlayerClassIdentifierDefinition");
            let mut body = ints(&[0]);
            body.extend_from_slice(&none);
            p.add_export(cls_pc, "GD_PlayerClassId.Siren", body);
            p.build()
        };

        // Package 2 (DLC/Aster/Compat/Content/Aster_Startup_SF.upk): exports Aster global pool + Siren Aster sub-pool
        // + ClassModBalanceDefinition -> ClassModDefinition (RequiredPlayerClass -> import GD_PlayerClassId.Siren).
        let aster_bytes = {
            let mut p = PackageBuilder::new_empty();
            let none = p.none();
            let wg = p.add_import("Core", "Package", 0, "WillowGame");
            let cls_ip = p.add_import("Core", "Class", wg, "ItemPoolDefinition");
            let cls_cm_bal = p.add_import("Core", "Class", wg, "ClassModBalanceDefinition");
            let cls_cm_def = p.add_import("Core", "Class", wg, "ClassModDefinition");
            let siren_imp = p.add_import("Core", "Object", 0, "GD_PlayerClassId.Siren");

            let init_struct = |p: &mut PackageBuilder, c: f32| -> Vec<u8> {
                let mut b = Vec::new();
                b.extend(p.float_tag("BaseValueConstant", c));
                b.extend(p.float_tag("BaseValueScaleConstant", 1.0));
                b.extend_from_slice(&none);
                b
            };
            let mut def_body = ints(&[0]);
            def_body.extend(p.object_tag("RequiredPlayerClass", siren_imp));
            def_body.extend_from_slice(&none);
            let cm_def = p.add_export(cls_cm_def, "CM.Def_Siren_Aster", def_body);

            let mut bal_body = ints(&[0]);
            bal_body.extend(p.array_tag("ClassModDefinitions", 1, &ints(&[cm_def])));
            bal_body.extend_from_slice(&none);
            let cm_bal = p.add_export(cls_cm_bal, "CM.Bal_Siren_Aster", bal_body);

            let mut bid = Vec::new();
            bid.extend(p.object_tag("InvBalanceDefinition", cm_bal));
            let pr = init_struct(&mut p, 1.0);
            bid.extend(p.struct_tag("Probability", "AttributeInitializationData", &pr));
            bid.extend(p.bool_tag("bDropOnDeath", true));
            bid.extend_from_slice(&none);
            let mut sub_body = ints(&[0]);
            let q = init_struct(&mut p, 1.0);
            sub_body.extend(p.struct_tag("Quantity", "AttributeInitializationData", &q));
            sub_body.extend(p.array_tag("BalancedItems", 1, &bid));
            sub_body.extend_from_slice(&none);
            p.add_export(
                cls_ip,
                "GD_Aster_ItemPools.ClassModPools.Pool_ClassMod_Siren_Aster",
                sub_body,
            );

            let mut glob_body = ints(&[0]);
            let q2 = init_struct(&mut p, 1.0);
            glob_body.extend(p.struct_tag("Quantity", "AttributeInitializationData", &q2));
            glob_body.extend_from_slice(&none);
            p.add_export(cls_ip, ow_items::pools::ASTER_CLASS_MOD_POOL, glob_body);
            p.build()
        };

        std::fs::write(base_dir.join("Startup.upk"), startup_bytes).unwrap();
        std::fs::write(dlc_dir.join("Aster_Startup_SF.upk"), aster_bytes).unwrap();

        let line = Line {
            count: 1,
            seeds: 1,
            ..Line::default()
        };
        let off = Session::open(&dir, &line, ParityMode::Off).unwrap();
        assert_eq!(
            off.pools.aster_class_mods("GD_PlayerClassId.Siren"),
            Some("GD_Aster_ItemPools.ClassModPools.Pool_ClassMod_Siren_Aster"),
            "CLI Off session must associate Aster sub-pool across Startup.upk and Aster_Startup_SF.upk"
        );
        let ref_sess = Session::open(&dir, &line, ParityMode::Reference).unwrap();
        assert!(!ref_sess.pools.class_drops_initialized());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
