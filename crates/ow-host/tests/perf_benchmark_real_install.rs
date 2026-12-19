//! Automated Startup, Memory, Collision Trace & Frame-Time Benchmark Gate (Wave E Lane WE-9 / Flaw #49).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Contains:
//! 1. Always-run synthetic performance & bound sanity test (`synthetic_collision_and_hud_perf_sanity`)
//!    so standard `cargo test --workspace` stays 100% synthetic (`AGENTS.md` Rule 9).
//! 2. `#[ignore]` real-install startup, package-cache, scene/collision construction, 5,000-trace,
//!    and 120-tick `PlayWorld` simulation benchmark (`real_install_startup_and_collision_perf_benchmark`).
//! 3. `#[ignore]` four-map vertical-slice `Package::load` startup comparison table
//!    (`real_install_four_map_startup_timing_table`).
//!
//! Zero game-derived payloads, hardcoded map coordinates, export indices, or verbatim BL2 text
//! (`AGENTS.md` Rule 1). Benchmark numbers are host timing observations only and do not imply
//! parity with the original executable (`AGENTS.md` Rule 7).
//!
//! Run synthetic gate:
//! `cargo test -p ow-host --test perf_benchmark_real_install -- --nocapture`
//!
//! Run real-install gates against a local Borderlands 2 installation:
//! `cargo test -p ow-host --test perf_benchmark_real_install -- --ignored --nocapture`

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ow_assets::movement::collide::{Brush, CollisionWorld, Plane, Shape};
use ow_assets::movement::level::{self, CollisionOptions};
use ow_assets::scene::{Scene, SceneAssets};
use ow_core::num::{cos_f64, sin_f64};
use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_package::package::Package;

use ow_host::doors::DoorsState;
use ow_host::early_campaign::discover_cooked_chapter1_anchors;
use ow_host::inventory::InventoryState;
use ow_host::loadout::CampaignStartProfile;
use ow_host::movement::sanctuary;
use ow_host::overlay::{
    DirectionalDamageArc, HitmarkerOverlayState, MinimapBlip, MinimapBlipKind, MinimapOverlayState,
    OverlayRenderer, WorldWaypointOverlayView,
};
use ow_host::play::{PlayStats, PlayWorld, step_seconds};
use ow_host::sim::{HostCommand, PlayInput, Simulation};
use ow_host::vfx::{
    ImpactDecalKind, ImpactSurfaceKind, MAX_IMPACT_DECALS, MAX_VFX_QUADS, VFX_VERTEX_BYTES,
    VfxElement, VfxState, build_combat_alpha_vfx_vertices, build_impact_decal_vertices,
    build_vfx_vertices,
};

/// Generous per-tick regression ceiling for the 120-tick `PlayWorld` debug simulation loop.
/// Keeps debug runs non-flaky on busy machines while still catching catastrophic O(N^2) stalls.
const PLAYWORLD_DEBUG_TICK_CEILING_MS: f64 = 100.0;

/// Generous p99 regression ceiling for synthetic 256-brush collision traces in debug mode.
const SYNTHETIC_TRACE_P99_CEILING_US: f64 = 25_000.0;

/// Generous p99 regression ceiling for synthetic VFX + HUD overlay frame processing in debug mode.
const SYNTHETIC_VFX_HUD_P99_CEILING_US: f64 = 100_000.0;

/// Vertical-slice map packages compared by `real_install_four_map_startup_timing_table`.
const VERTICAL_SLICE_MAPS: [&str; 4] = [
    "Glacial_P",
    "SouthernShelf_P",
    "Ice_P",
    "Sanctuary_P",
];

/// Triangle indices for an 8-corner axis-aligned box hull.
const BOX_TRIANGLES: [[u32; 3]; 12] = [
    [0, 2, 1],
    [0, 3, 2],
    [4, 5, 6],
    [4, 6, 7],
    [0, 1, 5],
    [0, 5, 4],
    [2, 3, 7],
    [2, 7, 6],
    [0, 4, 7],
    [0, 7, 3],
    [1, 2, 6],
    [1, 6, 5],
];

/// Simple deterministic 64-bit LCG for reproducible synthetic and relative-offset trace benchmarks.
struct DetRng {
    state: u64,
}

impl DetRng {
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.state
    }

    /// Uniform value in `[0.0, 1.0)`.
    fn next_unit_f64(&mut self) -> f64 {
        let top = self.next_u64() >> 11;
        (top as f64) * (1.0 / ((1u64 << 53) as f64))
    }

    /// Uniform value in `[lo, hi]`.
    fn range_f64(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next_unit_f64()
    }
}

/// Summary statistics computed over a non-empty slice of nanosecond sample durations.
#[derive(Debug, Clone, Copy)]
struct TimingStats {
    count: usize,
    min_us: f64,
    p50_us: f64,
    p95_us: f64,
    p99_us: f64,
    max_us: f64,
    mean_us: f64,
    total_ms: f64,
}

impl TimingStats {
    fn from_nanos(samples_ns: &[u128]) -> Self {
        assert!(!samples_ns.is_empty(), "timing sample slice must not be empty");
        let mut sorted = samples_ns.to_vec();
        sorted.sort_unstable();
        let n = sorted.len();
        let sum_ns: u128 = sorted.iter().copied().sum();

        let ns_to_us = |ns: u128| (ns as f64) / 1_000.0;
        let pct_idx = |pct: usize| -> usize { ((n.saturating_sub(1)) * pct) / 100 };

        let stats = Self {
            count: n,
            min_us: ns_to_us(sorted[0]),
            p50_us: ns_to_us(sorted[pct_idx(50)]),
            p95_us: ns_to_us(sorted[pct_idx(95)]),
            p99_us: ns_to_us(sorted[pct_idx(99)]),
            max_us: ns_to_us(sorted[n - 1]),
            mean_us: (sum_ns as f64) / ((n as f64) * 1_000.0),
            total_ms: (sum_ns as f64) / 1_000_000.0,
        };
        assert!(
            stats.min_us.is_finite()
                && stats.p50_us.is_finite()
                && stats.p95_us.is_finite()
                && stats.p99_us.is_finite()
                && stats.max_us.is_finite()
                && stats.mean_us.is_finite()
                && stats.total_ms.is_finite(),
            "all computed timing stats must be finite: {stats:?}"
        );
        assert!(
            stats.min_us >= 0.0
                && stats.min_us <= stats.p50_us
                && stats.p50_us <= stats.p95_us
                && stats.p95_us <= stats.p99_us
                && stats.p99_us <= stats.max_us,
            "percentiles must be monotonic: {stats:?}"
        );
        stats
    }
}

/// Formats a float rounded to 2 decimal places using `{val:?}` (N6-compliant).
fn fmt_f2(v: f64) -> String {
    let rounded = (v * 100.0).round() / 100.0;
    let clean = if rounded == 0.0 { 0.0 } else { rounded };
    format!("{clean:?}")
}

/// Formats a float rounded to 3 decimal places using `{val:?}` (N6-compliant).
fn fmt_f3(v: f64) -> String {
    let rounded = (v * 1000.0).round() / 1000.0;
    let clean = if rounded == 0.0 { 0.0 } else { rounded };
    format!("{clean:?}")
}

fn duration_ms(d: Duration) -> f64 {
    (d.as_nanos() as f64) / 1_000_000.0
}

fn bytes_to_mib(bytes: usize) -> f64 {
    (bytes as f64) / (1024.0 * 1024.0)
}

fn bytes_to_kib(bytes: usize) -> f64 {
    (bytes as f64) / 1024.0
}

/// Computes structural memory metrics `(brush_count, plane_count, approx_bytes)` for a `CollisionWorld`.
fn collision_world_memory_stats(world: &CollisionWorld) -> (usize, usize, usize) {
    let brushes = world.brushes();
    let brush_count = brushes.len();
    let plane_arena = world.plane_arena();
    let plane_count = plane_arena.len();
    let brush_bytes = brushes
        .iter()
        .next()
        .map_or(0, |b| brush_count.saturating_mul(std::mem::size_of_val(b)));
    let approx_bytes = brush_bytes.saturating_add(plane_count.saturating_mul(size_of::<Plane>()));
    (brush_count, plane_count, approx_bytes)
}

/// Optional pure-safe resident-set-size reader on Linux (`/proc/self/statm`); returns `None` elsewhere.
fn process_rss_mib_if_available() -> Option<f64> {
    let text = std::fs::read_to_string("/proc/self/statm").ok()?;
    let resident_pages: usize = text.split_whitespace().nth(1)?.parse().ok()?;
    // Standard 4 KiB page size fallback when queried without platform FFI (`unsafe_code = "forbid"`).
    Some(bytes_to_mib(resident_pages.saturating_mul(4096)))
}

/// Discovers the player's local Borderlands 2 `CookedPCConsole` directory using `BL2_GAME_DIR`
/// (preferred), `OW_GAME_DIR`, `OPENWILLOW_BL2`, `OW_BL2_ROOT`, or standard Steam install roots.
/// Returns `None` cleanly if no local installation is present.
fn discover_bl2_cooked_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for env_key in ["BL2_GAME_DIR", "OW_GAME_DIR", "OPENWILLOW_BL2", "OW_BL2_ROOT"] {
        if let Some(raw) = std::env::var_os(env_key)
            && !raw.is_empty()
        {
            candidates.push(PathBuf::from(raw));
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        candidates.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        candidates.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
    }
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"D:\SteamLibrary\steamapps\common\Borderlands 2",
    ));

    for root in candidates {
        if let Ok(install) = ow_host::find_install(&root) {
            return Some(install.cooked);
        }
        if root.is_dir()
            && ow_core::install::resolve_or_join(&root, "Startup.upk").is_ok_and(|p| p.is_file())
        {
            return Some(root);
        }
    }
    None
}

fn resolve_package_file(cooked: &Path, filename: &str) -> Option<PathBuf> {
    let path = ow_core::install::resolve(cooked, filename).ok().flatten()?;
    path.is_file().then_some(path)
}

/// Builds a synthetic axis-aligned box [`Brush`] spanning `lo..hi` with tag `source`.
fn make_synthetic_box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let corners = [
        [lo[0], lo[1], lo[2]],
        [hi[0], lo[1], lo[2]],
        [hi[0], hi[1], lo[2]],
        [lo[0], hi[1], lo[2]],
        [lo[0], lo[1], hi[2]],
        [hi[0], lo[1], hi[2]],
        [hi[0], hi[1], hi[2]],
        [lo[0], hi[1], hi[2]],
    ];
    Brush::from_hull(&corners, &BOX_TRIANGLES, source).expect("synthetic axis-aligned box hull")
}

/// Builds a deterministic 256-brush synthetic arena (`16 x 16` grid of floor slabs and pillars).
fn build_synthetic_256_brush_world() -> CollisionWorld {
    let mut brushes = Vec::with_capacity(256);
    for row in 0..16usize {
        for col in 0..16usize {
            let idx = row * 16 + col;
            let cx = (col as f64) * 320.0 - 2_400.0;
            let cy = (row as f64) * 320.0 - 2_400.0;
            let is_pillar = (row + col) % 3 == 0;
            let (lo, hi) = if is_pillar {
                let h = 140.0 + ((idx % 5) as f64) * 45.0;
                ([cx - 64.0, cy - 64.0, 0.0], [cx + 64.0, cy + 64.0, h])
            } else {
                let z_top = ((idx % 4) as f64) * 12.0;
                ([cx - 140.0, cy - 140.0, z_top - 24.0], [cx + 140.0, cy + 140.0, z_top])
            };
            brushes.push(make_synthetic_box_brush(lo, hi, idx as u32));
        }
    }
    assert_eq!(brushes.len(), 256, "synthetic arena must contain exactly 256 brushes");
    CollisionWorld::new(brushes)
}

#[derive(Debug, Clone)]
struct PackageLoadMeasurement {
    label: String,
    disk_bytes: u64,
    decoded_bytes: usize,
    exports: usize,
    imports: usize,
    names: usize,
    cold_ms: f64,
    repeat_ms: f64,
    repeat_us: f64,
}

static PACKAGE_CACHE_BENCH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn measure_cold_and_repeat_package_load(label: &str, path: &Path) -> PackageLoadMeasurement {
    let _cache_guard = PACKAGE_CACHE_BENCH_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let disk_bytes = std::fs::metadata(path)
        .unwrap_or_else(|e| panic!("failed to stat {}: {e}", path.display()))
        .len();

    Package::clear_load_cache();
    let t_cold = Instant::now();
    let cold_pkg = Package::load(path)
        .unwrap_or_else(|e| panic!("cold Package::load({}) failed: {e}", path.display()));
    let cold_dur = t_cold.elapsed();

    let t_repeat = Instant::now();
    let repeat_pkg = Package::load(path)
        .unwrap_or_else(|e| panic!("repeat Package::load({}) failed: {e}", path.display()));
    let repeat_dur = t_repeat.elapsed();

    assert!(
        Arc::ptr_eq(&cold_pkg, &repeat_pkg),
        "repeat Package::load({label}) must reuse the cached Arc<Package> instance"
    );
    assert!(
        !cold_pkg.data.is_empty(),
        "{label} decoded byte buffer must be non-empty"
    );
    assert!(
        !cold_pkg.exports.is_empty(),
        "{label} export table must be non-empty"
    );
    assert!(
        !cold_pkg.names.is_empty(),
        "{label} name table must be non-empty"
    );

    let cold_ms = duration_ms(cold_dur);
    let repeat_ms = duration_ms(repeat_dur);
    let repeat_us = (repeat_dur.as_nanos() as f64) / 1_000.0;
    assert!(
        cold_ms.is_finite() && cold_ms >= 0.0 && repeat_ms.is_finite() && repeat_ms >= 0.0,
        "package load timings must be finite and non-negative"
    );

    PackageLoadMeasurement {
        label: label.to_string(),
        disk_bytes,
        decoded_bytes: cold_pkg.data.len(),
        exports: cold_pkg.exports.len(),
        imports: cold_pkg.imports.len(),
        names: cold_pkg.names.len(),
        cold_ms,
        repeat_ms,
        repeat_us,
    }
}

#[test]
fn synthetic_collision_and_hud_perf_sanity() {
    eprintln!();
    eprintln!("================================================================================");
    eprintln!(" [PERF] SYNTHETIC COLLISION, VFX & HUD OVERLAY BENCHMARK GATE (WE-9)");
    eprintln!("================================================================================");

    // 1. Build 256-brush synthetic CollisionWorld and run 2,000 ray + capsule traces.
    let build_start = Instant::now();
    let world = build_synthetic_256_brush_world();
    let build_ms = duration_ms(build_start.elapsed());
    let (brush_count, plane_count, approx_bytes) = collision_world_memory_stats(&world);
    assert_eq!(brush_count, 256);
    assert!(plane_count >= 256 * 6);
    assert!(approx_bytes > 0);
    assert!(build_ms.is_finite() && build_ms >= 0.0);

    let capsule = Shape::Capsule {
        radius: 42.0,
        half_height: 80.0,
    };
    let ray_probe = Shape::Cylinder {
        radius: 0.5,
        half_height: 0.5,
    };

    let mut rng = DetRng::new(0x5EED_CAFE_0049_0001);
    let mut all_trace_ns: Vec<u128> = Vec::with_capacity(2_000);
    let mut capsule_trace_ns: Vec<u128> = Vec::with_capacity(1_000);
    let mut ray_trace_ns: Vec<u128> = Vec::with_capacity(1_000);
    let mut blocked_count = 0usize;
    let mut miss_count = 0usize;

    for i in 0..2_000usize {
        let sx = rng.range_f64(-2_200.0, 2_200.0);
        let sy = rng.range_f64(-2_200.0, 2_200.0);
        let sz = rng.range_f64(40.0, 220.0);
        let angle = rng.range_f64(0.0, std::f64::consts::TAU);
        let dist = rng.range_f64(160.0, 960.0);
        let dz = rng.range_f64(-200.0, 60.0);
        let start = [sx, sy, sz];
        let end = [sx + cos_f64(angle) * dist, sy + sin_f64(angle) * dist, sz + dz];

        let use_capsule = i % 2 == 0;
        let shape = if use_capsule { &capsule } else { &ray_probe };

        let t0 = Instant::now();
        let hit = world.trace(shape, start, end);
        let elapsed_ns = t0.elapsed().as_nanos();

        assert!(
            hit.fraction.is_finite() && (0.0..=1.0).contains(&hit.fraction),
            "trace {i} returned non-finite or out-of-range fraction: {hit:?}"
        );
        assert!(
            hit.end.iter().all(|c| c.is_finite()) && hit.normal.iter().all(|c| c.is_finite()),
            "trace {i} returned non-finite end/normal: {hit:?}"
        );

        if hit.blocked() {
            blocked_count += 1;
        } else {
            miss_count += 1;
        }
        all_trace_ns.push(elapsed_ns);
        if use_capsule {
            capsule_trace_ns.push(elapsed_ns);
        } else {
            ray_trace_ns.push(elapsed_ns);
        }
    }

    assert!(
        blocked_count > 0,
        "synthetic 256-brush arena must produce at least one blocking trace hit"
    );
    assert_eq!(blocked_count + miss_count, 2_000);

    let all_trace_stats = TimingStats::from_nanos(&all_trace_ns);
    let capsule_stats = TimingStats::from_nanos(&capsule_trace_ns);
    let ray_stats = TimingStats::from_nanos(&ray_trace_ns);

    assert!(
        all_trace_stats.p99_us < SYNTHETIC_TRACE_P99_CEILING_US,
        "synthetic trace p99 ({:?} us) exceeded generous ceiling ({:?} us)",
        all_trace_stats.p99_us,
        SYNTHETIC_TRACE_P99_CEILING_US
    );

    eprintln!(
        "[PERF] synthetic_collision_build | brushes={} | planes={} | mem_kib={} | build_ms={}",
        brush_count,
        plane_count,
        fmt_f2(bytes_to_kib(approx_bytes)),
        fmt_f3(build_ms),
    );
    eprintln!(
        "[PERF] synthetic_traces_all      | n={} | hits={} | misses={} | p50_us={} | p95_us={} | p99_us={} | max_us={} | total_ms={}",
        all_trace_stats.count,
        blocked_count,
        miss_count,
        fmt_f2(all_trace_stats.p50_us),
        fmt_f2(all_trace_stats.p95_us),
        fmt_f2(all_trace_stats.p99_us),
        fmt_f2(all_trace_stats.max_us),
        fmt_f2(all_trace_stats.total_ms),
    );
    eprintln!(
        "[PERF] synthetic_traces_capsule  | n={} | p50_us={} | p95_us={} | p99_us={} | max_us={}",
        capsule_stats.count,
        fmt_f2(capsule_stats.p50_us),
        fmt_f2(capsule_stats.p95_us),
        fmt_f2(capsule_stats.p99_us),
        fmt_f2(capsule_stats.max_us),
    );
    eprintln!(
        "[PERF] synthetic_traces_ray      | n={} | p50_us={} | p95_us={} | p99_us={} | max_us={}",
        ray_stats.count,
        fmt_f2(ray_stats.p50_us),
        fmt_f2(ray_stats.p95_us),
        fmt_f2(ray_stats.p99_us),
        fmt_f2(ray_stats.max_us),
    );

    // 2. Exercise VfxState step/emit + CPU vertex builds and HUD OverlayRenderer over 120 frames.
    const SIM_FRAMES: usize = 120;
    const DT_SEC: f32 = 1.0 / 60.0;
    let elements = [
        VfxElement::Kinetic,
        VfxElement::Fire,
        VfxElement::Shock,
        VfxElement::Corrosive,
        VfxElement::Explosive,
        VfxElement::Slag,
    ];
    let surfaces = [
        ImpactSurfaceKind::Flesh,
        ImpactSurfaceKind::Snow,
        ImpactSurfaceKind::Ice,
        ImpactSurfaceKind::Shield,
        ImpactSurfaceKind::Armor,
        ImpactSurfaceKind::Metal,
        ImpactSurfaceKind::Stone,
        ImpactSurfaceKind::Wood,
    ];
    let decals = [
        ImpactDecalKind::BulletHole,
        ImpactDecalKind::ScorchRing,
        ImpactDecalKind::BloodSplat,
        ImpactDecalKind::IceCrack,
    ];

    let mut vfx = VfxState::new();
    let mut overlay = OverlayRenderer::with_capacity(256);
    let mut vfx_frame_ns: Vec<u128> = Vec::with_capacity(SIM_FRAMES);
    let mut hud_frame_ns: Vec<u128> = Vec::with_capacity(SIM_FRAMES);
    let mut peak_additive_quads = 0usize;
    let mut peak_alpha_quads = 0usize;
    let mut peak_decal_quads = 0usize;
    let mut peak_hud_rects = 0usize;

    let cam_pos = [0.0_f32, -260.0, 96.0];
    let cam_right = [1.0_f32, 0.0, 0.0];
    let cam_up = [0.0_f32, 0.0, 1.0];

    for frame in 0..SIM_FRAMES {
        let t_vfx = Instant::now();
        let angle = (frame as f64) * 0.17;
        let muzzle = [
            (cos_f64(angle) * 24.0) as f32,
            (sin_f64(angle) * 24.0) as f32,
            84.0_f32,
        ];
        let impact = [
            (cos_f64(angle) * 420.0) as f32,
            (sin_f64(angle) * 420.0) as f32,
            64.0_f32 + ((frame % 7) as f32) * 8.0,
        ];
        let normal = [-cos_f64(angle) as f32, -sin_f64(angle) as f32, 0.25_f32];
        let elem = elements[frame % elements.len()];
        let surface = surfaces[frame % surfaces.len()];
        let decal = decals[frame % decals.len()];

        assert!(vfx.spawn_elemental_shot_fx(muzzle, impact, elem, true));
        assert!(vfx.spawn_surface_impact(
            impact,
            normal,
            surface,
            Some(elem.element_color_rgb()),
        ));
        assert!(vfx.spawn_impact_decal(impact, normal, 12.0, decal));
        if frame % 3 == 0 {
            assert!(vfx.spawn_rocket_smoke_puff(
                muzzle,
                [cos_f64(angle) as f32, sin_f64(angle) as f32, 0.0],
                elem.element_color_rgb(),
            ));
        }

        vfx.step(DT_SEC);

        let (add_bytes, add_quads) =
            build_vfx_vertices(cam_pos, cam_right, cam_up, &vfx).expect("build additive VFX");
        let (alpha_bytes, alpha_quads) =
            build_combat_alpha_vfx_vertices(cam_pos, cam_right, cam_up, &vfx)
                .expect("build combat alpha VFX");
        let (decal_bytes, decal_quads) = build_impact_decal_vertices(&vfx);
        vfx_frame_ns.push(t_vfx.elapsed().as_nanos());

        assert!(vfx.elapsed().is_finite() && vfx.elapsed() > 0.0);
        assert!(add_quads <= MAX_VFX_QUADS);
        assert!(alpha_quads <= MAX_VFX_QUADS);
        assert!(decal_quads <= MAX_IMPACT_DECALS);
        assert!(vfx.tracer_count() <= MAX_VFX_QUADS);
        assert!(vfx.muzzle_flash_count() <= MAX_VFX_QUADS);
        assert!(vfx.spark_count() <= MAX_VFX_QUADS);
        assert!(vfx.casing_count() <= MAX_VFX_QUADS);
        assert!(vfx.combat_alpha_particle_count() <= MAX_VFX_QUADS);
        assert!(vfx.impact_decal_count() <= MAX_IMPACT_DECALS);
        assert_eq!(add_bytes.len(), add_quads * 4 * VFX_VERTEX_BYTES);
        assert_eq!(alpha_bytes.len(), alpha_quads * 4 * VFX_VERTEX_BYTES);
        assert_eq!(decal_bytes.len(), decal_quads * 4 * VFX_VERTEX_BYTES);

        peak_additive_quads = peak_additive_quads.max(add_quads);
        peak_alpha_quads = peak_alpha_quads.max(alpha_quads);
        peak_decal_quads = peak_decal_quads.max(decal_quads);

        // Exercise HUD overlay rect builder with minimap, hitmarker, damage arcs, and waypoint.
        let t_hud = Instant::now();
        overlay.clear();
        let minimap = MinimapOverlayState {
            visible: true,
            player_pos: [0.0, 0.0, 0.0],
            player_yaw_rad: (frame as f32) * 0.05,
            radar_range_uu: 2_500.0,
            area_label: String::from("SYNTH_ARENA"),
            blips: vec![
                MinimapBlip {
                    world_pos: [400.0, 120.0, 0.0],
                    kind: MinimapBlipKind::Enemy,
                    host_label: None,
                },
                MinimapBlip {
                    world_pos: [-650.0, 340.0, 0.0],
                    kind: MinimapBlipKind::MissionObjective,
                    host_label: None,
                },
                MinimapBlip {
                    world_pos: [180.0, -480.0, 0.0],
                    kind: MinimapBlipKind::LootRare,
                    host_label: None,
                },
            ],
        };
        let hitmarker = HitmarkerOverlayState {
            alpha: 0.85,
            is_crit: frame % 4 == 0,
            is_kill: frame % 12 == 0,
            element_rgb: Some(elem.element_color_rgb()),
        };
        let dmg_arcs = [DirectionalDamageArc {
            relative_yaw_rad: 0.45,
            alpha: 0.7,
            is_shield_hit: frame % 2 == 0,
        }];
        let waypoint = WorldWaypointOverlayView {
            screen_x: 640.0 + (cos_f64(angle) as f32) * 180.0,
            screen_y: 360.0 + (sin_f64(angle) as f32) * 90.0,
            distance_m: 42.0,
            on_screen: true,
            label: None,
            is_optional: false,
        };
        overlay.push_minimap((1280, 720), &minimap);
        overlay.push_hitmarker((1280, 720), &hitmarker);
        overlay.push_directional_damage((1280, 720), &dmg_arcs);
        overlay.push_world_waypoint_diamond([1280.0, 720.0], &waypoint);
        hud_frame_ns.push(t_hud.elapsed().as_nanos());

        assert!(!overlay.is_empty(), "HUD overlay builder must emit rects");
        assert!(
            overlay.len() <= 4_096,
            "HUD overlay rect count must remain bounded, got {}",
            overlay.len()
        );
        peak_hud_rects = peak_hud_rects.max(overlay.len());
    }

    assert!(peak_additive_quads > 0 && peak_additive_quads <= MAX_VFX_QUADS);
    assert!(peak_alpha_quads > 0 && peak_alpha_quads <= MAX_VFX_QUADS);
    assert_eq!(
        peak_decal_quads, MAX_IMPACT_DECALS,
        "120 decals emitted into 64-slot ring buffer must saturate cleanly at MAX_IMPACT_DECALS"
    );
    assert!(peak_hud_rects > 0);

    let vfx_stats = TimingStats::from_nanos(&vfx_frame_ns);
    let hud_stats = TimingStats::from_nanos(&hud_frame_ns);
    assert!(
        vfx_stats.p99_us < SYNTHETIC_VFX_HUD_P99_CEILING_US,
        "synthetic VFX step/build p99 ({:?} us) exceeded ceiling ({:?} us)",
        vfx_stats.p99_us,
        SYNTHETIC_VFX_HUD_P99_CEILING_US
    );
    assert!(
        hud_stats.p99_us < SYNTHETIC_VFX_HUD_P99_CEILING_US,
        "synthetic HUD overlay build p99 ({:?} us) exceeded ceiling ({:?} us)",
        hud_stats.p99_us,
        SYNTHETIC_VFX_HUD_P99_CEILING_US
    );

    eprintln!(
        "[PERF] synthetic_vfx_120f        | frames={} | peak_add_q={}/{} | peak_alpha_q={}/{} | peak_decals={}/{} | p50_us={} | p95_us={} | p99_us={} | max_us={}",
        vfx_stats.count,
        peak_additive_quads,
        MAX_VFX_QUADS,
        peak_alpha_quads,
        MAX_VFX_QUADS,
        peak_decal_quads,
        MAX_IMPACT_DECALS,
        fmt_f2(vfx_stats.p50_us),
        fmt_f2(vfx_stats.p95_us),
        fmt_f2(vfx_stats.p99_us),
        fmt_f2(vfx_stats.max_us),
    );
    eprintln!(
        "[PERF] synthetic_hud_120f        | frames={} | peak_rects={} | p50_us={} | p95_us={} | p99_us={} | max_us={}",
        hud_stats.count,
        peak_hud_rects,
        fmt_f2(hud_stats.p50_us),
        fmt_f2(hud_stats.p95_us),
        fmt_f2(hud_stats.p99_us),
        fmt_f2(hud_stats.max_us),
    );
    eprintln!("================================================================================");
}

#[test]
#[ignore = "requires local Borderlands 2 installation (BL2_GAME_DIR / OW_GAME_DIR / Steam default)"]
fn real_install_startup_and_collision_perf_benchmark() {
    let Some(cooked) = discover_bl2_cooked_dir() else {
        eprintln!(
            "Skipping real_install_startup_and_collision_perf_benchmark: Borderlands 2 installation \
             not found (set BL2_GAME_DIR or install under Steam default)."
        );
        return;
    };

    let Some(startup_path) = resolve_package_file(&cooked, "Startup.upk") else {
        eprintln!("Skipping real_install_startup_and_collision_perf_benchmark: Startup.upk not found.");
        return;
    };
    let Some(glacial_path) = resolve_package_file(&cooked, "Glacial_P.upk") else {
        eprintln!("Skipping real_install_startup_and_collision_perf_benchmark: Glacial_P.upk not found.");
        return;
    };
    let Some(sanctuary_path) = resolve_package_file(&cooked, "Sanctuary_P.upk") else {
        eprintln!(
            "Skipping real_install_startup_and_collision_perf_benchmark: Sanctuary_P.upk not found."
        );
        return;
    };

    // 1. Cold vs repeat Package::load timings (Startup.upk, Glacial_P.upk, Sanctuary_P.upk).
    let startup_pkg = measure_cold_and_repeat_package_load("Startup.upk", &startup_path);
    let glacial_pkg = measure_cold_and_repeat_package_load("Glacial_P.upk", &glacial_path);
    let sanctuary_pkg = measure_cold_and_repeat_package_load("Sanctuary_P.upk", &sanctuary_path);

    // 2. Scene open (`DefStore::open` + `Scene::load_at` on Glacial_P) and `CollisionWorld` construction.
    {
        let _cache_guard = PACKAGE_CACHE_BENCH_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        Package::clear_load_cache();
    }
    let (map_name, map_file) =
        sanctuary::resolve_map(&cooked, "Glacial_P").expect("resolve Glacial_P map package");

    let t_defs = Instant::now();
    let mut defs = DefStore::open(
        cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("DefStore::open");
    let defs_open_ms = duration_ms(t_defs.elapsed());

    let t_scene = Instant::now();
    let mut space = ObjectSpace::new();
    let assets = SceneAssets::new(cooked.clone());
    let pkg_name = PackageName::parse(&map_name).expect("parse Glacial_P package name");
    let mut scene = Scene::load_at(&mut defs, &mut space, &assets, &pkg_name, map_file.as_deref())
        .expect("Scene::load_at(Glacial_P)");
    let synth_iodefs = scene
        .synthesize_interactive_object_definition_placements(&mut defs, &mut space)
        .unwrap_or(0);
    let scene_load_ms = duration_ms(t_scene.elapsed());

    assert!(!scene.levels.is_empty(), "Glacial_P scene must load levels");
    assert!(
        !scene.placements.is_empty(),
        "Glacial_P scene must contain static mesh placements"
    );
    assert!(
        !scene.player_starts.is_empty(),
        "Glacial_P scene must contain at least one PlayerStart"
    );

    let t_coll = Instant::now();
    let coll_opts = CollisionOptions::full_play(sanctuary::landed_excluded_levels(&map_name));
    let collision = level::build_with_options(&scene, &mut defs, &mut space, &coll_opts);
    let coll_build_ms = duration_ms(t_coll.elapsed());

    let (brush_count, plane_count, coll_mem_bytes) = collision_world_memory_stats(&collision.world);
    assert!(
        brush_count > 0,
        "Glacial_P CollisionWorld must contain brushes"
    );
    assert!(
        plane_count > 0,
        "Glacial_P CollisionWorld brushes must contain planes"
    );

    // 3. Spawn dynamically at cooked PlayerStart and run 5,000 live player-height collision traces.
    let mut spawn_notes = String::new();
    let mover = sanctuary::spawn(&scene, &collision.world, &mut spawn_notes)
        .expect("spawn player mover on Glacial_P");
    let player_shape = mover.params.shape;
    let origin = mover.location;
    assert!(
        origin.iter().all(|c| c.is_finite()),
        "spawned mover location must be finite"
    );

    const LIVE_TRACE_COUNT: usize = 5_000;
    let mut rng = DetRng::new(0x5EED_CAFE_0049_0002);
    let mut trace_ns: Vec<u128> = Vec::with_capacity(LIVE_TRACE_COUNT);
    let mut trace_hits = 0usize;
    let mut trace_misses = 0usize;

    for i in 0..LIVE_TRACE_COUNT {
        let angle = rng.range_f64(0.0, std::f64::consts::TAU);
        let radial_offset = rng.range_f64(0.0, 240.0);
        let start = [
            origin[0] + cos_f64(angle) * radial_offset,
            origin[1] + sin_f64(angle) * radial_offset,
            origin[2] + rng.range_f64(-16.0, 48.0),
        ];
        // Mix downward floor checks (25%) and horizontal/sloped player-height sweeps (75%).
        let end = if i % 4 == 0 {
            [start[0], start[1], start[2] - 420.0]
        } else {
            let sweep_ang = rng.range_f64(0.0, std::f64::consts::TAU);
            let sweep_dist = rng.range_f64(180.0, 720.0);
            [
                start[0] + cos_f64(sweep_ang) * sweep_dist,
                start[1] + sin_f64(sweep_ang) * sweep_dist,
                start[2] + rng.range_f64(-80.0, 40.0),
            ]
        };

        let t0 = Instant::now();
        let hit = collision.world.trace(&player_shape, start, end);
        trace_ns.push(t0.elapsed().as_nanos());

        assert!(
            hit.fraction.is_finite() && (0.0..=1.0).contains(&hit.fraction),
            "live trace {i} returned invalid fraction: {hit:?}"
        );
        assert!(
            hit.end.iter().all(|c| c.is_finite()) && hit.normal.iter().all(|c| c.is_finite()),
            "live trace {i} returned non-finite vector: {hit:?}"
        );
        if hit.blocked() {
            trace_hits += 1;
        } else {
            trace_misses += 1;
        }
    }
    assert!(
        trace_hits > 0,
        "5,000 live player-height traces around cooked Glacial_P spawn must hit world geometry"
    );
    let live_trace_stats = TimingStats::from_nanos(&trace_ns);

    // 4. Live PlayWorld 120-tick simulation loop timing.
    let doors = DoorsState::from_scene(&scene, &collision);
    let anchors = discover_cooked_chapter1_anchors(&scene);
    let campaign_profile = CampaignStartProfile::for_map(&map_name);
    let inventory_state = InventoryState::with_campaign_profile(&campaign_profile, Vec::new());
    let stats_handle = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(collision.world, mover, None, Rc::clone(&stats_handle))
        .with_doors(doors)
        .with_inventory(inventory_state)
        .with_map_name(map_name.clone())
        .with_cooked_chapter1_anchors(anchors)
        .with_campaign_start_profile(&campaign_profile);

    const LIVE_TICKS: usize = 120;
    let dt = Duration::from_secs_f64(step_seconds());
    let mut tick_ns: Vec<u128> = Vec::with_capacity(LIVE_TICKS);
    let mut spikes_over_ceiling = 0usize;

    for tick in 0..LIVE_TICKS {
        let mut input = PlayInput::default();
        if (10..60).contains(&tick) {
            input.forward = true;
            input.yaw = 180;
        } else if (60..90).contains(&tick) {
            input.forward = true;
            input.right = true;
            input.fast = true;
            input.yaw = -120;
        } else if (90..110).contains(&tick) {
            input.left = true;
            input.jump = tick == 92;
        }

        let t0 = Instant::now();
        let snap = sim
            .step(&[HostCommand::Play(input)], dt)
            .unwrap_or_else(|e| panic!("PlayWorld::step failed at tick {tick}: {e}"));
        let elapsed_ns = t0.elapsed().as_nanos();
        let elapsed_ms = (elapsed_ns as f64) / 1_000_000.0;
        if elapsed_ms > PLAYWORLD_DEBUG_TICK_CEILING_MS {
            spikes_over_ceiling += 1;
        }
        tick_ns.push(elapsed_ns);

        assert!(
            sim.mover().location.iter().all(|c| c.is_finite()),
            "mover location must remain finite on tick {tick}"
        );
        let view = snap
            .view
            .unwrap_or_else(|| panic!("PlayWorld snapshot missing ViewPose on tick {tick}"));
        assert!(
            view.eye.iter().all(|c| c.is_finite()),
            "snapshot eye pose must remain finite on tick {tick}"
        );
    }

    let tick_stats = TimingStats::from_nanos(&tick_ns);
    let tick_p50_ms = tick_stats.p50_us / 1_000.0;
    let tick_p95_ms = tick_stats.p95_us / 1_000.0;
    let tick_p99_ms = tick_stats.p99_us / 1_000.0;
    let tick_max_ms = tick_stats.max_us / 1_000.0;

    // Print crisp structured [PERF] benchmark summary table before regression assertions so
    // actual timings are always visible in test output.
    eprintln!();
    eprintln!("================================================================================");
    eprintln!(" [PERF] REAL-INSTALL STARTUP, MEMORY, COLLISION & PLAYWORLD BENCHMARK (WE-9)");
    eprintln!("================================================================================");
    eprintln!(
        "[PERF] {:<30} | {:>10} | {:>10} | {:>10} | {:>9} | {:>8}",
        "subsystem", "cold_ms", "repeat_ms", "decoded_mb", "exports", "notes"
    );
    for m in [&startup_pkg, &glacial_pkg, &sanctuary_pkg] {
        eprintln!(
            "[PERF] {:<30} | {:>10} | {:>10} | {:>10} | {:>9} | disk_mb={}",
            format!("Package::load({})", m.label),
            fmt_f2(m.cold_ms),
            fmt_f3(m.repeat_ms),
            fmt_f2(bytes_to_mib(m.decoded_bytes)),
            m.exports,
            fmt_f2(bytes_to_mib(m.disk_bytes as usize)),
        );
    }
    eprintln!("--------------------------------------------------------------------------------");
    eprintln!(
        "[PERF] defstore_open             | ms={}",
        fmt_f2(defs_open_ms),
    );
    eprintln!(
        "[PERF] scene_load(Glacial_P)     | ms={} | levels={} | placements={} (+{} iodefs) | starts={}",
        fmt_f2(scene_load_ms),
        scene.levels.len(),
        scene.placements.len(),
        synth_iodefs,
        scene.player_starts.len(),
    );
    eprintln!(
        "[PERF] collision_build(Glacial_P)| ms={} | brushes={} | planes={} | mem_mb={}",
        fmt_f2(coll_build_ms),
        brush_count,
        plane_count,
        fmt_f2(bytes_to_mib(coll_mem_bytes)),
    );
    eprintln!(
        "[PERF] collision_traces_5000     | hits={} | misses={} | p50_us={} | p95_us={} | p99_us={} | max_us={} | total_ms={}",
        trace_hits,
        trace_misses,
        fmt_f2(live_trace_stats.p50_us),
        fmt_f2(live_trace_stats.p95_us),
        fmt_f2(live_trace_stats.p99_us),
        fmt_f2(live_trace_stats.max_us),
        fmt_f2(live_trace_stats.total_ms),
    );
    eprintln!(
        "[PERF] playworld_sim_120ticks    | p50_ms={} | p95_ms={} | p99_ms={} | max_ms={} | total_ms={} | spikes_gt_{}ms={}",
        fmt_f3(tick_p50_ms),
        fmt_f3(tick_p95_ms),
        fmt_f3(tick_p99_ms),
        fmt_f3(tick_max_ms),
        fmt_f2(tick_stats.total_ms),
        fmt_f2(PLAYWORLD_DEBUG_TICK_CEILING_MS),
        spikes_over_ceiling,
    );
    if let Some(rss_mib) = process_rss_mib_if_available() {
        eprintln!("[PERF] process_rss_mib           | rss_mb={}", fmt_f2(rss_mib));
    }
    eprintln!("================================================================================");

    assert_eq!(
        spikes_over_ceiling, 0,
        "PlayWorld 120-tick loop had {spikes_over_ceiling} spike(s) above {:?} ms/tick (max={:?} ms)",
        PLAYWORLD_DEBUG_TICK_CEILING_MS, tick_max_ms
    );
}

#[test]
#[ignore = "requires local Borderlands 2 installation (BL2_GAME_DIR / OW_GAME_DIR / Steam default)"]
fn real_install_four_map_startup_timing_table() {
    let Some(cooked) = discover_bl2_cooked_dir() else {
        eprintln!(
            "Skipping real_install_four_map_startup_timing_table: Borderlands 2 installation \
             not found (set BL2_GAME_DIR or install under Steam default)."
        );
        return;
    };

    let mut rows: BTreeMap<&'static str, PackageLoadMeasurement> = BTreeMap::new();
    let mut missing: Vec<&'static str> = Vec::new();
    for map in VERTICAL_SLICE_MAPS {
        let filename = format!("{map}.upk");
        let Some(path) = resolve_package_file(&cooked, &filename) else {
            missing.push(map);
            continue;
        };
        rows.insert(map, measure_cold_and_repeat_package_load(&filename, &path));
    }

    if !missing.is_empty() {
        eprintln!(
            "Skipping real_install_four_map_startup_timing_table: missing vertical-slice map package(s): {missing:?}"
        );
        return;
    }

    let mut total_cold_ms = 0.0_f64;
    let mut total_repeat_us = 0.0_f64;
    let mut total_disk_bytes = 0u64;
    let mut total_decoded_bytes = 0usize;
    let mut total_exports = 0usize;
    let mut total_imports = 0usize;

    eprintln!();
    eprintln!("================================================================================");
    eprintln!(" [PERF] FOUR-MAP VERTICAL-SLICE Package::load TIMING TABLE (WE-9)");
    eprintln!("================================================================================");
    eprintln!(
        "[PERF] {:<16} | {:>8} | {:>9} | {:>8} | {:>10} | {:>7} | {:>7} | {:>7}",
        "map", "cold_ms", "repeat_us", "disk_mb", "decoded_mb", "exports", "imports", "names"
    );
    eprintln!("--------------------------------------------------------------------------------");
    for map in VERTICAL_SLICE_MAPS {
        let m = &rows[map];
        total_cold_ms += m.cold_ms;
        total_repeat_us += m.repeat_us;
        total_disk_bytes = total_disk_bytes.saturating_add(m.disk_bytes);
        total_decoded_bytes = total_decoded_bytes.saturating_add(m.decoded_bytes);
        total_exports = total_exports.saturating_add(m.exports);
        total_imports = total_imports.saturating_add(m.imports);
        eprintln!(
            "[PERF] {:<16} | {:>8} | {:>9} | {:>8} | {:>10} | {:>7} | {:>7} | {:>7}",
            map,
            fmt_f2(m.cold_ms),
            fmt_f2(m.repeat_us),
            fmt_f2(bytes_to_mib(m.disk_bytes as usize)),
            fmt_f2(bytes_to_mib(m.decoded_bytes)),
            m.exports,
            m.imports,
            m.names,
        );
    }
    eprintln!("--------------------------------------------------------------------------------");
    eprintln!(
        "[PERF] {:<16} | {:>8} | {:>9} | {:>8} | {:>10} | {:>7} | {:>7} |",
        "TOTAL (4 maps)",
        fmt_f2(total_cold_ms),
        fmt_f2(total_repeat_us),
        fmt_f2(bytes_to_mib(total_disk_bytes as usize)),
        fmt_f2(bytes_to_mib(total_decoded_bytes)),
        total_exports,
        total_imports,
    );
    eprintln!("================================================================================");

    assert_eq!(rows.len(), 4, "all 4 vertical-slice maps must be measured");
    assert!(total_cold_ms.is_finite() && total_cold_ms >= 0.0);
    assert!(total_decoded_bytes > 0);
    assert!(total_exports > 0);
}
