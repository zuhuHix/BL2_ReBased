//! `ow-host`: checks the Borderlands 2 install, then (with `--window` or `--frames N`) opens the host window and runs
//! the frame loop; `--walk` runs the scripted Sanctuary walk headless (lane H4); `--play` walks a map in the window
//! (defaulting to `RespawnSpeedMode::FastWarp`, or authentic BL2 timings with `--classic-respawn`; **UNVERIFIED**)
//! and `--play-script` drives it from a script, in the window or headless (lane H4-PLAY); `--headless-probe` prints the GPU adapter without a window. Commands and exit codes in
//! `args.rs` and below.
//!
//! Exit codes: 0 done; 1 refused or failed (no install, a GPU or window error, a `--frames` run closed early, a
//! `--walk` that could not load or did not pass its checks);
//! 2 bad command line; 4 `--headless-probe` found no adapter (no GPU or driver: not a fault of the build).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

use ow_host::app::{self, Outcome, RunOptions, StartupIntroHook};
use ow_host::args::{self, Command};
use ow_host::char_select_movie::{
    CharacterSelectStage, CharacterSelectSwfBundle, ConfirmedCharacterSelection,
    apply_confirmed_character_to_save, is_fresh_new_game_opening_transition,
    prepare_char_select_swf_bundle_cancellable, should_run_char_select_stage,
};
use ow_host::gpu;
use ow_host::loading_screen::{
    FrontendLegalStage, FrontendLegalSwfBundle, LoadingFadeState, LoadingProgress,
    LoadingScreenRenderer, friendly_map_title, prepare_frontend_legal_swf_bundle_cancellable,
};
use ow_host::sim::StubWorld;
use ow_host::startup_intro::{
    SkipInputKind, StartupIntroConfig, StartupIntroPass, StartupIntroState,
};
use ow_host::stats::millis;

fn profile_startup_enabled() -> bool {
    std::env::var_os("OPENWILLOW_PROFILE_STARTUP")
        .is_some_and(|v| !v.is_empty() && v != "0")
}

/// Computes a deterministic FNV-1a-64 cache fingerprint for `full_play` collision combining
/// `Scene::source_fingerprint`, excluded sublevel names, and synthesized interactive-def count
/// so `full_play` `.owcbvh` caches never collide with `walk_default` caches (Wave 6 W6-2 / W6-9).
fn collision_play_fingerprint(
    base_fp: u64,
    excluded_levels: &[String],
    synthesized_iodefs: usize,
) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ base_fp;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(&mut h, b"full_play_v1");
    mix(&mut h, &(synthesized_iodefs as u64).to_le_bytes());
    for lvl in excluded_levels {
        mix(&mut h, lvl.to_ascii_lowercase().as_bytes());
        mix(&mut h, &[0]);
    }
    h
}

/// Reconstructs `LevelCollision::placement_sources` in O(brushes) directly from a disk-cached
/// `CollisionWorld` and `Scene` (`brush.source == placement_idx` for `0..scene.placements.len()`;
/// Wave 6 W6-2 / W6-9).
fn reconstruct_placement_sources_from_world(
    scene: &Scene,
    world: &ow_host::movement::collide::CollisionWorld,
) -> ow_core::DetMap<ow_assets::scene::ExportKey, u32> {
    let keys: Vec<ow_assets::scene::ExportKey> = scene.placements.keys().copied().collect();
    let mut seen = vec![false; keys.len()];
    let mut sources = ow_core::DetMap::new();
    for brush in world.brushes() {
        let idx = brush.source as usize;
        if idx < keys.len() && !seen[idx] {
            seen[idx] = true;
            sources.insert(keys[idx], brush.source);
        }
    }
    sources
}

struct CachedPlayLoad {
    loaded: ow_host::movement::sanctuary::Loaded,
    scene_cache_hit: bool,
    collision_cache_hit: bool,
    scene_ms: f64,
    collision_ms: f64,
    prewarm_ms: f64,
    pinned_packages: Vec<std::sync::Arc<ow_package::package::Package>>,
}

/// Parallel-decompresses every unique level `.upk` referenced by `scene.levels` into the
/// process-wide `Package::load` cache and returns strong `Arc` pins so downstream `MaterialLibrary`,
/// `SceneLights`, `SceneLighting`, and `GameplayWorldLink` reuse them without sequential disk I/O
/// after a warm `Scene` binary cache hit (Wave 6 W6-9).
fn prewarm_scene_level_packages(
    cooked: &Path,
    store: &ow_package::PackageStore,
    level_names: &[String],
) -> Vec<std::sync::Arc<ow_package::package::Package>> {
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut seen: ow_core::DetSet<PathBuf> = ow_core::DetSet::new();
    for level_name in level_names {
        let trimmed = level_name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resolved = store
            .paths_named(trimmed)
            .first()
            .cloned()
            .or_else(|| {
                let candidate = cooked.join(format!("{trimmed}.upk"));
                candidate.is_file().then_some(candidate)
            });
        if let Some(path) = resolved
            && seen.insert(path.clone())
        {
            paths.push(path);
        }
    }
    if paths.len() <= 1 {
        return paths
            .into_iter()
            .filter_map(|p| ow_package::package::Package::load(&p).ok())
            .collect();
    }
    std::thread::scope(|s| {
        let handles: Vec<_> = paths
            .iter()
            .map(|p| s.spawn(move || ow_package::package::Package::load(p).ok()))
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok().flatten())
            .collect()
    })
}

/// Disk-cached equivalent of `sanctuary::load_for_play_at` using `W6-2`'s `Scene` binary cache
/// (`Scene::load_at_with_cache_status`) and `CollisionWorld` SAH-BVH binary cache
/// (`CollisionWorld::load_cache_file` / `save_cache_file`), falling back silently to a cold load
/// on any miss, mismatch, or test environment (Wave 6 W6-2 / W6-9; **UNVERIFIED**).
fn load_for_play_at_cached(
    cooked: &Path,
    map: &str,
    file: Option<&Path>,
) -> Result<CachedPlayLoad, String> {
    use ow_host::movement::collide::CollisionWorld;
    use ow_host::movement::level::{self, CollisionOptions, LevelCollision};
    use ow_host::movement::sanctuary;

    let started = Instant::now();
    let mut defs = DefStore::open(
        cooked.to_path_buf(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .map_err(|e| format!("definition store: {e}"))?;
    let mut space = ow_object::heap::ObjectSpace::new();
    let assets = SceneAssets::new(cooked.to_path_buf());
    let name = PackageName::parse(map).map_err(|e| format!("{map}: {e:?}"))?;
    let cache_dir = Scene::default_cache_dir();
    let (mut scene, scene_cache_hit) = Scene::load_at_with_cache_status(
        &mut defs,
        &mut space,
        &assets,
        &name,
        file,
        cache_dir.as_deref(),
    )
    .map_err(|e| format!("scene: {e}"))?;
    let prewarm_started = Instant::now();
    let pinned_packages = if scene_cache_hit {
        let level_names: Vec<String> = scene.levels.iter().map(|l| l.name.clone()).collect();
        prewarm_scene_level_packages(cooked, defs.packages(), &level_names)
    } else {
        Vec::new()
    };
    let prewarm_ms = prewarm_started.elapsed().as_secs_f64() * 1000.0;
    let synthesized_iodefs = scene
        .synthesize_interactive_object_definition_placements(&mut defs, &mut space)
        .unwrap_or(0)
        + scene
            .synthesize_mesh_particle_sign_placements(&mut defs, &mut space)
            .unwrap_or(0);
    let scene_time = started.elapsed();

    let excluded_levels = sanctuary::landed_excluded_levels(map);
    let options = CollisionOptions::full_play(excluded_levels.clone());
    let built = Instant::now();
    let play_fp = scene
        .source_fingerprint(&defs)
        .map(|base_fp| collision_play_fingerprint(base_fp, &excluded_levels, synthesized_iodefs));
    let cache_path = play_fp.and_then(|fp| CollisionWorld::default_cache_path(map, fp));

    let (collision, collision_cache_hit) = if let (Some(fp), Some(path)) = (play_fp, cache_path.as_deref())
        && let Ok(world) = CollisionWorld::load_cache_file(path, Some(fp))
    {
        let placement_sources = reconstruct_placement_sources_from_world(&scene, &world);
        (LevelCollision::from_world(world, placement_sources), true)
    } else {
        let built_col = level::build_with_options(&scene, &mut defs, &mut space, &options);
        if let (Some(fp), Some(path)) = (play_fp, cache_path.as_deref()) {
            let _ = built_col.world.save_cache_file(path, fp);
        }
        (built_col, false)
    };
    let build_time = built.elapsed();

    let mut text = String::new();
    if synthesized_iodefs > 0 {
        let _ = std::fmt::Write::write_fmt(
            &mut text,
            format_args!(
                "scene: {map}, {} levels, {} placements (+{synthesized_iodefs} interactive-def), loaded in {} s (cache={scene_cache_hit}); collision built in {} s (cache={collision_cache_hit})\n",
                scene.levels.len(),
                scene.placements.len(),
                ow_core::fmt::fmt_f(scene_time.as_secs_f64(), 2),
                ow_core::fmt::fmt_f(build_time.as_secs_f64(), 2),
            ),
        );
    } else {
        let _ = std::fmt::Write::write_fmt(
            &mut text,
            format_args!(
                "scene: {map}, {} levels, {} placements, loaded in {} s (cache={scene_cache_hit}); collision built in {} s (cache={collision_cache_hit})\n",
                scene.levels.len(),
                scene.placements.len(),
                ow_core::fmt::fmt_f(scene_time.as_secs_f64(), 2),
                ow_core::fmt::fmt_f(build_time.as_secs_f64(), 2),
            ),
        );
    }
    Ok(CachedPlayLoad {
        loaded: sanctuary::Loaded {
            scene,
            defs,
            space,
            collision,
            text,
        },
        scene_cache_hit,
        collision_cache_hit,
        scene_ms: scene_time.as_secs_f64() * 1000.0,
        collision_ms: build_time.as_secs_f64() * 1000.0,
        prewarm_ms,
        pinned_packages,
    })
}

/// Returns `true` when `W6-5`'s on-disk `OWTX` GPU texture pack for `plan` already exists on disk
/// with valid `.tfc` stamps so `prepare_windowed_play_map` can skip redundant parallel CPU `.tfc`
/// pre-decoding (`PlayDrawer::attach` will load straight from `.owtx`, falling back cleanly to
/// `gpu_source` if the file turns out stale or corrupt; Wave 6 W6-5 / W6-9).
fn has_warm_gpu_texture_pack(cooked: &Path, plan: &DrawPlan) -> bool {
    let Some(dir) = ow_host::render::GpuTextureDiskCache::default_dir() else {
        return false;
    };
    let stamps = ow_host::play::collect_cooked_tfc_source_stamps(cooked);
    if stamps.is_empty() {
        return false;
    }
    let key = ow_host::render::GpuTextureDiskCache::plan_pack_key(plan);
    let pack_path = dir.join(format!("{key}.owtx"));
    std::fs::metadata(&pack_path)
        .map(|m| m.is_file() && m.len() >= 16)
        .unwrap_or(false)
}

/// Live `StartupIntroHook` combining Borderlands 2's authentic `[FullScreenMovie]` boot flow
/// (`2K_logo.bik` -> `Gearbox_logo.bik`, or `MegaIntro.bik` on New Game, honoring `BinkSkipDelay`
/// & `BinkSkipTimeout` with `$WillowBody` skip prompts and timed `.txt` subtitles), real
/// `LT_<Map>_SF.upk` + 3D rotating weapon showcase / clean `Loading.bik` loading screen with
/// smooth fade-out, cooked `UI_Frontend_Legal.FrontEnd_Legal` SWF (`Menumap.upk`) before
/// `TitleMenusClik` main menu, and cooked `UI_CharacterSelectRedux.CharacterSelectRedux` SWF +
/// foreground 3D Vault Hunter + `FadeToWhite` before `Glacial_P` `ClaptrapIntro`
/// (Lanes NEXT-1 / LOADING-EXACT-1 / CHARSELECT-EXACT-1).
struct Bl2IntroAndLoadingHook {
    install_root: PathBuf,
    map_name: String,
    intro_state: StartupIntroState,
    intro_pass: Option<(wgpu::TextureFormat, StartupIntroPass)>,
    loading_renderer: Option<(wgpu::TextureFormat, LoadingScreenRenderer)>,
    loading_frames_rendered: u64,
    loading_fade: LoadingFadeState,
    want_frontend_legal: bool,
    frontend_legal_attempted: bool,
    frontend_legal_cancel: Arc<AtomicBool>,
    frontend_legal_rx: Option<mpsc::Receiver<Result<FrontendLegalSwfBundle, String>>>,
    frontend_legal_worker: Option<std::thread::JoinHandle<()>>,
    frontend_legal_bundle: Option<FrontendLegalSwfBundle>,
    frontend_legal: Option<FrontendLegalStage>,
    want_char_select: bool,
    char_select_attempted: bool,
    char_select_cancel: Arc<AtomicBool>,
    char_select_rx: Option<mpsc::Receiver<Result<CharacterSelectSwfBundle, String>>>,
    char_select_worker: Option<std::thread::JoinHandle<()>>,
    char_select_bundle: Option<CharacterSelectSwfBundle>,
    char_select: Option<CharacterSelectStage>,
    char_select_cancelled: bool,
    confirmed_character_out: Option<Arc<Mutex<Option<ConfirmedCharacterSelection>>>>,
    loader_ready: bool,
}

impl Bl2IntroAndLoadingHook {
    #[allow(clippy::too_many_arguments)]
    fn new(
        install_root: PathBuf,
        map_name: String,
        _progress: LoadingProgress,
        skip_intro: bool,
        want_frontend_legal: bool,
        play_mega_intro: bool,
        want_char_select: bool,
        confirmed_character_out: Option<Arc<Mutex<Option<ConfirmedCharacterSelection>>>>,
    ) -> Self {
        let config = if skip_intro {
            StartupIntroConfig::skipped()
        } else if play_mega_intro {
            StartupIntroConfig::mega_intro()
        } else {
            StartupIntroConfig::standard()
        };
        let intro_state = StartupIntroState::from_install(config, &install_root);
        let want_legal = want_frontend_legal && !skip_intro;
        let frontend_legal_cancel = Arc::new(AtomicBool::new(false));
        let mut frontend_legal_rx = None;
        let mut frontend_legal_worker = None;
        // Prepare `UI_Frontend_Legal.FrontEnd_Legal` off the render thread while startup movies
        // / `Loading.bik` play so `encode` never blocks synchronously on package I/O.
        if want_legal {
            let root = install_root.clone();
            let cancel = Arc::clone(&frontend_legal_cancel);
            let (tx, rx) = mpsc::channel();
            if let Ok(handle) = std::thread::Builder::new()
                .name("ow-frontend-legal-prep".to_string())
                .spawn(move || {
                    let res = prepare_frontend_legal_swf_bundle_cancellable(&root, &cancel);
                    let _ = tx.send(res);
                })
            {
                frontend_legal_rx = Some(rx);
                frontend_legal_worker = Some(handle);
            }
        }

        let want_cs = want_char_select && !skip_intro;
        let char_select_cancel = Arc::new(AtomicBool::new(false));
        let mut char_select_rx = None;
        let mut char_select_worker = None;
        // Prepare `UI_CharacterSelectRedux.CharacterSelectRedux` off the render thread while
        // `MegaIntro.bik` plays and `Glacial_P.upk` loads so there is zero render-thread stall.
        if want_cs {
            let root = install_root.clone();
            let cancel = Arc::clone(&char_select_cancel);
            let (tx, rx) = mpsc::channel();
            if let Ok(handle) = std::thread::Builder::new()
                .name("ow-charselect-swf-prep".to_string())
                .spawn(move || {
                    let res = prepare_char_select_swf_bundle_cancellable(&root, &cancel);
                    let _ = tx.send(res);
                })
            {
                char_select_rx = Some(rx);
                char_select_worker = Some(handle);
            }
        }

        Self {
            install_root,
            map_name,
            intro_state,
            intro_pass: None,
            loading_renderer: None,
            loading_frames_rendered: 0,
            loading_fade: LoadingFadeState::standard(),
            want_frontend_legal: want_legal,
            frontend_legal_attempted: false,
            frontend_legal_cancel,
            frontend_legal_rx,
            frontend_legal_worker,
            frontend_legal_bundle: None,
            frontend_legal: None,
            want_char_select: want_cs,
            char_select_attempted: false,
            char_select_cancel,
            char_select_rx,
            char_select_worker,
            char_select_bundle: None,
            char_select: None,
            char_select_cancelled: false,
            confirmed_character_out,
            loader_ready: false,
        }
    }

    fn poll_char_select_bundle(&mut self) {
        let Some(rx) = self.char_select_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(bundle)) => {
                self.char_select_rx = None;
                if let Some(worker) = self.char_select_worker.take() {
                    let _ = worker.join();
                }
                self.char_select_bundle = Some(bundle);
            }
            Ok(Err(err)) => {
                self.char_select_rx = None;
                if let Some(worker) = self.char_select_worker.take() {
                    let _ = worker.join();
                }
                self.char_select_attempted = true;
                eprintln!(
                    "ow-host: skipping UI_CharacterSelectRedux.CharacterSelectRedux ({err}); proceeding to Glacial_P"
                );
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.char_select_rx = None;
                if let Some(worker) = self.char_select_worker.take() {
                    let _ = worker.join();
                }
                self.char_select_attempted = true;
            }
        }
    }

    fn char_select_pending(&self) -> bool {
        if !self.want_char_select || self.was_cancelled() {
            return false;
        }
        if !self.char_select_attempted {
            return true;
        }
        self.char_select
            .as_ref()
            .is_some_and(CharacterSelectStage::is_active)
    }

    fn flush_confirmed_character(&mut self) {
        if self.was_cancelled() {
            if let Some(out) = self.confirmed_character_out.as_ref()
                && let Ok(mut guard) = out.lock()
            {
                *guard = None;
            }
            return;
        }
        if let Some(stage) = self.char_select.as_ref()
            && let Some(selection) = stage.confirmed_selection().cloned()
            && let Some(out) = self.confirmed_character_out.as_ref()
            && let Ok(mut guard) = out.lock()
        {
            *guard = Some(selection);
        }
    }

    fn poll_frontend_legal_bundle(&mut self) {
        let Some(rx) = self.frontend_legal_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(bundle)) => {
                self.frontend_legal_rx = None;
                if let Some(worker) = self.frontend_legal_worker.take() {
                    let _ = worker.join();
                }
                self.frontend_legal_bundle = Some(bundle);
            }
            Ok(Err(err)) => {
                self.frontend_legal_rx = None;
                if let Some(worker) = self.frontend_legal_worker.take() {
                    let _ = worker.join();
                }
                self.frontend_legal_attempted = true;
                eprintln!(
                    "ow-host: skipping UI_Frontend_Legal.FrontEnd_Legal ({err}); proceeding to Menumap"
                );
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.frontend_legal_rx = None;
                if let Some(worker) = self.frontend_legal_worker.take() {
                    let _ = worker.join();
                }
                self.frontend_legal_attempted = true;
            }
        }
    }

    fn loading_fade_pending(&self) -> bool {
        self.loading_frames_rendered > 0 && !self.loading_fade.is_finished()
    }

    fn frontend_legal_pending(&self) -> bool {
        if !self.want_frontend_legal {
            return false;
        }
        if !self.frontend_legal_attempted {
            return true;
        }
        self.frontend_legal
            .as_ref()
            .is_some_and(FrontendLegalStage::is_active)
    }
}

impl Drop for Bl2IntroAndLoadingHook {
    fn drop(&mut self) {
        self.flush_confirmed_character();
        self.frontend_legal_cancel.store(true, Ordering::Release);
        self.frontend_legal_rx = None;
        if let Some(worker) = self.frontend_legal_worker.take() {
            let _ = worker.join();
        }
        self.char_select_cancel.store(true, Ordering::Release);
        self.char_select_rx = None;
        if let Some(worker) = self.char_select_worker.take() {
            let _ = worker.join();
        }
    }
}

impl StartupIntroHook for Bl2IntroAndLoadingHook {
    fn is_active(&self) -> bool {
        if self.was_cancelled() {
            return false;
        }
        if !self.intro_state.is_complete() {
            return true;
        }
        if !self.loader_ready {
            return true;
        }
        if self.loading_fade_pending() {
            return true;
        }
        if self.frontend_legal_pending() {
            return true;
        }
        self.char_select_pending()
    }

    fn was_cancelled(&self) -> bool {
        self.char_select_cancelled
            || self
                .char_select
                .as_ref()
                .is_some_and(CharacterSelectStage::is_cancelled)
    }

    fn on_handoff(&mut self) {
        self.flush_confirmed_character();
        if let Some(stage) = self.char_select.as_mut() {
            stage.stop_music_loop();
        }
    }

    fn window_event(&mut self, event: &winit::event::WindowEvent) {
        use winit::event::{ElementState, MouseButton, WindowEvent};
        use winit::keyboard::{KeyCode, PhysicalKey};

        if !self.intro_state.is_complete() {
            match event {
                WindowEvent::KeyboardInput { event: key_ev, .. }
                    if key_ev.state == ElementState::Pressed && !key_ev.repeat =>
                {
                    let kind = if matches!(key_ev.physical_key, PhysicalKey::Code(KeyCode::Escape)) {
                        SkipInputKind::Escape
                    } else {
                        SkipInputKind::OtherKeyOrClick
                    };
                    let _ = self.intro_state.handle_skip_input(kind, true);
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    let _ = self
                        .intro_state
                        .handle_skip_input(SkipInputKind::OtherKeyOrClick, true);
                }
                _ => {}
            }
            return;
        }

        if let Some(legal) = self.frontend_legal.as_mut()
            && legal.is_active()
        {
            match event {
                WindowEvent::KeyboardInput { event: key_ev, .. }
                    if key_ev.state == ElementState::Pressed && !key_ev.repeat =>
                {
                    legal.on_any_key_or_click();
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    ..
                } => {
                    legal.on_any_key_or_click();
                }
                _ => {}
            }
            return;
        }

        if let Some(stage) = self.char_select.as_mut()
            && stage.is_active()
        {
            stage.window_event(event);
            if stage.is_cancelled() {
                self.char_select_cancelled = true;
                self.flush_confirmed_character();
            } else if let Some(selection) = stage.confirmed_selection().cloned()
                && let Some(out) = self.confirmed_character_out.as_ref()
                && let Ok(mut guard) = out.lock()
            {
                *guard = Some(selection);
            }
        }
    }

    fn set_loader_ready(&mut self, ready: bool) {
        self.loader_ready = ready;
        if ready && self.loading_frames_rendered > 0 && !self.loading_fade.is_active() {
            self.loading_fade.begin();
        }
    }

    fn encode(
        &mut self,
        instance: &wgpu::Instance,
        adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: Duration,
        progress: &LoadingProgress,
    ) -> Result<bool, String> {
        let format = target.texture().format();
        if self.want_frontend_legal {
            self.poll_frontend_legal_bundle();
        }
        if self.want_char_select {
            self.poll_char_select_bundle();
        }
        if !self.intro_state.is_complete() {
            self.intro_state.tick(dt.as_secs_f32());
            if !self.intro_state.is_complete() {
                let needs_new = self
                    .intro_pass
                    .as_ref()
                    .is_none_or(|(fmt, _)| *fmt != format);
                if needs_new {
                    let mut pass = StartupIntroPass::new(device, format);
                    let _ = pass.load_bl2_fonts_from_install(&self.install_root);
                    self.intro_pass = Some((format, pass));
                }
                if let Some((_, pass)) = self.intro_pass.as_mut() {
                    pass.encode(device, queue, encoder, target, size, &self.intro_state);
                }
                return Ok(true);
            }
        }

        // Loading screen (and smooth 0.25 s fade-out once map finishes loading).
        if !self.loader_ready || self.loading_fade_pending() {
            let needs_new = self
                .loading_renderer
                .as_ref()
                .is_none_or(|(fmt, _)| *fmt != format);
            if needs_new {
                let mut renderer = LoadingScreenRenderer::new(device, format);
                if !renderer.load_backdrop_from_install(
                    device,
                    queue,
                    &self.install_root,
                    &self.map_name,
                ) {
                    eprintln!(
                        "ow-host: failed to load BL2 loading backdrop or Loading.bik for map {:?} from {}",
                        self.map_name,
                        self.install_root.display()
                    );
                }
                self.loading_renderer = Some((format, renderer));
            }
            if self.loader_ready && self.loading_frames_rendered > 0 && !self.loading_fade.is_active() {
                self.loading_fade.begin();
            }
            let alpha = if self.loading_fade.is_active() {
                self.loading_fade.advance(dt.as_secs_f32())
            } else {
                1.0
            };
            if let Some((_, renderer)) = self.loading_renderer.as_mut() {
                renderer.set_fade_alpha(alpha);
                renderer.encode_with_device(device, queue, encoder, target, size, dt, progress);
                self.loading_frames_rendered = self.loading_frames_rendered.saturating_add(1);
                if self.loading_fade.is_finished() {
                    renderer.stop_loading_movie();
                }
                return Ok(true);
            }
        }

        // Authentic `UI_Frontend_Legal.FrontEnd_Legal` SWF (`Menumap.upk`, `SM_NoBorder`) right
        // after boot `Loading.bik` and before live 3D `Menumap` + `TitleMenusClik` main menu!
        if self.want_frontend_legal {
            if !self.frontend_legal_attempted {
                self.loading_renderer = None;
                self.poll_frontend_legal_bundle();
                if let Some(bundle) = self.frontend_legal_bundle.take() {
                    self.frontend_legal_attempted = true;
                    match FrontendLegalStage::from_bundle_with_wgpu(
                        instance.clone(),
                        adapter.clone(),
                        device,
                        queue,
                        format,
                        &bundle,
                        size,
                    ) {
                        Ok(stage) => self.frontend_legal = Some(stage),
                        Err(err) => {
                            eprintln!(
                                "ow-host: skipping UI_Frontend_Legal.FrontEnd_Legal ({err}); proceeding to Menumap"
                            );
                        }
                    }
                } else if self.frontend_legal_rx.is_some() {
                    // Background SWF prep still finishing: render matte black without stalling.
                    drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("frontend legal prep matte black clear"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: target,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    }));
                    return Ok(true);
                } else {
                    self.frontend_legal_attempted = true;
                }
            }
            if let Some(legal) = self.frontend_legal.as_mut()
                && legal.is_active()
            {
                legal.encode(device, queue, encoder, target, size, dt)?;
                return Ok(true);
            }
            self.frontend_legal = None;
        }

        // Authentic `UI_CharacterSelectRedux.CharacterSelectRedux` SWF + foreground 3D Vault Hunter
        // (`Glacial_P.upk`) -> `FadeToWhite` right after `MegaIntro.bik` on New Game!
        if self.want_char_select {
            if !self.char_select_attempted {
                self.loading_renderer = None;
                self.poll_char_select_bundle();
                if let Some(bundle) = self.char_select_bundle.take() {
                    self.char_select_attempted = true;
                    match CharacterSelectStage::from_bundle_with_wgpu(
                        instance.clone(),
                        adapter.clone(),
                        device,
                        queue,
                        format,
                        self.install_root.clone(),
                        &bundle,
                        size,
                    ) {
                        Ok(mut stage) => {
                            if let Ok(Some(cooked)) =
                                ow_core::install::cooked_folder(&self.install_root)
                            {
                                let audio = ow_host::audio::AudioEngine::new_optional(&cooked);
                                stage.attach_audio_engine(Arc::new(Mutex::new(audio)));
                            }
                            self.char_select = Some(stage);
                        }
                        Err(err) => {
                            eprintln!(
                                "ow-host: skipping UI_CharacterSelectRedux.CharacterSelectRedux ({err}); proceeding to Glacial_P"
                            );
                        }
                    }
                } else if self.char_select_rx.is_some() {
                    drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("char select prep matte black clear"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: target,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    }));
                    return Ok(true);
                } else {
                    self.char_select_attempted = true;
                }
            }
            if let Some(stage) = self.char_select.as_mut()
                && stage.is_active()
            {
                stage.encode(device, queue, encoder, target, size, dt)?;
                if stage.is_cancelled() {
                    self.char_select_cancelled = true;
                }
                if !stage.is_active() {
                    self.flush_confirmed_character();
                }
                return Ok(true);
            }
            if self
                .char_select
                .as_ref()
                .is_some_and(CharacterSelectStage::is_cancelled)
            {
                self.char_select_cancelled = true;
            }
            self.flush_confirmed_character();
            self.char_select = None;
        }

        Ok(false)
    }
}

use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::camera::FlyCamera;
use ow_host::draw::DrawPlan;
use ow_host::lighting::SceneLights;
use ow_host::lightmap::{self, SceneLighting};
use ow_host::material::{Blend, MaterialLibrary, decode_texture};
use ow_host::render::{DrawReport, Lighting, SceneDrawer};
use ow_host::scene::{Scene, SceneAssets};

/// How far above a player start the camera starts, uu (`tools/prepare_level.py` raises its camera by 100).
const EYE_HEIGHT: f32 = 100.0;
use std::time::Duration;

const CLASSIC_RESPAWN_USAGE_NOTE: &str =
    "       optional --play flags: [--classic-respawn] [--mod-dir PATH]... (repeatable mod SDK directory root; requires installed BL2)";

fn validate_and_log_mod_dirs(install: &ow_host::Install, mod_dirs: &[PathBuf]) -> Result<(), ExitCode> {
    if mod_dirs.is_empty() {
        return Ok(());
    }
    match ow_host::mod_sdk::ModRegistry::discover_for_install(install, mod_dirs) {
        Ok(registry) => {
            let mods = registry.mods();
            if mods.is_empty() {
                println!(
                    "mods: discovered 0 mods across {} --mod-dir root(s)",
                    mod_dirs.len()
                );
            } else {
                let ids: Vec<&str> = mods.iter().map(|m| m.manifest.id.as_str()).collect();
                println!(
                    "mods: discovered {} mod(s) from {} --mod-dir root(s): [{}]",
                    mods.len(),
                    mod_dirs.len(),
                    ids.join(", ")
                );
            }
            Ok(())
        }
        Err(err) => {
            eprintln!("ow-host: --mod-dir validation failed: {err}");
            Err(ExitCode::from(1))
        }
    }
}

fn main() -> ExitCode {
    let process_start_t0 = Instant::now();
    let mut raw: Vec<std::ffi::OsString> = Vec::new();
    let mut classic_respawn = false;
    let mut saw_skip_intro_alias = false;
    let mut mod_dirs: Vec<PathBuf> = Vec::new();
    let mut args_iter = std::env::args_os().skip(1);
    while let Some(arg) = args_iter.next() {
        if arg.to_str() == Some("--classic-respawn") {
            if classic_respawn {
                eprintln!("ow-host: --classic-respawn given twice\n{}\n{CLASSIC_RESPAWN_USAGE_NOTE}", args::USAGE);
                return ExitCode::from(2);
            }
            classic_respawn = true;
        } else if arg.to_str() == Some("--mod-dir") {
            let Some(path) = args_iter.next() else {
                eprintln!("ow-host: --mod-dir needs a directory path\n{}\n{CLASSIC_RESPAWN_USAGE_NOTE}", args::USAGE);
                return ExitCode::from(2);
            };
            if path.is_empty() {
                eprintln!("ow-host: --mod-dir path cannot be empty\n{}\n{CLASSIC_RESPAWN_USAGE_NOTE}", args::USAGE);
                return ExitCode::from(2);
            }
            mod_dirs.push(PathBuf::from(path));
        } else if let Some(val) = arg.to_str().and_then(|s| s.strip_prefix("--mod-dir=")) {
            if val.is_empty() {
                eprintln!("ow-host: --mod-dir= path cannot be empty\n{}\n{CLASSIC_RESPAWN_USAGE_NOTE}", args::USAGE);
                return ExitCode::from(2);
            }
            mod_dirs.push(PathBuf::from(val));
        } else if arg
            .to_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("-nostartupmovies") || s.eq_ignore_ascii_case("--nostartupmovies"))
        {
            if !saw_skip_intro_alias && !raw.iter().any(|a| a == "--skip-intro") {
                raw.push(std::ffi::OsString::from("--skip-intro"));
            }
            saw_skip_intro_alias = true;
        } else {
            raw.push(arg);
        }
    }
    let explicit_map = raw.iter().any(|a| a == "--map");
    let parsed = match args::parse_full(&raw) {
        Ok(parsed) => parsed,
        Err(reason) => {
            eprintln!("ow-host: {reason}\n{}\n{CLASSIC_RESPAWN_USAGE_NOTE}", args::USAGE);
            return ExitCode::from(2);
        }
    };
    let live_tune_path = parsed.live_tune.clone();
    let camera_override = parsed.effective_camera_deg();
    let command = parsed.command;
    if classic_respawn && !matches!(command, Command::Play { .. } | Command::PlayHeadless { .. }) {
        eprintln!(
            "ow-host: --classic-respawn is only valid with --play or --play-script\n{}\n{CLASSIC_RESPAWN_USAGE_NOTE}",
            args::USAGE
        );
        return ExitCode::from(2);
    }
    if !mod_dirs.is_empty() && matches!(command, Command::HeadlessProbe) {
        eprintln!(
            "ow-host: --mod-dir requires --game <Borderlands 2 install folder> (AGENTS.md rule 11)"
        );
        return ExitCode::from(2);
    }
    let respawn_speed_mode = if classic_respawn {
        ow_host::down::RespawnSpeedMode::ClassicBl2
    } else {
        ow_host::down::RespawnSpeedMode::FastWarp
    };
    match command {
        Command::HeadlessProbe => probe(),
        Command::Check { game } => match check(&game).and_then(|install| validate_and_log_mod_dirs(&install, &mod_dirs)) {
            Ok(()) => {
                println!("Install check only; add --window or --frames N to open the host window.");
                ExitCode::SUCCESS
            }
            Err(code) => code,
        },
        Command::Walk { game } => match check(&game).and_then(|install| validate_and_log_mod_dirs(&install, &mod_dirs)) {
            Ok(()) => walk(&game),
            Err(code) => code,
        },
        Command::Scene { game, map, frames, vsync, time_limit, size, screenshot } => match check(&game).and_then(|install| validate_and_log_mod_dirs(&install, &mod_dirs)) {
            Ok(()) => scene_window(
                &game,
                &map,
                RunOptions { frames, vsync, time_limit: time_limit.map(|s| Duration::from_secs(u64::from(s))) },
                size,
                screenshot,
                camera_override,
            ),
            Err(code) => code,
        },
        Command::Play {
            game,
            map,
            script,
            vsync,
            size,
            screenshot,
            weapon,
            roll_guns,
            arms,
            pawns,
            world,
            world_pawns,
            ui_swfs,
            no_ui,
            fov_deg,
            save_slot,
            import_bl2_save,
            front_end,
            skip_intro,
        } => match check(&game).and_then(|install| validate_and_log_mod_dirs(&install, &mod_dirs)) {
            Ok(()) => play(
                &game,
                &map,
                script.as_deref(),
                weapon.as_deref(),
                &roll_guns,
                world,
                &ui_swfs,
                Some(PlayWindow {
                    vsync,
                    size,
                    screenshot,
                    arms,
                    pawns,
                    world_pawns,
                    no_ui,
                    fov_deg,
                    respawn_speed_mode,
                    skip_intro,
                    live_tune: live_tune_path,
                    camera: camera_override,
                    startup_wall_t0: process_start_t0,
                }),
                save_slot,
                import_bl2_save.as_deref(),
                explicit_map,
                front_end,
            ),
            Err(code) => code,
        },
        Command::PlayHeadless {
            game,
            map,
            script,
            weapon,
            roll_guns,
            world,
            ui_swfs,
            save_slot,
            import_bl2_save,
            front_end,
        } => match check(&game).and_then(|install| validate_and_log_mod_dirs(&install, &mod_dirs)) {
            Ok(()) => play(
                &game,
                &map,
                Some(&script),
                weapon.as_deref(),
                &roll_guns,
                world,
                &ui_swfs,
                None,
                save_slot,
                import_bl2_save.as_deref(),
                explicit_map,
                front_end,
            ),
            Err(code) => code,
        },
        Command::SliceGate { game, cooked, windowed, past_errors, ui_swfs, vsync, size } => {
            if !mod_dirs.is_empty() {
                let install_res = if let Some(ref g) = game {
                    check(g)
                } else if let Some(ref c) = cooked {
                    let inferred_root = c
                        .parent()
                        .and_then(|p| p.parent())
                        .filter(|r| r.is_dir())
                        .unwrap_or(c.as_path());
                    Ok(ow_host::Install {
                        root: inferred_root.to_path_buf(),
                        cooked: c.clone(),
                    })
                } else {
                    eprintln!(
                        "ow-host: --mod-dir with --slice-gate requires --game or --cooked (AGENTS.md rule 11)"
                    );
                    Err(ExitCode::from(2))
                };
                let install = match install_res {
                    Ok(i) => i,
                    Err(code) => return code,
                };
                if let Err(code) = validate_and_log_mod_dirs(&install, &mod_dirs) {
                    return code;
                }
            }
            let mode = match ow_core::parity::init_parity_mode() {
                Ok(m) => m,
                Err(e) => {
                    eprintln!("ow-host: {e}");
                    return ExitCode::from(1);
                }
            };
            let config = ow_host::slice_gate::Config {
                game,
                cooked,
                windowed,
                grading: if past_errors {
                    ow_host::slice_gate::Grading::PastErrors
                } else {
                    ow_host::slice_gate::Grading::Strict
                },
                ui_swfs,
                vsync,
                size,
            };
            ow_host::slice_gate::run(&config, mode)
        }
        Command::Window { game, frames, vsync, time_limit } => match check(&game).and_then(|install| validate_and_log_mod_dirs(&install, &mod_dirs)) {
            Ok(()) => window(RunOptions {
                frames,
                vsync,
                time_limit: time_limit.map(|s| Duration::from_secs(u64::from(s))),
            }),
            Err(code) => code,
        },
        _ => ExitCode::from(2),
    }
}

fn check(game: &std::path::Path) -> Result<ow_host::Install, ExitCode> {
    match ow_host::find_install(game) {
        Ok(install) => {
            println!("Borderlands 2 install found: {}", install.cooked.display());
            Ok(install)
        }
        Err(e) => {
            eprintln!("ow-host refuses to start: {e}. The original game must be installed (AGENTS.md rule 11).");
            Err(ExitCode::from(1))
        }
    }
}

fn walk(game: &std::path::Path) -> ExitCode {
    let install = match ow_host::find_install(game) {
        Ok(install) => install,
        Err(e) => {
            eprintln!("ow-host --walk: {e}");
            return ExitCode::from(1);
        }
    };
    match ow_host::movement::sanctuary::run(&install.cooked) {
        Ok(run) => {
            print!("{}", run.text);
            if run.passed { ExitCode::SUCCESS } else { ExitCode::from(1) }
        }
        Err(e) => {
            eprintln!("ow-host --walk: {e}");
            ExitCode::from(1)
        }
    }
}

fn probe() -> ExitCode {
    match gpu::headless_probe() {
        Ok(adapter) => {
            println!("adapter: {}", adapter.name);
            println!("backend: {}", adapter.backend);
            println!("device type: {}", adapter.device_type);
            println!("driver: {}", adapter.driver);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("ow-host --headless-probe: {e}");
            ExitCode::from(4)
        }
    }
}

/// `--map`: loads the scene, builds its draw plan and runs the window with it (lane H2).
fn scene_window(
    game: &Path,
    map: &str,
    options: RunOptions,
    size: Option<(u32, u32)>,
    screenshot: Option<PathBuf>,
    camera_override: Option<[f32; 6]>,
) -> ExitCode {
    let Ok(install) = ow_host::find_install(game) else {
        return ExitCode::from(1);
    };
    let (map, map_file) = &match ow_host::movement::sanctuary::resolve_map(&install.cooked, map) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("ow-host: {e}");
            return ExitCode::from(1);
        }
    };
    let Ok(name) = PackageName::parse(map) else {
        eprintln!("ow-host: {map:?} is not a package name");
        return ExitCode::from(2);
    };
    let started = Instant::now();
    // The host runs no parity stand-in: the scene is read in ParityMode::Off.
    let mut defs = match DefStore::open(install.cooked.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off) {
        Ok(defs) => defs,
        Err(e) => {
            eprintln!("ow-host: {e}");
            return ExitCode::from(1);
        }
    };
    let mut space = ow_object::heap::ObjectSpace::new();
    let assets = SceneAssets::new(install.cooked.clone());
    let scene_cache_dir = Scene::default_cache_dir();
    let scene = match Scene::load_at_with_cache_status(
        &mut defs,
        &mut space,
        &assets,
        &name,
        map_file.as_deref(),
        scene_cache_dir.as_deref(),
    ) {
        Ok((scene, _)) => scene,
        Err(e) => {
            eprintln!("ow-host: loading {map}: {e}");
            return ExitCode::from(1);
        }
    };
    let loaded = started.elapsed();
    // Lane H8/V4/F1: the materials' and lights' reads, landed sublevel exclusions, terrain and BSP decodes, then the draw plan.
    let excluded_levels = ow_host::movement::sanctuary::landed_excluded_levels(map);
    let mut library = MaterialLibrary::read(&mut defs, &mut space, &scene);
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let baked = SceneLighting::read(&defs, &scene, lights.sun.as_ref().and_then(|s| s.light_guid));
    let mut terrains = scene.decode_terrains_excluding(&defs, &excluded_levels);
    library.prepare_terrain_textures(&mut defs, &mut space, &scene, &mut terrains.meshes);
    let bsp = scene.decode_bsp_batches_excluding(
        &defs,
        &ow_assets::bsp::BspBatchOptions::default(),
        &excluded_levels,
    );
    let bsp_materials = library.prepare_bsp_materials(&mut defs, &mut space, &scene, &bsp.batches);
    let materials_read = started.elapsed();
    let before = DrawPlan::build(&scene).stats;
    let mut plan = DrawPlan::build_lit_excluding(&scene, Some(&library), Some(&baked), &excluded_levels);
    let mut pillar_textures = match ow_host::sanctuary_pillar::load_if_sanctuary(&scene, &mut defs, &mut space) {
        Ok(Some(pillar)) => {
            pillar.append_to_draw_plan(&mut plan);
            let (verts, tris, texs) = pillar.counts();
            println!(
                "central pillar: {} verts, {} tris, {} baked textures, world Z [{}..{}]",
                verts,
                tris,
                texs,
                ow_core::fmt::fmt_f(f64::from(pillar.world_aabb.min[2]), 1),
                ow_core::fmt::fmt_f(f64::from(pillar.world_aabb.max[2]), 1),
            );
            pillar.textures
        }
        Ok(None) => ow_core::DetMap::new(),
        Err(e) => {
            println!("central pillar: skipped ({e})");
            ow_core::DetMap::new()
        }
    };
    if map.eq_ignore_ascii_case("Sanctuary_P") || map.eq_ignore_ascii_case("Sanctuary") {
        let skeletal_props = ow_host::sanctuary_pillar::SanctuarySkeletalProps::load_from_scene(&scene, &defs);
        if !skeletal_props.is_empty() {
            ow_host::sanctuary_pillar::append_sanctuary_skeletal_props_to_draw_plan(&skeletal_props, &mut plan);
            println!("{}", skeletal_props.summary());
            for (k, v) in skeletal_props.textures {
                pillar_textures.insert(k, v);
            }
        }
    }
    if !library.decals.is_empty() {
        println!("allowlisted graffiti decals: {} projection(s) decoded", library.decals.len());
    }
    // `ObjectSpace` is no longer needed once materials, lights, terrain/BSP, and pillar are read.
    drop(space);
    let planned = started.elapsed();
    let s = plan.stats;
    println!(
        "materials and lights read in {} ms: {} materials, {} textures only cooked lists name, {} dynamic lights",
        millis(materials_read - loaded),
        library.materials.len(),
        library.textures.len(),
        lights.dynamic_lights.len()
    );
    println!(
        "terrain: {} meshes, {} tris; bsp: {} batches, {} tris",
        terrains.meshes.len(),
        terrains.total_triangles(),
        bsp.batches.len(),
        bsp.total_triangles()
    );
    for e in terrains.errors.iter().chain(&bsp.errors).take(5) {
        println!("  terrain/bsp decode note: {e}");
    }
    let lighting = Lighting::from_scene(&lights);
    let post_process = lights.post_process.clone();
    let post_process_lut = match post_process.as_ref() {
        Some(pp) => {
            println!("{}", pp.summary());
            match ow_host::lighting::decode_color_grading_lut(&defs, &scene, pp) {
                Ok(Some(tex)) => {
                    let (w, h) = tex.mips.first().map_or((0, 0), |m| (m.width, m.height));
                    println!("post-process LUT decoded: {w}x{h} ({} mips)", tex.mips.len());
                    Some(tex)
                }
                Ok(None) => None,
                Err(e) => {
                    println!("post-process LUT decode note: {e}");
                    None
                }
            }
        }
        None => {
            println!("post-process: none decoded (using clean-room defaults)");
            None
        }
    };
    match &lights.sun {
        Some(sun) => println!(
            "sun {}:{}, brightness {}, toward {:?}; sky light {}; exposure {}",
            sun.level,
            sun.path,
            sun.brightness,
            sun.toward(),
            lights.sky.as_ref().map_or("none".to_string(), |k| format!("{}:{}", k.level, k.path)),
            lighting.exposure
        ),
        None => println!("no directional light: the viewer's constant light"),
    }
    let l = &lights.lightmaps;
    println!(
        "lightmap exports: {} LightMapTexture2D, {} ShadowMap2D, {} ShadowMap1D; the lighting texture reader on the \
         first: {}",
        l.light_map_textures,
        l.shadow_maps_2d,
        l.shadow_maps_1d,
        match &l.decodable {
            Some(Ok(())) => "decoded".to_string(),
            Some(Err(e)) => e.clone(),
            None => "none to try".to_string(),
        }
    );
    let c = &baked.census;
    println!(
        "baked lighting: {} components read, {} refused; {} texture light maps, {} per-vertex, {} none; {} shadowed \
         ({} second sun shadow maps and {} other lights' not used); {} lighting textures; {} shadow vertex buffers \
         and {} override colour streams not read; {} meshes whose light-map UV set did not read",
        c.parsed,
        c.refused,
        c.texture_light_maps,
        c.vertex_light_maps,
        c.no_light_map,
        c.shadowed,
        c.second_sun_shadow_maps,
        c.other_shadow_maps,
        baked.textures.len(),
        c.shadow_vertex_buffers,
        c.override_colors,
        c.uv_set_unread
    );
    for e in baked.errors.iter().take(5) {
        println!("  refused: {e}");
    }
    println!(
        "lit placements: {} by a texture light map, {} per vertex, {} shadowed; not applied: {} light maps and {} \
         shadow maps without the light-map UVs, {} with a vertex count mismatch; {} with a third coefficient not \
         bound; {} lighting slots",
        s.lit_texture,
        s.lit_vertex,
        s.shadowed,
        s.lightmap_no_uvs,
        s.shadow_no_uvs,
        s.lightmap_vertex_mismatch,
        s.third_coefficient,
        plan.lightings.len()
    );
    println!("scene {map}: {} levels, {} placements, loaded in {} ms", scene.levels.len(), s.placements, millis(loaded));
    println!(
        "draw plan in {} ms: {} drawn, {} hidden, {} excluded-level, {} without a decoded mesh, {} refused transforms, {} mirrored",
        millis(planned - materials_read),
        s.drawn,
        s.hidden,
        s.excluded_level,
        s.no_mesh,
        s.bad_transform,
        s.mirrored
    );
    println!(
        "{} meshes, {} material slots, {} batches, {} section instances ({} empty sections skipped)",
        plan.meshes.len(),
        plan.slots.len(),
        plan.batches.len(),
        s.instances,
        s.empty_sections
    );
    println!(
        "untextured section instances before (named diffuse only): {} with no material, {} with a material not in \
         the scene, {} whose material names no diffuse",
        before.untextured_no_material, before.untextured_unknown_material, before.untextured_no_diffuse
    );
    println!(
        "untextured section instances after: {} with no material, {} with a material not in the scene, {} with no \
         diffuse; {} textured by a fallback rule, {} by a constant colour",
        s.untextured_no_material,
        s.untextured_unknown_material,
        s.untextured_no_diffuse,
        s.fallback_textured,
        s.constant_coloured
    );
    println!(
        "section instances by blend: {} opaque, {} masked, {} translucent, {} additive, {} modulate, {} sky",
        s.blend_count(Blend::Opaque),
        s.blend_count(Blend::Masked),
        s.blend_count(Blend::Translucent),
        s.blend_count(Blend::Additive),
        s.blend_count(Blend::Modulate),
        s.sky_instances
    );
    println!(
        "blended (translucent, additive, modulate) section instances not drawn: {} with no diffuse",
        s.blended_skipped
    );
    let start = scene.player_starts.values().next();
    let camera = if let Some([x, y, z, pitch_deg, yaw_deg, roll_deg]) = camera_override {
        let rot = ow_host::play::rotator_from_deg(pitch_deg, yaw_deg, roll_deg);
        println!(
            "camera at --camera override xyz=({}, {}, {}) rot_deg=({}, {}, {})",
            ow_core::fmt::fmt_f(f64::from(x), 2),
            ow_core::fmt::fmt_f(f64::from(y), 2),
            ow_core::fmt::fmt_f(f64::from(z), 2),
            ow_core::fmt::fmt_f(f64::from(pitch_deg), 2),
            ow_core::fmt::fmt_f(f64::from(yaw_deg), 2),
            ow_core::fmt::fmt_f(f64::from(roll_deg), 2),
        );
        FlyCamera::at([x, y, z], rot)
    } else {
        match start {
            Some(p) => {
                let [x, y, z] = p.pose.location;
                println!("camera at player start {} (+{} uu)", p.path, EYE_HEIGHT);
                FlyCamera::at([x, y, z + EYE_HEIGHT], p.pose.rotation)
            }
            None => {
                println!("no player start: camera at the origin");
                FlyCamera::at([0.0; 3], Default::default())
            }
        }
    };
    let dynamic_lights = lights.dynamic_lights;
    // The texture sources share the scene and store via Rc, decoding one texture at a time while the renderer uploads:
    // `gpu_source` preserves raw BC1/BC3 blocks for GPU-native upload; `source` serves RGBA8 for terrain & BSP.
    let defs_rc = Rc::new(defs);
    let scene_rc = Rc::new(scene);
    let library_rc = Rc::new(library);
    let baked_rc = Rc::new(baked);
    let pillar_rc = Rc::new(pillar_textures);
    let source = {
        let defs = Rc::clone(&defs_rc);
        let scene = Rc::clone(&scene_rc);
        let library = Rc::clone(&library_rc);
        let baked = Rc::clone(&baked_rc);
        let pillar = Rc::clone(&pillar_rc);
        Box::new(move |path: &str| {
            if let Some(tex) = pillar.get(path) {
                return Ok(tex.clone());
            }
            texture_or_lighting(&defs, &scene, &library, &baked, path)
        })
    };
    let gpu_source = Box::new(move |path: &str| {
        if let Some(tex) = pillar_rc.get(path) {
            return Ok(ow_assets::texture::GpuTexture::Rgba(tex.clone()));
        }
        texture_or_lighting_for_gpu(&defs_rc, &scene_rc, &library_rc, &baked_rc, path)
    });
    let report = Rc::new(RefCell::new(DrawReport::default()));
    let drawer = SceneDrawer::new(
        plan,
        lighting,
        source,
        camera,
        size,
        screenshot.clone().map(|path| (u64::from(args::SCREENSHOT_FRAME), path)),
        Rc::clone(&report),
    )
    .with_post_process(post_process, post_process_lut)
    .with_gpu_textures(gpu_source)
    .with_dynamic_lights(dynamic_lights)
    .with_terrain(terrains.meshes)
    .with_bsp(bsp.batches, bsp_materials);
    let code = window_with(options, Some(Box::new(drawer)));
    let r = report.borrow();
    let u = r.upload;
    println!(
        "upload in {} ms: {} meshes ({} vertex and {} index bytes), {} instance bytes, {} textures ({} bytes), \
         {} candidate textures failed, {} materials on a later candidate, {} materials grey; {} lighting slots \
         ({} with a lighting texture that failed), {} per-vertex light bytes; {} instanced draws per frame",
        millis(r.upload_time),
        u.meshes,
        u.vertex_bytes,
        u.index_bytes,
        u.instance_bytes,
        u.textures,
        u.texture_bytes,
        u.textures_failed,
        u.fallbacks,
        u.grey_materials,
        u.lightings,
        u.lighting_failed,
        u.vertex_light_bytes,
        r.draw_calls
    );
    println!(
        "blended slots not drawn: {} translucent whose diffuse has no alpha below 255, {} whose candidates all \
         failed ({} section instances); {} blended instances drawn one by one",
        u.translucent_without_alpha, u.blended_undecoded, u.skipped_instances, r.blended_instances
    );
    if let Some((w, h)) = r.size {
        println!("drawable size {w}x{h}");
    }
    if let (Some(median), Some(p95)) = (r.quantile(0.5), r.quantile(0.95)) {
        println!(
            "frame time over {} intervals (nearest rank): median {} ms, p95 {} ms",
            r.intervals.len(),
            millis(median),
            millis(p95)
        );
    }
    // A screenshot asked for and not written fails the run, whatever the window did.
    let shot_failed = match (&screenshot, &r.screenshot) {
        (_, Some(Ok(path))) => {
            println!("screenshot: {}", path.display());
            false
        }
        (_, Some(Err(e))) => {
            eprintln!("ow-host: screenshot failed: {e}");
            true
        }
        (Some(_), None) => {
            eprintln!("ow-host: no screenshot: the run ended before frame {}", args::SCREENSHOT_FRAME);
            true
        }
        (None, None) => false,
    };
    if shot_failed { ExitCode::from(1) } else { code }
}

/// A renderer texture: a lighting texture by its key ([`lightmap::KEY_PREFIX`]), else a material's.
fn texture_or_lighting(
    defs: &ow_defs::DefStore,
    scene: &ow_host::scene::Scene,
    library: &MaterialLibrary,
    baked: &SceneLighting,
    path: &str,
) -> Result<ow_assets::texture::TextureAsset, String> {
    if path.starts_with(lightmap::KEY_PREFIX) {
        baked.decode(defs, scene, path)
    } else {
        decode_texture(defs, scene, library, path)
    }
}

/// Defense-in-depth ASCII case-insensitive check against [`ow_assets::scene::TEXTURE_CLASSES`]
/// (`"Engine.Texture2D"` / `"Engine.TerrainWeightMapTexture"`).
fn is_supported_gpu_texture_class(class: &str) -> bool {
    ow_assets::scene::TEXTURE_CLASSES
        .iter()
        .any(|expected| expected.eq_ignore_ascii_case(class))
}

/// PackageStore-backed variant of [`texture_or_lighting_for_gpu`] usable from read-only worker
/// threads (`PackageStore`, `Scene`, `MaterialLibrary`, and `SceneLighting` are all `Sync`) so
/// `DrawPlan` textures decode in parallel before GPU upload.
fn texture_or_lighting_for_gpu_from_packages(
    packages: &ow_package::store::PackageStore,
    scene: &ow_host::scene::Scene,
    library: &MaterialLibrary,
    baked: &SceneLighting,
    path: &str,
) -> Result<ow_assets::texture::GpuTexture, String> {
    if path.starts_with(lightmap::KEY_PREFIX) {
        let (_, holder) = baked
            .textures
            .get(path)
            .ok_or_else(|| format!("{path} is not a lighting texture of the scene"))?;
        return ow_assets::texture::read_lighting_texture_for_gpu(
            packages.get(holder.package),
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
        .ok_or_else(|| format!("texture {path} is in neither the scene nor the library"))?;
    if !is_supported_gpu_texture_class(&texture.class) {
        return Err(format!(
            "{path} is a {}, which ow-assets does not read",
            texture.class
        ));
    }
    let holder = texture
        .holder
        .as_ref()
        .ok_or_else(|| format!("no installed package holds {path}"))?;
    ow_assets::texture::read_texture_for_gpu(
        packages.get(holder.package),
        holder.export,
        ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
        &ow_package::props::NoArrayTypes,
        &scene.assets.tfc_root,
    )
    .map_err(|e| e.to_string())
}

/// GPU-native variant of [`texture_or_lighting`]: preserves raw validated BC1/BC3 blocks for `PF_DXT1` and `PF_DXT5`
/// textures (including `LightMapTexture2D` / `ShadowMapTexture2D`), falling back to RGBA8 for `PF_A8R8G8B8` / `PF_G8`.
fn texture_or_lighting_for_gpu(
    defs: &ow_defs::DefStore,
    scene: &ow_host::scene::Scene,
    library: &MaterialLibrary,
    baked: &SceneLighting,
    path: &str,
) -> Result<ow_assets::texture::GpuTexture, String> {
    texture_or_lighting_for_gpu_from_packages(defs.packages(), scene, library, baked, path)
}

/// Pre-decodes all unique primary scene/material/sky/lightmap `GpuTexture` payloads referenced by
/// `plan` in parallel across up to 8 CPU workers so `PlayDrawer::attach` uploads directly to VRAM
/// without serial `.tfc` / LZO decoding on the main thread (Wave 7B startup optimization; `UNVERIFIED`).
fn predecode_plan_gpu_textures_parallel<'a>(
    packages: &ow_package::store::PackageStore,
    scene: &ow_host::scene::Scene,
    library: &MaterialLibrary,
    baked: &SceneLighting,
    plan: &'a DrawPlan,
    override_sets: &[&ow_core::DetMap<String, ow_assets::texture::TextureAsset>],
) -> ow_core::DetMap<String, ow_assets::texture::GpuTexture> {
    let mut seen: std::collections::BTreeSet<&'a str> = std::collections::BTreeSet::new();
    let mut paths: Vec<&'a str> = Vec::new();
    let mut push_path = |p: &'a str| {
        if p.is_empty() || override_sets.iter().any(|m| m.contains_key(p)) {
            return;
        }
        if seen.insert(p) {
            paths.push(p);
        }
    };
    for slot in &plan.slots {
        if let Some(c) = slot.diffuse.first() {
            push_path(&c.path);
        }
        if let Some(c) = slot.normal_candidates.first() {
            push_path(&c.path);
        }
        if let Some(c) = slot.emissive_candidates.first() {
            push_path(&c.path);
        }
        if let Some(c) = slot.specular_candidates.first() {
            push_path(&c.path);
        }
        if let Some(ref sky) = slot.sky {
            push_path(&sky.strip);
            push_path(&sky.clouds);
        }
    }
    for l in &plan.lightings {
        for tex in &l.textures {
            if let Some(p) = tex.as_deref() {
                push_path(p);
            }
        }
        if let Some(p) = l.shadow.as_deref() {
            push_path(p);
        }
    }
    if paths.is_empty() {
        return ow_core::DetMap::new();
    }
    let worker_count = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4)
        .clamp(1, 8)
        .min(paths.len());
    let chunk_size = paths.len().div_ceil(worker_count);
    let mut out = ow_core::DetMap::new();
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(worker_count);
        for chunk in paths.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                let mut local = Vec::with_capacity(chunk.len());
                for &p in chunk {
                    if let Ok(tex) =
                        texture_or_lighting_for_gpu_from_packages(packages, scene, library, baked, p)
                    {
                        local.push((p.to_string(), tex));
                    }
                }
                local
            }));
        }
        for h in handles {
            if let Ok(local) = h.join() {
                for (k, v) in local {
                    out.insert(k, v);
                }
            }
        }
    });
    out
}

/// The window part of a `--play` run.
#[derive(Clone)]
struct PlayWindow {
    vsync: bool,
    size: Option<(u32, u32)>,
    screenshot: Option<PathBuf>,
    /// The UModel export folder of the first-person arms (lane H6-SKIN).
    arms: Option<PathBuf>,
    /// Third-person pawns (lane H-PAWNS).
    pawns: Vec<args::PawnArg>,
    /// UModel export folders for the loaded world's pawns (lane H-WORLD).
    world_pawns: Vec<PathBuf>,
    /// Explicitly disable Ruffle UI and fall back to `overlay.rs` (`--no-ui`, lane U4).
    no_ui: bool,
    /// Horizontal world field of view in degrees at 16:9 (`60.0..=120.0`, default `90.0`; lane F2).
    fov_deg: f64,
    /// Respawn & voluntary Fast Travel timing mode (`FastWarp` default in `--play`, `ClassicBl2` with `--classic-respawn`;
    /// Wave 2 Q4, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    respawn_speed_mode: ow_host::down::RespawnSpeedMode,
    /// Skip Borderlands 2's startup intro sequence (`--skip-intro`; Wave 6 W6-1 / W6-9).
    skip_intro: bool,
    /// Optional `--live-tune` / `--live-tune-file` JSON hot-reload path (Wave 7 W7-5 / W7-6; **UNVERIFIED**).
    live_tune: Option<PathBuf>,
    /// Optional exact `[x, y, z, pitch_deg, yaw_deg, roll_deg]` spawn pose from `--camera` / `--camera-u16`
    /// (Wave 7 W7-5 / W7-6; **UNVERIFIED**).
    camera: Option<[f32; 6]>,
    /// Process-entry `Instant` for `OPENWILLOW_PROFILE_STARTUP=1` Frame 1 wall-clock reporting.
    startup_wall_t0: Instant,
}

/// Hard upper bound on consecutive cross-map Fast Travel transitions to guard against runaway loops (lane WAB-INT).
const MAX_MAP_TRANSITIONS: usize = 32;
const CARRYOVER_SAVE_ENV: &str = "OW_CARRYOVER_SAVE_PATH";
const TRANSITION_DEPTH_ENV: &str = "OW_MAP_TRANSITION_DEPTH";
const SAVE_DIR_ENV: &str = "OW_SAVE_DIR";

struct PlaySessionOutcome {
    exit_code: ExitCode,
    exported_save: Option<ow_save::model::PlayerSaveGame>,
    next_transition: Option<ow_host::fast_travel_station::MapTransitionRequest>,
}

impl PlaySessionOutcome {
    fn exit(code: ExitCode) -> Self {
        Self {
            exit_code: code,
            exported_save: None,
            next_transition: None,
        }
    }
}

/// Resolves the host save directory deterministically across launch working directories:
/// 1. `OW_SAVE_DIR` environment variable when set and non-empty;
/// 2. `<repo_root>/local/saves` when `exe_path` sits inside `.../target/{release,debug,dev-play}/ow-host`
///    (or `.../target/<triple>/{release,debug,dev-play}/ow-host`) and `<repo_root>/Cargo.toml` exists;
/// 3. relative `local/saves` fallback (lane PERF-FAST-LOAD-RAM, AI-assisted (Antigravity / Gemini 4 Neon);
///    **UNVERIFIED** host policy).
fn resolve_host_saves_dir(
    env_save_dir: Option<&std::ffi::OsStr>,
    exe_path: Option<&Path>,
) -> PathBuf {
    if let Some(dir) = env_save_dir
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    if let Some(exe) = exe_path
        && let Some(profile_dir) = exe.parent()
        && let Some(profile_name) = profile_dir.file_name().and_then(|n| n.to_str())
        && matches!(
            profile_name.to_ascii_lowercase().as_str(),
            "release" | "debug" | "dev-play"
        )
    {
        let mut candidate_target = profile_dir.parent();
        if let Some(p) = candidate_target
            && !p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("target"))
        {
            candidate_target = p.parent();
        }
        if let Some(target_dir) = candidate_target
            && target_dir
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("target"))
            && let Some(repo_root) = target_dir.parent()
            && repo_root.join("Cargo.toml").is_file()
        {
            return repo_root.join("local").join("saves");
        }
    }
    PathBuf::from("local").join("saves")
}

fn host_saves_dir() -> PathBuf {
    resolve_host_saves_dir(
        std::env::var_os(SAVE_DIR_ENV).as_deref(),
        std::env::current_exe().ok().as_deref(),
    )
}

fn host_save_slot_path(slot: u32) -> PathBuf {
    host_saves_dir().join(format!("slot_{slot}.owsv"))
}

/// Rewrites the current process argv for a windowed cross-map transition:
/// - sets `--map <target_map>` (replacing any existing `--map`),
/// - ensures `--front-end` is present iff `target_map` is `Menumap`,
/// - preserves `--save-slot <N>` (including unified boot's default slot 1) without duplicating it,
/// - strips `--play-script <FILE>` so transitions run interactively.
fn build_windowed_map_transition_args<I>(
    current_args: I,
    target_map: &str,
    save_slot: Option<u32>,
) -> Vec<std::ffi::OsString>
where
    I: IntoIterator<Item = std::ffi::OsString>,
{
    let target_is_front_end = ow_host::pause_movie::is_front_end_menu_map(target_map);
    let mut next_args: Vec<std::ffi::OsString> = Vec::new();
    let mut it = current_args.into_iter();
    let mut replaced_map = false;
    let mut has_front_end = false;
    let mut has_skip_intro = false;
    let mut replaced_save_slot = false;
    while let Some(arg) = it.next() {
        match arg.to_str() {
            Some("--map") => {
                let _ = it.next();
                next_args.push(std::ffi::OsString::from("--map"));
                next_args.push(std::ffi::OsString::from(target_map));
                replaced_map = true;
            }
            Some("--front-end") => {
                if target_is_front_end && !has_front_end {
                    next_args.push(arg);
                    has_front_end = true;
                }
            }
            Some("--skip-intro") => {
                if !has_skip_intro {
                    next_args.push(arg);
                    has_skip_intro = true;
                }
            }
            Some("--save-slot") => {
                let existing = it.next();
                if let Some(slot) = save_slot {
                    next_args.push(std::ffi::OsString::from("--save-slot"));
                    next_args.push(std::ffi::OsString::from(slot.to_string()));
                    replaced_save_slot = true;
                } else if let Some(val) = existing {
                    next_args.push(arg);
                    next_args.push(val);
                    replaced_save_slot = true;
                }
            }
            Some("--play-script") | Some("--import-bl2-save") => {
                let _ = it.next();
            }
            _ => next_args.push(arg),
        }
    }
    if !replaced_map {
        next_args.push(std::ffi::OsString::from("--map"));
        next_args.push(std::ffi::OsString::from(target_map));
    }
    if target_is_front_end && !has_front_end {
        next_args.push(std::ffi::OsString::from("--front-end"));
    }
    if !has_skip_intro {
        next_args.push(std::ffi::OsString::from("--skip-intro"));
    }
    if let Some(slot) = save_slot
        && !replaced_save_slot
    {
        next_args.push(std::ffi::OsString::from("--save-slot"));
        next_args.push(std::ffi::OsString::from(slot.to_string()));
    }
    next_args
}

fn spawn_windowed_map_transition(
    target_map: &str,
    depth: usize,
    carryover_path: Option<&Path>,
    save_slot: Option<u32>,
) -> ExitCode {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ow-host: cross-map transition failed to locate current executable: {e}");
            return ExitCode::from(1);
        }
    };
    let next_args = build_windowed_map_transition_args(
        std::env::args_os().skip(1),
        target_map,
        save_slot,
    );
    let mut cmd = std::process::Command::new(exe);
    cmd.args(next_args);
    cmd.env(TRANSITION_DEPTH_ENV, depth.to_string());
    if let Some(p) = carryover_path {
        cmd.env(CARRYOVER_SAVE_ENV, p);
    } else {
        cmd.env_remove(CARRYOVER_SAVE_ENV);
    }
    match cmd.status() {
        Ok(status) => {
            if status.success() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(status.code().unwrap_or(1).clamp(1, 255) as u8)
            }
        }
        Err(e) => {
            if let Some(p) = carryover_path {
                let _ = std::fs::remove_file(p);
            }
            eprintln!("ow-host: cross-map transition failed to launch {target_map}: {e}");
            ExitCode::from(1)
        }
    }
}

/// True when windowed `--play` boots `Menumap` directly into the Front-End Title Screen without
/// explicit weapon overrides (`--weapon` / `--roll-gun`), allowing gameplay-only systems (arms,
/// rolled weapons, loot/vendors, doors, gameplay HUD/StatusMenu/Vendor/FastTravel/Scope SWFs,
/// challenges, world VM) to be skipped for fast startup (lane UNIFIED-BOOT, AI-assisted
/// (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
fn should_use_fast_menumap_startup(
    has_window: bool,
    is_menu_map: bool,
    front_end: bool,
    weapon: Option<&Path>,
    roll_guns: &[String],
) -> bool {
    has_window && is_menu_map && front_end && weapon.is_none() && roll_guns.is_empty()
}

/// True when `--play` opens an interactive window without `--play-script` or `--screenshot`,
/// enabling the instant-opening live animated blue digistruct loading screen
/// (lane UX-ANIMATED-LOADING-SCREEN; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
fn should_use_animated_loading_screen(window: Option<&PlayWindow>, scripted: bool) -> bool {
    window.is_some_and(|w| w.screenshot.is_none()) && !scripted
}

fn loading_screen_subtitle(_is_menu_map: bool, _front_end: bool, _transition_depth: usize) -> &'static str {
    ""
}

fn update_loading_stage(progress: Option<&LoadingProgress>, fraction: f32, stage: &str) {
    if let Some(p) = progress {
        p.set_stage(fraction, stage);
    }
}

fn loading_cancelled(progress: Option<&LoadingProgress>) -> bool {
    progress.is_some_and(LoadingProgress::is_cancelled)
}

/// `--play` (with `window`) or a headless `--play-script` (lane H4-PLAY), on the map loaded as a world unless
/// `on_world` is off (lane H-WORLD / H-PLAY-SYNC), with optional `OWSV` v1 save-slot persistence, Front-End
/// Main Menu, and bounded multi-map Fast Travel transition loop (lane WAB-INT, AI-assisted
/// (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
/// Resolves a `.sav` `last_traveled_teleporter` token to an installed playable map package name
/// under `cooked` (`None` if unknown or not installed; lane PHASE-BC-LIVE-WIRE, AI-assisted
/// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host heuristic).
fn resolve_imported_bl2_save_map(cooked: &Path, raw_map_hint: &str) -> Option<String> {
    let trimmed = raw_map_hint.trim();
    if trimmed.is_empty() {
        return None;
    }
    let profile = ow_host::fast_travel_station::map_zone_profile_for(trimmed);
    if !profile.map_stem.is_empty()
        && !ow_host::pause_movie::is_front_end_menu_map(&profile.map_stem)
        && ow_core::install::resolve(cooked, &format!("{}.upk", profile.map_stem))
            .ok()
            .flatten()
            .is_some()
    {
        return Some(profile.map_stem);
    }
    let destinations =
        ow_host::fast_travel_station::discover_installed_travel_destinations_sorted(cooked);
    let lower = trimmed.to_ascii_lowercase();
    for dest in destinations {
        if dest.station_id.eq_ignore_ascii_case(trimmed)
            || dest.display_name.eq_ignore_ascii_case(trimmed)
            || dest.map_package_name.eq_ignore_ascii_case(trimmed)
            || dest
                .map_package_name
                .trim_end_matches("_P")
                .eq_ignore_ascii_case(trimmed.trim_end_matches("_P"))
            || dest.station_id.to_ascii_lowercase().contains(&lower)
        {
            if !ow_host::pause_movie::is_front_end_menu_map(&dest.map_package_name) {
                return Some(dest.map_package_name);
            }
        }
    }
    None
}

/// Returns `true` when `carryover_save` represents a fresh pre-HUD opening `Glacial_P` session
/// (no HUD bootup, Eye-Rip, First Gun, gate unlock, boss defeat, or recorded checkpoint tag yet),
/// so New Game handoffs still align to the opening snowfield / `FastTravelStation_2` (`UNVERIFIED`).
fn is_fresh_glacial_opening_save(
    map: &str,
    carryover_save: Option<&ow_save::model::PlayerSaveGame>,
) -> bool {
    let is_glacial = map.eq_ignore_ascii_case("Glacial_P")
        || map.eq_ignore_ascii_case("Glacial")
        || map.eq_ignore_ascii_case("GlacialIntro_P");
    if !is_glacial {
        return false;
    }
    let Some(save) = carryover_save else {
        return true;
    };
    let camp = &save.campaign;
    !camp.has_story_flag(ow_save::campaign::FLAG_HUD_BOOTED)
        && !camp.has_story_flag(ow_host::early_campaign::FLAG_EYE_RIP_COMPLETED)
        && !camp.has_story_flag(ow_host::early_campaign::FLAG_GOT_FIRST_GUN)
        && !camp.has_story_flag(ow_save::campaign::FLAG_FIRST_GUN_LOOTED)
        && !camp.has_story_flag(ow_host::early_campaign::FLAG_GLACIAL_GATE_UNLOCKED)
        && !camp.has_story_flag(ow_save::campaign::FLAG_KNUCKLE_DRAGGER_DEFEATED)
        && !camp.has_story_flag(ow_host::early_campaign::FLAG_CLAPTRAP_EYE_PICKED_UP)
        && !camp.has_story_flag(ow_save::campaign::FLAG_CLAPTRAP_EYE_RETURNED)
        && !camp.has_story_flag(ow_host::early_campaign::FLAG_GLACIAL_EXIT_UNLOCKED)
        && !camp.is_boss_defeated(ow_host::early_campaign::BOSS_ID_KNUCKLE_DRAGGER)
        && camp.last_spawn_tag.as_deref().is_none_or(|t| t.trim().is_empty())
}

/// Resolves the BL2 checkpoint / Fast Travel station arrival spawn on a progressed `Continue`
/// save (`carryover_save.is_some()` and NOT a fresh pre-HUD `Glacial_P` opening), settling `mover`
/// onto walkable collision and returning `Some((location_f32, rotation))` when applied so both
/// `PlayWorld` and `GameplayWorld` start at the exact same checkpoint (`UNVERIFIED`).
fn resolve_continue_arrival_spawn(
    mover: &mut ow_host::movement::mover::Mover,
    collision: &ow_host::movement::collide::CollisionWorld,
    fast_travel_stations: &ow_host::fast_travel_station::FastTravelStationsState,
    map: &str,
    front_end: bool,
    carryover_save: Option<&ow_save::model::PlayerSaveGame>,
) -> Option<([f32; 3], ow_core::units::Rotator)> {
    use ow_host::movement::mover::{MoveInput, Physics};

    if front_end {
        return None;
    }
    let save = carryover_save?;
    if is_fresh_glacial_opening_save(map, Some(save)) {
        return None;
    }

    let target_map_canonical = ow_save::campaign::resolve_first_hour_map_from_station_or_map(map);
    let raw_station = save.world.last_travel_station.trim();
    let is_glacial_map = target_map_canonical == Some("Glacial_P");
    let past_glacial_igloo = save
        .campaign
        .has_story_flag(ow_host::early_campaign::FLAG_EYE_RIP_COMPLETED)
        || save
            .campaign
            .has_story_flag(ow_host::early_campaign::FLAG_GOT_FIRST_GUN)
        || save
            .campaign
            .has_story_flag(ow_save::campaign::FLAG_FIRST_GUN_LOOTED);

    // Discard stale cross-map station IDs (e.g. `"Station_Sanctuary"` on a progressed `Glacial_P`
    // save) or generic `"Glacial_P"` once past Eye-Rip/First Gun so `resolve_arrival_spawn` falls
    // back to `campaign.last_spawn_tag` or `primary_fast_travel()` (`GlacialIgloo` inside
    // Claptrap's Place) instead of hidden snowfield `FastTravelStation_2`.
    let station_id_opt = if raw_station.is_empty() {
        None
    } else if let Some(station_map) =
        ow_save::campaign::resolve_first_hour_map_from_station_or_map(raw_station)
        && target_map_canonical.is_some_and(|m| !m.eq_ignore_ascii_case(station_map))
    {
        None
    } else if is_glacial_map
        && past_glacial_igloo
        && (raw_station.eq_ignore_ascii_case("Glacial_P")
            || raw_station.eq_ignore_ascii_case("Glacial")
            || raw_station.eq_ignore_ascii_case("GlacialIntro_P"))
    {
        None
    } else {
        Some(raw_station)
    };

    let raw_tag = save
        .campaign
        .last_spawn_tag
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let spawn_tag_opt = raw_tag.filter(|tag| {
        if let Some(tag_map) = ow_save::campaign::resolve_first_hour_map_from_station_or_map(tag)
            && target_map_canonical.is_some_and(|m| !m.eq_ignore_ascii_case(tag_map))
        {
            return false;
        }
        true
    });

    let resolved = fast_travel_stations
        .resolve_arrival_spawn(station_id_opt, spawn_tag_opt)
        .map(|m| (m.location, m.yaw_deg, m.station_path))
        .or_else(|| {
            fast_travel_stations.primary_fast_travel().and_then(|st| {
                if let Some(exit) = st
                    .exit_points
                    .iter()
                    .find(|e| e.location.iter().all(|c| c.is_finite()) && e.yaw_deg.is_finite())
                {
                    Some((exit.location, exit.yaw_deg, st.path.clone()))
                } else if st.location.iter().all(|c| c.is_finite()) && st.yaw_deg().is_finite() {
                    Some((st.location, st.yaw_deg(), st.path.clone()))
                } else {
                    None
                }
            })
        })?;

    let (exit_loc, yaw_deg, station_path) = resolved;
    if !exit_loc.iter().all(|c| c.is_finite()) || !yaw_deg.is_finite() {
        return None;
    }
    let yaw_ru = (f64::from(yaw_deg) * 65536.0 / 360.0).round() as i32;
    let rot = ow_core::units::Rotator::new(0, ow_host::frame::normalize_axis(yaw_ru), 0);
    let mut candidate = ow_host::movement::mover::Mover::spawn(
        mover.params,
        [
            f64::from(exit_loc[0]),
            f64::from(exit_loc[1]),
            f64::from(exit_loc[2]),
        ],
        rot,
    );
    let _ = candidate.lift_out_of_solid(collision);

    let dt = ow_host::play::step_seconds();
    let mut probe = candidate.clone();
    let mut settled = None;
    for _ in 0..60 {
        probe.tick(collision, &MoveInput::default(), dt);
        if !probe.location.iter().all(|c| c.is_finite()) {
            break;
        }
        if probe.physics == Physics::Walking {
            probe.velocity = [0.0, 0.0, 0.0];
            probe.landing_impact_speed_uu_s = 0.0;
            probe.view = candidate.view;
            settled = Some(probe);
            break;
        }
    }
    let final_mover = if let Some(s) = settled {
        s
    } else if probe.location.iter().all(|c| c.is_finite()) {
        probe.velocity = [0.0, 0.0, 0.0];
        probe.landing_impact_speed_uu_s = 0.0;
        probe.view = candidate.view;
        probe
    } else {
        candidate
    };
    if !final_mover.location.iter().all(|c| c.is_finite()) {
        return None;
    }
    println!(
        "spawn: resolved Continue checkpoint on {map} ({station_path}) at ({}, {}, {}) yaw {} deg (physics {:?})",
        ow_core::fmt::fmt_f(final_mover.location[0], 1),
        ow_core::fmt::fmt_f(final_mover.location[1], 1),
        ow_core::fmt::fmt_f(final_mover.location[2], 1),
        ow_core::fmt::fmt_f(f64::from(yaw_deg), 1),
        final_mover.physics,
    );
    let spawn_loc = [
        final_mover.location[0] as f32,
        final_mover.location[1] as f32,
        final_mover.location[2] as f32,
    ];
    let spawn_rot = final_mover.view;
    *mover = final_mover;
    Some((spawn_loc, spawn_rot))
}

/// Returns `true` when starting a fresh `Glacial_P` gameplay session (neither `--front-end` nor
/// restoring a carryover save), so Player 1 aligns with `FastTravelStation_2`'s cooked arrival
/// pose (`GD_FastTravelStations.Zone1.Glacial`) facing Claptrap & the planted shovel instead of
/// settling on the off-center `WillowCoopPlayerStart_1` (`UNVERIFIED` host spawn selection).
fn should_prefer_initial_spawn_exit(
    map: &str,
    front_end: bool,
    has_carryover_save: bool,
) -> bool {
    !front_end
        && !has_carryover_save
        && (map.eq_ignore_ascii_case("Glacial_P") || map.eq_ignore_ascii_case("Glacial"))
}

/// Ensures non-Sanctuary, non-Menumap combat maps (such as `SouthernShelf_P`, `Glacial_P`, `Ice_P`)
/// land on solid walkable ground: when `prefer_initial_exit` is `true` (fresh `Glacial_P` New
/// Game), tries [`ow_host::fast_travel_station::FastTravelStationsState::initial_spawn_exit_point`]
/// first when walkable so Player 1 matches the cooked arrival pose; otherwise probes the default
/// `PlayerStart` spawn and falls back cleanly to `initial_spawn_exit_point` whenever bare
/// `PlayerStart` does not settle onto `Physics::Walking` (lane PHASE-BC-LIVE-WIRE / Wave 44,
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
fn ensure_combat_map_walkable_spawn(
    mover: &mut ow_host::movement::mover::Mover,
    collision: &ow_host::movement::collide::CollisionWorld,
    fast_travel_stations: &ow_host::fast_travel_station::FastTravelStationsState,
    map: &str,
    prefer_initial_exit: bool,
) {
    use ow_host::movement::mover::{MoveInput, Physics};
    let settle_on_walkable = |candidate: &ow_host::movement::mover::Mover|
        -> Option<ow_host::movement::mover::Mover> {
        let mut probe = candidate.clone();
        let dt = ow_host::play::step_seconds();
        for _ in 0..60 {
            probe.tick(collision, &MoveInput::default(), dt);
            if !probe.location.iter().all(|c| c.is_finite()) {
                return None;
            }
            if probe.physics == Physics::Walking {
                probe.velocity = [0.0, 0.0, 0.0];
                probe.landing_impact_speed_uu_s = 0.0;
                probe.view = candidate.view;
                return Some(probe);
            }
        }
        if probe.physics == Physics::Walking && probe.location.iter().all(|c| c.is_finite()) {
            probe.velocity = [0.0, 0.0, 0.0];
            probe.landing_impact_speed_uu_s = 0.0;
            probe.view = candidate.view;
            Some(probe)
        } else {
            None
        }
    };
    let build_initial_exit_mover = |exit_loc: [f32; 3], yaw_deg: f32|
        -> Option<ow_host::movement::mover::Mover> {
        if !exit_loc.iter().all(|c| c.is_finite()) || !yaw_deg.is_finite() {
            return None;
        }
        let yaw_ru = (f64::from(yaw_deg) * 65536.0 / 360.0).round() as i32;
        let rot = ow_core::units::Rotator::new(0, ow_host::frame::normalize_axis(yaw_ru), 0);
        let mut candidate = ow_host::movement::mover::Mover::spawn(
            mover.params,
            [
                f64::from(exit_loc[0]),
                f64::from(exit_loc[1]),
                f64::from(exit_loc[2]),
            ],
            rot,
        );
        let _ = candidate.lift_out_of_solid(collision);
        Some(candidate)
    };
    if prefer_initial_exit
        && let Some((exit_loc, yaw_deg)) = fast_travel_stations.initial_spawn_exit_point()
        && let Some(candidate) = build_initial_exit_mover(exit_loc, yaw_deg)
        && let Some(settled) = settle_on_walkable(&candidate)
    {
        println!(
            "spawn: aligned fresh {map} P1 to FastTravelStationsState::initial_spawn_exit_point at ({}, {}, {}) yaw {} deg (physics {:?})",
            ow_core::fmt::fmt_f(settled.location[0], 1),
            ow_core::fmt::fmt_f(settled.location[1], 1),
            ow_core::fmt::fmt_f(settled.location[2], 1),
            ow_core::fmt::fmt_f(f64::from(yaw_deg), 1),
            settled.physics,
        );
        *mover = settled;
        return;
    }
    if let Some(settled) = settle_on_walkable(mover) {
        *mover = settled;
        return;
    }
    if let Some((exit_loc, yaw_deg)) = fast_travel_stations.initial_spawn_exit_point()
        && let Some(mut fallback) = build_initial_exit_mover(exit_loc, yaw_deg)
    {
        let dt = ow_host::play::step_seconds();
        for _ in 0..45 {
            fallback.tick(collision, &MoveInput::default(), dt);
            if fallback.physics == Physics::Walking {
                break;
            }
        }
        if fallback.location.iter().all(|c| c.is_finite()) {
            fallback.velocity = [0.0, 0.0, 0.0];
            fallback.landing_impact_speed_uu_s = 0.0;
            println!(
                "spawn: PlayerStart did not settle on {map}; using FastTravelStationsState::initial_spawn_exit_point at ({}, {}, {}) yaw {} deg (physics {:?})",
                ow_core::fmt::fmt_f(fallback.location[0], 1),
                ow_core::fmt::fmt_f(fallback.location[1], 1),
                ow_core::fmt::fmt_f(fallback.location[2], 1),
                ow_core::fmt::fmt_f(f64::from(yaw_deg), 1),
                fallback.physics,
            );
            *mover = fallback;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn play(
    game: &Path,
    map: &str,
    script: Option<&Path>,
    weapon: Option<&Path>,
    roll_guns: &[String],
    on_world: bool,
    ui_swfs: &[PathBuf],
    window: Option<PlayWindow>,
    save_slot: Option<u32>,
    import_bl2_save: Option<&Path>,
    explicit_map: bool,
    front_end: bool,
) -> ExitCode {
    let mut carryover_save: Option<ow_save::model::PlayerSaveGame> = None;
    let mut current_map = map.to_string();
    if let Some(sav_path) = import_bl2_save {
        match ow_save::bl2_sav::import_bl2_sav_file(sav_path) {
            Ok((imported_save, summary)) => {
                let map_display = if summary.last_traveled_teleporter.trim().is_empty() {
                    "<none>"
                } else {
                    summary.last_traveled_teleporter.trim()
                };
                eprintln!(
                    "imported BL2 save: class={} level={} money={} map={}",
                    summary.character_class.key(),
                    summary.exp_level,
                    summary.money,
                    map_display,
                );
                if let Some(slot) = save_slot {
                    let slot_path = host_save_slot_path(slot);
                    if let Err(e) = ow_save::model::write_host_session_file(&slot_path, &imported_save)
                    {
                        eprintln!(
                            "ow-host: failed to persist imported save into slot {slot} ({}): {e}",
                            slot_path.display()
                        );
                    }
                }
                if !explicit_map
                    && !front_end
                    && let Ok(install) = ow_host::find_install(game)
                    && let Some(resolved_map) = resolve_imported_bl2_save_map(
                        &install.cooked,
                        &summary.last_traveled_teleporter,
                    )
                {
                    current_map = resolved_map;
                }
                carryover_save = Some(imported_save);
            }
            Err(err) => {
                eprintln!("ow-host: --import-bl2-save: {err}");
                return ExitCode::from(1);
            }
        }
    } else if let Some(carryover_path) = std::env::var_os(CARRYOVER_SAVE_ENV).map(PathBuf::from) {
        match ow_save::model::read_host_session_file(&carryover_path) {
            Ok(save) => {
                println!(
                    "save: loaded cross-map carryover from {} (Lv {}, ${}, {} Eridium)",
                    carryover_path.display(),
                    save.character.level,
                    save.wallet.money,
                    save.wallet.eridium,
                );
                carryover_save = Some(save);
            }
            Err(e) => {
                println!(
                    "save: carryover file {} unreadable ({e}); continuing fresh",
                    carryover_path.display()
                );
            }
        }
        let _ = std::fs::remove_file(&carryover_path);
    } else {
        let discovered_bl2 = ow_save::bl2_sav::discover_installed_bl2_saves();
        if !discovered_bl2.is_empty() {
            println!(
                "bl2 saves: discovered {} installed PC .sav file(s) (pass --import-bl2-save <PATH> to import)",
                discovered_bl2.len(),
            );
        }
        if let Some(slot) = save_slot {
            let path = host_save_slot_path(slot);
            match ow_save::model::read_host_session_file(&path) {
                Ok(save) => {
                    println!(
                        "save: loaded slot {slot} from {} (Lv {}, ${}, {} Eridium, map {})",
                        path.display(),
                        save.character.level,
                        save.wallet.money,
                        save.wallet.eridium,
                        save.world.last_map_name,
                    );
                    carryover_save = Some(save);
                }
                Err(e) => {
                    println!(
                        "save: slot {slot} at {} not loaded ({e}); starting fresh session",
                        path.display()
                    );
                }
            }
        }
    }

    if let Some(ref win) = window
        && script.is_none()
        && win.screenshot.is_none()
    {
        return run_persistent_windowed_play(
            game,
            &current_map,
            weapon,
            roll_guns,
            on_world,
            ui_swfs,
            win.clone(),
            save_slot,
            front_end,
            carryover_save,
        );
    }

    let env_depth = std::env::var(TRANSITION_DEPTH_ENV)
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);

    for hop in 0..=MAX_MAP_TRANSITIONS {
        let hop_script = if hop == 0 { script } else { None };
        let hop_front_end = if hop == 0 {
            front_end
        } else {
            ow_host::pause_movie::is_front_end_menu_map(&current_map)
        };
        let outcome = play_single_map(
            game,
            &current_map,
            hop_script,
            weapon,
            roll_guns,
            on_world,
            ui_swfs,
            window.clone(),
            save_slot,
            hop_front_end,
            carryover_save.as_ref(),
        );
        if let Some(slot) = save_slot
            && let Some(ref save) = outcome.exported_save
        {
            let path = host_save_slot_path(slot);
            match ow_save::model::write_host_session_file(&path, save) {
                Ok(()) => println!(
                    "save: wrote slot {slot} to {} (Lv {}, ${}, {} Eridium, map {})",
                    path.display(),
                    save.character.level,
                    save.wallet.money,
                    save.wallet.eridium,
                    save.world.last_map_name,
                ),
                Err(e) => eprintln!("ow-host: failed to write save slot {slot} ({}): {e}", path.display()),
            }
        }
        if outcome.exit_code != ExitCode::SUCCESS {
            return outcome.exit_code;
        }
        if let Some(req) = outcome.next_transition
            && !req.is_same_map
        {
            // Automated scripted / `--screenshot` runs always stop cleanly after completing their single run.
            if script.is_some() || window.as_ref().is_some_and(|w| w.screenshot.is_some()) {
                return ExitCode::SUCCESS;
            }
            let total_hops = env_depth.saturating_add(hop).saturating_add(1);
            if total_hops > MAX_MAP_TRANSITIONS {
                eprintln!(
                    "ow-host: reached cross-map transition limit ({MAX_MAP_TRANSITIONS}); stopping cleanly"
                );
                return ExitCode::SUCCESS;
            }
            let transition_kind =
                if ow_host::pause_movie::is_front_end_menu_map(&req.target_map_name) {
                    "front-end"
                } else {
                    "fast travel"
                };
            println!(
                "{transition_kind}: transitioning to {} ({}) -> {}",
                req.target_display_name,
                req.target_map_name,
                req.target_upk_path.display()
            );
            if window.is_some() {
                // `winit 0.30` permits only one `EventLoop::new()` per OS process; hand off cleanly to a fresh
                // `ow-host` window on the target map carrying Maya's exported `PlayerSaveGame`.
                let temp_carryover = if save_slot.is_none()
                    && let Some(ref save) = outcome.exported_save
                {
                    let tmp = host_saves_dir()
                        .join(format!("_carryover_{}.owsv", std::process::id()));
                    match ow_save::model::write_host_session_file(&tmp, save) {
                        Ok(()) => Some(tmp),
                        Err(e) => {
                            eprintln!("ow-host: carryover write failed ({e}); continuing without carryover");
                            None
                        }
                    }
                } else {
                    None
                };
                return spawn_windowed_map_transition(
                    &req.target_map_name,
                    total_hops,
                    temp_carryover.as_deref(),
                    save_slot,
                );
            }
            current_map = req.target_map_name;
            carryover_save = outcome.exported_save;
            continue;
        }
        return outcome.exit_code;
    }
    ExitCode::SUCCESS
}

struct PreloadedUiSwfs {
    /// Frame 1 primary HUD bundle (`UI_HUD.HUD`, ~5-10 ms warm from `W6-3` `OWSWFC01` disk cache).
    /// All secondary menus (`StatusMenu`, `Skills`, `Map`, `Missions`, `Vendor`, `Pause`,
    /// `FastTravel`, `Scope`) are queued lazily in background threads via `W6-3`'s
    /// `PlayWorld::queue_secondary_menus_for_play` so Frame 1 never blocks on unopened menus!
    hud: (Result<ow_assets::swf_movie::HudSwfBundle, String>, Duration),
}

struct PreloadedUiAndMeta {
    ui_swfs: Option<PreloadedUiSwfs>,
    challenges: Result<Vec<ow_assets::challenges::ExtractedChallengeDef>, String>,
    travel_destinations: Vec<ow_host::fast_travel_station::InstalledTravelDestination>,
    sanctuary_mission_def: Option<Result<Option<ow_assets::mission_log::ExtractedMissionDef>, String>>,
    respawn_loc: Option<ow_host::down::RespawnDialogStrings>,
    campaign_missions: ow_host::sanctuary_slice::CampaignMissionRunner,
}

fn preload_ui_and_meta(
    install_root: &Path,
    cooked: &Path,
    map: &str,
    _map_upk: Option<&Path>,
    want_ui_swfs: bool,
    is_sanctuary_map: bool,
) -> Box<PreloadedUiAndMeta> {
    let loc_dir = cooked
        .parent()
        .and_then(|parent| ow_core::install::resolve(parent, "Localization/INT").ok().flatten())
        .filter(|dir| dir.is_dir());
    let loc_ref = loc_dir.as_deref();
    let (ui_swfs, challenges, travel_destinations, sanctuary_mission_def, respawn_loc, campaign_missions) =
        std::thread::scope(|scope| {
            // Worker A: Frame-1 primary HUD ONLY (`UI_HUD.HUD`, disk-cached by W6-3 `OWSWFC01`).
            // All secondary menus warm off-thread after Frame 1 via `queue_secondary_menus_for_play`.
            let swf_hud_h = scope.spawn(move || {
                if !want_ui_swfs {
                    return None;
                }
                let hud_t = Instant::now();
                let hud = (
                    ow_assets::swf_movie::convert_hud_bundle(cooked, loc_ref)
                        .map_err(|e| e.to_string()),
                    hud_t.elapsed(),
                );
                Some(PreloadedUiSwfs { hud })
            });

            // Worker B: Disk-cached challenges (`OWCHLG01`) + travel destinations (`OWFTDS01`) +
            // campaign missions hydration (W6-4).
            let meta_h = scope.spawn(move || {
                let (challenges, travel_destinations, runner, sanctuary_extra) =
                    std::thread::scope(|s2| {
                        let ch_h = s2.spawn(|| {
                            ow_assets::challenges::extract_challenges_from_cooked(cooked)
                                .map_err(|e| e.to_string())
                        });
                        let td_h = s2.spawn(|| {
                            let mut td = ow_host::fast_travel_station::discover_installed_travel_destinations_sorted(cooked);
                            let current_map_stem = map
                                .strip_suffix("_P")
                                .or_else(|| map.strip_suffix("_p"))
                                .unwrap_or(map);
                            for dest in &mut td {
                                let pkg_stem = dest
                                    .map_package_name
                                    .strip_suffix("_P")
                                    .or_else(|| dest.map_package_name.strip_suffix("_p"))
                                    .unwrap_or(&dest.map_package_name);
                                dest.is_current_map = dest.map_package_name.eq_ignore_ascii_case(map)
                                    || pkg_stem.eq_ignore_ascii_case(current_map_stem)
                                    || dest.station_id.eq_ignore_ascii_case(current_map_stem);
                            }
                            td
                        });
                        let run_h = s2.spawn(|| {
                            let mut runner = ow_host::sanctuary_slice::CampaignMissionRunner::new();
                            let _ = runner.hydrate_from_cooked(cooked);
                            runner
                        });
                        let sanc_h = s2.spawn(|| {
                            if is_sanctuary_map {
                                let def = ow_assets::mission_log::extract_mission_definition(
                                    cooked,
                                    ow_host::sanctuary_slice::SANCTUARY_FIRE_MISSION_PATH,
                                )
                                .map_err(|e| e.to_string());
                                let loc = ow_host::down::HostPlayDownRuntime::load_respawn_localization(
                                    install_root,
                                );
                                (Some(def), Some(loc))
                            } else {
                                (None, None)
                            }
                        });
                        (
                            ch_h.join()
                                .unwrap_or_else(|_| Err("challenges preload worker panicked".to_string())),
                            td_h.join().unwrap_or_default(),
                            run_h.join().unwrap_or_else(|_| {
                                ow_host::sanctuary_slice::CampaignMissionRunner::new()
                            }),
                            sanc_h.join().unwrap_or_else(|_| {
                                (
                                    is_sanctuary_map.then(|| {
                                        Err("sanctuary mission preload worker panicked".to_string())
                                    }),
                                    None,
                                )
                            }),
                        )
                    });
                (challenges, travel_destinations, sanctuary_extra.0, sanctuary_extra.1, runner)
            });

            let ui_swfs = swf_hud_h.join().unwrap_or_default();
            let (challenges, travel_destinations, sanctuary_mission_def, respawn_loc, runner) =
                meta_h.join().unwrap_or_else(|_| {
                    (
                        Err("metadata preload worker panicked".to_string()),
                        Vec::new(),
                        is_sanctuary_map.then(|| {
                            Err("sanctuary mission preload worker panicked".to_string())
                        }),
                        None,
                        ow_host::sanctuary_slice::CampaignMissionRunner::new(),
                    )
                });
            (
                ui_swfs,
                challenges,
                travel_destinations,
                sanctuary_mission_def,
                respawn_loc,
                runner,
            )
        });

    Box::new(PreloadedUiAndMeta {
        ui_swfs,
        challenges,
        travel_destinations,
        sanctuary_mission_def,
        respawn_loc,
        campaign_missions,
    })
}

struct ParallelLoadoutPhase1 {
    play_loadout: Option<ow_host::loadout::PlayLoadout>,
    starter_pistol_slot: Option<ow_host::loadout::LoadoutSlot>,
    gun: ow_host::weapon::Gun,
    weapon_override: bool,
    loadout_used_dlc_scope: bool,
    log_lines: Vec<String>,
    loot_weapon_pool: Vec<ow_host::loadout::LoadoutSlot>,
    backpack_weapon_pool: Vec<ow_host::loadout::LoadoutSlot>,
    rolled_gear: ow_host::inventory::RolledStarterGear,
    gear_notes: Vec<String>,
}

struct ParallelVendorPhase2Req {
    level_names: Vec<String>,
    shared_store: ow_package::store::PackageStore,
    wd2_pkg_paths: Vec<PathBuf>,
}

struct ParallelVendorPhase2Out {
    loot_vendors: Result<
        (
            Vec<ow_host::loot::LootContainer>,
            ow_host::vendors::VendorsState,
            Duration,
        ),
        String,
    >,
    wd2_registry: ow_host::interact::LootContainerRegistry,
    container_socket_poses: ow_host::loot_meshes::ContainerSocketPoseTable,
    text_catalog: ow_assets::localization::GameTextCatalog,
}

fn format_loadout_slot_lines(loadout: &ow_host::loadout::PlayLoadout) -> Vec<String> {
    let mut lines = Vec::with_capacity(loadout.slots.len());
    for (i, slot) in loadout.slots.iter().enumerate() {
        let stats_desc = match slot.gun.stats() {
            Ok(ws) => {
                let fk = ow_host::play::fire_kind_label(ws.firing_profile.fire_kind);
                let elem = ws.firing_profile.element.label();
                let splash = if ws.firing_profile.impact_splash.is_some() {
                    ", splash"
                } else {
                    ""
                };
                format!(
                    "Lv {}, {fk}/{elem}{splash}, dmg {}, rate {} s, clip {}",
                    slot.level,
                    ow_core::fmt::fmt_f(ws.damage, 1),
                    ow_core::fmt::fmt_f(ws.fire_interval, 3),
                    ws.clip_size.map_or_else(|| "--".to_string(), |c| c.to_string()),
                )
            }
            Err(e) => format!("Lv {}, stats: {e}", slot.level),
        };
        lines.push(format!(
            "  [{}] {} ({} {}, {}, {stats_desc})",
            i + 1,
            slot.formatted_title(),
            slot.manufacturer,
            slot.weapon_type.label(),
            slot.rarity_name,
        ));
    }
    lines
}

/// Background worker running Phase 1 (shared `WeaponRollSession` across starter 4 + loot 16 + backpack 6 + starter
/// gear, releasing `Startup.upk` `RollData`/`Registry` immediately via `into_evaluator()`) and Phase 2 (scoped
/// interactive `MapView` + `VendorsState` reusing the warm `WeaponEvaluator` + WD2 loot containers), then dropping
/// all temporary buffers before returning (lane PERF-FAST-LOAD-RAM, AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED**).
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn run_weapon_and_vendor_worker(
    install_root: PathBuf,
    cooked: PathBuf,
    map: String,
    is_menu_map: bool,
    already_has_first_gun: bool,
    roll_guns: Vec<String>,
    parsed_weapon_spec: Option<ow_items::data::WeaponSpec>,
    phase1_tx: std::sync::mpsc::Sender<Result<Box<ParallelLoadoutPhase1>, String>>,
    phase2_rx: std::sync::mpsc::Receiver<ParallelVendorPhase2Req>,
) -> Option<Box<ParallelVendorPhase2Out>> {
    use ow_host::play;
    let campaign_profile = if is_menu_map {
        ow_host::loadout::CampaignStartProfile::for_map("Glacial_P")
    } else {
        ow_host::loadout::CampaignStartProfile::for_map(&map)
    };
    let mut session = ow_host::loadout::WeaponRollSession::open(&cooked);
    let spec_ref = parsed_weapon_spec.as_ref();
    let phase1_res: Result<Box<ParallelLoadoutPhase1>, String> = (|| {
        let mut log_lines: Vec<String> = Vec::new();
        let starter_pistol_slot = if campaign_profile.starts_unarmed {
            let bal = campaign_profile
                .starter_weapon_balances
                .first()
                .copied()
                .unwrap_or(ow_host::loadout::BL2_STARTER_PISTOL_BALANCE);
            let lvl = campaign_profile.level.clamp(1, 80);
            session
                .roll_balance_slot(bal, lvl, ow_host::loadout::DEFAULT_LOADOUT_SEED)
                .or_else(|_| session.roll_starter_pistol_slot(lvl, ow_host::loadout::DEFAULT_LOADOUT_SEED))
                .ok()
                .and_then(|slot| {
                    let mut single = ow_host::loadout::PlayLoadout::new(vec![slot]);
                    play::populate_loadout_firing_profiles(
                        &mut single,
                        &cooked,
                        ow_host::loadout::WeaponRegistryScope::BaseStartupOnly,
                        None,
                    );
                    single.slots.into_iter().next()
                })
        } else {
            None
        };
        let (play_loadout, gun, weapon_override, loadout_used_dlc_scope) = if !roll_guns.is_empty() {
            let roll_started = Instant::now();
            let mut slots: Vec<ow_host::loadout::LoadoutSlot> =
                Vec::with_capacity(ow_host::loadout::MAX_LOADOUT_SLOTS);
            let mut weapon_override_applied = false;
            if let Some(spec) = spec_ref {
                let mut single_cfg = ow_host::loadout::LoadoutConfig::default();
                single_cfg.max_slots = 1;
                let (override_lo, notes) = session.roll_starter_with_report(&single_cfg, Some(spec));
                let override_failed = notes.iter().any(|n| n.contains("weapon override"));
                let matched_slot = if override_failed {
                    None
                } else {
                    override_lo.slots.into_iter().next().filter(|first| {
                        first
                            .weapon_type_path
                            .as_deref()
                            .is_some_and(|wt| wt.eq_ignore_ascii_case(&spec.definition))
                    })
                };
                if let Some(first) = matched_slot {
                    slots.push(first);
                    weapon_override_applied = true;
                } else {
                    match ow_host::weapon::evaluate(&cooked, spec) {
                        Ok(stats) => {
                            let fam = ow_host::loadout::WeaponFamily::infer_from_path(&spec.definition);
                            let mfr = spec
                                .manufacturer
                                .clone()
                                .unwrap_or_else(|| "Unknown".to_string());
                            let mut slot = ow_host::loadout::LoadoutSlot::new(
                                spec.definition.clone(),
                                mfr,
                                fam,
                                "Common",
                                u32::try_from(spec.level.clamp(1, 80)).unwrap_or(1),
                                stats,
                                ow_host::loadout::GestaltParts::default(),
                            );
                            slot.balance_path = spec.balance.clone();
                            slot.weapon_type_path = Some(spec.definition.clone());
                            slots.push(slot);
                            weapon_override_applied = true;
                        }
                        Err(e) => {
                            return Err(format!("ow-host: the weapon {}: {e}", spec.definition));
                        }
                    }
                }
            }
            let mut used_dlc_scope = false;
            for (idx, query) in roll_guns.iter().enumerate() {
                if slots.len() >= ow_host::loadout::MAX_LOADOUT_SLOTS {
                    log_lines.push(format!(
                        "loadout: ignoring extra --roll-gun {query:?} ({}-slot cap reached)",
                        ow_host::loadout::MAX_LOADOUT_SLOTS
                    ));
                    break;
                }
                let seed = ow_host::loadout::DEFAULT_LOADOUT_SEED
                    ^ ((idx as u64).wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
                let rolled_slot = match ow_host::loadout::roll_weapon_balance(
                    &cooked,
                    ow_host::loadout::WeaponRegistryScope::BaseStartupOnly,
                    query,
                    ow_host::loadout::DEFAULT_LOADOUT_LEVEL,
                    seed,
                ) {
                    Ok(slot) => slot,
                    Err(base_err)
                        if base_err.contains("no weapon balance matched")
                            || base_err.contains("no weapon balances discovered") =>
                    {
                        used_dlc_scope = true;
                        match ow_host::loadout::roll_weapon_balance(
                            &cooked,
                            ow_host::loadout::WeaponRegistryScope::BaseAndDlc,
                            query,
                            ow_host::loadout::DEFAULT_LOADOUT_LEVEL,
                            seed,
                        ) {
                            Ok(slot) => slot,
                            Err(e) => {
                                return Err(format!("ow-host: --roll-gun {query:?}: {e}"));
                            }
                        }
                    }
                    Err(base_err) => {
                        return Err(format!("ow-host: --roll-gun {query:?}: {base_err}"));
                    }
                };
                slots.push(rolled_slot);
            }
            if slots.len() < ow_host::loadout::MAX_LOADOUT_SLOTS {
                let (starter_lo, _) =
                    session.roll_starter_with_report(&ow_host::loadout::LoadoutConfig::default(), None);
                for filler in starter_lo.slots {
                    if slots.len() >= ow_host::loadout::MAX_LOADOUT_SLOTS {
                        break;
                    }
                    let dup = filler.balance_path.as_deref().is_some_and(|bp| {
                        slots.iter().any(|s| {
                            s.balance_path
                                .as_deref()
                                .is_some_and(|eb| eb.eq_ignore_ascii_case(bp))
                        })
                    });
                    if !dup {
                        slots.push(filler);
                    }
                }
            }
            let mut rolled_loadout = ow_host::loadout::PlayLoadout::new(slots);
            let profile_scope = if used_dlc_scope {
                ow_host::loadout::WeaponRegistryScope::BaseAndDlc
            } else {
                ow_host::loadout::WeaponRegistryScope::BaseStartupOnly
            };
            play::populate_loadout_firing_profiles(
                &mut rolled_loadout,
                &cooked,
                profile_scope,
                if weapon_override_applied { spec_ref } else { None },
            );
            log_lines.push(format!(
                "loadout (--roll-gun): assembled {} weapon slot(s) in {} ms (scope {:?}, level {})",
                rolled_loadout.len(),
                millis(roll_started.elapsed()),
                profile_scope,
                ow_host::loadout::DEFAULT_LOADOUT_LEVEL,
            ));
            log_lines.extend(format_loadout_slot_lines(&rolled_loadout));
            let initial_gun = rolled_loadout
                .active_slot()
                .map(|s| s.gun.clone())
                .unwrap_or_else(|| ow_host::weapon::Gun::new(Err(ow_host::weapon::equipped_weapon())));
            (Some(rolled_loadout), initial_gun, true, used_dlc_scope)
        } else if campaign_profile.starts_unarmed && spec_ref.is_none() && already_has_first_gun {
            let roll_started = Instant::now();
            if let Some(slot) = starter_pistol_slot.clone() {
                let rolled_loadout = ow_host::loadout::PlayLoadout::new(vec![slot]);
                log_lines.push(format!(
                    "loadout: restored starter pistol from save flag in {} ms (level {})",
                    millis(roll_started.elapsed()),
                    campaign_profile.level,
                ));
                log_lines.extend(format_loadout_slot_lines(&rolled_loadout));
                let initial_gun = rolled_loadout
                    .active_slot()
                    .map(|s| s.gun.clone())
                    .unwrap_or_else(|| ow_host::weapon::Gun::new(Err(ow_host::weapon::equipped_weapon())));
                (Some(rolled_loadout), initial_gun, true, false)
            } else {
                log_lines.push(
                    "loadout: save has first-gun flag but cooked starter pistol roll failed; starting unarmed"
                        .to_string(),
                );
                (
                    Some(ow_host::loadout::PlayLoadout::new(Vec::new())),
                    ow_host::weapon::Gun::new(Err(ow_host::weapon::equipped_weapon())),
                    false,
                    false,
                )
            }
        } else {
            let roll_started = Instant::now();
            let (mut rolled_loadout, roll_report) = session.roll_campaign_loadout_with_report(
                &campaign_profile,
                ow_host::loadout::DEFAULT_LOADOUT_SEED,
                spec_ref,
            );
            if !rolled_loadout.is_empty() {
                let override_matched = spec_ref.filter(|spec| {
                    !roll_report.iter().any(|n| n.contains("weapon override"))
                        && rolled_loadout
                            .slots
                            .first()
                            .and_then(|s| s.weapon_type_path.as_deref())
                            .is_some_and(|wt| wt.eq_ignore_ascii_case(&spec.definition))
                });
                play::populate_loadout_firing_profiles(
                    &mut rolled_loadout,
                    &cooked,
                    ow_host::loadout::WeaponRegistryScope::BaseStartupOnly,
                    override_matched,
                );
                log_lines.push(format!(
                    "loadout: rolled {} starter weapons in {} ms (seed 0x{:x}, level {})",
                    rolled_loadout.len(),
                    millis(roll_started.elapsed()),
                    ow_host::loadout::DEFAULT_LOADOUT_SEED,
                    campaign_profile.level,
                ));
                log_lines.extend(format_loadout_slot_lines(&rolled_loadout));
                let initial_gun = rolled_loadout
                    .active_slot()
                    .map(|s| s.gun.clone())
                    .unwrap_or_else(|| ow_host::weapon::Gun::new(Err(ow_host::weapon::equipped_weapon())));
                (Some(rolled_loadout), initial_gun, true, false)
            } else if campaign_profile.starts_unarmed && spec_ref.is_none() {
                for diag in &roll_report {
                    log_lines.push(format!("loadout: {diag}"));
                }
                if let Some(ref slot) = starter_pistol_slot {
                    log_lines.push(format!(
                        "loadout: pre-rolled {} for Ep1_WeaponLocker pickup (level {}, {})",
                        slot.formatted_title(),
                        slot.level,
                        slot.rarity_name,
                    ));
                }
                (
                    Some(rolled_loadout),
                    ow_host::weapon::Gun::new(Err(ow_host::weapon::equipped_weapon())),
                    false,
                    false,
                )
            } else {
                for diag in &roll_report {
                    log_lines.push(format!("loadout: {diag}"));
                }
                let fallback_gun = match spec_ref {
                    Some(spec) => match ow_host::weapon::evaluate(&cooked, spec) {
                        Ok(mut stats) => {
                            stats.firing_profile =
                                play::extract_weapon_spec_firing_profile(&cooked, spec, &stats);
                            ow_host::weapon::Gun::new(Ok(stats))
                        }
                        Err(e) => {
                            return Err(format!("ow-host: the weapon {}: {e}", spec.definition));
                        }
                    },
                    None => {
                        let not_yet = ow_host::weapon::equipped_weapon();
                        log_lines.push(format!("weapon: {not_yet}"));
                        ow_host::weapon::Gun::new(Err(not_yet))
                    }
                };
                (None, fallback_gun, spec_ref.is_some(), false)
            }
        };

        let loot_weapon_pool = session.roll_pool(
            ow_host::loot::DEFAULT_LOOT_SEED,
            campaign_profile.level,
            16,
            &[],
        );
        let backpack_weapon_pool = if campaign_profile.include_starter_backpack_weapons {
            let backpack_seed = ow_host::loadout::DEFAULT_LOADOUT_SEED ^ 0x4241_434B_5041_434B;
            session.roll_pool(backpack_seed, campaign_profile.level, 6, &[])
        } else {
            Vec::new()
        };
        let (rolled_gear, gear_notes) = ow_host::gear_visuals::roll_starter_gear_loadout(
            &cooked,
            ow_host::gear_visuals::DEFAULT_GEAR_SEED,
            campaign_profile.level,
        );
        Ok(Box::new(ParallelLoadoutPhase1 {
            play_loadout,
            starter_pistol_slot,
            gun,
            weapon_override,
            loadout_used_dlc_scope,
            log_lines,
            loot_weapon_pool,
            backpack_weapon_pool,
            rolled_gear,
            gear_notes,
        }))
    })();

    // Release `Startup.upk` RollData / Registry / PackageCache immediately while retaining only the warm
    // `WeaponEvaluator` for Phase 2 vendor weapon evaluation!
    let mut vendor_evaluator = session.into_evaluator();

    let phase1_ok = phase1_res.is_ok();
    let loot_pool_for_vendors = phase1_res
        .as_ref()
        .map(|p| p.loot_weapon_pool.clone())
        .unwrap_or_default();
    if phase1_tx.send(phase1_res).is_err() || !phase1_ok {
        return None;
    }

    let Ok(req) = phase2_rx.recv() else {
        return None;
    };
    let interact_started = Instant::now();
    let level_refs: Vec<&str> = req.level_names.iter().map(String::as_str).collect();
    let scoped_census = ow_host::loot::build_scoped_interactive_map_census(&cooked, &level_refs);
    let loot_vendors = match ow_mission::vendors::MapView::open_for_mode(
        &scoped_census,
        &install_root,
        &map,
        ParityMode::Off,
    ) {
        Ok(map_view) => {
            let treasure_containers = ow_host::loot::extract_treasure_points(&map_view);
            let vendors = ow_host::vendors::VendorsState::from_map_view_with_pools_and_context(
                &map_view,
                &cooked,
                i32::try_from(campaign_profile.level.max(1))
                    .unwrap_or(ow_host::vendors::DEFAULT_VENDOR_LEVEL),
                ow_host::loot::DEFAULT_LOOT_SEED as u32,
                loot_pool_for_vendors,
                Some(req.shared_store),
                vendor_evaluator.as_mut(),
            );
            drop(map_view);
            Ok((treasure_containers, vendors, interact_started.elapsed()))
        }
        Err(e) => Err(e.to_string()),
    };
    drop(scoped_census);
    drop(vendor_evaluator);

    let (wd2_registry, container_socket_poses, text_catalog) = if is_menu_map {
        (
            ow_host::interact::LootContainerRegistry::new(),
            ow_host::loot_meshes::ContainerSocketPoseTable::new(),
            ow_assets::localization::GameTextCatalog::default(),
        )
    } else {
        let reg = ow_host::interact::extract_map_loot_container_registry_from_packages(
            &cooked,
            &req.wd2_pkg_paths,
        );
        let socket_poses = ow_host::loot_meshes::load_container_socket_poses_for_cooked_dir(
            &cooked,
            &req.wd2_pkg_paths,
        );
        let loc = ow_assets::localization::GameTextCatalog::load_for_map(&cooked, &req.wd2_pkg_paths);
        (reg, socket_poses, loc)
    };
    Some(Box::new(ParallelVendorPhase2Out {
        loot_vendors,
        wd2_registry,
        container_socket_poses,
        text_catalog,
    }))
}

/// RAII guard for background startup workers in [`play_single_map`]: drops channels first so the
/// weapon/vendor worker unblocks from `phase2_rx.recv()` on any early error return, then joins any
/// unjoined worker handles cleanly without detaching threads (lane PERF-FAST-LOAD-RAM).
#[derive(Default)]
struct StartupWorkersGuard {
    phase1_rx: Option<std::sync::mpsc::Receiver<Result<Box<ParallelLoadoutPhase1>, String>>>,
    phase2_tx: Option<std::sync::mpsc::Sender<ParallelVendorPhase2Req>>,
    weapon_vendor_handle: Option<std::thread::JoinHandle<Option<Box<ParallelVendorPhase2Out>>>>,
    async_world_handle: Option<
        std::thread::JoinHandle<
            Result<(ow_host::play::world_sync::GameplayWorldLink, ow_host::world::LoadSummary), String>,
        >,
    >,
    ui_meta_handle: Option<std::thread::JoinHandle<Box<PreloadedUiAndMeta>>>,
}

impl Drop for StartupWorkersGuard {
    fn drop(&mut self) {
        // Drop channels first so `run_weapon_and_vendor_worker` never blocks waiting on Phase 2.
        self.phase1_rx = None;
        self.phase2_tx = None;
        if let Some(h) = self.weapon_vendor_handle.take() {
            let _ = h.join();
        }
        if let Some(h) = self.async_world_handle.take() {
            let _ = h.join();
        }
        if let Some(h) = self.ui_meta_handle.take() {
            let _ = h.join();
        }
    }
}

/// Sendable inputs for preparing one windowed `--play` map on either the background loading thread
/// (interactive runs) or synchronously on the main thread (scripted / `--screenshot` runs).
struct WindowedPlayLoadReq {
    install: ow_host::Install,
    map: String,
    map_file: Option<PathBuf>,
    map_upk_path: Option<PathBuf>,
    is_menu_map: bool,
    fast_menu_mode: bool,
    is_sanctuary_map: bool,
    roll_guns: Vec<String>,
    parsed_weapon_spec: Option<ow_items::data::WeaponSpec>,
    on_world: bool,
    ui_movies: Vec<ow_ui::movie::MovieDescriptor>,
    window: PlayWindow,
    save_slot: Option<u32>,
    front_end: bool,
    carryover_save: Option<ow_save::model::PlayerSaveGame>,
    scripted: bool,
}

/// 100% `Send + 'static` payload produced by [`prepare_windowed_play_map`] and handed off to
/// [`assemble_windowed_play_session`] on the main thread so `!Send` `Rc`/audio handles construct in
/// `< 5 ms` without blocking the animated loading screen (lane UX-ANIMATED-LOADING-SCREEN;
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
struct PreparedWindowedPlayMap {
    install: ow_host::Install,
    map: String,
    map_upk_path: Option<PathBuf>,
    campaign_profile: ow_host::loadout::CampaignStartProfile,
    fast_menu_mode: bool,
    front_end: bool,
    save_slot: Option<u32>,
    carryover_save: Option<ow_save::model::PlayerSaveGame>,
    saved_summary: Option<String>,
    menu_stage: Option<ow_host::pause_movie::MenuStageLayout>,
    mover: ow_host::movement::mover::Mover,
    collision_world: ow_host::movement::collide::CollisionWorld,
    labels: Vec<String>,
    play_loadout: Option<ow_host::loadout::PlayLoadout>,
    starter_pistol_slot: Option<ow_host::loadout::LoadoutSlot>,
    gun: ow_host::weapon::Gun,
    fast_travel_stations: ow_host::fast_travel_station::FastTravelStationsState,
    gameplay_link: Option<ow_host::play::world_sync::GameplayWorldLink>,
    pending_gameplay_rx: Option<
        std::sync::mpsc::Receiver<
            Result<(ow_host::play::world_sync::GameplayWorldLink, ow_host::world::LoadSummary), String>,
        >,
    >,
    package_store: ow_package::store::PackageStore,
    scene: Scene,
    library: MaterialLibrary,
    lighting: Lighting,
    day_night_runtime: Option<(
        Box<ow_host::lighting::SceneLights>,
        ow_host::daynight::DayNightCycle,
        f32,
    )>,
    post_process: Option<ow_host::lighting::PostProcessSettings>,
    post_process_lut: Option<ow_assets::texture::TextureAsset>,
    bounded_pp_lights: Option<Box<ow_host::lighting::SceneLights>>,
    baked: SceneLighting,
    terrain_meshes: Vec<ow_assets::terrain::TerrainMesh>,
    bsp_batches: Vec<ow_assets::bsp::BspSurfaceBatch>,
    bsp_materials: std::collections::BTreeMap<String, ow_host::material::BspMaterialPaths>,
    dynamic_lights: Vec<ow_host::lighting::DynamicLight>,
    arms: Option<ow_host::anim::arms::ArmsLayer>,
    has_dlc_roots: bool,
    dlc_packages: Option<ow_package::store::PackageStore>,
    dlc_weapon_failed: bool,
    weapon_visuals: Option<ow_host::viewmodel::LoadoutVisuals>,
    prewarmed_starter_pistol_visual: Option<ow_host::viewmodel::WeaponVisualSlot>,
    pawns: Option<ow_host::anim::pawns::PawnLayer>,
    doors: ow_host::doors::DoorsState,
    ambient_vfx: ow_host::ambient_vfx::AmbientVfxState,
    cooked_particle_systems: Vec<(ow_assets::particle::ParticleSystemTemplate, [f32; 3])>,
    loot_state: ow_host::loot::LootWorldState,
    vendors_state: ow_host::vendors::VendorsState,
    plan: DrawPlan,
    pillar_textures: ow_core::DetMap<String, ow_assets::texture::TextureAsset>,
    skeletal_prop_textures: ow_core::DetMap<String, ow_assets::texture::TextureAsset>,
    vendor_textures: ow_core::DetMap<String, ow_assets::texture::TextureAsset>,
    ft_textures: ow_core::DetMap<String, ow_assets::texture::TextureAsset>,
    predecoded_gpu_textures: ow_core::DetMap<String, ow_assets::texture::GpuTexture>,
    ui_movies: Vec<ow_ui::movie::MovieDescriptor>,
    pre_ui_swfs: Option<PreloadedUiSwfs>,
    fast_menu_pause_bundle: Option<Result<(ow_assets::swf_movie::PauseMenuSwfBundle, Duration), String>>,
    inventory_state: ow_host::inventory::InventoryState,
    sanctuary_slice_wiring: Option<(
        ow_host::sanctuary_slice::SanctuaryFireMissionState,
        ow_host::down::HostPlayDownRuntime,
    )>,
    extracted_challenges: Vec<ow_assets::challenges::ExtractedChallengeDef>,
    prehydrated_campaign_missions: Option<ow_host::sanctuary_slice::CampaignMissionRunner>,
    world_encounters: Option<ow_host::ai::WorldEncounterDirector>,
    travel_destinations: Vec<ow_host::fast_travel_station::InstalledTravelDestination>,
    loot_containers: ow_host::interact::LootContainerRegistry,
    container_socket_poses: ow_host::loot_meshes::ContainerSocketPoseTable,
    story_cast_handle: Option<ow_host::story_actors::StoryCastLoadHandle>,
    loot_container_meshes_handle: Option<ow_host::loot_meshes::LootContainerMeshLoadHandle>,
    static_pickup_catalog_handle: Option<ow_host::loot_meshes::StaticPickupCatalogLoadHandle>,
    text_catalog: Option<ow_assets::localization::GameTextCatalog>,
    cabinet_door_slots: Vec<ow_host::play::CabinetDoorSlot>,
    generic_button_slots: Vec<ow_host::doors::GenericButtonSlot>,
    story_portals: ow_host::fast_travel_station::LevelTravelPortalSet,
    cooked_ch1_anchors: Option<ow_host::early_campaign::CookedChapter1Anchors>,
    cooked_eye_rip_matinee: Option<ow_host::early_campaign::CookedEyeRipMatinee>,
    cooked_ch2_anchors: Option<ow_host::early_campaign::CookedChapter2Anchors>,
    cooked_ch3_anchors: Option<ow_host::early_campaign::CookedChapter3Anchors>,
    cooked_sanctuary_anchors: Option<ow_host::early_campaign::CookedSanctuaryAnchors>,
    scripted: bool,
}

const _: fn() = || {
    fn assert_send_static<T: Send + 'static>() {}
    assert_send_static::<WindowedPlayLoadReq>();
    assert_send_static::<PreparedWindowedPlayMap>();
};

/// Runs one map session (`--play` or headless `--play-script`) and returns its exit code, final
/// exported `PlayerSaveGame`, and any pending cross-map [`MapTransitionRequest`].
struct ActivePersistentSessionHandles {
    stats: Rc<RefCell<ow_host::play::PlayStats>>,
    draw: Rc<RefCell<ow_host::play::PlayDrawReport>>,
    action_bridge: ow_host::play::ActionBridge,
    attached: Rc<Cell<bool>>,
    is_menu_map: bool,
    pre_menumap_save: Option<ow_save::model::PlayerSaveGame>,
}

fn print_windowed_play_session_summary(
    draw: &ow_host::play::PlayDrawReport,
    stats: &ow_host::play::PlayStats,
) {
    let u = draw.draw.upload;
    println!(
        "upload in {} ms, {} instanced draws per frame; {} textures, {} failed; {} lighting slots ({} with a lighting \
         texture that failed), {} per-vertex light bytes",
        millis(draw.draw.upload_time),
        draw.draw.draw_calls,
        u.textures,
        u.textures_failed,
        u.lightings,
        u.lighting_failed,
        u.vertex_light_bytes
    );
    if let (Some(median), Some(p95), Some(max)) = (
        draw.draw.quantile(0.5),
        draw.draw.quantile(0.95),
        draw.draw.quantile(1.0),
    ) {
        println!(
            "frame time over {} intervals (nearest rank): median {} ms, p95 {} ms, max {} ms",
            draw.draw.intervals.len(),
            millis(median),
            millis(p95),
            millis(max)
        );
    }
    print!("{}", ow_host::play::stats_text(stats));
}

fn persist_save_slot_if_present(
    save_slot: Option<u32>,
    exported_save: Option<&ow_save::model::PlayerSaveGame>,
) {
    if let Some(slot) = save_slot
        && let Some(save) = exported_save
    {
        let path = host_save_slot_path(slot);
        match ow_save::model::write_host_session_file(&path, save) {
            Ok(()) => println!(
                "save: wrote slot {slot} to {} (Lv {}, ${}, {} Eridium, map {})",
                path.display(),
                save.character.level,
                save.wallet.money,
                save.wallet.eridium,
                save.world.last_map_name,
            ),
            Err(e) => eprintln!(
                "ow-host: failed to write save slot {slot} ({}): {e}",
                path.display()
            ),
        }
    }
}

/// Runs interactive windowed `--play` inside a **single persistent OS window and wgpu device**
/// across every map transition (`Menumap` -> `Glacial_P` -> `SouthernShelf_P` -> `Ice_P` ->
/// `Sanctuary_P` -> `Menumap`, Fast Travel, and Save & Quit), keeping exact window size, position,
/// maximized state, and borderless fullscreen (`F11` / `Alt+Enter`) with zero child processes or
/// ghost windows (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host presentation).
#[allow(clippy::too_many_arguments)]
fn run_persistent_windowed_play(
    game: &Path,
    initial_map: &str,
    weapon: Option<&Path>,
    roll_guns: &[String],
    on_world: bool,
    ui_swfs: &[PathBuf],
    window: PlayWindow,
    save_slot: Option<u32>,
    initial_front_end: bool,
    initial_carryover: Option<ow_save::model::PlayerSaveGame>,
) -> ExitCode {
    use ow_host::app::{self, PendingLoadingSession, RunOptions};
    use ow_host::loading_screen::LoadingProgress;
    use ow_host::movement::sanctuary;
    use ow_host::play::ui_layer::load_movie_descriptor;
    use ow_host::play::{ActionBridge, PlayDrawReport, PlayStats, PlayWorld};

    let install = match ow_host::find_install(game) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("ow-host: {e}");
            return ExitCode::from(1);
        }
    };
    println!("Borderlands 2 install found: {}", install.cooked.display());

    let parsed_weapon_spec = match weapon {
        Some(path) => match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|t| ow_host::weapon::parse_spec(&t))
        {
            Ok(spec) => Some(spec),
            Err(e) => {
                eprintln!("ow-host: the weapon file {}: {e}", path.display());
                return ExitCode::from(2);
            }
        },
        None => None,
    };
    let mut ui_movies = Vec::with_capacity(ui_swfs.len());
    for swf_path in ui_swfs {
        match load_movie_descriptor(swf_path) {
            Ok(desc) => ui_movies.push(desc),
            Err(e) => {
                eprintln!("ow-host: {e}");
                return ExitCode::from(2);
            }
        }
    }

    let active_handles: Rc<RefCell<Option<ActivePersistentSessionHandles>>> =
        Rc::new(RefCell::new(None));
    #[derive(Clone)]
    struct PersistentMapSpawner {
        install: ow_host::Install,
        window: PlayWindow,
        parsed_weapon_spec: Option<ow_items::data::WeaponSpec>,
        ui_movies: Vec<ow_ui::movie::MovieDescriptor>,
        has_weapon_arg: bool,
        roll_guns_owned: Vec<String>,
        on_world: bool,
        save_slot: Option<u32>,
        active_handles: Rc<RefCell<Option<ActivePersistentSessionHandles>>>,
        hop_count: Rc<Cell<usize>>,
    }

    impl PersistentMapSpawner {
        fn spawn(
            &self,
            target_map: &str,
            front_end: bool,
            carryover: Option<ow_save::model::PlayerSaveGame>,
            is_new_game_opening: bool,
            cancel_restore_save: Option<ow_save::model::PlayerSaveGame>,
            hop_index: usize,
        ) -> Result<PendingLoadingSession<PlayWorld>, String> {
            let (map, map_file) = sanctuary::resolve_map(&self.install.cooked, target_map)
                .map_err(|e| format!("{e}"))?;
            let is_menu_map = ow_host::pause_movie::is_front_end_menu_map(&map);
            let fast_menu_mode = should_use_fast_menumap_startup(
                true,
                is_menu_map,
                front_end,
                self.has_weapon_arg.then_some(Path::new("")),
                &self.roll_guns_owned,
            );
            let map_upk_path = map_file.clone().or_else(|| {
                ow_core::install::resolve(&self.install.cooked, &format!("{map}.upk"))
                    .ok()
                    .flatten()
            });
            let is_sanctuary_map =
                map.eq_ignore_ascii_case("Sanctuary_P") || map.eq_ignore_ascii_case("SanctuaryAir_P");

            let mut window_for_hop = self.window.clone();
            if hop_index > 0 {
                window_for_hop.camera = None;
            }
            let pre_menumap_save_for_handle = if is_menu_map {
                carryover.clone()
            } else {
                None
            };
            let req = WindowedPlayLoadReq {
                install: self.install.clone(),
                map: map.clone(),
                map_file,
                map_upk_path,
                is_menu_map,
                fast_menu_mode,
                is_sanctuary_map,
                roll_guns: self.roll_guns_owned.clone(),
                parsed_weapon_spec: self.parsed_weapon_spec.clone(),
                on_world: self.on_world,
                ui_movies: self.ui_movies.clone(),
                window: window_for_hop.clone(),
                save_slot: self.save_slot,
                front_end,
                carryover_save: carryover,
                scripted: false,
            };

            let progress = LoadingProgress::new(
                friendly_map_title(&map),
                loading_screen_subtitle(is_menu_map, front_end, hop_index),
            );
            let _ = progress.load_bl2_assets(&self.install.root, &map);
            progress.set_stage(0.05, "Loading level geometry...");
            let progress_for_hook = progress.clone();
            let hook_install_root = self.install.root.clone();
            let hook_map_name = map.clone();
            let play_mega_intro_for_hop = is_new_game_opening && !self.window.skip_intro;
            let want_char_select_for_hop =
                should_run_char_select_stage(is_new_game_opening, self.window.skip_intro, false, false);
            let skip_intro_for_hop =
                self.window.skip_intro || (hop_index > 0 && !play_mega_intro_for_hop);
            let want_frontend_legal_for_hop =
                front_end && is_menu_map && hop_index == 0 && !self.window.skip_intro;

            let stats = Rc::new(RefCell::new(PlayStats::default()));
            let draw = Rc::new(RefCell::new(PlayDrawReport::default()));
            let action_bridge = ActionBridge::default();
            let attached = Rc::new(Cell::new(false));
            let confirmed_character: Arc<Mutex<Option<ConfirmedCharacterSelection>>> =
                Arc::new(Mutex::new(None));
            let confirmed_for_build = Arc::clone(&confirmed_character);
            let save_slot = self.save_slot;
            *self.active_handles.borrow_mut() = Some(ActivePersistentSessionHandles {
                stats: Rc::clone(&stats),
                draw: Rc::clone(&draw),
                action_bridge: action_bridge.clone(),
                attached: Rc::clone(&attached),
                is_menu_map,
                pre_menumap_save: pre_menumap_save_for_handle,
            });

            let window_for_build = window_for_hop;
            let mut pending = app::spawn_loading_session(
                progress,
                move |prog| prepare_windowed_play_map(req, Some(&prog)).map_err(|(_, msg)| msg),
                move |mut prepared| {
                    if let Ok(mut guard) = confirmed_for_build.lock()
                        && let Some(sel) = guard.take()
                    {
                        println!(
                            "char_select: confirmed {:?} {:?} (head={}, skin={}) -> spawning into Glacial_P",
                            sel.class, sel.player_name, sel.head_name, sel.skin_name
                        );
                        let save = prepared
                            .carryover_save
                            .get_or_insert_with(|| ow_save::model::PlayerSaveGame::new(save_slot.unwrap_or(1)));
                        apply_confirmed_character_to_save(save, &sel);
                    }
                    attached.set(true);
                    Ok(assemble_windowed_play_session(
                        prepared,
                        &window_for_build,
                        None,
                        stats,
                        draw,
                        action_bridge,
                    ))
                },
            )?;
            pending = pending.with_startup_intro(Box::new(Bl2IntroAndLoadingHook::new(
                hook_install_root,
                hook_map_name,
                progress_for_hook,
                skip_intro_for_hop,
                want_frontend_legal_for_hop,
                play_mega_intro_for_hop,
                want_char_select_for_hop,
                Some(confirmed_character),
            )));
            if want_char_select_for_hop {
                let cancel_spawner = self.clone();
                pending = pending.with_on_cancel(move || {
                    println!(
                        "char_select: cancelled via Esc -> returning cleanly to Menumap (save preserved)"
                    );
                    let next_hop = cancel_spawner.hop_count.get().saturating_add(1);
                    cancel_spawner.hop_count.set(next_hop);
                    let next = cancel_spawner.spawn(
                        "Menumap",
                        true,
                        cancel_restore_save,
                        false,
                        None,
                        next_hop,
                    )?;
                    Ok(Some(next))
                });
            }
            Ok(pending)
        }
    }

    let hop_count = Rc::new(Cell::new(0usize));
    let spawner = PersistentMapSpawner {
        install: install.clone(),
        window: window.clone(),
        parsed_weapon_spec,
        ui_movies,
        has_weapon_arg: weapon.is_some(),
        roll_guns_owned: roll_guns.to_vec(),
        on_world,
        save_slot,
        active_handles: Rc::clone(&active_handles),
        hop_count: Rc::clone(&hop_count),
    };

    let initial_session = match spawner.spawn(
        initial_map,
        initial_front_end,
        initial_carryover,
        false,
        None,
        0,
    ) {
        Ok(session) => session,
        Err(e) => {
            eprintln!("ow-host: {e}");
            return ExitCode::from(1);
        }
    };

    let options = RunOptions { frames: None, vsync: window.vsync, time_limit: None };
    let handles_for_transition = Rc::clone(&active_handles);
    let skip_intro_for_transition = window.skip_intro;

    let run_result = app::run_play_persistent(
        options,
        window.size,
        initial_session,
        move |finished_sim| {
            let handles = handles_for_transition.borrow_mut().take();
            let outgoing_front_end = handles
                .as_ref()
                .filter(|h| h.is_menu_map)
                .map(|_| finished_sim.front_end_menu().clone());
            // Drop the outgoing simulation explicitly before loading the next map so transient
            // world/collision memory never overlaps across a map transition.
            drop(finished_sim);
            let Some(handles) = handles else {
                return Ok(None);
            };
            if handles.attached.get() {
                print_windowed_play_session_summary(&handles.draw.borrow(), &handles.stats.borrow());
            }
            let exported_save = handles.action_bridge.take_session_save();
            let req = handles.action_bridge.take_map_transition();

            let is_new_game_opening = req.as_ref().is_some_and(|r| {
                !r.is_same_map
                    && is_fresh_new_game_opening_transition(
                        handles.is_menu_map,
                        &r.target_map_name,
                        exported_save.as_ref(),
                        handles.pre_menumap_save.as_ref(),
                        outgoing_front_end.as_ref(),
                    )
            });
            let entering_char_select = should_run_char_select_stage(
                is_new_game_opening,
                skip_intro_for_transition,
                false,
                false,
            );
            // When leaving `Menumap` to enter `CharacterSelectStage` on New Game, defer writing
            // `save_slot` on disk until gameplay saves so pressing `Esc` in character select never
            // overwrites the player's existing save slot.
            if !entering_char_select {
                persist_save_slot_if_present(save_slot, exported_save.as_ref());
            }

            let Some(req) = req else {
                return Ok(None);
            };
            if req.is_same_map {
                return Ok(None);
            }
            let next_hop = spawner.hop_count.get().saturating_add(1);
            spawner.hop_count.set(next_hop);
            if next_hop > MAX_MAP_TRANSITIONS {
                eprintln!(
                    "ow-host: reached cross-map transition limit ({MAX_MAP_TRANSITIONS}); stopping cleanly"
                );
                return Ok(None);
            }
            let next_front_end =
                ow_host::pause_movie::is_front_end_menu_map(&req.target_map_name);
            let transition_kind = if next_front_end { "front-end" } else { "fast travel" };
            println!(
                "{transition_kind}: transitioning to {} ({}) -> {} (single window)",
                req.target_display_name,
                req.target_map_name,
                req.target_upk_path.display(),
            );
            let next = spawner.spawn(
                &req.target_map_name,
                next_front_end,
                exported_save,
                is_new_game_opening,
                handles.pre_menumap_save,
                next_hop,
            )?;
            Ok(Some(next))
        },
    );

    if let Some(handles) = active_handles.borrow_mut().take() {
        if handles.attached.get() {
            print_windowed_play_session_summary(&handles.draw.borrow(), &handles.stats.borrow());
        }
        let exported_save = handles.action_bridge.take_session_save();
        persist_save_slot_if_present(save_slot, exported_save.as_ref());
    }

    match run_result {
        Ok(report) => print_run(&report, options),
        Err(e) => {
            eprintln!("ow-host: {e}");
            ExitCode::from(1)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn play_single_map(
    game: &Path,
    map: &str,
    script: Option<&Path>,
    weapon: Option<&Path>,
    roll_guns: &[String],
    on_world: bool,
    ui_swfs: &[PathBuf],
    window: Option<PlayWindow>,
    save_slot: Option<u32>,
    front_end: bool,
    carryover_save: Option<&ow_save::model::PlayerSaveGame>,
) -> PlaySessionOutcome {
    use ow_host::movement::sanctuary;
    use ow_host::play::script::parse_play_script;
    use ow_host::play::ui_layer::load_movie_descriptor;
    use ow_host::play::{self, ActionBridge, PlayDrawReport, PlayStats};
    let Ok(install) = ow_host::find_install(game) else {
        return PlaySessionOutcome::exit(ExitCode::from(1));
    };
    let script = match script {
        Some(path) => match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| parse_play_script(&text))
        {
            Ok(script) => Some(script),
            Err(e) => {
                eprintln!("ow-host: the play script {}: {e}", path.display());
                return PlaySessionOutcome::exit(ExitCode::from(2));
            }
        },
        None => None,
    };
    let parsed_weapon_spec = match weapon {
        Some(path) => match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|t| ow_host::weapon::parse_spec(&t))
        {
            Ok(spec) => Some(spec),
            Err(e) => {
                eprintln!("ow-host: the weapon file {}: {e}", path.display());
                return PlaySessionOutcome::exit(ExitCode::from(2));
            }
        },
        None => None,
    };
    let mut ui_movies = Vec::with_capacity(ui_swfs.len());
    for swf_path in ui_swfs {
        match load_movie_descriptor(swf_path) {
            Ok(desc) => ui_movies.push(desc),
            Err(e) => {
                eprintln!("ow-host: {e}");
                return PlaySessionOutcome::exit(ExitCode::from(2));
            }
        }
    }
    let (map, map_file) = match sanctuary::resolve_map(&install.cooked, map) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("ow-host: {e}");
            return PlaySessionOutcome::exit(ExitCode::from(1));
        }
    };
    let is_menu_map = ow_host::pause_movie::is_front_end_menu_map(&map);
    let fast_menu_mode =
        should_use_fast_menumap_startup(window.is_some(), is_menu_map, front_end, weapon, roll_guns);
    let map_upk_path = map_file.clone().or_else(|| {
        ow_core::install::resolve(&install.cooked, &format!("{map}.upk"))
            .ok()
            .flatten()
    });
    let is_sanctuary_map =
        map.eq_ignore_ascii_case("Sanctuary_P") || map.eq_ignore_ascii_case("SanctuaryAir_P");

    let Some(window) = window else {
        return play_single_map_headless(
            &install,
            &map,
            map_file.as_deref(),
            map_upk_path.as_deref(),
            is_menu_map,
            front_end,
            script,
            parsed_weapon_spec.as_ref(),
            roll_guns,
            on_world,
            ui_movies,
        );
    };

    let scripted = script.is_some();
    let use_animated_loading = should_use_animated_loading_screen(Some(&window), scripted);
    let req = WindowedPlayLoadReq {
        install,
        map: map.clone(),
        map_file,
        map_upk_path,
        is_menu_map,
        fast_menu_mode,
        is_sanctuary_map,
        roll_guns: roll_guns.to_vec(),
        parsed_weapon_spec,
        on_world,
        ui_movies,
        window: window.clone(),
        save_slot,
        front_end,
        carryover_save: carryover_save.cloned(),
        scripted,
    };

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let draw = Rc::new(RefCell::new(PlayDrawReport::default()));
    let action_bridge = ActionBridge::default();
    let session_attached = Rc::new(Cell::new(false));
    let options = RunOptions { frames: None, vsync: window.vsync, time_limit: None };

    let code = if use_animated_loading {
        let env_depth = std::env::var(TRANSITION_DEPTH_ENV)
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        let progress = LoadingProgress::new(
            friendly_map_title(&map),
            loading_screen_subtitle(is_menu_map, front_end, env_depth),
        );
        let _ = progress.load_bl2_assets(&req.install.root, &map);
        progress.set_stage(0.05, "Loading level geometry...");
        let progress_for_hook = progress.clone();
        let hook_install_root = req.install.root.clone();
        let hook_map_name = map.clone();
        let skip_intro_for_run = window.skip_intro || env_depth > 0;
        let window_for_build = window.clone();
        let stats_for_build = Rc::clone(&stats);
        let draw_for_build = Rc::clone(&draw);
        let bridge_for_build = action_bridge.clone();
        let attached_for_build = Rc::clone(&session_attached);
        let pending = app::spawn_loading_session(
            progress,
            move |prog| prepare_windowed_play_map(req, Some(&prog)).map_err(|(_, msg)| msg),
            move |prepared| {
                attached_for_build.set(true);
                Ok(assemble_windowed_play_session(
                    prepared,
                    &window_for_build,
                    None,
                    stats_for_build,
                    draw_for_build,
                    bridge_for_build,
                ))
            },
        )
        .map(|session| {
            session.with_startup_intro(Box::new(Bl2IntroAndLoadingHook::new(
                hook_install_root,
                hook_map_name,
                progress_for_hook,
                skip_intro_for_run,
                front_end && is_menu_map && !skip_intro_for_run,
                false,
                false,
                None,
            )))
        });
        match pending.and_then(|session| {
            app::run_play_persistent(options, window.size, session, |_sim| Ok(None))
        }) {
            Ok(report) => print_run(&report, options),
            Err(e) => {
                eprintln!("ow-host: {e}");
                ExitCode::from(1)
            }
        }
    } else {
        let prepared = match prepare_windowed_play_map(req, None) {
            Ok(prepared) => prepared,
            Err((code, msg)) => {
                if !msg.is_empty() {
                    eprintln!("{msg}");
                }
                return PlaySessionOutcome::exit(code);
            }
        };
        session_attached.set(true);
        let (sim, drawer, input) = assemble_windowed_play_session(
            prepared,
            &window,
            script,
            Rc::clone(&stats),
            Rc::clone(&draw),
            action_bridge.clone(),
        );
        match app::run_play_with_adapter(options, sim, drawer, input) {
            Ok(report) => print_run(&report, options),
            Err(e) => {
                eprintln!("ow-host: {e}");
                ExitCode::from(1)
            }
        }
    };

    if !session_attached.get() {
        return PlaySessionOutcome::exit(code);
    }

    let d = draw.borrow();
    let u = d.draw.upload;
    println!(
        "upload in {} ms, {} instanced draws per frame; {} textures, {} failed; {} lighting slots ({} with a lighting \
         texture that failed), {} per-vertex light bytes",
        millis(d.draw.upload_time),
        d.draw.draw_calls,
        u.textures,
        u.textures_failed,
        u.lightings,
        u.lighting_failed,
        u.vertex_light_bytes
    );
    if let (Some(median), Some(p95), Some(max)) = (d.draw.quantile(0.5), d.draw.quantile(0.95), d.draw.quantile(1.0)) {
        println!(
            "frame time over {} intervals (nearest rank): median {} ms, p95 {} ms, max {} ms",
            d.draw.intervals.len(),
            millis(median),
            millis(p95),
            millis(max)
        );
    }
    if d.first_inventory_open_ms.is_some() || d.inventory_prewarm_done_frame.is_some() {
        let prewarm_str = d
            .inventory_prewarm_done_frame
            .map_or_else(|| "pending".to_string(), |f| format!("done@frame {f}"));
        let first_open_str = d
            .first_inventory_open_ms
            .map_or_else(|| "n/a".to_string(), |ms| format!("{} ms", ow_core::fmt::fmt_f(ms, 2)));
        let steady_str = if d.inventory_open_intervals.is_empty() {
            "n/a".to_string()
        } else {
            let mut sorted = d.inventory_open_intervals.clone();
            sorted.sort();
            let med = sorted[sorted.len() / 2];
            let p95 = sorted[((sorted.len() * 95) / 100).min(sorted.len() - 1)];
            let fps = if med.as_secs_f64() > 0.0 {
                1.0 / med.as_secs_f64()
            } else {
                0.0
            };
            format!(
                "median {} ms ({} FPS), p95 {} ms over {} frames",
                millis(med),
                ow_core::fmt::fmt_f(fps, 1),
                millis(p95),
                sorted.len()
            )
        };
        println!(
            "inventory perf: prewarm={prewarm_str}, first_open={first_open_str}, steady_open={steady_str}"
        );
    }
    let mut failed = false;
    for (what, shot) in [("start", &d.start_shot), ("end", &d.end_shot)] {
        match (shot, &window.screenshot) {
            (Some(Ok(path)), _) => println!("screenshot {what}: {}", path.display()),
            (Some(Err(e)), _) => {
                eprintln!("ow-host: the {what} screenshot failed: {e}");
                failed = true;
            }
            (None, Some(_)) if what == "start" || scripted => {
                eprintln!("ow-host: no {what} screenshot was taken");
                failed = true;
            }
            _ => {}
        }
    }
    let s = stats.borrow();
    print!("{}", play::stats_text(&s));
    // A scripted run passes only when its script ran to the end.
    if scripted && !s.finished {
        eprintln!("ow-host: the play script did not finish");
        failed = true;
    }
    let exported_save = action_bridge.take_session_save();
    let next_transition = action_bridge.take_map_transition();
    PlaySessionOutcome {
        exit_code: if failed { ExitCode::from(1) } else { code },
        exported_save,
        next_transition,
    }
}

/// Runs headless `--play-script` (no window), preserving exact deterministic behaviour.
#[allow(clippy::too_many_arguments)]
fn play_single_map_headless(
    install: &ow_host::Install,
    map: &str,
    map_file: Option<&Path>,
    map_upk_path: Option<&Path>,
    is_menu_map: bool,
    front_end: bool,
    script: Option<ow_host::play::script::PlayScript>,
    parsed_weapon_spec: Option<&ow_items::data::WeaponSpec>,
    roll_guns: &[String],
    on_world: bool,
    ui_movies: Vec<ow_ui::movie::MovieDescriptor>,
) -> PlaySessionOutcome {
    use ow_host::movement::sanctuary;
    use ow_host::play::ui_layer::HeadlessUiHost;
    use ow_host::play::world_sync::{
        GameplayBuilder, GameplayStep, GameplayWorldLink, build_installed_gameplay_with_hydration,
    };
    use ow_host::play;

    let Some(script) = script else {
        return PlaySessionOutcome::exit(ExitCode::from(2));
    };
    let loaded = match sanctuary::load_for_play_at(&install.cooked, map, map_file) {
        Ok(loaded) => loaded,
        Err(e) => {
            eprintln!("ow-host: loading {map}: {e}");
            return PlaySessionOutcome::exit(ExitCode::from(1));
        }
    };
    print!("{}", loaded.text);
    let menu_stage = if is_menu_map || front_end {
        let map_pkg = map_upk_path
            .and_then(|path| ow_package::package::Package::load(path).ok());
        let stage = map_pkg
            .as_deref()
            .and_then(ow_host::pause_movie::extract_menu_stage_from_package);
        drop(map_pkg);
        stage
    } else {
        None
    };
    if let Some(ref stage) = menu_stage {
        println!(
            "front-end stage (WE-INT): {} camera={} ({} stand-in(s), primary={})",
            map,
            stage.camera.name,
            stage.stand_ins.len(),
            stage.primary_stand_in.name,
        );
    }
    let mut spawn_text = String::new();
    let mut mover = if is_menu_map {
        match (
            sanctuary::spawn(&loaded.scene, &loaded.collision.world, &mut spawn_text),
            menu_stage.as_ref(),
        ) {
            (Ok(mover), Some(stage)) => {
                let podium = stage.primary_podium_feet_location();
                let dx = mover.location[0] - podium[0];
                let dy = mover.location[1] - podium[1];
                let dz = mover.location[2] - podium[2];
                let dist_sq = dx * dx + dy * dy + dz * dz;
                if !dist_sq.is_finite() || dist_sq > 1000.0 * 1000.0 {
                    let mut view = stage.primary_stand_in.rotation;
                    view.pitch = 0;
                    view.roll = 0;
                    let mut m = ow_host::movement::mover::Mover::spawn(
                        ow_host::movement::mover::MovementParams::maya(),
                        podium,
                        view,
                    );
                    let _ = m.lift_out_of_solid(&loaded.collision.world);
                    spawn_text = format!(
                        "spawn: Menumap primary stand-in {} at ({}, {}, {}) yaw {}\n",
                        stage.primary_stand_in.name,
                        ow_core::fmt::fmt_f(podium[0], 1),
                        ow_core::fmt::fmt_f(podium[1], 1),
                        ow_core::fmt::fmt_f(podium[2], 1),
                        view.yaw,
                    );
                    m
                } else {
                    mover
                }
            }
            (Err(_), Some(stage)) => {
                let podium = stage.primary_podium_feet_location();
                let mut view = stage.primary_stand_in.rotation;
                view.pitch = 0;
                view.roll = 0;
                let mut m = ow_host::movement::mover::Mover::spawn(
                    ow_host::movement::mover::MovementParams::maya(),
                    podium,
                    view,
                );
                let _ = m.lift_out_of_solid(&loaded.collision.world);
                spawn_text = format!(
                    "spawn: Menumap primary stand-in {} at ({}, {}, {}) yaw {} (no PlayerStart)\n",
                    stage.primary_stand_in.name,
                    ow_core::fmt::fmt_f(podium[0], 1),
                    ow_core::fmt::fmt_f(podium[1], 1),
                    ow_core::fmt::fmt_f(podium[2], 1),
                    view.yaw,
                );
                m
            }
            (Ok(mover), None) => mover,
            (Err(e), None) => {
                eprintln!("ow-host: {e}");
                return PlaySessionOutcome::exit(ExitCode::from(1));
            }
        }
    } else {
        match sanctuary::spawn(&loaded.scene, &loaded.collision.world, &mut spawn_text) {
            Ok(mover) => mover,
            Err(e) => {
                eprintln!("ow-host: {e}");
                return PlaySessionOutcome::exit(ExitCode::from(1));
            }
        }
    };
    print!("{spawn_text}");

    let (play_loadout, gun, weapon_override) = if !roll_guns.is_empty() {
        let roll_started = Instant::now();
        let mut slots: Vec<ow_host::loadout::LoadoutSlot> =
            Vec::with_capacity(ow_host::loadout::MAX_LOADOUT_SLOTS);
        let mut weapon_override_applied = false;
        if let Some(spec) = parsed_weapon_spec {
            let mut single_cfg = ow_host::loadout::LoadoutConfig::default();
            single_cfg.max_slots = 1;
            let (override_lo, notes) = ow_host::loadout::roll_starter_loadout_with_report(
                &install.cooked,
                &single_cfg,
                Some(spec),
            );
            let override_failed = notes.iter().any(|n| n.contains("weapon override"));
            let matched_slot = if override_failed {
                None
            } else {
                override_lo.slots.into_iter().next().filter(|first| {
                    first
                        .weapon_type_path
                        .as_deref()
                        .is_some_and(|wt| wt.eq_ignore_ascii_case(&spec.definition))
                })
            };
            if let Some(first) = matched_slot {
                slots.push(first);
                weapon_override_applied = true;
            } else {
                match ow_host::weapon::evaluate(&install.cooked, spec) {
                    Ok(stats) => {
                        let fam = ow_host::loadout::WeaponFamily::infer_from_path(&spec.definition);
                        let mfr = spec.manufacturer.clone().unwrap_or_else(|| "Unknown".to_string());
                        let mut slot = ow_host::loadout::LoadoutSlot::new(
                            spec.definition.clone(),
                            mfr,
                            fam,
                            "Common",
                            u32::try_from(spec.level.clamp(1, 80)).unwrap_or(1),
                            stats,
                            ow_host::loadout::GestaltParts::default(),
                        );
                        slot.balance_path = spec.balance.clone();
                        slot.weapon_type_path = Some(spec.definition.clone());
                        slots.push(slot);
                        weapon_override_applied = true;
                    }
                    Err(e) => {
                        eprintln!("ow-host: the weapon {}: {e}", spec.definition);
                        return PlaySessionOutcome::exit(ExitCode::from(1));
                    }
                }
            }
        }
        let mut used_dlc_scope = false;
        for (idx, query) in roll_guns.iter().enumerate() {
            if slots.len() >= ow_host::loadout::MAX_LOADOUT_SLOTS {
                println!(
                    "loadout: ignoring extra --roll-gun {query:?} ({}-slot cap reached)",
                    ow_host::loadout::MAX_LOADOUT_SLOTS
                );
                break;
            }
            let seed = ow_host::loadout::DEFAULT_LOADOUT_SEED
                ^ ((idx as u64).wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let rolled_slot = match ow_host::loadout::roll_weapon_balance(
                &install.cooked,
                ow_host::loadout::WeaponRegistryScope::BaseStartupOnly,
                query,
                ow_host::loadout::DEFAULT_LOADOUT_LEVEL,
                seed,
            ) {
                Ok(slot) => slot,
                Err(base_err)
                    if base_err.contains("no weapon balance matched")
                        || base_err.contains("no weapon balances discovered") =>
                {
                    used_dlc_scope = true;
                    match ow_host::loadout::roll_weapon_balance(
                        &install.cooked,
                        ow_host::loadout::WeaponRegistryScope::BaseAndDlc,
                        query,
                        ow_host::loadout::DEFAULT_LOADOUT_LEVEL,
                        seed,
                    ) {
                        Ok(slot) => slot,
                        Err(e) => {
                            eprintln!("ow-host: --roll-gun {query:?}: {e}");
                            return PlaySessionOutcome::exit(ExitCode::from(1));
                        }
                    }
                }
                Err(base_err) => {
                    eprintln!("ow-host: --roll-gun {query:?}: {base_err}");
                    return PlaySessionOutcome::exit(ExitCode::from(1));
                }
            };
            slots.push(rolled_slot);
        }
        let mut rolled_loadout = ow_host::loadout::PlayLoadout::new(slots);
        let profile_scope = if used_dlc_scope {
            ow_host::loadout::WeaponRegistryScope::BaseAndDlc
        } else {
            ow_host::loadout::WeaponRegistryScope::BaseStartupOnly
        };
        play::populate_loadout_firing_profiles(
            &mut rolled_loadout,
            &install.cooked,
            profile_scope,
            if weapon_override_applied { parsed_weapon_spec } else { None },
        );
        println!(
            "loadout (--roll-gun): assembled {} weapon slot(s) in {} ms (scope {:?}, level {})",
            rolled_loadout.len(),
            millis(roll_started.elapsed()),
            profile_scope,
            ow_host::loadout::DEFAULT_LOADOUT_LEVEL,
        );
        for line in format_loadout_slot_lines(&rolled_loadout) {
            println!("{line}");
        }
        let initial_gun = rolled_loadout
            .active_slot()
            .map(|s| s.gun.clone())
            .unwrap_or_else(|| ow_host::weapon::Gun::new(Err(ow_host::weapon::equipped_weapon())));
        (Some(rolled_loadout), initial_gun, true)
    } else {
        let weapon_override = parsed_weapon_spec.is_some();
        let stats = match parsed_weapon_spec {
            Some(spec) => {
                let started = Instant::now();
                match ow_host::weapon::evaluate(&install.cooked, spec) {
                    Ok(mut stats) => {
                        stats.firing_profile =
                            play::extract_weapon_spec_firing_profile(&install.cooked, spec, &stats);
                        println!(
                            "weapon {} (level {}, {}): damage {}, fire interval {} s, projectiles {}, range {}; {} (evaluated in {} ms)",
                            spec.definition,
                            spec.level,
                            play::fire_kind_label(stats.firing_profile.fire_kind),
                            ow_core::fmt::fmt_f(stats.damage, 2),
                            ow_core::fmt::fmt_f(stats.fire_interval, 4),
                            stats.projectiles.map_or_else(|| "unresolved".to_string(), |p| ow_core::fmt::fmt_f(p, 0)),
                            stats.range.map_or_else(|| "none".to_string(), |r| format!("{} uu", ow_core::fmt::fmt_f(r, 0))),
                            stats.notifications_text(),
                            millis(started.elapsed())
                        );
                        Ok(stats)
                    }
                    Err(e) => {
                        eprintln!("ow-host: the weapon {}: {e}", spec.definition);
                        return PlaySessionOutcome::exit(ExitCode::from(1));
                    }
                }
            }
            None => {
                let not_yet = ow_host::weapon::equipped_weapon();
                println!("weapon: {not_yet}");
                Err(not_yet)
            }
        };
        (None, ow_host::weapon::Gun::new(stats), weapon_override)
    };

    let mut labels: Vec<String> = loaded.collision.source_labels(&loaded.scene);
    let sanctuary::Loaded { scene, mut defs, mut space, mut collision, .. } = loaded;
    if let Ok(Some(pillar)) = ow_host::sanctuary_pillar::load_if_sanctuary(&scene, &mut defs, &mut space) {
        let pillar_source = u32::try_from(labels.len()).unwrap_or(u32::MAX);
        let pillar_brushes = pillar.collision_brushes(pillar_source);
        let brush_count = pillar_brushes.len();
        labels.push(ow_host::sanctuary_pillar::PILLAR_COMPONENT_PATH.to_string());
        let mut all_brushes = collision.world.brushes().to_vec();
        all_brushes.extend(pillar_brushes);
        collision.world = ow_host::movement::collide::CollisionWorld::new(all_brushes);
        let (verts, tris, texs) = pillar.counts();
        println!(
            "central pillar: {} verts, {} tris, {} baked textures, {} collision brushes, world Z [{}..{}]",
            verts,
            tris,
            texs,
            brush_count,
            ow_core::fmt::fmt_f(f64::from(pillar.world_aabb.min[2]), 1),
            ow_core::fmt::fmt_f(f64::from(pillar.world_aabb.max[2]), 1),
        );
    }
    if let Ok(ft) = ow_host::fast_travel_station::FastTravelStationsState::load_from_scene(
        &scene,
        &mut defs,
        &mut space,
    ) {
        let (st_count, verts, tris, texs) = ft.counts();
        let exit_count: usize = ft.stations().iter().map(|s| s.exit_points.len()).sum();
        let mut ft_brush_count = 0usize;
        if st_count > 0 {
            let ft_source = u32::try_from(labels.len()).unwrap_or(u32::MAX);
            let ft_brushes = ft.collision_brushes(ft_source);
            ft_brush_count = ft_brushes.len();
            if ft_brush_count > 0 {
                labels.push(ow_host::fast_travel_station::FAST_TRAVEL_MESH_PATH.to_string());
                let mut all_brushes = collision.world.brushes().to_vec();
                all_brushes.extend(ft_brushes);
                collision.world = ow_host::movement::collide::CollisionWorld::new(all_brushes);
            }
        }
        println!(
            "fast travel stations: {st_count} station(s), {verts} verts, {tris} tris, {texs} texture(s), {exit_count} exit point(s), {ft_brush_count} collision brush(es)",
        );
        if !is_menu_map
            && !map.eq_ignore_ascii_case("Sanctuary_P")
            && !map.eq_ignore_ascii_case("Sanctuary")
        {
            ensure_combat_map_walkable_spawn(
                &mut mover,
                &collision.world,
                &ft,
                map,
                should_prefer_initial_spawn_exit(map, front_end, false),
            );
        }
    }

    let gameplay = if on_world {
        let (nav_map, nav_problems) = ow_host::nav::NavMap::from_scene(&scene, &defs);
        if !nav_problems.is_empty() {
            println!("navmesh: {} meshes loaded, {} read problems", nav_map.meshes().len(), nav_problems.len());
        }
        let (cooked, name) = (install.cooked.clone(), map.to_string());
        let world_collision = collision.world.clone();
        let world_gun = gun.clone();
        let headless_movies = ui_movies.clone();
        let build: GameplayBuilder = Box::new(move || {
            let (gw, summary) = build_installed_gameplay_with_hydration(
                cooked,
                name,
                world_collision,
                None,
                nav_map,
                world_gun,
                weapon_override,
                headless_movies,
                None,
                None,
            )?;
            Ok((gw.with_fov_deg(play::DEFAULT_FOV_DEG), summary))
        });
        match GameplayWorldLink::spawn(build) {
            Ok((link, summary)) => {
                print!("{}", summary.text());
                Some(Box::new(link) as Box<dyn GameplayStep>)
            }
            Err(e) => {
                eprintln!("ow-host: loading {map} as a world: {e}");
                return PlaySessionOutcome::exit(ExitCode::from(1));
            }
        }
    } else {
        eprintln!("world: not loaded (--no-world): the play mode runs on the scene alone");
        None
    };

    let standalone_ui = if !on_world && !ui_movies.is_empty() {
        let mut host = HeadlessUiHost::new();
        for desc in &ui_movies {
            if let Err(e) = host.load_movie(desc) {
                eprintln!("ow-host: loading headless UI movie {}: {e}", desc.path);
                return PlaySessionOutcome::exit(ExitCode::from(1));
            }
        }
        Some(host)
    } else {
        None
    };
    let started = Instant::now();
    match play::run_headless_gameplay_with_loadout(
        collision.world,
        mover,
        script,
        &play::HEADLESS_FRAMES,
        gun,
        play_loadout,
        labels,
        gameplay,
        standalone_ui,
    ) {
        Ok(stats) => {
            print!("{}", play::stats_text(&stats));
            println!("headless play in {} ms", millis(started.elapsed()));
            let code = if stats.finished { ExitCode::SUCCESS } else { ExitCode::from(1) };
            PlaySessionOutcome::exit(code)
        }
        Err(e) => {
            eprintln!("ow-host: {e}");
            PlaySessionOutcome::exit(ExitCode::from(1))
        }
    }
}

/// Prepares all heavy CPU map/asset/world/UI data for windowed `--play` and returns a `Send + 'static`
/// [`PreparedWindowedPlayMap`]. Runs on the background loader thread for interactive runs (reporting
/// live stage progress to the animated loading screen) and synchronously on the main thread for
/// scripted / `--screenshot` runs.
fn prepare_windowed_play_map(
    req: WindowedPlayLoadReq,
    progress: Option<&LoadingProgress>,
) -> Result<Box<PreparedWindowedPlayMap>, (ExitCode, String)> {
    use ow_host::movement::sanctuary;
    use ow_host::play::world_sync::{
        GameplayBuilder, GameplayWorldLink, build_installed_gameplay_with_hydration,
    };
    use ow_host::play;

    let WindowedPlayLoadReq {
        install,
        map,
        map_file,
        map_upk_path,
        is_menu_map,
        fast_menu_mode,
        is_sanctuary_map,
        roll_guns,
        parsed_weapon_spec,
        on_world,
        ui_movies,
        window,
        save_slot,
        front_end,
        carryover_save,
        scripted,
    } = req;

    let profile_startup = profile_startup_enabled();
    let prepare_started = Instant::now();
    update_loading_stage(progress, 0.05, "Loading level geometry...");
    if loading_cancelled(progress) {
        return Err((ExitCode::SUCCESS, String::new()));
    }

    let campaign_profile = if is_menu_map {
        ow_host::loadout::CampaignStartProfile::for_map("Glacial_P")
    } else {
        ow_host::loadout::CampaignStartProfile::for_map(&map)
    };
    let already_has_first_gun = !front_end
        && carryover_save.as_ref().is_some_and(|s| {
            s.campaign
                .has_story_flag(ow_host::early_campaign::FLAG_GOT_FIRST_GUN)
                || s.campaign
                    .has_story_flag(ow_save::campaign::FLAG_FIRST_GUN_LOOTED)
        });
    if !fast_menu_mode {
        let starts_unarmed_effective = campaign_profile.starts_unarmed
            && !already_has_first_gun
            && parsed_weapon_spec.is_none()
            && roll_guns.is_empty();
        println!(
            "campaign start profile: {map} (Lv {}, {} HP, unarmed={}, shield={}, grenades={}, eridium={}, ${})",
            campaign_profile.level,
            ow_core::fmt::fmt_f(f64::from(campaign_profile.max_health), 0),
            starts_unarmed_effective,
            campaign_profile.equip_starter_shield,
            campaign_profile.starting_grenades,
            campaign_profile.starting_eridium,
            campaign_profile.starting_money,
        );
    }

    // Load & install real cooked `Startup.upk` `GlobalsDefinition` once per process before rolling
    // loadouts or spawning encounters (rarity colors & level-difference combat scaling; lanes
    // PERF-2 / PERF-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED live).
    if ow_host::loadout::installed_cooked_globals().is_none() {
        let globals_started = Instant::now();
        match ow_host::loadout::load_cooked_globals_data(&install.cooked) {
            Ok(data) => {
                let installed = ow_host::loadout::install_cooked_globals(data);
                println!(
                    "globals (PERF-2): Startup.upk loaded in {} ms ({} rarity colors, {} player dmg, {} ai dmg)",
                    millis(globals_started.elapsed()),
                    installed.rarity_colors.len(),
                    installed.player_damage_by_level_diff.len(),
                    installed.ai_damage_by_level_diff.len(),
                );
            }
            Err(e) => {
                println!("globals (PERF-2): Startup.upk fallback ({e})");
            }
        }
    }

    // For windowed gameplay (`!fast_menu_mode`), launch independent startup workers concurrently with the scene load
    // (lane PERF-FAST-LOAD-RAM, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    let use_parallel_startup = !fast_menu_mode;
    let mut startup_workers = StartupWorkersGuard::default();
    if use_parallel_startup {
        let want_bl2_ui = !window.no_ui && ui_movies.is_empty();
        let (ui_root, ui_cooked, ui_map, ui_map_upk) = (
            install.root.clone(),
            install.cooked.clone(),
            map.clone(),
            map_upk_path.clone(),
        );
        startup_workers.ui_meta_handle = Some(std::thread::spawn(move || {
            preload_ui_and_meta(
                &ui_root,
                &ui_cooked,
                &ui_map,
                ui_map_upk.as_deref(),
                want_bl2_ui,
                is_sanctuary_map,
            )
        }));
        let (p1_tx, p1_rx) = std::sync::mpsc::channel();
        let (p2_tx, p2_rx) = std::sync::mpsc::channel();
        startup_workers.phase1_rx = Some(p1_rx);
        startup_workers.phase2_tx = Some(p2_tx);
        let (wv_root, wv_cooked, wv_map, wv_roll_guns, wv_spec) = (
            install.root.clone(),
            install.cooked.clone(),
            map.clone(),
            roll_guns.clone(),
            parsed_weapon_spec.clone(),
        );
        startup_workers.weapon_vendor_handle = Some(std::thread::spawn(move || {
            run_weapon_and_vendor_worker(
                wv_root,
                wv_cooked,
                wv_map,
                is_menu_map,
                already_has_first_gun,
                wv_roll_guns,
                wv_spec,
                p1_tx,
                p2_rx,
            )
        }));
    }
    // Spawn non-blocking cooked 3D opening-campaign story actor cast loader concurrently with
    // `Scene::load` on windowed non-Menumap play (lane STORY-C3, AI-assisted (Antigravity /
    // Gemini 4 Neon); UNVERIFIED).
    let story_cast_handle = if !is_menu_map {
        let archetypes = ow_host::story_actors::story_archetypes_for_map(&map);
        if !archetypes.is_empty() {
            Some(ow_host::story_actors::spawn_story_cast_loader(
                install.cooked.clone(),
                map.clone(),
                archetypes.to_vec(),
            ))
        } else {
            None
        }
    } else {
        None
    };

    let cached_play_load = match load_for_play_at_cached(&install.cooked, &map, map_file.as_deref()) {
        Ok(loaded) => loaded,
        Err(e) => {
            return Err((ExitCode::from(1), format!("ow-host: loading {map}: {e}")));
        }
    };
    let _pinned_warm_sublevels = cached_play_load.pinned_packages;
    if profile_startup {
        eprintln!(
            "[STARTUP_PROFILE] STAGE scene_ms={} (cache_hit={}) prewarm_sublevels_ms={} (count={}) collision_ms={} (cache_hit={})",
            ow_core::fmt::fmt_f(cached_play_load.scene_ms, 2),
            cached_play_load.scene_cache_hit,
            ow_core::fmt::fmt_f(cached_play_load.prewarm_ms, 2),
            _pinned_warm_sublevels.len(),
            ow_core::fmt::fmt_f(cached_play_load.collision_ms, 2),
            cached_play_load.collision_cache_hit,
        );
    }
    let loaded = cached_play_load.loaded;
    if loading_cancelled(progress) {
        return Err((ExitCode::SUCCESS, String::new()));
    }
    print!("{}", loaded.text);
    if fast_menu_mode {
        println!(
            "front-end (UNIFIED-BOOT): fast Menumap startup active (skipping gameplay-only arms, weapons, loot/vendors, doors, gameplay SWFs, and challenges)"
        );
    }
    update_loading_stage(progress, 0.22, "Rolling weapons & loot...");
    let menu_stage = if is_menu_map || front_end {
        let map_pkg = map_upk_path
            .as_deref()
            .and_then(|path| ow_package::package::Package::load(path).ok());
        let stage = map_pkg
            .as_deref()
            .and_then(ow_host::pause_movie::extract_menu_stage_from_package);
        drop(map_pkg);
        stage
    } else {
        None
    };
    if let Some(ref stage) = menu_stage {
        println!(
            "front-end stage (WE-INT): {} camera={} ({} stand-in(s), primary={})",
            map,
            stage.camera.name,
            stage.stand_ins.len(),
            stage.primary_stand_in.name,
        );
    }
    let mut spawn_text = String::new();
    let mut mover = if is_menu_map {
        match (
            sanctuary::spawn(&loaded.scene, &loaded.collision.world, &mut spawn_text),
            menu_stage.as_ref(),
        ) {
            (Ok(mover), Some(stage)) => {
                let podium = stage.primary_podium_feet_location();
                let dx = mover.location[0] - podium[0];
                let dy = mover.location[1] - podium[1];
                let dz = mover.location[2] - podium[2];
                let dist_sq = dx * dx + dy * dy + dz * dz;
                if !dist_sq.is_finite() || dist_sq > 1000.0 * 1000.0 {
                    let mut view = stage.primary_stand_in.rotation;
                    view.pitch = 0;
                    view.roll = 0;
                    let mut m = ow_host::movement::mover::Mover::spawn(
                        ow_host::movement::mover::MovementParams::maya(),
                        podium,
                        view,
                    );
                    let _ = m.lift_out_of_solid(&loaded.collision.world);
                    spawn_text = format!(
                        "spawn: Menumap primary stand-in {} at ({}, {}, {}) yaw {}\n",
                        stage.primary_stand_in.name,
                        ow_core::fmt::fmt_f(podium[0], 1),
                        ow_core::fmt::fmt_f(podium[1], 1),
                        ow_core::fmt::fmt_f(podium[2], 1),
                        view.yaw,
                    );
                    m
                } else {
                    mover
                }
            }
            (Err(_), Some(stage)) => {
                let podium = stage.primary_podium_feet_location();
                let mut view = stage.primary_stand_in.rotation;
                view.pitch = 0;
                view.roll = 0;
                let mut m = ow_host::movement::mover::Mover::spawn(
                    ow_host::movement::mover::MovementParams::maya(),
                    podium,
                    view,
                );
                let _ = m.lift_out_of_solid(&loaded.collision.world);
                spawn_text = format!(
                    "spawn: Menumap primary stand-in {} at ({}, {}, {}) yaw {} (no PlayerStart)\n",
                    stage.primary_stand_in.name,
                    ow_core::fmt::fmt_f(podium[0], 1),
                    ow_core::fmt::fmt_f(podium[1], 1),
                    ow_core::fmt::fmt_f(podium[2], 1),
                    view.yaw,
                );
                m
            }
            (Ok(mover), None) => mover,
            (Err(e), None) => {
                return Err((ExitCode::from(1), format!("ow-host: {e}")));
            }
        }
    } else {
        match sanctuary::spawn(&loaded.scene, &loaded.collision.world, &mut spawn_text) {
            Ok(mover) => mover,
            Err(e) => {
                return Err((ExitCode::from(1), format!("ow-host: {e}")));
            }
        }
    };
    print!("{spawn_text}");
    // The held weapon / Maya's 4-slot rolled loadout (lanes H4-WEAPON, G3, G4).
    let mut pre_loot_weapon_pool: Option<Vec<ow_host::loadout::LoadoutSlot>> = None;
    let mut pre_backpack_weapon_pool: Option<Vec<ow_host::loadout::LoadoutSlot>> = None;
    let mut pre_starter_gear: Option<(ow_host::inventory::RolledStarterGear, Vec<String>)> = None;
    let mut starter_pistol_slot: Option<ow_host::loadout::LoadoutSlot> = None;
    let (play_loadout, gun, weapon_override, loadout_used_dlc_scope) = if let Some(p1_rx) = startup_workers.phase1_rx.take() {
        let phase1 = match p1_rx.recv() {
            Ok(Ok(p1)) => *p1,
            Ok(Err(err_msg)) => {
                return Err((ExitCode::from(1), err_msg));
            }
            Err(_) => {
                return Err((
                    ExitCode::from(1),
                    "ow-host: loadout worker exited unexpectedly".to_string(),
                ));
            }
        };
        for line in &phase1.log_lines {
            println!("{line}");
        }
        pre_loot_weapon_pool = Some(phase1.loot_weapon_pool);
        pre_backpack_weapon_pool = Some(phase1.backpack_weapon_pool);
        pre_starter_gear = Some((phase1.rolled_gear, phase1.gear_notes));
        starter_pistol_slot = phase1.starter_pistol_slot;
        (
            phase1.play_loadout,
            phase1.gun,
            phase1.weapon_override,
            phase1.loadout_used_dlc_scope,
        )
    } else if fast_menu_mode {
        (
            None,
            ow_host::weapon::Gun::new(Err(ow_host::weapon::equipped_weapon())),
            false,
            false,
        )
    } else if !roll_guns.is_empty() {
        let roll_started = Instant::now();
        let mut slots: Vec<ow_host::loadout::LoadoutSlot> = Vec::with_capacity(ow_host::loadout::MAX_LOADOUT_SLOTS);
        // Deterministic ordering: --weapon FILE occupies slot 0 when combined with --roll-gun.
        let mut weapon_override_applied = false;
        if let Some(spec) = parsed_weapon_spec.as_ref() {
            let mut single_cfg = ow_host::loadout::LoadoutConfig::default();
            single_cfg.max_slots = 1;
            let (override_lo, notes) = ow_host::loadout::roll_starter_loadout_with_report(
                &install.cooked,
                &single_cfg,
                Some(spec),
            );
            let override_failed = notes.iter().any(|n| n.contains("weapon override"));
            let matched_slot = if override_failed {
                None
            } else {
                override_lo.slots.into_iter().next().filter(|first| {
                    first
                        .weapon_type_path
                        .as_deref()
                        .is_some_and(|wt| wt.eq_ignore_ascii_case(&spec.definition))
                })
            };
            if let Some(first) = matched_slot {
                slots.push(first);
                weapon_override_applied = true;
            } else {
                match ow_host::weapon::evaluate(&install.cooked, spec) {
                    Ok(stats) => {
                        let fam = ow_host::loadout::WeaponFamily::infer_from_path(&spec.definition);
                        let mfr = spec.manufacturer.clone().unwrap_or_else(|| "Unknown".to_string());
                        let mut slot = ow_host::loadout::LoadoutSlot::new(
                            spec.definition.clone(),
                            mfr,
                            fam,
                            "Common",
                            u32::try_from(spec.level.clamp(1, 80)).unwrap_or(1),
                            stats,
                            ow_host::loadout::GestaltParts::default(),
                        );
                        slot.balance_path = spec.balance.clone();
                        slot.weapon_type_path = Some(spec.definition.clone());
                        slots.push(slot);
                        weapon_override_applied = true;
                    }
                    Err(e) => {
                        return Err((ExitCode::from(1), format!("ow-host: the weapon {}: {e}", spec.definition)));
                    }
                }
            }
        }
        let mut used_dlc_scope = false;
        for (idx, query) in roll_guns.iter().enumerate() {
            if slots.len() >= ow_host::loadout::MAX_LOADOUT_SLOTS {
                println!(
                    "loadout: ignoring extra --roll-gun {query:?} ({}-slot cap reached)",
                    ow_host::loadout::MAX_LOADOUT_SLOTS
                );
                break;
            }
            let seed = ow_host::loadout::DEFAULT_LOADOUT_SEED
                ^ ((idx as u64).wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let rolled_slot = match ow_host::loadout::roll_weapon_balance(
                &install.cooked,
                ow_host::loadout::WeaponRegistryScope::BaseStartupOnly,
                query,
                ow_host::loadout::DEFAULT_LOADOUT_LEVEL,
                seed,
            ) {
                Ok(slot) => slot,
                Err(base_err)
                    if base_err.contains("no weapon balance matched")
                        || base_err.contains("no weapon balances discovered") =>
                {
                    used_dlc_scope = true;
                    match ow_host::loadout::roll_weapon_balance(
                        &install.cooked,
                        ow_host::loadout::WeaponRegistryScope::BaseAndDlc,
                        query,
                        ow_host::loadout::DEFAULT_LOADOUT_LEVEL,
                        seed,
                    ) {
                        Ok(slot) => slot,
                        Err(e) => {
                            return Err((ExitCode::from(1), format!("ow-host: --roll-gun {query:?}: {e}")));
                        }
                    }
                }
                Err(base_err) => {
                    return Err((ExitCode::from(1), format!("ow-host: --roll-gun {query:?}: {base_err}")));
                }
            };
            slots.push(rolled_slot);
        }
        let mut rolled_loadout = ow_host::loadout::PlayLoadout::new(slots);
        let profile_scope = if used_dlc_scope {
            ow_host::loadout::WeaponRegistryScope::BaseAndDlc
        } else {
            ow_host::loadout::WeaponRegistryScope::BaseStartupOnly
        };
        play::populate_loadout_firing_profiles(
            &mut rolled_loadout,
            &install.cooked,
            profile_scope,
            if weapon_override_applied { parsed_weapon_spec.as_ref() } else { None },
        );
        println!(
            "loadout (--roll-gun): assembled {} weapon slot(s) in {} ms (scope {:?}, level {})",
            rolled_loadout.len(),
            millis(roll_started.elapsed()),
            profile_scope,
            ow_host::loadout::DEFAULT_LOADOUT_LEVEL,
        );
        for line in format_loadout_slot_lines(&rolled_loadout) {
            println!("{line}");
        }
        let initial_gun = rolled_loadout
            .active_slot()
            .map(|s| s.gun.clone())
            .unwrap_or_else(|| ow_host::weapon::Gun::new(Err(ow_host::weapon::equipped_weapon())));
        (Some(rolled_loadout), initial_gun, true, used_dlc_scope)
    } else {
        let weapon_override = parsed_weapon_spec.is_some();
        let stats = match parsed_weapon_spec.as_ref() {
            Some(spec) => {
                let started = Instant::now();
                match ow_host::weapon::evaluate(&install.cooked, spec) {
                    Ok(mut stats) => {
                        stats.firing_profile =
                            play::extract_weapon_spec_firing_profile(&install.cooked, spec, &stats);
                        println!(
                            "weapon {} (level {}, {}): damage {}, fire interval {} s, projectiles {}, range {}; {} (evaluated in {} ms)",
                            spec.definition,
                            spec.level,
                            play::fire_kind_label(stats.firing_profile.fire_kind),
                            ow_core::fmt::fmt_f(stats.damage, 2),
                            ow_core::fmt::fmt_f(stats.fire_interval, 4),
                            stats.projectiles.map_or_else(|| "unresolved".to_string(), |p| ow_core::fmt::fmt_f(p, 0)),
                            stats.range.map_or_else(|| "none".to_string(), |r| format!("{} uu", ow_core::fmt::fmt_f(r, 0))),
                            stats.notifications_text(),
                            millis(started.elapsed())
                        );
                        Ok(stats)
                    }
                    Err(e) => {
                        return Err((ExitCode::from(1), format!("ow-host: the weapon {}: {e}", spec.definition)));
                    }
                }
            }
            None => {
                let not_yet = ow_host::weapon::equipped_weapon();
                println!("weapon: {not_yet}");
                Err(not_yet)
            }
        };
        (None, ow_host::weapon::Gun::new(stats), weapon_override, false)
    };
    // Each brush's placement (plus BSP/terrain sources), by `Brush::source`, for the shot log.
    let mut labels: Vec<String> = loaded.collision.source_labels(&loaded.scene);
    let sanctuary::Loaded { scene, mut defs, mut space, mut collision, .. } = loaded;
    // Batch extra collision brushes (pillar + Sanctuary skeletal props + Fast Travel stations)
    // into a single `CollisionWorld::new` BVH rebuild instead of rebuilding 3x sequentially.
    let mut batched_extra_brushes: Vec<ow_host::movement::collide::Brush> = Vec::new();
    // Landed Sanctuary central pillar / monolith (lane F7): solid collision brushes in `--play` only
    // (leaving `ow-host --walk` and `--slice-gate` untouched) plus textured draw batches below.
    let pillar = if fast_menu_mode {
        None
    } else {
        match ow_host::sanctuary_pillar::load_if_sanctuary(&scene, &mut defs, &mut space) {
            Ok(Some(pillar)) => {
                let pillar_source = u32::try_from(labels.len()).unwrap_or(u32::MAX);
                let pillar_brushes = pillar.collision_brushes(pillar_source);
                let brush_count = pillar_brushes.len();
                labels.push(ow_host::sanctuary_pillar::PILLAR_COMPONENT_PATH.to_string());
                batched_extra_brushes.extend(pillar_brushes);
                let (verts, tris, texs) = pillar.counts();
                println!(
                    "central pillar: {} verts, {} tris, {} baked textures, {} collision brushes, world Z [{}..{}]",
                    verts,
                    tris,
                    texs,
                    brush_count,
                    ow_core::fmt::fmt_f(f64::from(pillar.world_aabb.min[2]), 1),
                    ow_core::fmt::fmt_f(f64::from(pillar.world_aabb.max[2]), 1),
                );
                Some(pillar)
            }
            Ok(None) => None,
            Err(e) => {
                println!("central pillar: skipped ({e})");
                None
            }
        }
    };
    // Sanctuary / map Fast Travel & New-U stations (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED):
    // native `Skel_FastTravel` pedestal + procedural cyan hologram + collision brushes + round-robin respawn exits.
    let is_sanctuary_hub =
        map.eq_ignore_ascii_case("Sanctuary_P") || map.eq_ignore_ascii_case("Sanctuary");
    // Sanctuary_Px cloth banners/tarps, Moxxi slot machines, and shield pylons (lane W3-INTEGRATION-HOST; UNVERIFIED).
    let sanctuary_skeletal_props = if fast_menu_mode || !is_sanctuary_hub {
        ow_host::sanctuary_pillar::SanctuarySkeletalProps::empty()
    } else {
        let props = ow_host::sanctuary_pillar::SanctuarySkeletalProps::load_from_scene(&scene, &defs);
        if !props.is_empty() {
            let prop_source = u32::try_from(labels.len()).unwrap_or(u32::MAX);
            let prop_brushes = props.collision_brushes(prop_source);
            let brush_count = prop_brushes.len();
            if brush_count > 0 {
                labels.push("Sanctuary_Px.SkeletalProps".to_string());
                batched_extra_brushes.extend(prop_brushes);
            }
            println!("{}, {brush_count} solid collision brush(es)", props.summary());
        }
        props
    };
    let fast_travel_stations = if fast_menu_mode {
        ow_host::fast_travel_station::FastTravelStationsState::empty()
    } else {
        match ow_host::fast_travel_station::FastTravelStationsState::load_from_scene(
            &scene,
            &mut defs,
            &mut space,
        ) {
            Ok(ft) => {
                let (st_count, verts, tris, texs) = ft.counts();
                let exit_count: usize = ft.stations().iter().map(|s| s.exit_points.len()).sum();
                let mut ft_brush_count = 0usize;
                if st_count > 0 {
                    let ft_source = u32::try_from(labels.len()).unwrap_or(u32::MAX);
                    let ft_brushes = ft.collision_brushes(ft_source);
                    ft_brush_count = ft_brushes.len();
                    if ft_brush_count > 0 {
                        labels.push(ow_host::fast_travel_station::FAST_TRAVEL_MESH_PATH.to_string());
                        batched_extra_brushes.extend(ft_brushes);
                    }
                }
                println!(
                    "fast travel stations: {st_count} station(s), {verts} verts, {tris} tris, {texs} texture(s), {exit_count} exit point(s), {ft_brush_count} collision brush(es)",
                );
                ft
            }
            Err(e) => {
                println!("fast travel stations: unavailable ({e}); continuing with empty stations");
                ow_host::fast_travel_station::FastTravelStationsState::empty()
            }
        }
    };
    if !batched_extra_brushes.is_empty() {
        let mut all_brushes = collision.world.brushes().to_vec();
        all_brushes.extend(batched_extra_brushes);
        collision.world = ow_host::movement::collide::CollisionWorld::new(all_brushes);
    }
    // Resolve Continue checkpoint / Fast Travel station spawn on progressed saves across ALL
    // 4 playable First-Hour maps (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`), falling
    // back cleanly to opening snowfield / walkable combat spawn for fresh New Game sessions
    // (Wave 17 Lane 2; UNVERIFIED host spawn resolution).
    let mut resolved_continue_spawn: Option<([f32; 3], ow_core::units::Rotator)> = None;
    if !is_menu_map {
        resolved_continue_spawn = resolve_continue_arrival_spawn(
            &mut mover,
            &collision.world,
            &fast_travel_stations,
            &map,
            front_end,
            carryover_save.as_ref(),
        );
        if resolved_continue_spawn.is_none() && !is_sanctuary_hub {
            let prefer_initial_exit =
                !front_end && is_fresh_glacial_opening_save(&map, carryover_save.as_ref());
            ensure_combat_map_walkable_spawn(
                &mut mover,
                &collision.world,
                &fast_travel_stations,
                &map,
                prefer_initial_exit,
            );
        }
    }
    let world_encounters = if !is_menu_map && !is_sanctuary_hub {
        let mut spawns =
            ow_host::ai::extract_world_enemy_spawns_from_scene(&install.cooked, &scene);
        if spawns.is_empty() {
            spawns = ow_host::ai::fallback_opening_zone_spawns(&map);
        }
        if spawns.is_empty() {
            None
        } else {
            let level = carryover_save
                .as_ref()
                .map(|s| s.character.level.max(1))
                .unwrap_or(campaign_profile.level);
            let director = ow_host::ai::WorldEncounterDirector::new(spawns, 0x574F_524C_445F_4149)
                .with_enemy_level(level);
            println!(
                "world encounters: initialized {} den/spawn point(s) on {map} (level {level})",
                director.spawns().len()
            );
            Some(director)
        }
    } else {
        None
    };
    // Collect loaded map + streamed sublevel package paths for WD2 loot containers, runtime
    // localization text, and background 3D skeletal loot-container mesh decoding.
    let mut map_wd2_pkg_paths: Vec<PathBuf> = Vec::new();
    if !is_menu_map {
        if let Some(ref p) = map_upk_path {
            map_wd2_pkg_paths.push(p.clone());
        }
        for level in &scene.levels {
            let level_name = level.name.trim();
            if level_name.is_empty() {
                continue;
            }
            if let Ok(Some(resolved)) =
                ow_core::install::resolve(&install.cooked, &format!("{level_name}.upk"))
                && !map_wd2_pkg_paths.iter().any(|existing| existing == &resolved)
            {
                map_wd2_pkg_paths.push(resolved);
            }
        }
    }
    let loot_container_meshes_handle = if !is_menu_map && !map_wd2_pkg_paths.is_empty() {
        Some(ow_host::loot_meshes::LootContainerMeshLoadHandle::spawn(
            install.cooked.clone(),
            map_wd2_pkg_paths.clone(),
        ))
    } else {
        None
    };
    let is_glacial_ch1_map = map.eq_ignore_ascii_case("Glacial_P")
        || map.eq_ignore_ascii_case("Glacial")
        || map.eq_ignore_ascii_case("GlacialIntro_P");
    let cabinet_door_slots = if is_glacial_ch1_map {
        ow_host::play::extract_cabinet_door_slots(&scene, Some(&collision))
    } else {
        Vec::new()
    };
    let generic_button_slots = if is_glacial_ch1_map {
        ow_host::doors::extract_generic_button_slots(&scene)
    } else {
        Vec::new()
    };
    // Kick off Phase 2 on Worker 1 (loot & vendors + WD2 containers + localization) concurrently with world + rendering prep!
    if let Some(tx) = startup_workers.phase2_tx.take() {
        let _ = tx.send(ParallelVendorPhase2Req {
            level_names: scene.levels.iter().map(|l| l.name.clone()).collect(),
            shared_store: defs.packages().preview_clone(),
            wd2_pkg_paths: map_wd2_pkg_paths.clone(),
        });
    }

    // The map as a Wave-2 GameplayWorld (lane H-PLAY-SYNC), on its own thread, in Off: the slice gate counts only there.
    let skip_menu_world = fast_menu_mode && window.world_pawns.is_empty();
    let mut pending_gameplay_rx: Option<
        std::sync::mpsc::Receiver<
            Result<(GameplayWorldLink, ow_host::world::LoadSummary), String>,
        >,
    > = None;
    let mut gameplay = if on_world && !skip_menu_world {
        let (nav_map, nav_problems) = ow_host::nav::NavMap::from_scene(&scene, &defs);
        if !nav_problems.is_empty() {
            println!("navmesh: {} meshes loaded, {} read problems", nav_map.meshes().len(), nav_problems.len());
        }
        let (cooked, name) = (install.cooked.clone(), map.clone());
        let world_collision = collision.world.clone();
        let world_gun = gun.clone();
        let gameplay_fov_deg = window.fov_deg;
        let campaign_hydration = carryover_save
            .as_ref()
            .filter(|_| !front_end)
            .map(|s| s.campaign.clone());
        let initial_spawn_pose = resolved_continue_spawn;
        let build: GameplayBuilder = Box::new(move || {
            let (gw, summary) = build_installed_gameplay_with_hydration(
                cooked,
                name,
                world_collision,
                None,
                nav_map,
                world_gun,
                weapon_override,
                Vec::new(),
                campaign_hydration,
                initial_spawn_pose,
            )?;
            Ok((gw.with_fov_deg(gameplay_fov_deg), summary))
        });
        if use_parallel_startup && !scripted && window.world_pawns.is_empty() {
            // Non-blocking Wave 6 W6-9 instant-launch: run `ParityMode::Off` GameplayWorld bring-up
            // off-thread and attach cleanly on the first `PlayWorld::step()` tick after completion
            // so Frame 1 never blocks on world VM bring-up!
            let (gw_tx, gw_rx) = std::sync::mpsc::channel();
            let _ = std::thread::Builder::new()
                .name("ow-world-bringup".into())
                .spawn(move || {
                    let _ = gw_tx.send(GameplayWorldLink::spawn(build));
                });
            pending_gameplay_rx = Some(gw_rx);
            None
        } else if use_parallel_startup {
            // Overlap GameplayWorld bring-up with materials/lights/arms/3D weapons/DrawPlan on the loader thread!
            startup_workers.async_world_handle = Some(std::thread::spawn(move || GameplayWorldLink::spawn(build)));
            None
        } else {
            match GameplayWorldLink::spawn(build) {
                Ok((link, summary)) => {
                    print!("{}", summary.text());
                    let pawns = summary.pawns.clone();
                    Some((link, pawns))
                }
                Err(e) => {
                    eprintln!(
                        "world: bring-up stopped ({e}); continuing windowed --play on scene collision + loadout runtime (UNVERIFIED fallback)"
                    );
                    None
                }
            }
        }
    } else if skip_menu_world {
        println!("world: skipped on Menumap front-end (fast startup)");
        None
    } else {
        eprintln!("world: not loaded (--no-world): the play mode runs on the scene alone");
        None
    };

    if loading_cancelled(progress) {
        return Err((ExitCode::SUCCESS, String::new()));
    }
    update_loading_stage(progress, 0.35, "Building lighting, arms & world...");
    // Wave 6 W6-9 parallel CPU startup stage (`std::thread::scope`): run independent map-load CPU
    // stages concurrently while preserving 100% deterministic merge order (`BTreeMap`/`DetMap` only):
    //   Branch A: `MaterialLibrary::read` + `SceneLights::read` + `SceneLighting::read` + terrain + BSP
    //   Branch B: Maya first-person `ArmsLayer` + 3D Gestalt `LoadoutVisuals` (on a cloned `PackageStore`)
    //   Branch C: `DoorsState` + `AmbientVfxState` + `LevelTravelPortalSet` + cooked chapter anchors
    let excluded_levels = sanctuary::landed_excluded_levels(&map);
    let spawn_eye = mover.eye();
    let spawn_eye_f32 = [spawn_eye[0] as f32, spawn_eye[1] as f32, spawn_eye[2] as f32];
    let has_dlc_roots = !ow_core::install::dlc_content_roots(&install.cooked).is_empty();
    let pkgs_for_arms = defs.packages().preview_clone();
    let pkgs_for_world_aux = defs.packages().preview_clone();
    let parallel_stage_started = Instant::now();

    let (mat_light_res, arms_weapons_res, aux_res) = std::thread::scope(|scope| {
        let scene_ref = &scene;
        let excluded_ref = &excluded_levels;
        let map_ref = &map;
        let install_ref = &install;
        let window_ref = &window;
        let play_loadout_ref = &play_loadout;
        let starter_pistol_ref = &starter_pistol_slot;
        let collision_ref = &collision;

        // Branch B: Native Maya first-person arms + 3D Gestalt weapons (isolated DefStore/ObjectSpace).
        let arms_h = scope.spawn(move || -> Result<_, (ExitCode, String)> {
            let arms_stage_t = Instant::now();
            let mut local_defs = DefStore::new(
                pkgs_for_arms,
                IdentityPolicy::FirstInScanOrder,
                ParityMode::Off,
            );
            let mut local_space = ow_object::heap::ObjectSpace::new();
            let mut local_library = MaterialLibrary::default();
            let mut arms = match &window_ref.arms {
                Some(dir) => match ow_host::anim::arms::load(
                    &mut local_defs,
                    &mut local_space,
                    std::slice::from_ref(dir),
                ) {
                    Ok(arms) => {
                        let arm_mats = ow_host::viewmodel::resolve_arms_materials(
                            &install_ref.cooked,
                            &arms.mesh.materials,
                            &mut local_defs,
                            &mut local_space,
                            scene_ref,
                            &mut local_library,
                            None,
                        );
                        let diff_n = arm_mats.iter().filter(|m| m.diffuse.is_some()).count();
                        let nrm_n = arm_mats.iter().filter(|m| m.normal.is_some()).count();
                        println!(
                            "arms: {} bones, {} vertices, {} triangles, {} materials ({} diffuse, {} normal), posed by {}",
                            arms.skeleton.bone_count(),
                            arms.mesh.vertices.len(),
                            arms.mesh.triangle_count(),
                            arm_mats.len(),
                            diff_n,
                            nrm_n,
                            ow_host::anim::tree::report::HANDS_TREE
                        );
                        Some(ow_host::anim::arms::ArmsLayer::new(arms).with_materials(arm_mats))
                    }
                    Err(e) => {
                        return Err((
                            ExitCode::from(1),
                            format!("ow-host: loading the arms from {}: {e}", dir.display()),
                        ));
                    }
                },
                None if fast_menu_mode => None,
                None => {
                    let arms_started = Instant::now();
                    match ow_host::viewmodel::load_native_maya_arms(
                        &install_ref.cooked,
                        &mut local_defs,
                        &mut local_space,
                        scene_ref,
                        &mut local_library,
                    ) {
                        Ok((layer, rep)) => {
                            println!(
                                "arms (native {} in {} ms): {} bones, {} vertices, {} triangles, {} materials ({} diffuse, {} normal, procedural_pose={})",
                                rep.source,
                                millis(arms_started.elapsed()),
                                rep.bones,
                                rep.vertices,
                                rep.triangles,
                                rep.materials,
                                rep.diffuse_textures,
                                rep.normal_textures,
                                rep.procedural_pose,
                            );
                            Some(layer)
                        }
                        Err(e) => {
                            println!("arms (native): unavailable ({e})");
                            None
                        }
                    }
                }
            };
            if play_loadout_ref.as_ref().is_some_and(ow_host::loadout::PlayLoadout::is_empty)
                && let Some(ref mut a) = arms
            {
                a.set_unarmed(true);
            }
            let mut dlc_weapon_ctx: Option<Box<DlcWeaponContext>> = None;
            let mut dlc_weapon_failed = false;
            let mut prewarmed_starter_pistol_visual: Option<ow_host::viewmodel::WeaponVisualSlot> =
                None;
            let weapon_visuals = play_loadout_ref.as_ref().map(|loadout| {
                if loadout.is_empty() {
                    if let Some(starter_slot) = starter_pistol_ref.as_ref() {
                        let prewarm_started = Instant::now();
                        let mut base_cache = ow_core::DetMap::new();
                        match ow_host::viewmodel::assemble_weapon_slot_visual(
                            0,
                            starter_slot,
                            &mut local_defs,
                            &mut local_space,
                            scene_ref,
                            &mut local_library,
                            &mut base_cache,
                        ) {
                            Ok((visual, rep)) => {
                                println!(
                                    "weapons (3D Gestalt): unarmed start; pre-warmed starter pistol {} ({} verts, {} tris, {} mats in {} ms)",
                                    rep.title,
                                    rep.vertices,
                                    rep.triangles,
                                    rep.materials,
                                    millis(prewarm_started.elapsed()),
                                );
                                prewarmed_starter_pistol_visual = Some(visual.with_key(
                                    ow_host::viewmodel::WeaponVisualKey::from_slot(starter_slot),
                                ));
                            }
                            Err(e) => {
                                println!(
                                    "weapons (3D Gestalt): unarmed start (starter pistol pre-warm skipped: {e})"
                                );
                            }
                        }
                    } else {
                        println!(
                            "weapons (3D Gestalt): unarmed start (waiting for Ep1_WeaponLocker pickup)"
                        );
                    }
                    return ow_host::viewmodel::LoadoutVisuals::new(Vec::new());
                }
                let weap_started = Instant::now();
                let (visuals, reports) = if loadout_used_dlc_scope && has_dlc_roots {
                    match DlcWeaponContext::open(&install_ref.cooked) {
                        Ok(mut ctx) => {
                            let res = ow_host::viewmodel::load_loadout_visuals(
                                loadout,
                                &mut ctx.defs,
                                &mut ctx.space,
                                &ctx.scene,
                                &mut ctx.library,
                            );
                            dlc_weapon_ctx = Some(ctx);
                            res
                        }
                        Err(e) => {
                            println!("weapons (DLC DefStore fallback unavailable): {e}");
                            dlc_weapon_failed = true;
                            ow_host::viewmodel::load_loadout_visuals(
                                loadout,
                                &mut local_defs,
                                &mut local_space,
                                scene_ref,
                                &mut local_library,
                            )
                        }
                    }
                } else {
                    let (base_visuals, base_reports) = ow_host::viewmodel::load_loadout_visuals(
                        loadout,
                        &mut local_defs,
                        &mut local_space,
                        scene_ref,
                        &mut local_library,
                    );
                    let needs_dlc_fallback = has_dlc_roots
                        && loadout
                            .slots
                            .iter()
                            .enumerate()
                            .zip(base_reports.iter())
                            .any(|((idx, slot), rep)| {
                                slot_needs_dlc_fallback(slot, base_visuals.slot(idx), rep)
                            });
                    if needs_dlc_fallback {
                        match DlcWeaponContext::open(&install_ref.cooked) {
                            Ok(mut ctx) => {
                                let res = ow_host::viewmodel::load_loadout_visuals(
                                    loadout,
                                    &mut ctx.defs,
                                    &mut ctx.space,
                                    &ctx.scene,
                                    &mut ctx.library,
                                );
                                dlc_weapon_ctx = Some(ctx);
                                res
                            }
                            Err(e) => {
                                println!("weapons (DLC DefStore fallback unavailable): {e}");
                                dlc_weapon_failed = true;
                                (base_visuals, base_reports)
                            }
                        }
                    } else {
                        (base_visuals, base_reports)
                    }
                };
                println!(
                    "weapons (3D Gestalt): assembled {}/{} slots in {} ms",
                    visuals.assembled_count(),
                    visuals.slot_count(),
                    millis(weap_started.elapsed()),
                );
                for rep in &reports {
                    match &rep.note {
                        Some(note) if rep.vertices == 0 => {
                            println!(
                                "  [{}] {} ({}): skipped ({note})",
                                rep.slot_index + 1,
                                rep.title,
                                rep.weapon_type
                            );
                        }
                        _ => {
                            println!(
                                "  [{}] {} ({}): {} verts, {} tris, {} sections, {} mats ({} diffuse, {} normal), muzzle={}",
                                rep.slot_index + 1,
                                rep.title,
                                rep.weapon_type,
                                rep.vertices,
                                rep.triangles,
                                rep.sections,
                                rep.materials,
                                rep.diffuse_textures,
                                rep.normal_textures,
                                rep.has_muzzle_socket,
                            );
                        }
                    }
                }
                visuals
            });
            let dlc_packages = dlc_weapon_ctx
                .take()
                .map(|ctx| ctx.defs.packages().preview_clone());
            Ok((
                arms,
                weapon_visuals,
                prewarmed_starter_pistol_visual,
                dlc_packages,
                dlc_weapon_failed,
                local_library.textures,
                arms_stage_t.elapsed(),
            ))
        });

        // Branch C: Doors + AmbientVfx + StoryPortals + Cooked Chapter Anchors.
        let aux_h = scope.spawn(move || {
            let aux_defs = DefStore::new(
                pkgs_for_world_aux,
                IdentityPolicy::FirstInScanOrder,
                ParityMode::Off,
            );
            let doors = if fast_menu_mode {
                ow_host::doors::DoorsState::empty()
            } else {
                let d = ow_host::doors::DoorsState::from_scene(scene_ref, collision_ref);
                println!("doors: {} interactive door(s) discovered", d.len());
                d
            };
            let ambient_vfx = ow_host::ambient_vfx::AmbientVfxState::from_scene_excluding(
                &aux_defs,
                scene_ref,
                excluded_ref,
            );
            let biome_snow = ow_host::fast_travel_station::map_zone_profile_for(map_ref)
                .atmosphere_hint()
                .snowfall_intensity;
            let snow = ambient_vfx.snowfall_intensity().max(biome_snow);
            let ambient_vfx = ambient_vfx.with_snowfall_intensity(snow);
            println!("{}", ambient_vfx.summary());
            let cooked_particle_systems = if fast_menu_mode {
                Vec::new()
            } else {
                let placed = ow_host::cooked_particles::collect_placed_cooked_systems(
                    &aux_defs,
                    scene_ref,
                    &ambient_vfx,
                );
                if !placed.is_empty() {
                    println!(
                        "cooked particles: {} world ParticleSystem placement(s) bound to VfxState",
                        placed.len(),
                    );
                }
                placed
            };

            let story_portals = if !is_menu_map {
                ow_host::fast_travel_station::LevelTravelPortalSet::from_scene_or_builtin(
                    scene_ref,
                    &aux_defs,
                    map_ref,
                )
            } else {
                ow_host::fast_travel_station::LevelTravelPortalSet::empty()
            };
            if !story_portals.portals().is_empty() {
                println!(
                    "story portals (STORY-C3): {} portal(s) ready for {map_ref}",
                    story_portals.portals().len(),
                );
            }

            let map_leaf_lower = map_ref
                .trim()
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(map_ref)
                .to_ascii_lowercase();
            let map_stem_lower = map_leaf_lower
                .strip_suffix(".upk")
                .unwrap_or(&map_leaf_lower);
            let (cooked_ch1_anchors, cooked_eye_rip_matinee) = if !is_menu_map
                && matches!(
                    map_stem_lower,
                    "glacial_p" | "glacial" | "glacialintro_p" | "glacialintro" | "windshearwaste"
                ) {
                let anchors = ow_host::early_campaign::discover_cooked_chapter1_anchors(scene_ref);
                let eye_rip =
                    ow_host::early_campaign::discover_cooked_chapter1_eye_rip_matinee(scene_ref);
                println!(
                    "chapter1 anchors: claptrap_hub={}, pistol_cabinet={}, power_switch={}, knuckle_dragger={}, eye_rip_matinee={}",
                    anchors.claptrap_hub.is_some(),
                    anchors.pistol_cabinet.is_some(),
                    anchors.power_switch.is_some(),
                    anchors.knuckle_dragger.is_some(),
                    eye_rip.is_some(),
                );
                (Some(anchors), eye_rip)
            } else {
                (None, None)
            };
            let cooked_ch2_anchors = if !is_menu_map
                && matches!(map_stem_lower, "southernshelf_p" | "southernshelf" | "liarsberg")
            {
                let anchors = ow_host::early_campaign::discover_cooked_chapter2_anchors(scene_ref);
                println!(
                    "chapter2 anchors: hammerlock={}, boom_bewm={}, captain_flynt={}, liars_berg_switch={}",
                    anchors.hammerlock.is_some(),
                    anchors.boom_bewm_arena.is_some(),
                    anchors.captain_flynt_arena.is_some(),
                    anchors.liars_berg_switch.is_some(),
                );
                Some(anchors)
            } else {
                None
            };
            let cooked_ch3_anchors = if !is_menu_map
                && matches!(map_stem_lower, "ice_p" | "ice" | "threehornsdivide")
            {
                let anchors = ow_host::early_campaign::discover_cooked_chapter3_anchors(scene_ref);
                println!(
                    "chapter3 anchors: catch_a_ride={}, reiss_camp={}, sanctuary_gate={}",
                    anchors.catch_a_ride_terminal.is_some(),
                    anchors.reiss_camp.is_some(),
                    anchors.sanctuary_gate.is_some(),
                );
                Some(anchors)
            } else {
                None
            };
            let cooked_sanctuary_anchors = if !is_menu_map
                && matches!(map_stem_lower, "sanctuary_p" | "sanctuary" | "sanctuaryair_p")
            {
                let anchors =
                    ow_host::early_campaign::discover_cooked_sanctuary_anchors_from_scene(scene_ref);
                let named_npcs = [
                    anchors.marcus.is_some(),
                    anchors.hammerlock.is_some(),
                    anchors.claptrap.is_some(),
                    anchors.roland.is_some(),
                    anchors.lilith.is_some(),
                    anchors.tannis.is_some(),
                    anchors.zed.is_some(),
                    anchors.scooter.is_some(),
                    anchors.moxxi.is_some(),
                    anchors.crazy_earl.is_some(),
                ]
                .into_iter()
                .filter(|&b| b)
                .count();
                println!(
                    "sanctuary anchors: npcs={named_npcs}/10, firing_range={}, patrol_loops={}",
                    anchors.firing_range_anchor.is_some(),
                    anchors.patrol_loops.len(),
                );
                Some(anchors)
            } else {
                None
            };
            (
                doors,
                ambient_vfx,
                cooked_particle_systems,
                story_portals,
                cooked_ch1_anchors,
                cooked_eye_rip_matinee,
                cooked_ch2_anchors,
                cooked_ch3_anchors,
                cooked_sanctuary_anchors,
            )
        });

        // Branch A: Materials, Lights, PostProcess LUT, Lightmaps, Terrain, BSP run on the current
        // loader thread concurrently with Branch B (`arms_h`) and Branch C (`aux_h`), keeping `!Send`
        // `&mut DefStore` / `&mut ObjectSpace` strictly on this thread.
        let mat_light_res = {
            let read_started = Instant::now();
            let mut library = MaterialLibrary::read(&mut defs, &mut space, scene_ref);
            if !library.decals.is_empty() {
                println!(
                    "allowlisted graffiti decals: {} projection(s) decoded for DrawPlan",
                    library.decals.len()
                );
            }
            let mut lights = SceneLights::read(&mut defs, &mut space, scene_ref);
            let lighting = Lighting::from_scene(&lights);
            let has_bounded_pp = !lights.bounded_post_process_volumes.is_empty();
            let post_process = if has_bounded_pp {
                println!(
                    "post-process volumes: {} bounded volume(s) wired for per-camera stacking",
                    lights.bounded_post_process_volumes.len()
                );
                Some(lights.post_process_for_camera(spawn_eye_f32))
            } else {
                lights.post_process.clone()
            };
            let post_process_lut = match post_process.as_ref() {
                Some(pp) => {
                    println!("{}", pp.summary());
                    match ow_host::lighting::decode_color_grading_lut(&defs, scene_ref, pp) {
                        Ok(Some(tex)) => {
                            let (w, h) = tex.mips.first().map_or((0, 0), |m| (m.width, m.height));
                            println!("post-process LUT decoded: {w}x{h} ({} mips)", tex.mips.len());
                            Some(tex)
                        }
                        Ok(None) => None,
                        Err(e) => {
                            println!("post-process LUT decode note: {e}");
                            None
                        }
                    }
                }
                None => {
                    println!("post-process: none decoded (using clean-room defaults)");
                    None
                }
            };
            let baked =
                SceneLighting::read(&defs, scene_ref, lights.sun.as_ref().and_then(|s| s.light_guid));
            let mut terrains = scene_ref.decode_terrains_excluding(&defs, excluded_ref);
            library.prepare_terrain_textures(&mut defs, &mut space, scene_ref, &mut terrains.meshes);
            let bsp = scene_ref.decode_bsp_batches_excluding(
                &defs,
                &ow_assets::bsp::BspBatchOptions::default(),
                excluded_ref,
            );
            let bsp_materials =
                library.prepare_bsp_materials(&mut defs, &mut space, scene_ref, &bsp.batches);
            let dynamic_lights = std::mem::take(&mut lights.dynamic_lights);
            let bounded_pp_lights = has_bounded_pp.then(|| Box::new(lights.clone()));
            let extended_track_count = lights
                .day_night_extended
                .as_ref()
                .map_or(0, ow_host::daynight::DayNightExtendedCurves::track_count);
            let day_night_runtime = if let Some(cycle) = lights.day_night.clone() {
                let start_t = cycle.initial_time_for_map(map_ref);
                let live_enabled = !is_menu_map
                    && (ow_host::daynight::should_apply_initial_on_load(map_ref)
                        || extended_track_count > 0);
                println!(
                    "day/night (PERF-1 / S2-2): decoded {} core + {} extended Matinee tracks (duration {}s, start {}s, live={})",
                    cycle.track_count(),
                    extended_track_count,
                    ow_core::fmt::fmt_f(f64::from(cycle.sanitized_duration()), 1),
                    ow_core::fmt::fmt_f(f64::from(start_t), 2),
                    live_enabled,
                );
                if live_enabled {
                    Some((Box::new(lights), cycle, start_t))
                } else {
                    None
                }
            } else {
                None
            };
            println!(
                "materials and lights read in {} ms: {} materials, {} dynamic lights; exposure {}; {} components with baked lighting",
                millis(read_started.elapsed()),
                library.materials.len(),
                dynamic_lights.len(),
                lighting.exposure,
                baked.components.len()
            );
            println!(
                "terrain: {} meshes, {} tris; bsp: {} batches, {} tris",
                terrains.meshes.len(),
                terrains.total_triangles(),
                bsp.batches.len(),
                bsp.total_triangles()
            );
            (
                library,
                lighting,
                post_process,
                post_process_lut,
                baked,
                terrains,
                bsp,
                bsp_materials,
                dynamic_lights,
                bounded_pp_lights,
                day_night_runtime,
                read_started.elapsed(),
            )
        };

        (
            mat_light_res,
            arms_h.join().unwrap_or_else(|_| {
                Err((
                    ExitCode::FAILURE,
                    "arms/weapons preload worker panicked".to_string(),
                ))
            }),
            aux_h.join().unwrap_or_else(|_| {
                (
                    ow_host::doors::DoorsState::empty(),
                    ow_host::ambient_vfx::AmbientVfxState::empty(),
                    Vec::new(),
                    ow_host::fast_travel_station::LevelTravelPortalSet::empty(),
                    None,
                    None,
                    None,
                    None,
                    None,
                )
            }),
        )
    });

    let (
        mut library,
        lighting,
        post_process,
        post_process_lut,
        baked,
        terrains,
        bsp,
        bsp_materials,
        dynamic_lights,
        bounded_pp_lights,
        day_night_runtime,
        mat_elapsed,
    ) = mat_light_res;
    let (
        arms,
        weapon_visuals,
        prewarmed_starter_pistol_visual,
        dlc_packages,
        dlc_weapon_failed,
        arms_extra_textures,
        arms_elapsed,
    ) = arms_weapons_res?;
    for (k, v) in arms_extra_textures {
        if !library.textures.contains_key(&k) {
            library.textures.insert(k, v);
        }
    }
    let (
        doors,
        ambient_vfx,
        cooked_particle_systems,
        story_portals,
        cooked_ch1_anchors,
        cooked_eye_rip_matinee,
        cooked_ch2_anchors,
        cooked_ch3_anchors,
        cooked_sanctuary_anchors,
    ) = aux_res;
    if profile_startup {
        eprintln!(
            "[STARTUP_PROFILE] STAGE parallel_mat_arms_aux_ms={} (mat_ms={}, arms_weap_ms={})",
            ow_core::fmt::fmt_f(parallel_stage_started.elapsed().as_secs_f64() * 1000.0, 2),
            ow_core::fmt::fmt_f(mat_elapsed.as_secs_f64() * 1000.0, 2),
            ow_core::fmt::fmt_f(arms_elapsed.as_secs_f64() * 1000.0, 2),
        );
    }
    if loading_cancelled(progress) {
        return Err((ExitCode::SUCCESS, String::new()));
    }
    update_loading_stage(progress, 0.58, "Preparing world, weapons & UI...");
    // Join background GameplayWorld bring-up when required synchronously (scripted / `--world-pawns`).
    if let Some(handle) = startup_workers.async_world_handle.take() {
        gameplay = match handle.join() {
            Ok(Ok((link, summary))) => {
                print!("{}", summary.text());
                let pawns = summary.pawns.clone();
                Some((link, pawns))
            }
            Ok(Err(e)) => {
                eprintln!(
                    "world: bring-up stopped ({e}); continuing windowed --play on scene collision + loadout runtime (UNVERIFIED fallback)"
                );
                None
            }
            Err(_) => {
                eprintln!(
                    "world: bring-up thread panicked; continuing windowed --play on scene collision + loadout runtime (UNVERIFIED fallback)"
                );
                None
            }
        };
    }
    // Third-person pawns, through the same store and object space (lane H-PAWNS), and the loaded world's placed
    // pawns from their archetypes (lane H-WORLD): the look is read through the scene's store, never the world's.
    let mut world_drawn = Vec::new();
    if !window.world_pawns.is_empty()
        && let Some((_, placed)) = &gameplay
    {
        for actor in placed {
            let Some(archetype) = &actor.archetype else {
                println!("world pawn {} not drawn: its export names no archetype", actor.path);
                continue;
            };
            let Some(at) = ow_host::anim::pawns::world_placement(actor.location, actor.rotation) else {
                println!("world pawn {} not drawn: its location is not finite", actor.path);
                continue;
            };
            match ow_host::anim::pawns::load_archetype(&mut defs, &mut space, &actor.path, archetype, &window.world_pawns, at) {
                Ok(pawn) => world_drawn.push(pawn),
                Err(e) => println!("world pawn {} not drawn: {e}", actor.path),
            }
        }
    }
    let pawns = if window.pawns.is_empty() && world_drawn.is_empty() && gameplay.is_none() {
        None
    } else {
        let mut loaded = world_drawn;
        for arg in &window.pawns {
            let Some(kind) = ow_host::anim::pawns::kind(&arg.kind) else {
                return Err((ExitCode::from(2), format!("ow-host: --pawn {}: not a known pawn (bullymong, maya)", arg.kind)));
            };
            let Some(actor) = ow_host::anim::pawns::actor_placement(arg.location, arg.yaw_degrees) else {
                return Err((ExitCode::from(2), format!("ow-host: --pawn {}: the placement is not finite", arg.kind)));
            };
            match ow_host::anim::pawns::load(&mut defs, &mut space, kind, std::slice::from_ref(&arg.dir), actor) {
                Ok(pawn) => loaded.push(pawn),
                Err(e) => {
                    return Err((
                        ExitCode::from(1),
                        format!("ow-host: loading pawn {} from {}: {e}", arg.kind, arg.dir.display()),
                    ));
                }
            }
        }
        let layer = ow_host::anim::pawns::PawnLayer::new(loaded);
        for line in layer.summary() {
            println!("{line}");
        }
        Some(layer)
    };
    // Release the map's `ObjectSpace` immediately on the loader thread; any `--world-pawns` runtime
    // spawner starts with a clean `ObjectSpace` on the main thread alongside the shared `PackageStore`.
    drop(space);
    if loading_cancelled(progress) {
        return Err((ExitCode::SUCCESS, String::new()));
    }
    update_loading_stage(progress, 0.65, "Preparing world, weapons & UI...");
    let (loot_state, mut vendors_state, pre_wd2_registry, pre_container_socket_poses, pre_text_catalog) = if fast_menu_mode {
        (
            ow_host::loot::LootWorldState::empty(),
            ow_host::vendors::VendorsState::empty(),
            None,
            None,
            None,
        )
    } else if let Some(handle) = startup_workers.weapon_vendor_handle.take() {
        let phase2_out = handle.join().ok().flatten().map(|b| *b);
        match phase2_out {
            Some(ParallelVendorPhase2Out {
                loot_vendors: Ok((treasure_containers, vendors, elapsed)),
                wd2_registry,
                container_socket_poses,
                text_catalog,
            }) => {
                let mut loot = ow_host::loot::LootWorldState::from_scene_with_collision(&scene, Some(&collision));
                loot.extend_containers(treasure_containers);
                let loot = loot.with_weapon_pool(pre_loot_weapon_pool.take().unwrap_or_default());
                let pool_summaries = vendors.pool_roll_summaries();
                let pool_machines = pool_summaries.iter().filter(|s| s.rolled_from_pools).count();
                let total_pool_drops: usize = pool_summaries.iter().map(|s| s.pool_drop_count).sum();
                let weapon_drops: usize = pool_summaries.iter().map(|s| s.weapon_drops).sum();
                let gear_drops: usize = pool_summaries.iter().map(|s| s.gear_drops).sum();
                let ammo_drops: usize = pool_summaries.iter().map(|s| s.ammo_drops).sum();
                let health_drops: usize = pool_summaries.iter().map(|s| s.health_drops).sum();
                println!(
                    "loot & vendors in {} ms: {} loot container(s), {} vending machine(s) ({pool_machines} rolled from BL2 ItemPools: {total_pool_drops} drops [weapons={weapon_drops}, gear={gear_drops}, ammo={ammo_drops}, health={health_drops}]), restock {} s",
                    millis(elapsed),
                    loot.container_count(),
                    vendors.len(),
                    ow_core::fmt::fmt_f(f64::from(vendors.reset_interval_seconds()), 0),
                );
                (
                    loot,
                    vendors,
                    Some(wd2_registry),
                    Some(container_socket_poses),
                    Some(text_catalog),
                )
            }
            Some(ParallelVendorPhase2Out {
                loot_vendors: Err(e),
                wd2_registry,
                container_socket_poses,
                text_catalog,
            }) => {
                println!("loot & vendors: MapView unavailable ({e}); falling back to scene-only containers");
                (
                    ow_host::loot::LootWorldState::from_scene_with_collision(&scene, Some(&collision)),
                    ow_host::vendors::VendorsState::empty(),
                    Some(wd2_registry),
                    Some(container_socket_poses),
                    Some(text_catalog),
                )
            }
            None => {
                println!("loot & vendors: worker unavailable; falling back to scene-only containers");
                (
                    ow_host::loot::LootWorldState::from_scene_with_collision(&scene, Some(&collision)),
                    ow_host::vendors::VendorsState::empty(),
                    None,
                    None,
                    None,
                )
            }
        }
    } else {
        let interact_started = Instant::now();
        let level_names: Vec<&str> = scene.levels.iter().map(|l| l.name.as_str()).collect();
        let scoped_census = ow_host::loot::build_scoped_interactive_map_census(&install.cooked, &level_names);
        match ow_mission::vendors::MapView::open_for_mode(
            &scoped_census,
            &install.root,
            &map,
            ParityMode::Off,
        ) {
            Ok(map_view) => {
                let weapon_pool = pre_loot_weapon_pool.take().unwrap_or_else(|| {
                    ow_host::loadout::roll_weapon_pool(
                        &install.cooked,
                        ow_host::loot::DEFAULT_LOOT_SEED,
                        campaign_profile.level,
                        16,
                        &[],
                    )
                });
                let loot = ow_host::loot::LootWorldState::from_scene_and_map(
                    &scene,
                    Some(&collision),
                    &map_view,
                )
                .with_weapon_pool(weapon_pool.clone());
                let vendors = ow_host::vendors::VendorsState::from_map_view_with_pools_and_context(
                    &map_view,
                    &install.cooked,
                    i32::try_from(campaign_profile.level.max(1))
                        .unwrap_or(ow_host::vendors::DEFAULT_VENDOR_LEVEL),
                    ow_host::loot::DEFAULT_LOOT_SEED as u32,
                    weapon_pool,
                    Some(defs.packages().preview_clone()),
                    None,
                );
                let pool_summaries = vendors.pool_roll_summaries();
                let pool_machines = pool_summaries.iter().filter(|s| s.rolled_from_pools).count();
                let total_pool_drops: usize = pool_summaries.iter().map(|s| s.pool_drop_count).sum();
                let weapon_drops: usize = pool_summaries.iter().map(|s| s.weapon_drops).sum();
                let gear_drops: usize = pool_summaries.iter().map(|s| s.gear_drops).sum();
                let ammo_drops: usize = pool_summaries.iter().map(|s| s.ammo_drops).sum();
                let health_drops: usize = pool_summaries.iter().map(|s| s.health_drops).sum();
                println!(
                    "loot & vendors in {} ms: {} loot container(s), {} vending machine(s) ({pool_machines} rolled from BL2 ItemPools: {total_pool_drops} drops [weapons={weapon_drops}, gear={gear_drops}, ammo={ammo_drops}, health={health_drops}]), restock {} s",
                    millis(interact_started.elapsed()),
                    loot.container_count(),
                    vendors.len(),
                    ow_core::fmt::fmt_f(f64::from(vendors.reset_interval_seconds()), 0),
                );
                (loot, vendors, None, None, None)
            }
            Err(e) => {
                println!("loot & vendors: MapView unavailable ({e}); falling back to scene-only containers");
                (
                    ow_host::loot::LootWorldState::from_scene_with_collision(&scene, Some(&collision)),
                    ow_host::vendors::VendorsState::empty(),
                    None,
                    None,
                    None,
                )
            }
        }
    };
    let mut plan = DrawPlan::build_lit_excluding(&scene, Some(&library), Some(&baked), &excluded_levels);
    let pillar_textures = if let Some(pillar) = pillar {
        pillar.append_to_draw_plan(&mut plan);
        pillar.textures
    } else {
        ow_core::DetMap::new()
    };
    let skeletal_prop_textures = if !sanctuary_skeletal_props.is_empty() {
        ow_host::sanctuary_pillar::append_sanctuary_skeletal_props_to_draw_plan(
            &sanctuary_skeletal_props,
            &mut plan,
        );
        sanctuary_skeletal_props.textures
    } else {
        ow_core::DetMap::new()
    };
    let vendor_textures = if !fast_menu_mode && !vendors_state.is_empty() {
        let loaded_mesh = vendors_state.load_visuals_from_scene(&scene, &defs);
        vendors_state.append_to_draw_plan(&mut plan);
        let vendor_source = u32::try_from(labels.len()).unwrap_or(u32::MAX);
        let vendor_brushes = vendors_state.collision_brushes(vendor_source);
        let v_brush_count = vendor_brushes.len();
        if v_brush_count > 0 {
            labels.push("Prop_VendingMachines.Meshes.Skel_WeaponVendingMachine".to_string());
            let mut all_brushes = collision.world.brushes().to_vec();
            all_brushes.extend(vendor_brushes);
            collision.world = ow_host::movement::collide::CollisionWorld::new(all_brushes);
        }
        println!(
            "vending machines 3D: mesh_decoded={loaded_mesh}, cabinets={}, textures={}, collision_brushes={v_brush_count}",
            vendors_state.visual_machine_count(),
            vendors_state.textures().len(),
        );
        vendors_state.textures().clone()
    } else {
        ow_core::DetMap::new()
    };
    fast_travel_stations.append_to_draw_plan(&mut plan);
    let ft_textures = fast_travel_stations.textures().clone();
    println!(
        "draw plan: {} drawn ({} excluded-level), {} batches, {} section instances; eye {} uu above the pawn's centre, world FOV {} deg horiz ({} deg vert), step {} s, at most {} steps a frame",
        plan.stats.drawn,
        plan.stats.excluded_level,
        plan.batches.len(),
        plan.stats.instances,
        ow_core::fmt::fmt_f(mover.params.base_eye_height, 0),
        ow_core::fmt::fmt_f(window.fov_deg, 1),
        ow_core::fmt::fmt_f(play::vertical_fov_deg_for(window.fov_deg), 2),
        ow_core::fmt::fmt_f(play::step_seconds(), 6),
        play::MAX_STEPS_PER_FRAME
    );
    let wd2_level_names: Vec<String> = scene.levels.iter().map(|l| l.name.clone()).collect();
    let mut pre_ui_meta = startup_workers.ui_meta_handle.take().and_then(|h| h.join().ok());
    let fast_menu_pause_bundle = if !window.no_ui && ui_movies.is_empty() && fast_menu_mode {
        let pause_started = Instant::now();
        Some(
            ow_assets::swf_movie::prepare_pause_menu_swf_bundle(&install.root)
                .map(|bundle| (bundle, pause_started.elapsed()))
                .map_err(|e| e.to_string()),
        )
    } else {
        None
    };
    let pre_ui_swfs = pre_ui_meta.as_mut().and_then(|m| m.ui_swfs.take());
    if loading_cancelled(progress) {
        return Err((ExitCode::SUCCESS, String::new()));
    }
    update_loading_stage(progress, 0.80, "Finalizing world & inventory...");
    let inventory_state = if fast_menu_mode || is_menu_map {
        ow_host::inventory::InventoryState::empty_front_end()
    } else {
        let mut starter_backpack_weapons = Vec::new();
        if campaign_profile.include_starter_backpack_weapons {
            let rolled_pool = pre_backpack_weapon_pool.take().unwrap_or_else(|| {
                let backpack_seed = ow_host::loadout::DEFAULT_LOADOUT_SEED ^ 0x4241_434B_5041_434B;
                ow_host::loadout::roll_weapon_pool(
                    &install.cooked,
                    backpack_seed,
                    campaign_profile.level,
                    6,
                    &[],
                )
            });
            for wanted in [
                ow_host::loadout::WeaponFamily::SniperRifle,
                ow_host::loadout::WeaponFamily::Launcher,
                ow_host::loadout::WeaponFamily::Pistol,
            ] {
                if let Some(slot) = rolled_pool.iter().find(|s| s.weapon_type == wanted) {
                    starter_backpack_weapons.push(slot.clone());
                }
            }
            drop(rolled_pool);
        } else {
            let _ = pre_backpack_weapon_pool.take();
        }
        let (rolled_gear, gear_notes) = pre_starter_gear.take().unwrap_or_else(|| {
            ow_host::gear_visuals::roll_starter_gear_loadout(
                &install.cooked,
                ow_host::gear_visuals::DEFAULT_GEAR_SEED,
                campaign_profile.level,
            )
        });
        let gear_backup_count = if campaign_profile.is_sanctuary_sandbox {
            rolled_gear.backpack.len()
        } else {
            0
        };
        let mut inventory_state = ow_host::inventory::InventoryState::with_campaign_profile(
            &campaign_profile,
            starter_backpack_weapons,
        );
        inventory_state.apply_rolled_gear_for_profile(rolled_gear, &campaign_profile);
        let gear_equipped_count = inventory_state.equipped_gear.iter().flatten().count();
        println!(
            "starter gear (BaseStartupOnly): {gear_equipped_count} equipped, {gear_backup_count} backup ({} fallback notes)",
            gear_notes.len(),
        );
        println!(
            "inventory: {} equipped, {}/{} backpack ({} eridium)",
            play_loadout.as_ref().map_or(0, ow_host::loadout::PlayLoadout::len),
            inventory_state.used(),
            inventory_state.capacity(),
            campaign_profile.starting_eridium,
        );
        inventory_state
    };
    let spawn_location = mover.location;
    let spawn_rotation = mover.view;
    let sanctuary_slice_wiring = if is_sanctuary_map {
        let extracted_mission = match pre_ui_meta.as_mut().and_then(|m| m.sanctuary_mission_def.take()) {
            Some(Ok(def)) => def,
            Some(Err(e)) => {
                println!(
                    "sanctuary slice: Fire Mission extraction unavailable ({e}); using neutral fallback labels"
                );
                None
            }
            None => match ow_assets::mission_log::extract_mission_definition(
                &install.cooked,
                ow_host::sanctuary_slice::SANCTUARY_FIRE_MISSION_PATH,
            ) {
                Ok(def) => def,
                Err(e) => {
                    println!(
                        "sanctuary slice: Fire Mission extraction unavailable ({e}); using neutral fallback labels"
                    );
                    None
                }
            },
        };
        let marcus_pawn_loc = gameplay.as_ref().and_then(|(_, pawns)| {
            pawns.iter().find_map(|p| {
                let is_marcus = p.path.to_ascii_lowercase().contains("marcus")
                    || p.archetype
                        .as_deref()
                        .is_some_and(|a| a.to_ascii_lowercase().contains("marcus"));
                if is_marcus && p.location.iter().all(|c| c.is_finite()) {
                    Some([
                        f64::from(p.location[0]),
                        f64::from(p.location[1]),
                        f64::from(p.location[2]),
                    ])
                } else {
                    None
                }
            })
        });
        let weapons_vendor_loc = vendors_state.machines().iter().find_map(|m| {
            if m.kind == ow_mission::vendors::ShopKind::Weapons
                && m.location.iter().all(|c| c.is_finite())
            {
                // Offset beside Marcus Munitions so Marcus's aim prompt stays distinct from the shop terminal (UNVERIFIED).
                Some([
                    f64::from(m.location[0]) + 120.0,
                    f64::from(m.location[1]),
                    f64::from(m.location[2]),
                ])
            } else {
                None
            }
        });
        let (marcus_loc, marcus_source) = if let Some(loc) = marcus_pawn_loc {
            (loc, "Marcus NPC pawn")
        } else if let Some(loc) = weapons_vendor_loc {
            (loc, "Weapons vending machine")
        } else {
            (
                [spawn_location[0] + 220.0, spawn_location[1], spawn_location[2]],
                "spawn fallback",
            )
        };
        // Host stand-in firing range zone beside Marcus's shop (UNVERIFIED).
        let range_center = [marcus_loc[0] + 380.0, marcus_loc[1] - 160.0, marcus_loc[2]];
        let mission = ow_host::sanctuary_slice::SanctuaryFireMissionState::new(
            extracted_mission,
            marcus_loc,
            range_center,
            ow_host::sanctuary_slice::DEFAULT_RANGE_RADIUS_UU,
        );
        let mut down_runtime = ow_host::down::HostPlayDownRuntime::new(ow_host::down::HostPlayDownConfig {
            respawn_station_location: spawn_location,
            respawn_station_rotation: spawn_rotation,
            ..ow_host::down::HostPlayDownConfig::bl2_live_timings()
        });
        let respawn_loc = pre_ui_meta
            .as_mut()
            .and_then(|m| m.respawn_loc.take())
            .unwrap_or_else(|| ow_host::down::HostPlayDownRuntime::load_respawn_localization(&install.root));
        let loc_from_game = respawn_loc.from_game_install;
        down_runtime.set_respawn_localization(respawn_loc);
        let respawn_station = fast_travel_stations
            .primary_fast_travel()
            .filter(|s| !s.exit_points.is_empty())
            .or_else(|| {
                fast_travel_stations
                    .stations()
                    .iter()
                    .find(|s| s.can_resurrect && !s.exit_points.is_empty())
            });
        if let Some(station) = respawn_station {
            let exits = station.exit_points.iter().map(|ep| {
                let yaw_ru = (f64::from(ep.yaw_deg) * 65536.0 / 360.0).round() as i32;
                ow_host::down::RespawnExitPoint::new(
                    [
                        f64::from(ep.location[0]),
                        f64::from(ep.location[1]),
                        f64::from(ep.location[2]),
                    ],
                    ow_core::units::Rotator::new(0, ow_host::frame::normalize_axis(yaw_ru), 0),
                )
            });
            down_runtime.set_respawn_exit_points(exits);
        }
        let respawn_mode_desc = match window.respawn_speed_mode {
            ow_host::down::RespawnSpeedMode::FastWarp => "FastWarp 2.4s / 0.55s (UNVERIFIED QOL)",
            ow_host::down::RespawnSpeedMode::ClassicBl2 => "Classic BL2 12.3s / 1.8s",
            _ => "Classic BL2",
        };
        println!(
            "sanctuary slice: Fire Mission {:?} (extracted={}) wired at {} + New-U respawn at spawn ({respawn_mode_desc}, localization_from_game={})",
            mission.mission_title(),
            mission.definition().is_some(),
            marcus_source,
            loc_from_game,
        );
        Some((mission, down_runtime))
    } else {
        None
    };
    let (extracted_challenges, travel_destinations, prehydrated_campaign_missions) = if fast_menu_mode {
        (Vec::new(), Vec::new(), None)
    } else if let Some(meta) = pre_ui_meta.take() {
        let meta = *meta;
        let ch = match meta.challenges {
            Ok(defs) => {
                println!(
                    "challenges: extracted {} ChallengeDefinition entries from Startup.upk",
                    defs.len()
                );
                defs
            }
            Err(e) => {
                println!(
                    "challenges: Startup.upk challenge extraction unavailable ({e}); using empty fallback"
                );
                Vec::new()
            }
        };
        let td = meta.travel_destinations;
        println!(
            "fast travel: discovered {} installed destination(s) for {map}",
            td.len()
        );
        (ch, td, Some(meta.campaign_missions))
    } else {
        let ch = match ow_assets::challenges::extract_challenges_from_cooked(&install.cooked) {
            Ok(defs) => {
                println!(
                    "challenges: extracted {} ChallengeDefinition entries from Startup.upk",
                    defs.len()
                );
                defs
            }
            Err(e) => {
                println!(
                    "challenges: Startup.upk challenge extraction unavailable ({e}); using empty fallback"
                );
                Vec::new()
            }
        };
        let mut td =
            ow_host::fast_travel_station::discover_installed_travel_destinations_sorted(&install.cooked);
        let current_map_stem = map
            .strip_suffix("_P")
            .or_else(|| map.strip_suffix("_p"))
            .unwrap_or(&map);
        for dest in &mut td {
            let pkg_stem = dest
                .map_package_name
                .strip_suffix("_P")
                .or_else(|| dest.map_package_name.strip_suffix("_p"))
                .unwrap_or(&dest.map_package_name);
            dest.is_current_map = dest.map_package_name.eq_ignore_ascii_case(&map)
                || pkg_stem.eq_ignore_ascii_case(current_map_stem)
                || dest.station_id.eq_ignore_ascii_case(current_map_stem);
        }
        println!(
            "fast travel: discovered {} installed destination(s) for {map}",
            td.len()
        );
        (ch, td, None)
    };
    let saved_summary = carryover_save.as_ref().map(|s| {
        format!(
            "LV {} {} - {}",
            s.character.level,
            if s.character.character_name.is_empty() {
                "Maya"
            } else {
                s.character.character_name.as_str()
            },
            if s.world.last_map_name.is_empty() {
                map.as_str()
            } else {
                s.world.last_map_name.as_str()
            }
        )
    });
    let (loot_containers, wd2_extracted_count) = if is_menu_map {
        (ow_host::interact::LootContainerRegistry::new(), 0)
    } else {
        let mut regs = pre_wd2_registry.unwrap_or_else(|| {
            ow_host::interact::extract_map_loot_container_registry_from_packages(
                &install.cooked,
                &map_wd2_pkg_paths,
            )
        });
        if regs.is_empty() {
            let map_pkg = map_upk_path
                .as_deref()
                .and_then(|path| ow_package::package::Package::load(path).ok());
            if let Some(pkg) = map_pkg.as_deref() {
                regs = ow_host::interact::LootContainerRegistry::extract_from_package(pkg);
            }
            drop(map_pkg);
        }
        let extracted_count = regs.len();
        if regs.is_empty() {
            let spawn_pos_f32 = [
                spawn_location[0] as f32,
                spawn_location[1] as f32,
                spawn_location[2] as f32,
            ];
            let spawn_yaw_rad =
                (f64::from(spawn_rotation.yaw) * std::f64::consts::TAU / 65536.0) as f32;
            regs = regs.with_fallback_sanctuary_and_map_containers(
                &map,
                spawn_pos_f32,
                spawn_yaw_rad,
            );
        }
        (regs, extracted_count)
    };
    let container_socket_poses = if is_menu_map {
        ow_host::loot_meshes::ContainerSocketPoseTable::new()
    } else {
        pre_container_socket_poses.unwrap_or_else(|| {
            ow_host::loot_meshes::load_container_socket_poses_for_cooked_dir(
                &install.cooked,
                &map_wd2_pkg_paths,
            )
        })
    };
    let text_catalog = if is_menu_map {
        None
    } else {
        let catalog = pre_text_catalog.unwrap_or_else(|| {
            ow_assets::localization::GameTextCatalog::load_for_map(
                &install.cooked,
                &map_wd2_pkg_paths,
            )
        });
        println!(
            "localization: {} subtitles, {} missions, {} prompts, {} discovery area(s), {} cabinet door slot(s)",
            catalog.subtitles.len(),
            catalog.missions.len(),
            catalog.map_text.interaction_prompts.len(),
            catalog.map_text.discovery_areas.len(),
            cabinet_door_slots.len(),
        );
        Some(catalog)
    };
    println!(
        "loot containers (WD2): {} container(s) ready for {map} (extracted={wd2_extracted_count}, socket_templates={})",
        loot_containers.len(),
        container_socket_poses.len(),
    );

    // Move warm `PackageStore` handles (`Arc<Package>` refs) across the thread boundary while
    // dropping `!Send` `DefStore` instances right here on the loader thread.
    let package_store = defs.packages().preview_clone();
    drop(defs);

    // Pre-decode primary `DrawPlan` GPU textures across CPU cores in parallel ONLY when `W6-5`'s
    // on-disk `OWTX` texture pack is cold; warm runs load straight from `.owtx` in `PlayDrawer::attach`!
    let tex_predecode_started = Instant::now();
    let warm_owtx = has_warm_gpu_texture_pack(&install.cooked, &plan);
    let predecoded_gpu_textures = if warm_owtx {
        ow_core::DetMap::new()
    } else {
        predecode_plan_gpu_textures_parallel(
            &package_store,
            &scene,
            &library,
            &baked,
            &plan,
            &[
                &pillar_textures,
                &skeletal_prop_textures,
                &vendor_textures,
                &ft_textures,
            ],
        )
    };
    if warm_owtx {
        println!("gpu textures (W6-5 OWTX disk cache): warm pack found; skipped CPU pre-decode");
    } else {
        println!(
            "gpu textures (parallel pre-decode): {} texture(s) ready in {} ms",
            predecoded_gpu_textures.len(),
            millis(tex_predecode_started.elapsed()),
        );
    }
    if profile_startup {
        eprintln!(
            "[STARTUP_PROFILE] STAGE tex_predecode_ms={} (skipped_warm_owtx={}) prepare_total_ms={}",
            ow_core::fmt::fmt_f(tex_predecode_started.elapsed().as_secs_f64() * 1000.0, 2),
            warm_owtx,
            ow_core::fmt::fmt_f(prepare_started.elapsed().as_secs_f64() * 1000.0, 2),
        );
    }

    // Spawn background pre-warm for the 11 common static world-pickup 3D meshes (ammo/cash/health/eridium)
    // directly from the already-open `Arc<Package>` handles (`0` extra disk reads, `0 ms` render-thread stall
    // on first chest open; Wave 7B / W7-5).
    let static_pickup_catalog_handle = if !fast_menu_mode && !is_menu_map {
        let open_pkgs: Vec<std::sync::Arc<ow_package::package::Package>> = (0..package_store.loaded_count())
            .map(|i| package_store.shared(i as u32))
            .collect();
        if open_pkgs.is_empty() {
            None
        } else {
            Some(ow_host::loot_meshes::StaticPickupCatalogLoadHandle::spawn_from_packages(
                open_pkgs,
                Some(install.cooked.clone()),
            ))
        }
    } else {
        None
    };

    drop(pre_ui_meta);
    drop(startup_workers);
    drop(wd2_level_names);

    update_loading_stage(progress, 0.90, "Uploading to GPU...");
    if let Some(p) = progress {
        p.mark_ready();
    }
    Ok(Box::new(PreparedWindowedPlayMap {
        install,
        map,
        map_upk_path,
        campaign_profile,
        fast_menu_mode,
        front_end,
        save_slot,
        carryover_save,
        saved_summary,
        menu_stage,
        mover,
        collision_world: collision.world,
        labels,
        play_loadout,
        starter_pistol_slot,
        gun,
        fast_travel_stations,
        gameplay_link: gameplay.map(|(link, _)| link),
        pending_gameplay_rx,
        package_store,
        scene,
        library,
        lighting,
        day_night_runtime,
        post_process,
        post_process_lut,
        bounded_pp_lights,
        baked,
        terrain_meshes: terrains.meshes,
        bsp_batches: bsp.batches,
        bsp_materials,
        dynamic_lights,
        arms,
        has_dlc_roots,
        dlc_packages,
        dlc_weapon_failed,
        weapon_visuals,
        prewarmed_starter_pistol_visual,
        pawns,
        doors,
        ambient_vfx,
        cooked_particle_systems,
        loot_state,
        vendors_state,
        plan,
        pillar_textures,
        skeletal_prop_textures,
        vendor_textures,
        ft_textures,
        predecoded_gpu_textures,
        ui_movies,
        pre_ui_swfs,
        fast_menu_pause_bundle,
        inventory_state,
        sanctuary_slice_wiring,
        extracted_challenges,
        prehydrated_campaign_missions,
        world_encounters,
        travel_destinations,
        loot_containers,
        container_socket_poses,
        story_cast_handle,
        loot_container_meshes_handle,
        static_pickup_catalog_handle,
        text_catalog,
        cabinet_door_slots,
        generic_button_slots,
        story_portals,
        cooked_ch1_anchors,
        cooked_eye_rip_matinee,
        cooked_ch2_anchors,
        cooked_ch3_anchors,
        cooked_sanctuary_anchors,
        scripted,
    }))
}

/// Main-thread `< 5 ms` handoff converting a `Send` [`PreparedWindowedPlayMap`] into the live
/// `(PlayWorld, PlayDrawer, InputCollector)` session, constructing `!Send` `Rc` texture/weapon
/// closures, Ruffle UI layer queues, and live audio output stream on the event-loop thread.
fn assemble_windowed_play_session(
    prepared: Box<PreparedWindowedPlayMap>,
    window: &PlayWindow,
    script: Option<ow_host::play::script::PlayScript>,
    stats: Rc<RefCell<ow_host::play::PlayStats>>,
    draw: Rc<RefCell<ow_host::play::PlayDrawReport>>,
    action_bridge: ow_host::play::ActionBridge,
) -> (
    ow_host::play::PlayWorld,
    ow_host::play::PlayDrawer,
    ow_host::play::InputCollector,
) {
    use ow_host::play::ui_layer::WindowedUiLayer;
    use ow_host::play::world_sync::GameplayStep;
    use ow_host::play::{InputCollector, PlayDrawer, PlayWorld};

    let assemble_started = Instant::now();
    let PreparedWindowedPlayMap {
        install,
        map,
        map_upk_path,
        campaign_profile,
        fast_menu_mode,
        front_end,
        save_slot,
        carryover_save,
        saved_summary,
        menu_stage,
        mover,
        collision_world,
        labels,
        play_loadout,
        starter_pistol_slot,
        gun,
        fast_travel_stations,
        gameplay_link,
        pending_gameplay_rx,
        package_store,
        scene,
        library,
        lighting,
        day_night_runtime,
        post_process,
        post_process_lut,
        bounded_pp_lights,
        baked,
        terrain_meshes,
        bsp_batches,
        bsp_materials,
        dynamic_lights,
        arms,
        has_dlc_roots,
        dlc_packages,
        dlc_weapon_failed,
        weapon_visuals,
        prewarmed_starter_pistol_visual,
        pawns,
        doors,
        ambient_vfx,
        cooked_particle_systems,
        loot_state,
        vendors_state,
        plan,
        pillar_textures,
        skeletal_prop_textures,
        vendor_textures,
        ft_textures,
        predecoded_gpu_textures,
        ui_movies,
        pre_ui_swfs,
        fast_menu_pause_bundle,
        inventory_state,
        sanctuary_slice_wiring,
        extracted_challenges,
        prehydrated_campaign_missions,
        world_encounters,
        travel_destinations,
        loot_containers,
        container_socket_poses,
        story_cast_handle,
        loot_container_meshes_handle,
        static_pickup_catalog_handle,
        text_catalog,
        cabinet_door_slots,
        generic_button_slots,
        story_portals,
        cooked_ch1_anchors,
        cooked_eye_rip_matinee,
        cooked_ch2_anchors,
        cooked_ch3_anchors,
        cooked_sanctuary_anchors,
        scripted,
    } = *prepared;

    let defs = DefStore::new(package_store, IdentityPolicy::FirstInScanOrder, ParityMode::Off);
    let defs_cell = Rc::new(RefCell::new(defs));
    let spawner_defs = (!window.world_pawns.is_empty()).then(|| Rc::clone(&defs_cell));
    let spawner_space = (!window.world_pawns.is_empty())
        .then(|| Rc::new(RefCell::new(ow_object::heap::ObjectSpace::new())));
    let cabinet_item1_socket = ow_host::play::extract_cabinet_item1_socket(&scene);
    // Retain a lightweight placement-only `Scene` (stripping heavy CPU meshes/materials/textures/
    // terrains/models) so `PlayDrawer` registers all dynamic actors (e.g. `InterpActor_30`
    // Claptrap's planted shovel) synchronously on Frame 1 with bit-identical `ExportKey`s to
    // `DrawPlan` (Wave 4B Bug #2c).
    let placement_only_scene = ow_assets::scene::Scene {
        map: scene.map.clone(),
        assets: ow_assets::scene::SceneAssets::new(scene.assets.tfc_root.clone()),
        levels: scene.levels.clone(),
        placements: scene.placements.clone(),
        interactive_component_states: scene.interactive_component_states.clone(),
        interactive_object_sockets: scene.interactive_object_sockets.clone(),
        excluded: ow_core::OrderedMap::new(),
        meshes: ow_core::OrderedMap::new(),
        materials: ow_core::OrderedMap::new(),
        textures: ow_core::OrderedMap::new(),
        player_starts: scene.player_starts.clone(),
        lights: ow_core::OrderedMap::new(),
        terrains: ow_core::OrderedMap::new(),
        models: ow_core::OrderedMap::new(),
        gaps: Vec::new(),
    };
    let scene_rc = Rc::new(scene);
    let library_rc = Rc::new(library);
    let baked_rc = Rc::new(baked);
    let pillar_rc = Rc::new(pillar_textures);
    let skeletal_prop_rc = Rc::new(skeletal_prop_textures);
    let vendor_rc = Rc::new(vendor_textures);
    let ft_rc = Rc::new(ft_textures);
    let source = {
        let tex_defs = Rc::clone(&defs_cell);
        let tex_scene = Rc::clone(&scene_rc);
        let tex_lib = Rc::clone(&library_rc);
        let tex_baked = Rc::clone(&baked_rc);
        let tex_pillar = Rc::clone(&pillar_rc);
        let tex_skeletal = Rc::clone(&skeletal_prop_rc);
        let tex_vendor = Rc::clone(&vendor_rc);
        let tex_ft = Rc::clone(&ft_rc);
        Box::new(move |path: &str| {
            if let Some(tex) = tex_pillar.get(path) {
                return Ok(tex.clone());
            }
            if let Some(tex) = tex_skeletal.get(path) {
                return Ok(tex.clone());
            }
            if let Some(tex) = tex_vendor.get(path) {
                return Ok(tex.clone());
            }
            if let Some(tex) = tex_ft.get(path) {
                return Ok(tex.clone());
            }
            texture_or_lighting(&tex_defs.borrow(), &tex_scene, &tex_lib, &tex_baked, path)
        })
    };
    // Move the final stack handles into `gpu_source` so nothing outside `PlayDrawer` retains
    // references to the map's `DefStore`, `Scene`, `MaterialLibrary`, `SceneLighting`, or baked
    // pillar/skeletal/vendor/FT textures: once `PlayDrawer::attach` finishes GPU upload and drops
    // `textures` + `gpu_textures`, all decoded map UPK buffers are freed immediately before gameplay frame 1.
    let predecoded_gpu_cell = RefCell::new(predecoded_gpu_textures);
    let gpu_source = Box::new(move |path: &str| {
        if let Some(tex) = predecoded_gpu_cell.borrow_mut().remove(path) {
            return Ok(tex);
        }
        if let Some(tex) = pillar_rc.get(path) {
            return Ok(ow_assets::texture::GpuTexture::Rgba(tex.clone()));
        }
        if let Some(tex) = skeletal_prop_rc.get(path) {
            return Ok(ow_assets::texture::GpuTexture::Rgba(tex.clone()));
        }
        if let Some(tex) = vendor_rc.get(path) {
            return Ok(ow_assets::texture::GpuTexture::Rgba(tex.clone()));
        }
        if let Some(tex) = ft_rc.get(path) {
            return Ok(ow_assets::texture::GpuTexture::Rgba(tex.clone()));
        }
        texture_or_lighting_for_gpu(&defs_cell.borrow(), &scene_rc, &library_rc, &baked_rc, path)
    });

    let end_shot = window.screenshot.as_ref().map(|p| {
        let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        p.with_file_name(format!("{stem}_end.png"))
    });
    let native_arms_active = arms
        .as_ref()
        .is_some_and(ow_host::anim::arms::ArmsLayer::has_native_clips);
    let mut drawer = PlayDrawer::new(
        plan,
        lighting,
        source,
        window.size,
        window.screenshot.clone().map(|p| (u64::from(args::SCREENSHOT_FRAME), p)),
        end_shot,
        Rc::clone(&draw),
    )
    .with_post_process(post_process, post_process_lut)
    .with_gpu_textures(gpu_source)
    .with_dynamic_lights(dynamic_lights)
    .with_terrain(terrain_meshes)
    .with_bsp(bsp_batches, bsp_materials)
    .with_arms(arms)
    .with_weapons(weapon_visuals)
    .with_pawns(pawns)
    .with_ambient_vfx(ambient_vfx)
    .with_cooked_particles(&cooked_particle_systems)
    .with_fov_deg(window.fov_deg)
    .with_map_name(map.clone())
    .with_cooked(Some(install.cooked.clone()))
    .with_angel_vog_movies_root(&install.root)
    .with_inventory_prewarm(!fast_menu_mode)
    .with_dynamic_actor_scene(placement_only_scene);
    if let Some(starter_visual) = prewarmed_starter_pistol_visual {
        drawer = drawer.with_prewarmed_weapon_slot(starter_visual);
    }
    if let Some((base_lights, cycle, start_t)) = day_night_runtime {
        drawer = drawer.with_day_night(*base_lights, cycle, start_t);
    }
    if let Some(pp_lights) = bounded_pp_lights {
        drawer = drawer.with_scene_lights_post_process(*pp_lights);
    }
    if let Some(loadout) = play_loadout.as_ref() {
        drawer = drawer.with_prewarm_loadout_slots(loadout.slots.clone());
    }
    if let Some(handle) = story_cast_handle {
        drawer = drawer.with_story_cast_handle(handle);
    }
    if let Some(handle) = loot_container_meshes_handle {
        drawer = drawer.with_loot_container_meshes_handle(handle);
    }
    if let Some(handle) = static_pickup_catalog_handle {
        drawer = drawer.with_static_pickup_catalog_handle(handle);
    }
    // Live windowed `--play`: offload uncached 3D world-pickup weapon/gear decodes to a persistent
    // background worker thread (holding its own `!Send` `RuntimeWeaponGearContext`) so opening
    // chests or killing bosses NEVER stalls the render thread (`0.0 ms`, Wave 7B / W7-5; scripted
    // captures keep synchronous decode for deterministic single-frame shots).
    if !fast_menu_mode && !scripted {
        let async_cooked = install.cooked.clone();
        let (req_tx, req_rx) =
            std::sync::mpsc::channel::<ow_host::loot_meshes::PickupDecodeRequest>();
        let (res_tx, res_rx) =
            std::sync::mpsc::channel::<ow_host::loot_meshes::PickupDecodeResponse>();
        if std::thread::Builder::new()
            .name("ow-world-pickup-decode".into())
            .spawn(move || {
                let mut async_ctx: Option<Box<RuntimeWeaponGearContext>> = None;
                let mut async_failed = false;
                let mut async_gear_base_cache: ow_core::DetMap<
                    String,
                    ow_assets::skeletal_lods::NativeSkeletalMesh,
                > = ow_core::DetMap::new();
                while let Ok(req) = req_rx.recv() {
                    let built = if async_failed {
                        None
                    } else {
                        if async_ctx.is_none() {
                            match RuntimeWeaponGearContext::open(&async_cooked) {
                                Ok(ctx) => async_ctx = Some(ctx),
                                Err(_) => {
                                    async_failed = true;
                                }
                            }
                        }
                        async_ctx.as_deref_mut().and_then(|ctx| match &req {
                            ow_host::loot_meshes::PickupDecodeRequest::Gear {
                                spec,
                                rarity_color,
                            } => ow_host::gear_visuals::assemble_gear_visual_with_cache(
                                &async_cooked,
                                &mut ctx.defs,
                                &mut ctx.space,
                                &ctx.scene,
                                &mut ctx.library,
                                spec,
                                *rarity_color,
                                Some(ow_host::loot_meshes::WORLD_PICKUP_MIP_CAP),
                                None,
                                &mut async_gear_base_cache,
                            )
                            .ok(),
                            ow_host::loot_meshes::PickupDecodeRequest::Weapon { slot, .. } => {
                                let prev_cap = ctx.library.set_max_decode_mip_dim(Some(
                                    ow_host::loot_meshes::WORLD_PICKUP_MIP_CAP,
                                ));
                                let res = ow_host::viewmodel::assemble_weapon_slot_visual(
                                    0,
                                    slot,
                                    &mut ctx.defs,
                                    &mut ctx.space,
                                    &ctx.scene,
                                    &mut ctx.library,
                                    &mut ctx.base_cache,
                                );
                                ctx.library.set_max_decode_mip_dim(prev_cap);
                                res.ok().map(|(visual, _)| visual)
                            }
                        })
                    };
                    let resp = ow_host::loot_meshes::PickupDecodeResponse::from_request(&req, built);
                    if res_tx.send(resp).is_err() {
                        break;
                    }
                }
            })
            .is_ok()
        {
            drawer = drawer.with_async_pickup_channel(req_tx, res_rx);
        }
    }

    let dlc_weapon_ctx: Rc<RefCell<Option<Box<DlcWeaponContext>>>> = Rc::new(RefCell::new(
        dlc_packages.map(|pkgs| DlcWeaponContext::from_packages(&install.cooked, pkgs)),
    ));
    let dlc_weapon_failed: Rc<RefCell<bool>> = Rc::new(RefCell::new(dlc_weapon_failed));
    let runtime_wg_ctx: Rc<RefCell<Option<Box<RuntimeWeaponGearContext>>>> = Rc::new(RefCell::new(None));
    let runtime_wg_failed: Rc<RefCell<bool>> = Rc::new(RefCell::new(false));
    {
        let wb_cooked = install.cooked.clone();
        let wb_ctx = Rc::clone(&runtime_wg_ctx);
        let wb_failed = Rc::clone(&runtime_wg_failed);
        let wb_dlc_ctx = Rc::clone(&dlc_weapon_ctx);
        let wb_dlc_failed = Rc::clone(&dlc_weapon_failed);
        drawer = drawer.with_weapon_builder(Box::new(move |slot_idx, slot| {
            if wb_dlc_ctx.borrow().is_some()
                && let Some(visual) = try_assemble_dlc_weapon_slot(
                    &wb_cooked,
                    &wb_dlc_ctx,
                    &wb_dlc_failed,
                    slot_idx,
                    slot,
                    None,
                )
            {
                return Ok(visual);
            }
            let base_res = with_runtime_weapon_gear_ctx(&wb_cooked, &wb_ctx, &wb_failed, |ctx| {
                ow_host::viewmodel::assemble_weapon_slot_visual(
                    slot_idx,
                    slot,
                    &mut ctx.defs,
                    &mut ctx.space,
                    &ctx.scene,
                    &mut ctx.library,
                    &mut ctx.base_cache,
                )
            });
            let needs_dlc = match &base_res {
                Ok((visual, rep)) => slot_needs_dlc_fallback(slot, Some(visual), rep),
                Err(_) => true,
            };
            if needs_dlc
                && has_dlc_roots
                && let Some(visual) = try_assemble_dlc_weapon_slot(
                    &wb_cooked,
                    &wb_dlc_ctx,
                    &wb_dlc_failed,
                    slot_idx,
                    slot,
                    None,
                )
            {
                return Ok(visual);
            }
            base_res.map(|(visual, _)| visual)
        }));
    }
    {
        let tb_cooked = install.cooked.clone();
        let tb_ctx = Rc::clone(&runtime_wg_ctx);
        let tb_failed = Rc::clone(&runtime_wg_failed);
        let tb_dlc_ctx = Rc::clone(&dlc_weapon_ctx);
        let tb_dlc_failed = Rc::clone(&dlc_weapon_failed);
        drawer = drawer.with_thumb_weapon_builder(Box::new(move |slot_idx, slot| {
            let max_mip = Some(ow_host::inventory_thumbs::WEAPON_THUMB_MAX_MIP_DIM);
            if tb_dlc_ctx.borrow().is_some()
                && let Some(visual) = try_assemble_dlc_weapon_slot(
                    &tb_cooked,
                    &tb_dlc_ctx,
                    &tb_dlc_failed,
                    slot_idx,
                    slot,
                    max_mip,
                )
            {
                return Ok(visual);
            }
            let base_res = with_runtime_weapon_gear_ctx(&tb_cooked, &tb_ctx, &tb_failed, |ctx| {
                let prev_cap = ctx.library.set_max_decode_mip_dim(max_mip);
                let res = ow_host::viewmodel::assemble_weapon_slot_visual(
                    slot_idx,
                    slot,
                    &mut ctx.defs,
                    &mut ctx.space,
                    &ctx.scene,
                    &mut ctx.library,
                    &mut ctx.base_cache,
                );
                ctx.library.set_max_decode_mip_dim(prev_cap);
                res
            });
            let needs_dlc = match &base_res {
                Ok((visual, rep)) => slot_needs_dlc_fallback(slot, Some(visual), rep),
                Err(_) => true,
            };
            if needs_dlc
                && has_dlc_roots
                && let Some(visual) = try_assemble_dlc_weapon_slot(
                    &tb_cooked,
                    &tb_dlc_ctx,
                    &tb_dlc_failed,
                    slot_idx,
                    slot,
                    max_mip,
                )
            {
                return Ok(visual);
            }
            base_res.map(|(visual, _)| visual)
        }));
    }
    {
        let gb_cooked = install.cooked.clone();
        let gb_ctx = Rc::clone(&runtime_wg_ctx);
        let gb_failed = Rc::clone(&runtime_wg_failed);
        drawer = drawer.with_gear_builder(Box::new(
            move |spec, rarity_color, max_mip_dim, prewarmed_startup, base_cache| {
                with_runtime_weapon_gear_ctx(&gb_cooked, &gb_ctx, &gb_failed, |ctx| {
                    ow_host::gear_visuals::assemble_gear_visual_with_cache(
                        &gb_cooked,
                        &mut ctx.defs,
                        &mut ctx.space,
                        &ctx.scene,
                        &mut ctx.library,
                        spec,
                        rarity_color,
                        max_mip_dim,
                        prewarmed_startup,
                        base_cache,
                    )
                })
            },
        ));
    }
    drop(runtime_wg_ctx);
    drop(runtime_wg_failed);
    drop(dlc_weapon_ctx);
    drop(dlc_weapon_failed);
    if let (Some(spawner_defs), Some(spawner_space)) = (spawner_defs, spawner_space) {
        let roots = window.world_pawns.clone();
        drawer = drawer.with_pawn_spawner(Box::new(move |snap, placement| {
            let archetype = snap
                .actor
                .archetype
                .as_deref()
                .ok_or_else(|| format!("world pawn {} names no archetype", snap.actor.path))?;
            ow_host::anim::pawns::load_archetype(
                &mut spawner_defs.borrow_mut(),
                &mut spawner_space.borrow_mut(),
                &snap.actor.path,
                archetype,
                &roots,
                placement,
            )
        }));
    }

    let mut deferred_ui_layer: Option<WindowedUiLayer> = None;
    if window.no_ui {
        println!("hud: Ruffle UI disabled (--no-ui); using legacy overlay");
    } else if !ui_movies.is_empty() {
        drawer = drawer.with_ui(WindowedUiLayer::with_movies(ui_movies));
    } else if fast_menu_mode {
        if let Some(pause_res) = fast_menu_pause_bundle {
            match pause_res {
                Ok((pause_bundle, elapsed)) => {
                    println!(
                        "pause ui (fast front-end): queued native BL2 TitleMenusClik ({} movies, {} virtual SWF assets, {} KiB in {} ms)",
                        pause_bundle.movies.len(),
                        pause_bundle.virtual_assets.len(),
                        pause_bundle.pause_swf.len() / 1024,
                        millis(elapsed),
                    );
                    let mut layer = WindowedUiLayer::new().with_cooked_dir(install.cooked.clone());
                    layer.queue_bl2_pause_movie(
                        ow_ui::movie::MovieDescriptor::new(
                            "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
                            pause_bundle.pause_swf,
                        ),
                        pause_bundle.virtual_assets,
                    );
                    deferred_ui_layer = Some(layer);
                }
                Err(e) => {
                    println!(
                        "pause ui (fast front-end): native BL2 TitleMenusClik unavailable ({e}); using fallback overlay"
                    );
                }
            }
        }
    } else if let Some(pre) = pre_ui_swfs {
        let layer = match pre.hud {
            (Ok(bundle), elapsed) => {
                println!(
                    "hud (W6-3 Frame 1 primary): loaded native BL2 UI_HUD.HUD ({} movies, {} virtual SWF assets, {} KiB in {} ms); queueing secondary menus in background",
                    bundle.reports.len(),
                    bundle.virtual_assets.len(),
                    bundle.hud_swf.len() / 1024,
                    millis(elapsed),
                );
                WindowedUiLayer::with_bl2_hud(bundle).with_cooked_dir(install.cooked.clone())
            }
            (Err(e), _) => {
                println!(
                    "hud: native BL2 UI_HUD.HUD unavailable ({e}); falling back to legacy overlay (secondary menus queued in background)"
                );
                WindowedUiLayer::new().with_cooked_dir(install.cooked.clone())
            }
        };
        deferred_ui_layer = Some(layer);
    }

    let audio = if scripted {
        ow_host::audio::cues::PlayAudioBridge::new_headless(Some(&install.cooked), 48_000, &map)
    } else {
        ow_host::audio::cues::PlayAudioBridge::new(&install.cooked, &map)
    };
    let audio_stats = audio.stats();
    let audio_mode = if scripted {
        "headless (scripted)"
    } else if audio_stats.has_output_device {
        "live output"
    } else {
        "silent (no output device)"
    };
    println!(
        "audio: {audio_mode} ({} cues resolved, {} clips prewarmed, ambience {})",
        audio_stats.resolved_cues,
        audio_stats.prewarmed_clips,
        if audio_stats.ambience_active { "on" } else { "off" },
    );
    drawer = drawer
        .with_audio(audio)
        .with_action_bridge(action_bridge.clone())
        .with_live_tune(window.live_tune.clone())
        .with_startup_wall_t0(window.startup_wall_t0);

    let mut sim = PlayWorld::new(collision_world, mover, None, stats)
        .with_gun(gun, labels, !scripted)
        .with_action_bridge(action_bridge.clone())
        .with_doors(doors)
        .with_loot(loot_state)
        .with_loot_containers(loot_containers)
        .with_container_socket_poses(container_socket_poses)
        .with_vendors(vendors_state)
        .with_fast_travel_stations(fast_travel_stations)
        .with_story_portals(story_portals)
        .with_installed_travel_destinations(travel_destinations, Some(install.cooked.clone()))
        .with_inventory(inventory_state)
        .with_map_name(map)
        .with_save_slot(save_slot)
        .with_fov_deg(window.fov_deg)
        .with_mission_turn_in_modal(!scripted && !fast_menu_mode);
    drawer = drawer.with_mission_turn_in_handle(sim.mission_turn_in_handle());
    if !fast_menu_mode {
        if let Some(runner) = prehydrated_campaign_missions {
            sim = sim.with_prehydrated_campaign_missions(runner);
        } else {
            sim = sim.with_cooked_campaign_missions(&install.cooked);
        }
    }
    if let Some((pos, rot)) = cabinet_item1_socket {
        sim = sim.with_cabinet_item1_socket(pos, rot);
    }
    if let Some(director) = world_encounters {
        sim = sim.with_world_encounters(director);
    }
    if !extracted_challenges.is_empty() {
        sim = sim.with_extracted_challenges(&extracted_challenges);
    }
    if let Some((sanctuary_mission, host_down_runtime)) = sanctuary_slice_wiring {
        sim = sim
            .with_sanctuary_mission(sanctuary_mission)
            .with_host_down_runtime(host_down_runtime);
    }
    sim = sim
        .with_respawn_speed_mode(window.respawn_speed_mode)
        .with_menu_stage(menu_stage)
        .with_front_end_open(
            front_end,
            carryover_save.is_some(),
            save_slot.unwrap_or(1),
            saved_summary,
        );
    if let Some(loadout) = play_loadout {
        sim = sim.with_loadout(loadout);
    }
    if let Some(anchors) = cooked_ch1_anchors {
        sim = sim.with_cooked_chapter1_anchors(anchors);
    }
    if let Some(matinee) = cooked_eye_rip_matinee {
        sim = sim.with_cooked_eye_rip_matinee(matinee);
    }
    if let Some(anchors) = cooked_ch2_anchors {
        sim = sim.with_cooked_chapter2_anchors(anchors);
    }
    if let Some(anchors) = cooked_ch3_anchors {
        sim = sim.with_cooked_chapter3_anchors(anchors);
    }
    if let Some(anchors) = cooked_sanctuary_anchors {
        sim = sim.with_cooked_sanctuary_anchors(anchors);
    }
    if let Some(catalog) = text_catalog {
        sim = sim.with_text_catalog(catalog);
    }
    if !cabinet_door_slots.is_empty() {
        sim = sim.with_cabinet_door_slots(cabinet_door_slots);
    }
    if !generic_button_slots.is_empty() {
        sim = sim.with_generic_button_slots(generic_button_slots);
    }
    if starter_pistol_slot.is_some() {
        sim = sim.with_starter_pistol_slot(starter_pistol_slot);
    }
    if carryover_save.is_none() || front_end {
        sim = sim.with_campaign_start_profile(&campaign_profile);
    }
    if let Some(ref save) = carryover_save {
        if front_end {
            sim = sim.with_pending_continue_save(Some(save.clone()));
        } else {
            sim.import_host_save(save);
        }
    }
    // Queue all secondary Scaleform menus lazily in background threads via W6-3 so Frame 1 ONLY
    // waits for `UI_HUD` (or `TitleMenusClik` on `Menumap`), while opening any menu works on demand!
    if let Some(mut ui_layer) = deferred_ui_layer {
        if fast_menu_mode {
            sim.queue_secondary_menus_for_front_end(
                &mut ui_layer,
                &install.root,
                &install.cooked,
                map_upk_path.as_deref(),
            );
        } else {
            sim.queue_secondary_menus_for_play(
                &mut ui_layer,
                &install.root,
                &install.cooked,
                map_upk_path.as_deref(),
            );
        }
        drawer = drawer.with_ui(ui_layer);
    }
    if !fast_menu_mode
        && let Some(prewarm_view) = sim.build_prewarm_inventory_view()
    {
        drawer = drawer.with_prewarm_inventory_view(prewarm_view);
    }
    if let Some(script) = script {
        sim = sim.with_play_script(script);
    }
    if let Some(link) = gameplay_link {
        sim = sim.with_gameplay_world(Box::new(link) as Box<dyn GameplayStep>);
    } else if let Some(rx) = pending_gameplay_rx {
        sim = sim.with_pending_gameplay_world(rx);
    }
    if let Some(cam_pose) = window.camera
        && sim.apply_camera_pose_deg(cam_pose)
    {
        println!(
            "camera override: xyz=({}, {}, {}) rot_deg=({}, {}, {})",
            ow_core::fmt::fmt_f(f64::from(cam_pose[0]), 2),
            ow_core::fmt::fmt_f(f64::from(cam_pose[1]), 2),
            ow_core::fmt::fmt_f(f64::from(cam_pose[2]), 2),
            ow_core::fmt::fmt_f(f64::from(cam_pose[3]), 2),
            ow_core::fmt::fmt_f(f64::from(cam_pose[4]), 2),
            ow_core::fmt::fmt_f(f64::from(cam_pose[5]), 2),
        );
    }
    sim.set_native_arms_active(native_arms_active);
    if profile_startup_enabled() {
        eprintln!(
            "[STARTUP_PROFILE] STAGE assemble_session_ms={}",
            ow_core::fmt::fmt_f(assemble_started.elapsed().as_secs_f64() * 1000.0, 2)
        );
    }
    let input = InputCollector::new(!scripted).with_action_bridge(action_bridge);
    (sim, drawer, input)
}

/// Lazily opened `install.cooked` `DefStore` + `SceneAssets(cooked)` context for runtime weapon/gear
/// rebuilds and 3D inventory/vendor thumbnails after the loaded map's UPK buffers are released before
/// gameplay frame 1 (lane PERF-R2-WIRE-IGPU-AND-RAM; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host memory optimization).
struct RuntimeWeaponGearContext {
    defs: DefStore,
    space: ow_object::heap::ObjectSpace,
    scene: Scene,
    library: MaterialLibrary,
    base_cache: ow_core::DetMap<String, ow_assets::skeletal_lods::NativeSkeletalMesh>,
}

impl RuntimeWeaponGearContext {
    fn open(cooked: &Path) -> Result<Box<Self>, String> {
        let defs = DefStore::open(cooked.to_path_buf(), IdentityPolicy::FirstInScanOrder, ParityMode::Off)
            .map_err(|e| format!("opening runtime weapon/gear DefStore: {e}"))?;
        let space = ow_object::heap::ObjectSpace::new();
        let scene = Scene::empty("RuntimeWeaponGearVisuals", SceneAssets::new(cooked.to_path_buf()));
        let library = MaterialLibrary::default();
        Ok(Box::new(Self {
            defs,
            space,
            scene,
            library,
            base_cache: ow_core::DetMap::new(),
        }))
    }
}

fn with_runtime_weapon_gear_ctx<T>(
    cooked: &Path,
    ctx_cell: &Rc<RefCell<Option<Box<RuntimeWeaponGearContext>>>>,
    failed_cell: &Rc<RefCell<bool>>,
    f: impl FnOnce(&mut RuntimeWeaponGearContext) -> Result<T, String>,
) -> Result<T, String> {
    if *failed_cell.borrow() {
        return Err("runtime weapon/gear DefStore unavailable".into());
    }
    let mut guard = ctx_cell.borrow_mut();
    if guard.is_none() {
        match RuntimeWeaponGearContext::open(cooked) {
            Ok(ctx) => *guard = Some(ctx),
            Err(err) => {
                *failed_cell.borrow_mut() = true;
                return Err(err);
            }
        }
    }
    let ctx = guard
        .as_deref_mut()
        .ok_or_else(|| "runtime weapon/gear DefStore unavailable".to_string())?;
    f(ctx)
}

/// Lazily opened `content_root` `DefStore` + `SceneAssets(cooked)` context for assembling DLC weapon meshes
/// and skin materials without slowing down default `install.cooked`-only Sanctuary startup (lane A1; `UNVERIFIED`).
struct DlcWeaponContext {
    defs: DefStore,
    space: ow_object::heap::ObjectSpace,
    scene: Scene,
    library: MaterialLibrary,
    base_cache: ow_core::DetMap<String, ow_assets::skeletal_lods::NativeSkeletalMesh>,
}

impl DlcWeaponContext {
    fn open(cooked: &Path) -> Result<Box<Self>, String> {
        let content_root = cooked
            .parent()
            .and_then(Path::parent)
            .map(|p| {
                if p.as_os_str().is_empty() {
                    PathBuf::from(".")
                } else {
                    p.to_path_buf()
                }
            })
            .unwrap_or_else(|| cooked.to_path_buf());
        let defs = DefStore::open(content_root, IdentityPolicy::FirstInScanOrder, ParityMode::Off)
            .map_err(|e| format!("opening DLC weapon DefStore: {e}"))?;
        let space = ow_object::heap::ObjectSpace::new();
        let scene = Scene::empty("DlcWeaponVisuals", SceneAssets::new(cooked.to_path_buf()));
        let library = MaterialLibrary::default();
        Ok(Box::new(Self {
            defs,
            space,
            scene,
            library,
            base_cache: ow_core::DetMap::new(),
        }))
    }

    fn from_packages(cooked: &Path, packages: ow_package::store::PackageStore) -> Box<Self> {
        let defs = DefStore::new(packages, IdentityPolicy::FirstInScanOrder, ParityMode::Off);
        let space = ow_object::heap::ObjectSpace::new();
        let scene = Scene::empty("DlcWeaponVisuals", SceneAssets::new(cooked.to_path_buf()));
        let library = MaterialLibrary::default();
        Box::new(Self {
            defs,
            space,
            scene,
            library,
            base_cache: ow_core::DetMap::new(),
        })
    }

    fn assemble_slot(
        &mut self,
        slot_index: usize,
        slot: &ow_host::loadout::LoadoutSlot,
        max_mip_dim: Option<u32>,
    ) -> Result<(ow_host::viewmodel::WeaponVisualSlot, ow_host::viewmodel::WeaponVisualReport), String> {
        let prev_cap = self.library.set_max_decode_mip_dim(max_mip_dim);
        let res = ow_host::viewmodel::assemble_weapon_slot_visual(
            slot_index,
            slot,
            &mut self.defs,
            &mut self.space,
            &self.scene,
            &mut self.library,
            &mut self.base_cache,
        );
        self.library.set_max_decode_mip_dim(prev_cap);
        res
    }
}

/// True when a weapon slot assembled on `install.cooked` is missing its mesh or primary skin
/// diffuse texture (section 0) and should retry through [`DlcWeaponContext`] (lane A1).
fn slot_needs_dlc_fallback(
    slot: &ow_host::loadout::LoadoutSlot,
    visual: Option<&ow_host::viewmodel::WeaponVisualSlot>,
    rep: &ow_host::viewmodel::WeaponVisualReport,
) -> bool {
    let body_missing_diffuse = visual
        .and_then(|v| v.materials.first())
        .is_some_and(|m| m.base.diffuse.is_none() && m.gpu_diffuse.is_none());
    (rep.vertices > 0
        && slot.skin_material_path.is_some()
        && (rep.diffuse_textures == 0 || body_missing_diffuse))
        || (rep.vertices == 0 && (slot.gestalt_def_path.is_some() || !slot.nongestalt_meshes.is_empty()))
}

fn try_assemble_dlc_weapon_slot(
    cooked: &Path,
    dlc_ctx: &Rc<RefCell<Option<Box<DlcWeaponContext>>>>,
    dlc_failed: &Rc<RefCell<bool>>,
    slot_index: usize,
    slot: &ow_host::loadout::LoadoutSlot,
    max_mip_dim: Option<u32>,
) -> Option<ow_host::viewmodel::WeaponVisualSlot> {
    if *dlc_failed.borrow() {
        return None;
    }
    let mut ctx_guard = dlc_ctx.borrow_mut();
    if ctx_guard.is_none() {
        match DlcWeaponContext::open(cooked) {
            Ok(ctx) => *ctx_guard = Some(ctx),
            Err(_) => {
                *dlc_failed.borrow_mut() = true;
                return None;
            }
        }
    }
    let ctx = ctx_guard.as_deref_mut()?;
    ctx.assemble_slot(slot_index, slot, max_mip_dim).ok().map(|(v, _)| v)
}

fn window(options: RunOptions) -> ExitCode {
    window_with(options, None)
}

fn window_with(options: RunOptions, drawer: Option<Box<dyn ow_host::render::Drawer>>) -> ExitCode {
    match app::run_with(options, StubWorld::new(), drawer) {
        Ok(report) => print_run(&report, options),
        Err(e) => {
            eprintln!("ow-host: {e}");
            ExitCode::from(1)
        }
    }
}

/// Prints a window run's report and gives its exit code.
fn print_run(report: &app::RunReport, options: RunOptions) -> ExitCode {
    if let Some(adapter) = &report.adapter {
        println!(
            "adapter: {} ({}), backend: {}, driver: {}",
            adapter.name, adapter.device_type, adapter.backend, adapter.driver
        );
    }
    if let Some(mode) = &report.present_mode {
        println!("present mode asked for: {mode}");
    }
    for grab in &report.cursor {
        println!("cursor: {grab:?}");
    }
    println!(
        "frames presented: {}, skipped: {}, first to last present: {} ms",
        report.presented,
        report.skipped,
        millis(report.elapsed)
    );
    if let Some(summary) = report.timer.summary() {
        let median = match summary.median {
            Some(median) if summary.sampled == summary.intervals => format!("median {} ms, ", millis(median)),
            Some(median) => format!("median {} ms (of the first {}), ", millis(median), summary.sampled),
            None => String::new(),
        };
        println!(
            "frame time over {} intervals: {median}min {} ms, max {} ms",
            summary.intervals,
            millis(summary.min),
            millis(summary.max)
        );
    }
    match (&report.outcome, options.frames) {
        (Outcome::Completed, _) | (Outcome::Closed, None) => ExitCode::SUCCESS,
        (Outcome::Closed, Some(n)) => {
            eprintln!("ow-host: the window was closed after {} of {n} frames", report.presented);
            ExitCode::from(1)
        }
        (Outcome::Failed(reason), _) => {
            eprintln!("ow-host: {reason}");
            ExitCode::from(1)
        }
        (_, _) => ExitCode::from(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn os_args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn windowed_map_transition_args_handles_unified_boot_gameplay_and_return_to_menumap() {
        // 1. Unified boot (`--game X --play`, defaulted `save_slot = Some(1)`) -> `Sanctuary_P`:
        //    adds `--map Sanctuary_P` and `--save-slot 1`, strips `--front-end`, parses cleanly.
        let to_sanctuary =
            build_windowed_map_transition_args(os_args(&["--game", "X", "--play", "--size", "1280x720"]), "Sanctuary_P", Some(1));
        assert!(matches!(
            args::parse(&to_sanctuary),
            Ok(Command::Play {
                ref map,
                front_end: false,
                save_slot: Some(1),
                size: Some((1280, 720)),
                ..
            }) if map == "Sanctuary_P"
        ));

        // 2. Gameplay (`Sanctuary_P --save-slot 1`) -> Pause SAVE & QUIT -> `Menumap`:
        //    replaces `--map Menumap`, adds `--front-end`, keeps `--save-slot 1` once.
        let to_menu = build_windowed_map_transition_args(to_sanctuary, "Menumap", Some(1));
        assert!(matches!(
            args::parse(&to_menu),
            Ok(Command::Play {
                ref map,
                front_end: true,
                save_slot: Some(1),
                size: Some((1280, 720)),
                ..
            }) if map == "Menumap"
        ));

        // 3. `Menumap --front-end --save-slot 1` -> CONTINUE -> `SouthernShelf_P`:
        //    strips `--front-end`, replaces `--map SouthernShelf_P`, keeps `--save-slot 1` once.
        let to_shelf = build_windowed_map_transition_args(to_menu, "SouthernShelf_P", Some(1));
        assert!(matches!(
            args::parse(&to_shelf),
            Ok(Command::Play {
                ref map,
                front_end: false,
                save_slot: Some(1),
                size: Some((1280, 720)),
                ..
            }) if map == "SouthernShelf_P"
        ));

        // 4. Stateless gameplay (`--map Sanctuary_P --play`, `save_slot = None`) -> `Menumap`:
        //    replaces `--map Menumap`, adds `--front-end`, stays stateless (`save_slot: None`).
        let stateless_to_menu = build_windowed_map_transition_args(
            os_args(&["--game", "X", "--map", "Sanctuary_P", "--play", "--play-script", "walk.txt"]),
            "Menumap",
            None,
        );
        assert!(matches!(
            args::parse(&stateless_to_menu),
            Ok(Command::Play {
                ref map,
                front_end: true,
                save_slot: None,
                script: None,
                ..
            }) if map == "Menumap"
        ));
    }

    #[test]
    fn fast_menumap_startup_guard_respects_front_end_and_weapon_overrides() {
        assert!(should_use_fast_menumap_startup(true, true, true, None, &[]));
        assert!(!should_use_fast_menumap_startup(false, true, true, None, &[]));
        assert!(!should_use_fast_menumap_startup(true, false, true, None, &[]));
        assert!(!should_use_fast_menumap_startup(true, true, false, None, &[]));
        assert!(!should_use_fast_menumap_startup(
            true,
            true,
            true,
            Some(Path::new("gun.txt")),
            &[]
        ));
        assert!(!should_use_fast_menumap_startup(
            true,
            true,
            true,
            None,
            &["SynthAlpha".to_string()]
        ));
    }

    #[test]
    fn gpu_texture_class_check_is_ascii_case_insensitive() {
        assert!(is_supported_gpu_texture_class("Engine.Texture2D"));
        assert!(is_supported_gpu_texture_class("engine.texture2d"));
        assert!(is_supported_gpu_texture_class("ENGINE.TERRAINWEIGHTMAPTEXTURE"));
        assert!(!is_supported_gpu_texture_class("Engine.TextureRenderTarget2D"));
    }

    #[test]
    fn resolve_host_saves_dir_prefers_env_then_repo_target_then_relative_fallback() {
        let env_dir = resolve_host_saves_dir(
            Some(std::ffi::OsStr::new("/custom/ow/saves")),
            Some(Path::new("/repo/target/release/ow-host")),
        );
        assert_eq!(env_dir, PathBuf::from("/custom/ow/saves"));

        let fake_repo = std::env::temp_dir().join(format!("ow_save_dir_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&fake_repo);
        std::fs::create_dir_all(fake_repo.join("target").join("release")).unwrap();
        std::fs::create_dir_all(fake_repo.join("target").join("debug")).unwrap();
        std::fs::create_dir_all(fake_repo.join("target").join("dev-play")).unwrap();
        std::fs::write(fake_repo.join("Cargo.toml"), "[workspace]\n").unwrap();

        for profile in ["release", "debug", "dev-play"] {
            let exe = fake_repo.join("target").join(profile).join("ow-host");
            let resolved = resolve_host_saves_dir(None, Some(&exe));
            assert_eq!(resolved, fake_repo.join("local").join("saves"));
        }

        let orphan_dir = std::env::temp_dir().join(format!("ow_save_dir_orphan_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&orphan_dir);
        std::fs::create_dir_all(orphan_dir.join("target").join("release")).unwrap();
        let orphan_exe = orphan_dir.join("target").join("release").join("ow-host");
        assert_eq!(
            resolve_host_saves_dir(None, Some(&orphan_exe)),
            PathBuf::from("local").join("saves")
        );

        let _ = std::fs::remove_dir_all(&fake_repo);
        let _ = std::fs::remove_dir_all(&orphan_dir);
    }

    #[test]
    fn animated_loading_screen_gate_only_activates_for_interactive_windowed_play() {
        let interactive_window = PlayWindow {
            vsync: true,
            size: Some((1280, 720)),
            screenshot: None,
            arms: None,
            pawns: Vec::new(),
            world_pawns: Vec::new(),
            no_ui: false,
            fov_deg: 90.0,
            respawn_speed_mode: ow_host::down::RespawnSpeedMode::FastWarp,
            skip_intro: false,
            live_tune: None,
            camera: None,
            startup_wall_t0: Instant::now(),
        };
        let screenshot_window = PlayWindow {
            screenshot: Some(PathBuf::from("shot.png")),
            ..interactive_window.clone()
        };

        assert!(should_use_animated_loading_screen(Some(&interactive_window), false));
        assert!(!should_use_animated_loading_screen(Some(&interactive_window), true));
        assert!(!should_use_animated_loading_screen(Some(&screenshot_window), false));
        assert!(!should_use_animated_loading_screen(Some(&screenshot_window), true));
        assert!(!should_use_animated_loading_screen(None, false));
        assert!(!should_use_animated_loading_screen(None, true));

        assert_eq!(loading_screen_subtitle(true, true, 0), "");
        assert_eq!(loading_screen_subtitle(false, false, 1), "");
        assert_eq!(loading_screen_subtitle(false, false, 0), "");
    }

    #[test]
    fn glacial_fresh_spawn_prefers_walkable_initial_fast_travel_exit() {
        use ow_core::units::Rotator;
        use ow_host::fast_travel_station::{
            FastTravelStationsState, PlacedTravelStation, StationExitPoint, TravelStationKind,
        };
        use ow_host::movement::collide::{Brush, CollisionWorld};
        use ow_host::movement::mover::{MovementParams, Mover, Physics};

        assert!(should_prefer_initial_spawn_exit("Glacial_P", false, false));
        assert!(should_prefer_initial_spawn_exit("glacial_p", false, false));
        assert!(should_prefer_initial_spawn_exit("Glacial", false, false));
        assert!(!should_prefer_initial_spawn_exit("Glacial_P", true, false));
        assert!(!should_prefer_initial_spawn_exit("Glacial_P", false, true));
        assert!(!should_prefer_initial_spawn_exit("SouthernShelf_P", false, false));
        assert!(!should_prefer_initial_spawn_exit("Sanctuary_P", false, false));

        // Flat synthetic ground slab spanning X: [-2000..2000], Y: [-2000..2000], Z: [-100..0].
        let floor_pts = [
            [-2000.0, -2000.0, -100.0],
            [2000.0, -2000.0, -100.0],
            [2000.0, 2000.0, -100.0],
            [-2000.0, 2000.0, -100.0],
            [-2000.0, -2000.0, 0.0],
            [2000.0, -2000.0, 0.0],
            [2000.0, 2000.0, 0.0],
            [-2000.0, 2000.0, 0.0],
        ];
        let floor = Brush::from_hull(&floor_pts, &[], 0).expect("synthetic floor brush");
        let collision = CollisionWorld::new(vec![floor]);

        let exit_yaw_ru = 16384; // 90 deg
        let mut st = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_2",
            TravelStationKind::FastTravel,
            [300.0, 400.0, 90.0],
            Rotator::default(),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.StationTeleporterExitPoint_0",
                [300.0, 400.0, 95.0],
                Rotator::new(0, exit_yaw_ru, 0),
            )],
        )
        .expect("synthetic glacial station");
        st.level = "Glacial_P".to_string();
        st.travel_definition = Some("GD_FastTravelStations.Zone1.Glacial".to_string());
        let ft = FastTravelStationsState::from_stations(vec![st]);

        // 1. Fresh Glacial_P (`prefer_initial_exit = true`): moves from off-center PlayerStart
        //    to FastTravelStation_2's walkable arrival pose and aligns yaw.
        let mut mover =
            Mover::spawn(MovementParams::maya(), [-180.0, -220.0, 95.0], Rotator::default());
        ensure_combat_map_walkable_spawn(&mut mover, &collision, &ft, "Glacial_P", true);
        assert_eq!(mover.physics, Physics::Walking);
        assert!((mover.location[0] - 300.0).abs() < 1.0);
        assert!((mover.location[1] - 400.0).abs() < 1.0);
        assert_eq!(mover.view.yaw, exit_yaw_ru);

        // 2. Carryover / non-preferred (`prefer_initial_exit = false`): preserves walkable PlayerStart.
        let mut carryover_mover =
            Mover::spawn(MovementParams::maya(), [-180.0, -220.0, 95.0], Rotator::default());
        ensure_combat_map_walkable_spawn(&mut carryover_mover, &collision, &ft, "Glacial_P", false);
        assert_eq!(carryover_mover.physics, Physics::Walking);
        assert!((carryover_mover.location[0] - (-180.0)).abs() < 1.0);
        assert!((carryover_mover.location[1] - (-220.0)).abs() < 1.0);

        // 3. If initial exit is off the walkable slab (void), falls back safely to walkable PlayerStart.
        let mut void_st = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_2",
            TravelStationKind::FastTravel,
            [9000.0, 9000.0, 90.0],
            Rotator::default(),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.StationTeleporterExitPoint_0",
                [9000.0, 9000.0, 95.0],
                Rotator::new(0, exit_yaw_ru, 0),
            )],
        )
        .expect("synthetic void station");
        void_st.level = "Glacial_P".to_string();
        void_st.travel_definition = Some("GD_FastTravelStations.Zone1.Glacial".to_string());
        let void_ft = FastTravelStationsState::from_stations(vec![void_st]);
        let mut fallback_mover =
            Mover::spawn(MovementParams::maya(), [-180.0, -220.0, 95.0], Rotator::default());
        ensure_combat_map_walkable_spawn(
            &mut fallback_mover,
            &collision,
            &void_ft,
            "Glacial_P",
            true,
        );
        assert_eq!(fallback_mover.physics, Physics::Walking);
        assert!((fallback_mover.location[0] - (-180.0)).abs() < 1.0);
        assert!((fallback_mover.location[1] - (-220.0)).abs() < 1.0);
    }

    #[test]
    fn continue_glacial_blindsided_with_stale_sanctuary_station_spawns_at_glacial_igloo() {
        use ow_assets::movement::MovementParams;
        use ow_core::units::Rotator;
        use ow_host::fast_travel_station::{
            FastTravelStationsState, PlacedTravelStation, StationExitPoint, TravelStationKind,
        };
        use ow_host::movement::collide::{Brush, CollisionWorld};
        use ow_host::movement::mover::{Mover, Physics};
        use ow_save::model::PlayerSaveGame;

        let floor_pts = [
            [-10_000.0, -10_000.0, -100.0],
            [10_000.0, -10_000.0, -100.0],
            [10_000.0, 10_000.0, -100.0],
            [-10_000.0, 10_000.0, -100.0],
            [-10_000.0, -10_000.0, 0.0],
            [10_000.0, -10_000.0, 0.0],
            [10_000.0, 10_000.0, 0.0],
            [-10_000.0, 10_000.0, 0.0],
        ];
        let floor = Brush::from_hull(&floor_pts, &[], 0).expect("floor brush");
        let collision = CollisionWorld::new(vec![floor]);

        // Snowfield FastTravelStation_2 (hidden) vs Claptrap's Place FastTravelStation_0 (GlacialIgloo).
        let mut st_snow = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_2",
            TravelStationKind::FastTravel,
            [300.0, 400.0, 90.0],
            Rotator::default(),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.StationTeleporterExitPoint_2",
                [300.0, 400.0, 95.0],
                Rotator::default(),
            )],
        )
        .expect("snow station");
        st_snow.level = "Glacial_P".to_string();
        st_snow.travel_definition = Some("GD_FastTravelStations.Zone1.Glacial".to_string());

        let igloo_yaw_ru = (90.0_f64 * 65536.0 / 360.0).round() as i32;
        let mut st_igloo = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            TravelStationKind::FastTravel,
            [7_000.0, 1_000.0, 90.0],
            Rotator::new(0, igloo_yaw_ru, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.StationTeleporterExitPoint_0",
                [7_100.0, 1_000.0, 95.0],
                Rotator::new(0, igloo_yaw_ru, 0),
            )],
        )
        .expect("igloo station");
        st_igloo.level = "Glacial_P".to_string();
        st_igloo.travel_definition = Some("GD_FastTravelStations.Zone1.GlacialIgloo".to_string());

        let ft = FastTravelStationsState::from_stations(vec![st_snow, st_igloo])
            .with_map_name("Glacial_P")
            .with_hidden_station("TheWorld.PersistentLevel.FastTravelStation_2");

        // Progressed BLINDSIDED save carrying stale `Station_Sanctuary` -> MUST resolve to GlacialIgloo!
        let mut progressed = PlayerSaveGame::default();
        progressed.world.last_map_name = "Glacial_P".to_string();
        progressed.world.last_travel_station = "Station_Sanctuary".to_string();
        progressed.campaign.current_map = "Glacial_P".to_string();
        progressed.campaign.mark_story_flag(ow_save::campaign::FLAG_HUD_BOOTED);
        progressed
            .campaign
            .mark_story_flag(ow_host::early_campaign::FLAG_EYE_RIP_COMPLETED);
        progressed
            .campaign
            .mark_story_flag(ow_host::early_campaign::FLAG_GOT_FIRST_GUN);

        let mut mover =
            Mover::spawn(MovementParams::maya(), [-180.0, -220.0, 95.0], Rotator::default());
        let resolved = resolve_continue_arrival_spawn(
            &mut mover,
            &collision,
            &ft,
            "Glacial_P",
            false,
            Some(&progressed),
        )
        .expect("progressed Continue save must resolve to GlacialIgloo");
        assert_eq!(mover.physics, Physics::Walking);
        assert!(
            (mover.location[0] - 7_100.0).abs() < 2.0 && (mover.location[1] - 1_000.0).abs() < 2.0,
            "expected GlacialIgloo exit (7100, 1000), got {:?}",
            mover.location
        );
        assert_eq!(mover.view.yaw, igloo_yaw_ru);
        assert!((resolved.0[0] - 7_100.0).abs() < 2.0);
        assert_eq!(resolved.1.yaw, igloo_yaw_ru);

        // Fresh New Game pre-HUD save -> MUST NOT hijack spawn; stays eligible for initial snowfield exit!
        let mut fresh = PlayerSaveGame::default();
        fresh.world.last_map_name = "Glacial_P".to_string();
        fresh.campaign = ow_save::CampaignSaveState::new_game_opening();
        assert!(is_fresh_glacial_opening_save("Glacial_P", Some(&fresh)));
        let mut fresh_mover =
            Mover::spawn(MovementParams::maya(), [-180.0, -220.0, 95.0], Rotator::default());
        assert!(
            resolve_continue_arrival_spawn(
                &mut fresh_mover,
                &collision,
                &ft,
                "Glacial_P",
                false,
                Some(&fresh),
            )
            .is_none()
        );
    }
}
