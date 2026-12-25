//! Owner: lane H2-SCENE (moved by lane LINK-2-HEADLESS-MOVER, decision 2026-11-19-66). The scene loader's two
//! installed-game drivers, `#[ignore]`d: they read `OW_BL2_ROOT` and write their reports under ignored `local/p2/`,
//! never into a tracked file. The loader moved to `ow_assets::scene`; these stay here because they use `ow-host`'s
//! install, material and lighting modules.

use ow_assets::scene::*;
use ow_core::fmt::fmt_py_repr;
use ow_core::{DetMap, DetSet, OrderedMap, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use std::fmt::Write as _;
use std::path::Path;

// ------------------------------------------------------------------------------------------ installed driver

/// Floats as Python's `repr` prints the same `f64` (`ow_core::fmt`), so the TSV compares with the tool's JSON.
fn num(x: f32) -> String {
    fmt_py_repr(f64::from(x))
}

fn pose_columns(pose: &Pose) -> String {
    match pose {
        Pose::Attached { actor, component } => format!(
            "attached\t{} {} {}\t{} {} {}\t{} {} {} {}\t{} {} {}\t{} {} {}\t{} {} {} {}",
            num(actor.location[0]),
            num(actor.location[1]),
            num(actor.location[2]),
            actor.rotation.pitch,
            actor.rotation.yaw,
            actor.rotation.roll,
            num(actor.draw_scale),
            num(actor.draw_scale3d[0]),
            num(actor.draw_scale3d[1]),
            num(actor.draw_scale3d[2]),
            num(component.translation[0]),
            num(component.translation[1]),
            num(component.translation[2]),
            component.rotation.pitch,
            component.rotation.yaw,
            component.rotation.roll,
            num(component.scale),
            num(component.scale3d[0]),
            num(component.scale3d[1]),
            num(component.scale3d[2]),
        ),
        Pose::Collection {
            matrix,
            scale3d,
            scale,
            scale_source,
        } => {
            let m: Vec<String> = matrix.iter().map(|&v| num(v)).collect();
            format!(
                "collection\t{}\t{} {} {} {}\t{scale_source:?}",
                m.join(" "),
                num(scale3d[0]),
                num(scale3d[1]),
                num(scale3d[2]),
                num(*scale),
            )
        }
    }
}

/// Sanctuary on the installed game: resolves the install via unified env vars / Steam defaults. Run with
/// `cargo test --release -p ow-host --locked -- --ignored sanctuary_on_the_installed_game`.
#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT / unified discovery); writes local/p2/h2-scene/"]
fn sanctuary_on_the_installed_game() {
    let install = resolve_local_bl2_install();
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/p2/h2-scene");
    std::fs::create_dir_all(&out).expect("the output folder");
    let started = std::time::Instant::now();
    let mut defs = DefStore::open(
        install.cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("the store");
    let mut space = ObjectSpace::new();
    let assets = SceneAssets::new(install.cooked.clone());
    let map = PackageName::parse("Sanctuary_P").unwrap();
    let scene = Scene::load(&mut defs, &mut space, &assets, &map).expect("the scene");
    let load_time = started.elapsed();

    let mut tsv = String::new();
    for (key, p) in scene.placements.iter() {
        let _ = writeln!(
            tsv,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}",
            scene.levels[key.level as usize].name,
            p.path,
            p.owner_class,
            p.mesh,
            u8::from(p.hidden.hidden_game),
            u8::from(p.hidden.owner_hidden),
            pose_columns(&p.pose)
        );
    }
    std::fs::write(out.join("placements.tsv"), tsv).expect("placements.tsv");
    let mut excluded = String::new();
    for (key, e) in scene.excluded.iter() {
        let _ = writeln!(
            excluded,
            "{}\t{}\t{:?}",
            scene.levels[key.level as usize].name, e.path, e.reason
        );
    }
    std::fs::write(out.join("excluded.tsv"), excluded).expect("excluded.tsv");
    let mut meshes = String::new();
    for (path, m) in scene.meshes.iter() {
        let sections = match &m.status {
            MeshStatus::Decoded(mesh) => mesh.lods.first().map_or(0, |l| l.sections.len()),
            _ => 0,
        };
        let _ = writeln!(
            meshes,
            "{path}	{}	{}	{sections}",
            m.holder.as_ref().map_or("-", |h| h.file.as_str()),
            m.lod0_triangles().map_or(-1, |t| t as i64)
        );
    }
    std::fs::write(out.join("meshes.tsv"), meshes).expect("meshes.tsv");
    let mut materials = String::new();
    for p in scene.placements.values() {
        let effective = scene.effective_materials(p);
        let textures: Vec<&str> = effective
            .iter()
            .flatten()
            .filter_map(|m| scene.materials.get(m.as_str()))
            .flat_map(|m| m.textures.iter().map(|t| t.path.as_str()))
            .collect();
        let _ = writeln!(materials, "{}	{}", p.path, textures.join(" "));
    }
    std::fs::write(out.join("placement_textures.tsv"), materials).expect("placement_textures.tsv");

    // Every named texture decoded once and dropped.
    let decode_started = std::time::Instant::now();
    let mut decoded = 0usize;
    let mut texture_failures: DetMap<String, usize> = DetMap::new();
    let mut decoded_set = DetSet::new();
    for path in scene.textures.keys() {
        match scene.decode_texture(&defs, path) {
            Ok(_) => {
                decoded += 1;
                decoded_set.insert(path.clone());
            }
            Err(e) => *texture_failures.entry(e.to_string()).or_insert(0) += 1,
        }
    }
    let decode_time = decode_started.elapsed();

    let s = scene.summary();
    let mut r = String::new();
    let _ = writeln!(
        r,
        "# H2 scene report: {} (local, game-derived counts only)",
        scene.map
    );
    let _ = writeln!(
        r,
        "load {} ms, texture decode {} ms",
        load_time.as_millis(),
        decode_time.as_millis()
    );
    let levels: Vec<&str> = scene.levels.iter().map(|l| l.name.as_str()).collect();
    let _ = writeln!(r, "levels ({}): {}", levels.len(), levels.join(", "));
    let _ = writeln!(
        r,
        "placements {} hidden {} drawn {}",
        s.placements,
        s.hidden,
        s.placements - s.hidden
    );
    let hidden_game = scene
        .placements
        .values()
        .filter(|p| p.hidden.hidden_game)
        .count();
    let owner_hidden = scene
        .placements
        .values()
        .filter(|p| p.hidden.owner_hidden)
        .count();
    let movers_hidden = scene
        .placements
        .values()
        .filter(|p| p.is_hidden() && p.owner_class == "Engine.InterpActor")
        .count();
    let _ = writeln!(
        r,
        "hidden by HiddenGame {hidden_game}, by owner bHidden {owner_hidden}, hidden InterpActor placements {movers_hidden}"
    );
    let mut per_level: OrderedMap<String, usize> = OrderedMap::new();
    for (key, _) in scene.placements.iter() {
        let name = scene.levels[key.level as usize].name.clone();
        let n = per_level.get(name.as_str()).copied().unwrap_or(0);
        per_level.insert(name, n + 1);
    }
    for (name, n) in per_level.iter() {
        let _ = writeln!(r, "  {name}: {n}");
    }
    let mut owners: OrderedMap<String, usize> = OrderedMap::new();
    for p in scene.placements.values() {
        let n = owners.get(p.owner_class.as_str()).copied().unwrap_or(0);
        owners.insert(p.owner_class.clone(), n + 1);
    }
    for (name, n) in owners.iter() {
        let _ = writeln!(r, "  owner {name}: {n}");
    }
    let mut reasons: DetMap<String, usize> = DetMap::new();
    for e in scene.excluded.values() {
        let reason = match &e.reason {
            Exclusion::LoadFailed(t) => format!("LoadFailed: {t}"),
            other => format!("{other:?}"),
        };
        *reasons.entry(reason).or_insert(0) += 1;
    }
    let _ = writeln!(r, "excluded {}", scene.excluded.len());
    for (reason, n) in &reasons {
        let _ = writeln!(r, "  {n} {reason}");
    }
    let _ = writeln!(
        r,
        "meshes {} (drawn {}), decoded {}, not yet {}, refused {}",
        s.meshes, s.meshes_drawn, s.meshes_decoded, s.meshes_not_yet, s.meshes_refused
    );
    let mut refusals: DetMap<String, usize> = DetMap::new();
    for m in scene.meshes.values() {
        if let MeshStatus::Refused(e) = &m.status {
            *refusals.entry(e.to_string()).or_insert(0) += 1;
        }
    }
    for (reason, n) in &refusals {
        let _ = writeln!(r, "  mesh refused {n}: {reason}");
    }
    let _ = writeln!(
        r,
        "triangles (LOD 0) all {} drawn {}",
        s.triangles_all, s.triangles_drawn
    );
    let mut material_status: DetMap<String, usize> = DetMap::new();
    for m in scene.materials.values() {
        let k = match &m.status {
            MaterialStatus::Read => "read".to_string(),
            MaterialStatus::NotYet(n) => format!("not yet: {}", n.what),
            MaterialStatus::Failed(t) => format!("failed: {t}"),
        };
        *material_status.entry(k).or_insert(0) += 1;
    }
    let _ = writeln!(r, "materials {}", scene.materials.len());
    for (k, n) in &material_status {
        let _ = writeln!(r, "  {n} {k}");
    }
    let drawn_decoded = scene
        .placements
        .values()
        .filter(|p| !p.is_hidden())
        .flat_map(|p| scene.effective_materials(p))
        .flatten()
        .filter_map(|m| scene.materials.get(m.as_str()))
        .flat_map(|m| m.textures.iter().map(|t| &t.path))
        .filter(|t| decoded_set.contains(*t))
        .collect::<DetSet<_>>()
        .len();
    let _ = writeln!(
        r,
        "textures named {} (by all placements {}, by drawn {}), decoded {} (of the drawn set {}), failed {}",
        s.textures_named,
        s.textures_all,
        s.textures_drawn,
        decoded,
        drawn_decoded,
        s.textures_named - decoded
    );
    for (reason, n) in &texture_failures {
        let _ = writeln!(r, "  texture failed {n}: {reason}");
    }
    let mut classes: DetMap<String, usize> = DetMap::new();
    for t in scene.textures.values() {
        *classes.entry(t.class.clone()).or_insert(0) += 1;
    }
    for (class, n) in &classes {
        let _ = writeln!(r, "  texture class {class}: {n}");
    }
    let _ = writeln!(r, "player starts {}", scene.player_starts.len());
    for (key, p) in scene.player_starts.iter() {
        let _ = writeln!(
            r,
            "  {}:{} {} at {} {} {} yaw {}",
            scene.levels[key.level as usize].name,
            p.path,
            p.class,
            num(p.pose.location[0]),
            num(p.pose.location[1]),
            num(p.pose.location[2]),
            p.pose.rotation.yaw
        );
    }
    let _ = writeln!(r, "lights (components by class)");
    for (class, n) in scene.lights.iter() {
        let _ = writeln!(
            r,
            "  {class}: {} ({} in collections)",
            n.total, n.in_collections
        );
    }
    let _ = writeln!(r, "terrains {}", scene.terrains.len());
    for (key, t) in scene.terrains.iter() {
        let _ = writeln!(
            r,
            "  {}:{} components {}",
            scene.levels[key.level as usize].name, t.path, t.components
        );
    }
    let _ = writeln!(r, "models (BSP) by level");
    for (level, m) in scene.models.iter() {
        let _ = writeln!(
            r,
            "  {}: {} models, {} components",
            scene.levels[*level as usize].name, m.models, m.components
        );
    }
    let _ = writeln!(r, "gaps {}", scene.gaps.len());
    for ((part, what), n) in &s.gaps {
        let _ = writeln!(r, "  {part:?} {n}: {what}");
    }
    std::fs::write(out.join("report.md"), &r).expect("report.md");
    print!("{r}");
}

/// A `fmt::Write` sink that keeps only the FNV-1a 64 digest and the length of what is written.
struct Digest {
    hash: u64,
    bytes: u64,
}

impl Digest {
    fn of(value: &dyn std::fmt::Debug) -> (u64, u64) {
        let mut d = Digest {
            hash: 0xcbf2_9ce4_8422_2325,
            bytes: 0,
        };
        let _ = write!(d, "{value:?}");
        (d.hash, d.bytes)
    }
}

impl std::fmt::Write for Digest {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        for b in s.bytes() {
            self.hash ^= u64::from(b);
            self.hash = self.hash.wrapping_mul(0x0100_0000_01b3);
        }
        self.bytes += s.len() as u64;
        Ok(())
    }
}

/// Lane FIX-SCENE-LOAD: Sanctuary's load times, and digests of everything the loads answer (the whole `Debug` output
/// of the scene, the material library and the lights), so that a speed-up can be shown to change no answer. Writes
/// `local/p2/scene-load/<OW_RUN_TAG or "run">.txt`. Run with
/// `cargo test --release -p ow-host --locked -- --ignored sanctuary_load_digest_on_the_installed_game --nocapture`.
#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT / unified discovery); writes local/p2/scene-load/"]
fn sanctuary_load_digest_on_the_installed_game() {
    use crate::lighting::SceneLights;
    use crate::material::MaterialLibrary;
    let install = resolve_local_bl2_install();
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/p2/scene-load");
    std::fs::create_dir_all(&out).expect("the output folder");
    let tag = std::env::var("OW_RUN_TAG").unwrap_or_else(|_| "run".into());
    let started = std::time::Instant::now();
    let mut defs = DefStore::open(
        install.cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("the store");
    let opened = started.elapsed();
    let mut space = ObjectSpace::new();
    let assets = SceneAssets::new(install.cooked.clone());
    let map = PackageName::parse("Sanctuary_P").unwrap();
    let scene = Scene::load(&mut defs, &mut space, &assets, &map).expect("the scene");
    let loaded = started.elapsed();
    let library = MaterialLibrary::read(&mut defs, &mut space, &scene);
    let materials = started.elapsed();
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let lit = started.elapsed();
    let ms = |d: std::time::Duration| d.as_millis();
    let mut r = String::new();
    let _ = writeln!(
        r,
        "# Sanctuary load ({tag}; local, timings and digests only)"
    );
    let _ = writeln!(
        r,
        "store open {} ms; Scene::load {} ms; MaterialLibrary::read {} ms; SceneLights::read {} ms; total {} ms",
        ms(opened),
        ms(loaded - opened),
        ms(materials - loaded),
        ms(lit - materials),
        ms(lit)
    );
    for (what, value) in [
        ("scene", &scene as &dyn std::fmt::Debug),
        ("materials", &library),
        ("lights", &lights),
    ] {
        let (hash, bytes) = Digest::of(value);
        let _ = writeln!(r, "digest {what}: {hash:016x} over {bytes} bytes");
    }
    std::fs::write(out.join(format!("{tag}.txt")), &r).expect("the report");
    print!("{r}");
}

// ------------------------------------------------------------------------------------------ WC2 outdoor map readiness

/// RAII temp-directory guard for synthetic multi-map tests (AGENTS.md rule 9).
struct TempDirGuard(std::path::PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Unified env vars checked in priority order for local Borderlands 2 install / cooked discovery.
const BL2_INSTALL_ENV_VARS: &[&str] = &[
    "OW_COOKED_DIR",
    "BL2_COOKED",
    "OW_BL2_ROOT",
    "OPENWILLOW_BL2",
    "BL2_ROOT",
    "OW_GAME_DIR",
    "BL2_GAME_DIR",
];

/// Resolves a candidate path that may be either an install root (`WillowGame/CookedPCConsole` or
/// `steamassets/willowgame/cookedpcconsole`, case-insensitive) or a direct cooked package directory.
fn resolve_install_candidate(candidate: &Path) -> Option<crate::Install> {
    if let Ok(install) = crate::find_install(candidate) {
        return Some(install);
    }
    if !candidate.is_dir() {
        return None;
    }
    for name in crate::REQUIRED_PACKAGES {
        let pkg = ow_core::install::resolve_or_join(candidate, name).ok()?;
        if !pkg.is_file() {
            return None;
        }
    }
    let root = candidate
        .parent()
        .and_then(|p| {
            let parent_name = p.file_name()?.to_str()?;
            if parent_name.eq_ignore_ascii_case("WillowGame") {
                p.parent().map(|gp| {
                    let gp_name = gp.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if gp_name.eq_ignore_ascii_case("steamassets") {
                        gp.parent().unwrap_or(gp)
                    } else {
                        gp
                    }
                })
            } else {
                None
            }
        })
        .unwrap_or(candidate);
    Some(crate::Install {
        root: root.to_path_buf(),
        cooked: candidate.to_path_buf(),
    })
}

/// Pure helper that picks the first valid Borderlands 2 install from ordered env values and fallback roots.
fn resolve_install_from_candidates(
    env_candidates: impl IntoIterator<Item = std::path::PathBuf>,
    fallback_candidates: impl IntoIterator<Item = std::path::PathBuf>,
) -> Option<crate::Install> {
    for candidate in env_candidates.into_iter().chain(fallback_candidates) {
        if let Some(install) = resolve_install_candidate(&candidate) {
            return Some(install);
        }
    }
    None
}

/// Builds the cross-platform Windows + Linux Steam fallback list for Borderlands 2 installs.
fn steam_fallback_install_roots(home: Option<&Path>) -> Vec<std::path::PathBuf> {
    let mut roots = vec![
        std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
        std::path::PathBuf::from(r"C:\Program Files\Steam\steamapps\common\Borderlands 2"),
        std::path::PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
        std::path::PathBuf::from(r"E:\SteamLibrary\steamapps\common\Borderlands 2"),
        std::path::PathBuf::from(r"F:\SteamLibrary\steamapps\common\Borderlands 2"),
        std::path::PathBuf::from(r"C:\SteamLibrary\steamapps\common\Borderlands 2"),
        std::path::PathBuf::from("/mnt/games/SteamLibrary/steamapps/common/Borderlands 2"),
    ];
    if let Some(h) = home {
        roots.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        roots.push(h.join(".steam/debian-installation/steamapps/common/Borderlands 2"));
        roots.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
    }
    roots
}

/// Resolves the local Borderlands 2 installation from unified env vars or Windows/Linux Steam paths.
fn resolve_local_bl2_install() -> crate::Install {
    let env_candidates: Vec<std::path::PathBuf> = BL2_INSTALL_ENV_VARS
        .iter()
        .filter_map(std::env::var_os)
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .collect();
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let fallbacks = steam_fallback_install_roots(home.as_deref());
    resolve_install_from_candidates(env_candidates, fallbacks).unwrap_or_else(|| {
        panic!(
            "BL2 install not found; checked env vars {:?} and standard Windows/Linux Steam paths",
            BL2_INSTALL_ENV_VARS
        )
    })
}

/// AI-assisted (Antigravity / Gemini Helium Medium).
/// Synthetic check verifying unified Windows + Linux Steam install & direct cooked discovery.
#[test]
fn unified_install_discovery_accepts_windows_and_linux_cooked_layouts() {
    let dir = std::env::temp_dir().join(format!(
        "ow-host-unified-install-discovery-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let _guard = TempDirGuard(dir.clone());

    let win_root = dir.join("win_bl2");
    let win_cooked = win_root.join("WillowGame").join("CookedPCConsole");
    std::fs::create_dir_all(&win_cooked).expect("create synthetic windows cooked dir");
    for name in crate::REQUIRED_PACKAGES {
        std::fs::write(win_cooked.join(name), b"").expect("write synthetic core package");
    }

    let linux_root = dir.join("linux_bl2");
    let linux_cooked = linux_root
        .join("steamassets")
        .join("willowgame")
        .join("cookedpcconsole");
    std::fs::create_dir_all(&linux_cooked).expect("create synthetic linux cooked dir");
    for name in crate::REQUIRED_PACKAGES {
        std::fs::write(linux_cooked.join(name.to_ascii_lowercase()), b"")
            .expect("write synthetic lowercase core package");
    }

    let resolved_win = resolve_install_from_candidates([win_root.clone()], std::iter::empty())
        .expect("windows install root must resolve");
    assert_eq!(resolved_win.cooked, win_cooked);
    assert_eq!(resolved_win.root, win_root);

    let resolved_linux =
        resolve_install_from_candidates([linux_root.clone()], std::iter::empty())
            .expect("linux steamassets install root must resolve");
    assert!(resolved_linux.cooked.is_dir());
    assert!(resolved_linux.cooked.to_string_lossy().eq_ignore_ascii_case(&linux_cooked.to_string_lossy()));
    assert_eq!(resolved_linux.root, linux_root);

    let direct_win = resolve_install_from_candidates([win_cooked.clone()], std::iter::empty())
        .expect("direct windows cooked dir must resolve");
    assert_eq!(direct_win.cooked, win_cooked);
    assert_eq!(direct_win.root, win_root);

    let direct_linux = resolve_install_from_candidates([linux_cooked.clone()], std::iter::empty())
        .expect("direct linux cooked dir must resolve");
    assert_eq!(direct_linux.cooked, linux_cooked);
    assert_eq!(direct_linux.root, linux_root);

    let fallback_hit = resolve_install_from_candidates(
        [dir.join("does_not_exist")],
        [linux_root.clone()],
    )
    .expect("fallback must resolve after missing env candidate");
    assert!(fallback_hit.cooked.is_dir());
    assert!(fallback_hit.cooked.to_string_lossy().eq_ignore_ascii_case(&linux_cooked.to_string_lossy()));

    let linux_fallbacks = steam_fallback_install_roots(Some(Path::new("/virtual/account")));
    assert!(linux_fallbacks.iter().any(|p| p
        .to_string_lossy()
        .contains(".local/share/Steam/steamapps/common/Borderlands 2")));
    assert!(linux_fallbacks.iter().any(|p| p
        .to_string_lossy()
        .contains(".steam/debian-installation/steamapps/common/Borderlands 2")));
    assert!(linux_fallbacks.iter().any(|p| p
        .to_string_lossy()
        .contains("/mnt/games/SteamLibrary/steamapps/common/Borderlands 2")));
}

fn aabb_is_finite(min: [f32; 3], max: [f32; 3]) -> bool {
    min.iter().all(|v| v.is_finite())
        && max.iter().all(|v| v.is_finite())
        && min[0] <= max[0]
        && min[1] <= max[1]
        && min[2] <= max[2]
}

fn extend_aabb(acc: &mut Option<([f32; 3], [f32; 3])>, bounds: ([f32; 3], [f32; 3])) {
    *acc = Some(match *acc {
        Some(prev) => crate::draw::union_aabb(prev, bounds),
        None => bounds,
    });
}

/// Verifies every mesh vertex and every batch world transform in `plan` produces finite bounds, returning the
/// combined world-space AABB across all drawn instances.
fn verify_draw_plan_bounds(plan: &crate::draw::DrawPlan) -> Result<Option<([f32; 3], [f32; 3])>, String> {
    let mut mesh_bounds: Vec<Option<([f32; 3], [f32; 3])>> = Vec::with_capacity(plan.meshes.len());
    for (mesh_idx, mesh) in plan.meshes.iter().enumerate() {
        for (v_idx, v) in mesh.vertices.iter().enumerate() {
            if !v.position.iter().all(|c| c.is_finite()) {
                return Err(format!(
                    "mesh[{mesh_idx}] '{}' vertex {v_idx} has non-finite position {:?}",
                    mesh.path, v.position
                ));
            }
        }
        let local = mesh.local_bounds();
        if let Some((lo, hi)) = local
            && !aabb_is_finite(lo, hi)
        {
            return Err(format!(
                "mesh[{mesh_idx}] '{}' has invalid local bounds {lo:?}..{hi:?}",
                mesh.path
            ));
        }
        mesh_bounds.push(local);
    }

    let mut world_bounds: Option<([f32; 3], [f32; 3])> = None;
    for (batch_idx, batch) in plan.batches.iter().enumerate() {
        if batch.instances.is_empty() {
            continue;
        }
        let mesh_idx = batch.key.mesh as usize;
        let local = mesh_bounds.get(mesh_idx).copied().flatten().ok_or_else(|| {
            format!("batch[{batch_idx}] references mesh {mesh_idx} without finite local bounds")
        })?;
        let bounds = crate::draw::instances_world_bounds(Some(local), &batch.instances).ok_or_else(|| {
            format!(
                "batch[{batch_idx}] (mesh {mesh_idx}, {} instances) produced non-finite world bounds",
                batch.instances.len()
            )
        })?;
        if !aabb_is_finite(bounds.0, bounds.1) {
            return Err(format!(
                "batch[{batch_idx}] produced invalid world bounds {:?}..{:?}",
                bounds.0, bounds.1
            ));
        }
        extend_aabb(&mut world_bounds, bounds);
    }
    Ok(world_bounds)
}

/// Verifies that decoded `SceneLights` fields contain no NaN or infinite values.
fn verify_scene_lights_finite(lights: &crate::lighting::SceneLights) -> Result<(), String> {
    if let Some(sun) = &lights.sun
        && (!sun.color.iter().all(|c| c.is_finite()) || !sun.brightness.is_finite())
    {
        return Err(format!("non-finite sun light in {}: {:?}", sun.path, sun));
    }
    if let Some(sky) = &lights.sky
        && (!sky.color.iter().all(|c| c.is_finite())
            || !sky.brightness.is_finite()
            || !sky.lower_color.iter().all(|c| c.is_finite())
            || !sky.lower_brightness.is_finite())
    {
        return Err(format!("non-finite sky light in {}: {:?}", sky.path, sky));
    }
    for (idx, light) in lights.dynamic_lights.iter().enumerate() {
        if !light.is_valid() {
            return Err(format!(
                "invalid/non-finite dynamic light[{idx}] '{}': {:?}",
                light.path, light
            ));
        }
    }
    if let Some(fog) = &lights.height_fog
        && (!fog.height.is_finite()
            || !fog.color.iter().all(|c| c.is_finite())
            || !fog.brightness.is_finite()
            || !fog.density.is_finite()
            || !fog.start_distance.is_finite()
            || !fog.extinction_distance.is_finite())
    {
        return Err(format!("non-finite height fog in {}: {:?}", fog.path, fog));
    }
    if let Some(pp) = &lights.post_process {
        let s = pp.sanitized();
        if !s.bloom_scale.is_finite()
            || !s.bloom_threshold.is_finite()
            || !s.bloom_tint.iter().all(|c| c.is_finite())
            || !s.tonemapper_scale.is_finite()
            || !s.desaturation.is_finite()
            || !s.shadows.iter().all(|c| c.is_finite())
            || !s.mid_tones.iter().all(|c| c.is_finite())
            || !s.high_lights.iter().all(|c| c.is_finite())
        {
            return Err(format!("non-finite sanitized post-process settings: {:?}", s));
        }
    }
    Ok(())
}

/// Lane WC2-OUTDOOR-MAP-READINESS (AI-assisted: Antigravity / Gemini 4 Neon).
///
/// Synthetic multi-map Fast Travel readiness sanity test (AGENTS.md rule 9): verifies
/// `resolve_travel_map_package`, `plan_fast_travel_transition`, and `discover_installed_travel_destinations`
/// across synthetic `SouthernShelf_P`, `Ice_P`, `Glacial_P`, and `Sanctuary_P` packages.
#[test]
fn synthetic_outdoor_multimap_travel_readiness() {
    use crate::fast_travel_station::{
        discover_installed_travel_destinations, plan_fast_travel_transition, resolve_travel_map_package,
    };

    let dir = std::env::temp_dir().join(format!(
        "ow-host-wc2-outdoor-readiness-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("synthetic cooked dir");
    let _guard = TempDirGuard(dir.clone());

    let core_maps = [
        ("Sanctuary_P", "GD_FastTravelStations.Sanctuary", "Sanctuary"),
        (
            "SouthernShelf_P",
            "GD_FastTravelStations.SouthernShelf",
            "SouthernShelf",
        ),
        (
            "Ice_P",
            "GD_FastTravelStations.ThreeHornsDivide",
            "ThreeHornsDivide",
        ),
        (
            "Glacial_P",
            "GD_FastTravelStations.WindshearWaste",
            "WindshearWaste",
        ),
    ];

    for (map_pkg, _, _) in core_maps {
        std::fs::write(dir.join(format!("{map_pkg}.upk")), b"").expect("write synthetic upk");
    }

    // 1. resolve_travel_map_package resolves canonical names both with and without cooked_dir.
    for (expected_pkg, loc_id, outpost) in core_maps {
        let on_disk = resolve_travel_map_package(loc_id, outpost, Some(&dir))
            .unwrap_or_else(|| panic!("resolve_travel_map_package failed for {loc_id} / {outpost}"));
        assert_eq!(on_disk.map_package_name, expected_pkg);
        assert!(on_disk.installed, "{expected_pkg} must be marked installed");
        assert!(
            on_disk.upk_path.as_ref().is_some_and(|p| p.is_file()),
            "{expected_pkg} upk_path must exist on disk"
        );

        let by_stem = resolve_travel_map_package(expected_pkg, "", Some(&dir))
            .unwrap_or_else(|| panic!("resolve_travel_map_package failed for raw stem {expected_pkg}"));
        assert_eq!(by_stem.map_package_name, expected_pkg);
        assert!(by_stem.installed);

        let offline = resolve_travel_map_package(loc_id, outpost, None)
            .unwrap_or_else(|| panic!("offline resolve failed for {loc_id}"));
        assert_eq!(offline.map_package_name, expected_pkg);
        assert!(!offline.installed);
        assert!(offline.upk_path.is_none());
    }

    // 2. plan_fast_travel_transition handles cross-map and same-map transitions across all 4 maps.
    for &(from_map, _, _) in &core_maps {
        for &(to_map, to_loc, to_outpost) in &core_maps {
            let plan = plan_fast_travel_transition(from_map, to_loc, to_outpost, &dir)
                .unwrap_or_else(|e| panic!("plan {from_map} -> {to_map} failed: {e}"));
            assert_eq!(plan.target_map_name, to_map);
            assert_eq!(plan.is_same_map, from_map.eq_ignore_ascii_case(to_map));
            assert!(
                plan.target_upk_path.is_file(),
                "planned target upk must exist: {}",
                plan.target_upk_path.display()
            );
        }
    }

    // 3. Missing map packages and path traversal inputs are refused cleanly.
    let missing = plan_fast_travel_transition(
        "Sanctuary_P",
        "GD_FastTravelStations.MissingOutpost",
        "MissingOutpost",
        &dir,
    );
    assert!(missing.is_err(), "uninstalled target map must be refused");
    assert!(resolve_travel_map_package("../Sanctuary_P", "", Some(&dir)).is_none());
    assert!(plan_fast_travel_transition("Sanctuary_P", "..\\Ice_P", "", &dir).is_err());

    // 4. discover_installed_travel_destinations finds all 4 synthetic maps deterministically.
    for &(current_map, _, _) in &core_maps {
        let discovered_a = discover_installed_travel_destinations(&dir, current_map);
        let discovered_b = discover_installed_travel_destinations(&dir, &current_map.to_ascii_lowercase());
        assert_eq!(discovered_a, discovered_b, "discovery must be deterministic");
        assert_eq!(discovered_a.len(), core_maps.len());
        for &(expected_pkg, _, _) in &core_maps {
            let entry = discovered_a
                .iter()
                .find(|d| d.map_package_name.eq_ignore_ascii_case(expected_pkg))
                .unwrap_or_else(|| panic!("{expected_pkg} missing from discovered list"));
            assert!(entry.installed);
            assert_eq!(entry.is_current_map, expected_pkg.eq_ignore_ascii_case(current_map));
        }
    }
}

/// Lane WC2-OUTDOOR-MAP-READINESS (AI-assisted: Antigravity / Gemini 4 Neon).
///
/// Phase 5 multi-map readiness census across three outdoor Borderlands 2 maps (`SouthernShelf_P`,
/// `Ice_P`, `Glacial_P`) through the exact `ow-host` scene, collision, Fast Travel, vendor,
/// lighting, and `DrawPlan` pipeline used by `Sanctuary_P`.
///
/// Run with:
/// `cargo test -p ow-host --lib scene_install_tests::outdoor_maps_readiness_census_on_installed_game -- --ignored --nocapture --test-threads=1`
#[test]
#[ignore = "requires local Borderlands 2 installation"]
fn outdoor_maps_readiness_census_on_installed_game() {
    use crate::draw::DrawPlan;
    use crate::fast_travel_station::{
        FastTravelStationsState, TravelStationKind, discover_installed_travel_destinations,
        plan_fast_travel_transition,
    };
    use crate::lighting::SceneLights;
    use crate::lightmap::SceneLighting;
    use crate::loot::{LootWorldState, build_scoped_map_census};
    use crate::material::MaterialLibrary;
    use crate::movement::mover::{MoveInput, Physics};
    use crate::movement::sanctuary;
    use crate::vendors::{DEFAULT_VENDOR_LEVEL, VendorsState};
    use ow_assets::bsp::BspBatchOptions;
    use ow_mission::vendors::MapView;

    const OUTDOOR_MAPS: [(&str, &str, &str, &str); 3] = [
        (
            "SouthernShelf_P",
            "Southern Shelf",
            "GD_FastTravelStations.SouthernShelf",
            "SouthernShelf",
        ),
        (
            "Ice_P",
            "Three Horns Divide",
            "GD_FastTravelStations.ThreeHornsDivide",
            "ThreeHornsDivide",
        ),
        (
            "Glacial_P",
            "Windshear Waste",
            "GD_FastTravelStations.WindshearWaste",
            "WindshearWaste",
        ),
    ];

    let install = resolve_local_bl2_install();
    println!(
        "# WC2 outdoor multi-map readiness census (install: {})",
        install.root.display()
    );

    for (map_pkg, label, ft_loc_id, ft_outpost) in OUTDOOR_MAPS {
        let total_started = std::time::Instant::now();
        let mut gaps: Vec<String> = Vec::new();

        // 1. Resolve & load Scene + full-play LevelCollision (static hulls + per-poly + BSP + terrain).
        let (resolved, file) = sanctuary::resolve_map(&install.cooked, map_pkg)
            .unwrap_or_else(|e| panic!("{map_pkg}: resolve_map failed: {e}"));
        assert!(
            file.as_ref().is_some_and(|p| p.is_file()),
            "{map_pkg}: persistent package not found under {}",
            install.cooked.display()
        );
        let loaded = sanctuary::load_for_play_at(&install.cooked, &resolved, file.as_deref())
            .unwrap_or_else(|e| panic!("{map_pkg}: load_for_play_at failed: {e}"));
        let sanctuary::Loaded {
            scene,
            mut defs,
            mut space,
            collision,
            ..
        } = loaded;

        let summary = scene.summary();
        assert!(
            !scene.levels.is_empty(),
            "{map_pkg}: scene must contain at least one level"
        );
        assert!(
            summary.placements > 0 || !scene.terrains.is_empty() || !scene.models.is_empty(),
            "{map_pkg}: scene must contain static mesh placements, terrain, or BSP models"
        );
        if !scene.gaps.is_empty() {
            gaps.push(format!("scene loader recorded {} gap(s)", scene.gaps.len()));
        }

        // 2. Decode terrains & BSP batches with exact counts and finite-bounds checks.
        let excluded_levels = sanctuary::landed_excluded_levels(&resolved);
        let mut terrains = scene.decode_terrains_excluding(&defs, &excluded_levels);
        let bsp = scene.decode_bsp_batches_excluding(&defs, &BspBatchOptions::default(), &excluded_levels);
        if !terrains.errors.is_empty() {
            gaps.push(format!(
                "terrain decode reported {} error(s)",
                terrains.errors.len()
            ));
        }
        if !bsp.errors.is_empty() {
            gaps.push(format!("BSP decode reported {} error(s)", bsp.errors.len()));
        }
        if scene.models.is_empty() {
            gaps.push("0 BSP models in scene".to_string());
        }
        if scene.terrains.is_empty() {
            gaps.push("0 Terrain actors in scene".to_string());
        }

        let mut scene_world_bounds: Option<([f32; 3], [f32; 3])> = None;
        for mesh in &terrains.meshes {
            assert!(
                aabb_is_finite(mesh.bounds_min, mesh.bounds_max),
                "{map_pkg}: terrain '{}' has non-finite bounds {:?}..{:?}",
                mesh.name,
                mesh.bounds_min,
                mesh.bounds_max
            );
            extend_aabb(&mut scene_world_bounds, (mesh.bounds_min, mesh.bounds_max));
        }
        for (batch_idx, batch) in bsp.batches.iter().enumerate() {
            let mut bmin = [f32::INFINITY; 3];
            let mut bmax = [f32::NEG_INFINITY; 3];
            let mut any = false;
            for (v_idx, v) in batch.vertices.iter().enumerate() {
                assert!(
                    v.position.iter().all(|c| c.is_finite()),
                    "{map_pkg}: BSP batch[{batch_idx}] vertex {v_idx} is non-finite: {:?}",
                    v.position
                );
                any = true;
                for k in 0..3 {
                    bmin[k] = bmin[k].min(v.position[k]);
                    bmax[k] = bmax[k].max(v.position[k]);
                }
            }
            if any {
                assert!(aabb_is_finite(bmin, bmax), "{map_pkg}: BSP batch[{batch_idx}] bounds invalid");
                extend_aabb(&mut scene_world_bounds, (bmin, bmax));
            }
        }

        // 3. Verify LevelCollision brushes, bounds, and player spawn / walkable settle.
        let brushes = collision.world.brushes();
        assert!(
            !brushes.is_empty(),
            "{map_pkg}: LevelCollision must build non-zero brushes"
        );
        let mut col_min = [f64::INFINITY; 3];
        let mut col_max = [f64::NEG_INFINITY; 3];
        for (b_idx, brush) in brushes.iter().enumerate() {
            assert!(
                brush.lo.iter().all(|v| v.is_finite())
                    && brush.hi.iter().all(|v| v.is_finite())
                    && brush.lo[0] <= brush.hi[0]
                    && brush.lo[1] <= brush.hi[1]
                    && brush.lo[2] <= brush.hi[2],
                "{map_pkg}: collision brush[{b_idx}] has invalid bounds {:?}..{:?}",
                brush.lo,
                brush.hi
            );
            for k in 0..3 {
                col_min[k] = col_min[k].min(brush.lo[k]);
                col_max[k] = col_max[k].max(brush.hi[k]);
            }
        }
        if collision.census.terrain_brushes > 0 && collision.census.bsp_brushes == 0 {
            gaps.push("no BSP collision brushes (terrain + static-mesh collision only)".to_string());
        }

        let mut spawn_log = String::new();
        let mut mover = sanctuary::spawn(&scene, &collision.world, &mut spawn_log)
            .unwrap_or_else(|e| panic!("{map_pkg}: spawn failed: {e}"));
        assert!(
            mover.location.iter().all(|v| v.is_finite()),
            "{map_pkg}: spawn location is non-finite: {:?}",
            mover.location
        );
        let spawn_z = mover.location[2];
        assert!(
            spawn_z >= col_min[2] - 2048.0 && spawn_z <= col_max[2] + 2048.0,
            "{map_pkg}: spawn Z {spawn_z} outside collision Z [{}, {}]",
            col_min[2],
            col_max[2]
        );
        if spawn_log.contains("inside solid and no free height") {
            gaps.push("spawn started inside solid with no free height within SPAWN_LIFT".to_string());
        }

        // Step up to 180 ticks (3.0 s) with zero input to verify the pawn settles onto a walkable surface.
        let dt = sanctuary::walk_dt();
        let idle = MoveInput::default();
        let mut settled_tick: Option<u32> = None;
        for tick in 1..=180u32 {
            let _ = mover.tick(&collision.world, &idle, dt);
            assert!(
                mover.location.iter().all(|v| v.is_finite()),
                "{map_pkg}: mover location became non-finite on tick {tick}"
            );
            if mover.physics == Physics::Walking && settled_tick.is_none() {
                settled_tick = Some(tick);
                break;
            }
        }
        if settled_tick.is_none() {
            gaps.push(format!(
                "spawn did not settle to Physics::Walking within 180 ticks (ended {:?} at z={})",
                mover.physics,
                ow_core::fmt::fmt_f(mover.location[2], 1)
            ));
        }

        // 4. Fast Travel station discovery & destination resolution.
        let fast_travel_stations =
            match FastTravelStationsState::load_from_scene(&scene, &mut defs, &mut space) {
                Ok(ft) => ft,
                Err(e) => {
                    gaps.push(format!("FastTravelStationsState::load_from_scene error: {e}"));
                    FastTravelStationsState::empty()
                }
            };
        let ft_interactive = fast_travel_stations
            .stations()
            .iter()
            .filter(|s| s.kind == TravelStationKind::FastTravel)
            .count();
        let ft_checkpoints = fast_travel_stations
            .stations()
            .iter()
            .filter(|s| s.kind == TravelStationKind::ResurrectCheckpoint)
            .count();
        let ft_exits: usize = fast_travel_stations
            .stations()
            .iter()
            .map(|s| s.exit_points.len())
            .sum();
        if ft_interactive == 0 {
            gaps.push(format!(
                "0 interactive FastTravelStation actors discovered in scene ({ft_checkpoints} New-U checkpoint(s))"
            ));
        }

        let destinations = discover_installed_travel_destinations(&install.cooked, &resolved);
        assert!(
            !destinations.is_empty(),
            "{map_pkg}: discover_installed_travel_destinations returned empty"
        );
        let dest_entry = destinations
            .iter()
            .find(|d| d.map_package_name.eq_ignore_ascii_case(&resolved))
            .unwrap_or_else(|| panic!("{map_pkg}: not found by discover_installed_travel_destinations"));
        assert!(
            dest_entry.is_current_map && dest_entry.installed,
            "{map_pkg}: destination entry flags invalid: {dest_entry:?}"
        );
        assert!(
            dest_entry.upk_path.as_ref().is_some_and(|p| p.is_file()),
            "{map_pkg}: destination upk_path missing on disk"
        );

        let transition_plan =
            plan_fast_travel_transition("Sanctuary_P", ft_loc_id, ft_outpost, &install.cooked)
                .unwrap_or_else(|e| panic!("{map_pkg}: plan_fast_travel_transition failed: {e}"));
        assert!(!transition_plan.is_same_map);
        assert!(
            transition_plan
                .target_map_name
                .eq_ignore_ascii_case(&resolved),
            "{map_pkg}: transition plan resolved to unexpected map '{}'",
            transition_plan.target_map_name
        );
        assert!(transition_plan.target_upk_path.is_file());

        // 5. Vendors & Loot via the exact `MapView` + `VendorsState` + `LootWorldState` pipeline.
        let level_names: Vec<&str> = scene.levels.iter().map(|l| l.name.as_str()).collect();
        let scoped_census = build_scoped_map_census(&install.cooked, &level_names);
        let (loot_containers, vendor_count) = match MapView::open_for_mode(
            &scoped_census,
            &install.root,
            &resolved,
            ParityMode::Off,
        ) {
            Ok(map_view) => {
                let loot = LootWorldState::from_scene_and_map(&scene, Some(&collision), &map_view);
                let vendors = VendorsState::from_map_view(&map_view, DEFAULT_VENDOR_LEVEL, Vec::new());
                if vendors.is_empty() {
                    gaps.push("0 vending machines discovered via MapView".to_string());
                }
                (loot.container_count(), vendors.len())
            }
            Err(e) => {
                gaps.push(format!("MapView::open_for_mode unavailable: {e}"));
                let loot = LootWorldState::from_scene_with_collision(&scene, Some(&collision));
                (loot.container_count(), 0)
            }
        };

        // 6. Materials, SceneLights, SceneLighting (baked lightmaps), and DrawPlan.
        let mut library = MaterialLibrary::read(&mut defs, &mut space, &scene);
        library.prepare_terrain_textures(&mut defs, &mut space, &scene, &mut terrains.meshes);
        let bsp_materials = library.prepare_bsp_materials(&mut defs, &mut space, &scene, &bsp.batches);
        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        verify_scene_lights_finite(&lights)
            .unwrap_or_else(|e| panic!("{map_pkg}: SceneLights finite check failed: {e}"));
        if lights.sun.is_none() {
            gaps.push("no DominantDirectionalLight (sun) decoded".to_string());
        }
        if lights.sky.is_none() {
            gaps.push("no SkyLightComponent decoded".to_string());
        }
        let baked = SceneLighting::read(
            &defs,
            &scene,
            lights.sun.as_ref().and_then(|s| s.light_guid),
        );
        let mut plan =
            DrawPlan::build_lit_excluding(&scene, Some(&library), Some(&baked), &excluded_levels);
        fast_travel_stations.append_to_draw_plan(&mut plan);

        let draw_bounds = verify_draw_plan_bounds(&plan)
            .unwrap_or_else(|e| panic!("{map_pkg}: DrawPlan bounds check failed: {e}"));
        if let Some(db) = draw_bounds {
            extend_aabb(&mut scene_world_bounds, db);
        }
        assert!(
            !plan.batches.is_empty() || !terrains.meshes.is_empty() || !bsp.batches.is_empty(),
            "{map_pkg}: DrawPlan + terrains + BSP produced zero drawable geometry"
        );
        let (world_min, world_max) = scene_world_bounds
            .unwrap_or_else(|| panic!("{map_pkg}: scene produced no finite world bounds"));
        assert!(
            aabb_is_finite(world_min, world_max),
            "{map_pkg}: combined scene world bounds are invalid: {world_min:?}..{world_max:?}"
        );

        let elapsed_ms = total_started.elapsed().as_millis();
        println!("## {resolved} ({label}) [{elapsed_ms} ms]");
        println!(
            "  scene: levels={}, placements={} (drawn={}, hidden={}), meshes={} (decoded={}, refused={}), lod0_tris_drawn={}, player_starts={}, gaps={}",
            scene.levels.len(),
            summary.placements,
            summary.placements - summary.hidden,
            summary.hidden,
            summary.meshes,
            summary.meshes_decoded,
            summary.meshes_refused,
            summary.triangles_drawn,
            scene.player_starts.len(),
            scene.gaps.len(),
        );
        println!(
            "  terrain/bsp: terrain_actors={} (decoded_meshes={}, tris={}), bsp_levels={} (batches={}, tris={}, materials={})",
            scene.terrains.len(),
            terrains.meshes.len(),
            terrains.total_triangles(),
            scene.models.len(),
            bsp.batches.len(),
            bsp.total_triangles(),
            bsp_materials.len(),
        );
        println!(
            "  collision: brushes={} (hulls={}, per_poly={}, bsp={}, terrain={}), blocking={}, not_blocking={}, spawn_z={}, settled_tick={:?}, final_physics={:?} final_z={}",
            brushes.len(),
            collision.census.body_hulls,
            collision.census.per_poly_brushes,
            collision.census.bsp_brushes,
            collision.census.terrain_brushes,
            collision.census.blocking,
            collision.census.not_blocking,
            ow_core::fmt::fmt_f(spawn_z, 1),
            settled_tick,
            mover.physics,
            ow_core::fmt::fmt_f(mover.location[2], 1),
        );
        println!(
            "  travel: placed_stations={} (fast_travel={}, checkpoints={}, exits={}), discovered_destinations={}, resolved_station_id='{}', transition_target='{}'",
            fast_travel_stations.stations().len(),
            ft_interactive,
            ft_checkpoints,
            ft_exits,
            destinations.len(),
            dest_entry.station_id,
            transition_plan.target_map_name,
        );
        println!(
            "  vendors/loot: vendors={}, loot_containers={}",
            vendor_count, loot_containers,
        );
        println!(
            "  draw/lighting: materials={}, batches={}, instances={}, baked_components={}, sun={}, sky={}, dynamic_lights={}, fog={}, post_process={}",
            library.materials.len(),
            plan.batches.len(),
            plan.stats.instances,
            baked.components.len(),
            lights.sun.is_some(),
            lights.sky.is_some(),
            lights.dynamic_lights.len(),
            lights.height_fog.is_some(),
            lights.post_process.is_some(),
        );
        println!(
            "  world_bounds: min=[{}, {}, {}] max=[{}, {}, {}]",
            ow_core::fmt::fmt_f(f64::from(world_min[0]), 1),
            ow_core::fmt::fmt_f(f64::from(world_min[1]), 1),
            ow_core::fmt::fmt_f(f64::from(world_min[2]), 1),
            ow_core::fmt::fmt_f(f64::from(world_max[0]), 1),
            ow_core::fmt::fmt_f(f64::from(world_max[1]), 1),
            ow_core::fmt::fmt_f(f64::from(world_max[2]), 1),
        );
        if gaps.is_empty() {
            println!("  gaps/notes: none");
        } else {
            println!("  gaps/notes ({}): {}", gaps.len(), gaps.join("; "));
        }
    }
}
