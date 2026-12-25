use super::*;

/// Runs `script` from `mover` in `world` through [`PlayWorld`] with no window, the frame times cycling through
/// `frames` (each frame one [`Simulation::step`] with no messages), until the script is done. The weapon is the
/// player's equipped one, which is `NotYet` ([`crate::weapon::equipped_weapon`]); [`run_headless_with`] gives one.
pub fn run_headless(world: CollisionWorld, mover: Mover, script: Vec<Segment>, frames: &[Duration]) -> Result<PlayStats, SimError> {
    run_headless_with(world, mover, script, frames, Gun::new(Err(crate::weapon::equipped_weapon())), Vec::new())
}

/// [`run_headless`] with `gun` held and `labels` naming each brush's placement in the shot log.
pub fn run_headless_with(
    world: CollisionWorld,
    mover: Mover,
    script: Vec<Segment>,
    frames: &[Duration],
    gun: Gun,
    labels: Vec<String>,
) -> Result<PlayStats, SimError> {
    run_headless_on(world, mover, script, frames, gun, labels, None)
}

/// A loaded world for a play run (lane H-WORLD): the world and its pawns as loaded.
pub type LoadedWorld = (Box<dyn WorldTick>, Vec<crate::world::PawnActor>);

/// [`run_headless_with`] on a loaded world when `loaded` gives one (lane H-WORLD).
pub fn run_headless_on(
    world: CollisionWorld,
    mover: Mover,
    script: Vec<Segment>,
    frames: &[Duration],
    gun: Gun,
    labels: Vec<String>,
    loaded: Option<LoadedWorld>,
) -> Result<PlayStats, SimError> {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world, mover, Some(script), Rc::clone(&stats)).with_gun(gun, labels, false);
    if let Some((w, pawns)) = loaded {
        sim = sim.with_world(w, pawns);
    }
    let frames = if frames.is_empty() { &HEADLESS_FRAMES[..] } else { frames };
    // Ten million frames at the shortest pattern frame is hours of game time: a guard, not a limit anyone meets.
    for i in 0..10_000_000usize {
        let snapshot = sim.step(&[], frames[i % frames.len()])?;
        if snapshot.finished {
            break;
        }
    }
    let out = stats.borrow().clone();
    Ok(out)
}

/// Runs an extended [`PlayScript`] headlessly with optional Wave-2 [`GameplayStep`] and standalone
/// [`HeadlessUiHost`] (lane H-PLAY-SYNC).
#[allow(clippy::too_many_arguments)]
pub fn run_headless_gameplay(
    world: CollisionWorld,
    mover: Mover,
    script: PlayScript,
    frames: &[Duration],
    gun: Gun,
    labels: Vec<String>,
    gameplay: Option<Box<dyn GameplayStep>>,
    headless_ui: Option<HeadlessUiHost>,
) -> Result<PlayStats, SimError> {
    run_headless_gameplay_with_loadout(world, mover, script, frames, gun, None, labels, gameplay, headless_ui)
}

/// Like [`run_headless_gameplay`], attaching an optional rolled [`PlayLoadout`] (used by `--play-script --roll-gun`;
/// lane W2B).
#[allow(clippy::too_many_arguments)]
pub fn run_headless_gameplay_with_loadout(
    world: CollisionWorld,
    mover: Mover,
    script: PlayScript,
    frames: &[Duration],
    gun: Gun,
    loadout: Option<PlayLoadout>,
    labels: Vec<String>,
    gameplay: Option<Box<dyn GameplayStep>>,
    headless_ui: Option<HeadlessUiHost>,
) -> Result<PlayStats, SimError> {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(world, mover, None, Rc::clone(&stats))
        .with_play_script(script)
        .with_gun(gun, labels, false);
    if let Some(lo) = loadout {
        sim = sim.with_loadout(lo);
    }
    if let Some(g) = gameplay {
        sim = sim.with_gameplay_world(g);
    }
    if let Some(ui) = headless_ui {
        sim = sim.with_headless_ui(ui);
    }
    let frames = if frames.is_empty() { &HEADLESS_FRAMES[..] } else { frames };
    for i in 0..10_000_000usize {
        let snapshot = sim.step(&[], frames[i % frames.len()])?;
        if snapshot.finished {
            break;
        }
    }
    let out = stats.borrow().clone();
    Ok(out)
}

/// `origin + direction x length`.
pub(super) fn add_v(origin: V3, direction: V3, length: f64) -> V3 {
    [origin[0] + direction[0] * length, origin[1] + direction[1] * length, origin[2] + direction[2] * length]
}

/// One shot's log line: where it went, what it hit, and its damage number or why there is none.
pub fn shot_text(n: usize, shot: &Shot, label: &str) -> String {
    let f = |x: f64| ow_core::fmt::fmt_f(x, 2);
    let p3 = |v: V3| format!("{} {} {}", f(v[0]), f(v[1]), f(v[2]));
    let range = match shot.range_source {
        RangeSource::Weapon => format!("{} uu (WeaponRange)", f(shot.range)),
        _ => format!("{} uu (host probe range, no weapon range)", f(shot.range)),
    };
    let hit = match &shot.hit {
        Some(h) => format!("hit {} (normal {}) on {label} after {} uu", p3(h.point), p3(h.normal), f(h.distance)),
        None => "no hit".to_string(),
    };
    let damage = match &shot.damage {
        Ok(d) => {
            let pellets = shot.projectiles.map_or_else(String::new, |p| format!(" x{} projectiles", f(p)));
            format!("damage {} per projectile{pellets} (WeaponDamage); against the target: {}", f(*d), crate::weapon::target_damage())
        }
        Err(e) => format!("damage: {e}"),
    };
    format!(
        "shot {n} step {} t={}: from {} along {} for {range}: {hit}; {damage}",
        shot.step,
        f(shot.step as f64 * step_seconds()),
        p3(shot.origin),
        p3(shot.direction),
    )
}

/// The text of a play run's stats: steps, frames, drops, each segment's digest (the same digests `--walk` prints for
/// the same script), the end and the whole path's digest.
pub fn stats_text(s: &PlayStats) -> String {
    use std::fmt::Write as _;
    let p3 = |v: V3| {
        format!(
            "{} {} {}",
            ow_core::fmt::fmt_f(v[0], 2),
            ow_core::fmt::fmt_f(v[1], 2),
            ow_core::fmt::fmt_f(v[2], 2)
        )
    };
    let mut out = String::new();
    for (step, at) in &s.trace {
        let _ = writeln!(out, "play t={} at {}", ow_core::fmt::fmt_f(*step as f64 * step_seconds(), 2), p3(*at));
    }
    for (i, (shot, label)) in s.shots.iter().enumerate() {
        let _ = writeln!(out, "play {}", shot_text(i, shot, label));
    }
    for (i, name, steps, digest) in &s.segments {
        let _ = writeln!(out, "play segment {i} {name}: steps {steps}, digest {:016x}", digest.0);
    }
    let _ = writeln!(
        out,
        "play: {} steps over {} frames, at most {} steps in a frame, {} steps' time dropped, script finished: {}, \
         fly toggles {}, end {}, digest {:016x}",
        s.steps,
        s.frames,
        s.max_steps_in_frame,
        s.dropped_steps,
        s.finished,
        s.fly_toggles,
        p3(s.end),
        s.digest.0
    );
    let _ = writeln!(out, "play shots: {}, shot digest {:016x}", s.shots.len(), s.shot_digest.0);
    if let Some(w) = &s.world {
        out.push_str(&world_text(w));
    }
    if let Some(hud) = &s.hud {
        let _ = writeln!(
            out,
            "play gameplay: hits {}, kills {}, interacts {}, phaselocks {}, respawns {}, down {:?}, stops {}",
            s.combat_hits,
            s.combat_kills,
            s.interact_uses,
            s.phaselock_casts,
            s.respawns,
            hud.down_phase,
            s.gameplay_stops.len()
        );
    }
    if let Some(ui) = &s.ui {
        let _ = writeln!(
            out,
            "play ui: {} movies (wgpu={}), {} callbacks, {} watched vars",
            ui.movies.len(),
            ui.backend_wgpu,
            ui.total_callbacks,
            ui.variables.len()
        );
    }
    for stop in &s.gameplay_stops {
        let kind = if stop.not_yet { "NotYet" } else { "error" };
        let partial = if stop.partial_writes { ", stopped after partial writes" } else { "" };
        let _ = writeln!(
            out,
            "play gameplay stop step {} [{}] ({kind}{partial}): {}",
            stop.step, stop.subsystem, stop.message
        );
    }
    out
}

/// The loaded world's lines of a play run's stats (lane H-WORLD): the trace, the pawns, the clock and the digest, and
/// why the world halted if it did.
pub fn world_text(w: &WorldStats) -> String {
    use std::fmt::Write as _;
    let time = |t: Option<f32>| t.map_or_else(|| "none".to_string(), |t| ow_core::fmt::fmt_f(f64::from(t), 6));
    let mut out = String::new();
    for (step, ticks, t) in &w.trace {
        let _ = writeln!(out, "play world step {step}: {ticks} ticks, TimeSeconds {}", time(*t));
    }
    for p in &w.last.pawns {
        let _ = writeln!(out, "play world pawn {}", crate::world::pawn_text(p));
    }
    for p in &w.last.unplaced {
        let _ = writeln!(out, "play world pawn left out: {p}");
    }
    let _ = writeln!(
        out,
        "play world: {} ticks asked, {} completed, TimeSeconds {}, DeltaSeconds {}, {} pawns, world digest {:016x}",
        w.requested,
        w.last.ticks,
        time(w.last.time_seconds),
        time(w.last.delta_seconds),
        w.last.pawns.len(),
        w.digest.0
    );
    match &w.last.halted {
        Some(h) => {
            let kind = if h.not_yet { "NotYet" } else { "error" };
            let partial = if h.partial_writes { ", stopped after partial writes" } else { "" };
            let _ = writeln!(out, "play world halted at tick {} ({kind}{partial}): {}", h.tick, h.message);
        }
        None => {
            let _ = writeln!(out, "play world halted: no");
        }
    }
    out
}

// --------------------------------------------------------------------------------------------------- drawing

/// Dynamic pawn spawner callback invoked by [`PlayDrawer`] when a newly appeared world pawn is synced.
pub type PawnSpawner = Box<dyn FnMut(&WorldPawnSnapshot, Placement) -> Result<Pawn, String>>;

/// Dynamic 3D Gestalt weapon slot builder invoked by [`PlayDrawer`] when a looted/bought weapon changes a slot.
pub type WeaponSlotBuilder = Box<dyn FnMut(usize, &LoadoutSlot) -> Result<WeaponVisualSlot, String>>;

/// Dynamic 3D non-weapon gear builder invoked by [`PlayDrawer`] so 3D Shield/Grenade/ClassMod/Relic thumbnails
/// and `[F]` Inspect reuse Sanctuary's already-loaded packages & materials instead of opening a second `DefStore`.
pub type GearSlotBuilder = Box<
    dyn FnMut(
        &GearVisualSpec,
        [f32; 3],
        Option<u32>,
        Option<&Package>,
        &mut DetMap<String, NativeSkeletalMesh>,
    ) -> Result<WeaponVisualSlot, String>,
>;

/// Where the play drawer's screenshots went, or why they did not.
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct PlayDrawReport {
    pub draw: DrawReport,
    pub start_shot: Option<Result<PathBuf, String>>,
    pub end_shot: Option<Result<PathBuf, String>>,
    /// Any `ArmsActionError` recorded when triggering an arms one-shot (never fabricated or panicked).
    pub arms_action_errors: Vec<String>,
    /// Last `PawnLayer::sync_snapshots` summary.
    pub pawn_sync: Option<SyncReport>,
    /// Last windowed Ruffle UI snapshot.
    pub ui: Option<UiSnapshot>,
    /// Live-play audio bridge diagnostics, when attached (lane A3).
    pub audio: Option<AudioBridgeStats>,
    /// Wall-clock encode+present interval (ms) of the very first frame Inventory opened (lane T1-WIRE).
    pub first_inventory_open_ms: Option<f64>,
    /// Steady-state frame intervals recorded while Inventory was open (excluding the first-open frame; lane T1-WIRE).
    pub inventory_open_intervals: Vec<Duration>,
    /// Presented frame index on which background inventory pre-warm finished (`None` if disabled/unfinished).
    pub inventory_prewarm_done_frame: Option<u64>,
}

/// Whether the start screenshot (asked for at presented frame `frame`) is due at presented frame `presented`: at
/// that frame, or earlier when the run is finishing, so a script shorter than `frame` frames still gets one (it is
/// then the same frame as the end shot).
pub fn start_shot_due(frame: u64, presented: u64, finished: bool) -> bool {
    presented >= frame || finished
}

/// Selects the [`InventoryBackdropParams`] for [`crate::postprocess::PostProcessPass::encode_resolve_with_backdrop`]
/// based on the active [`InventoryOverlayView`] state (`disabled()` = 0 cost when closed).
pub fn inventory_backdrop_for_view(view: Option<&InventoryOverlayView>) -> InventoryBackdropParams {
    match view {
        None => InventoryBackdropParams::disabled(),
        Some(v) if v.inspect_open => InventoryBackdropParams::inspect(),
        Some(v) if v.compare_active || v.pending_swap_label.is_some() => {
            InventoryBackdropParams::compare()
        }
        Some(_) => InventoryBackdropParams::inventory(),
    }
}

/// Tab-aware variant of [`inventory_backdrop_for_view`]: keeps curved ECHO glass + dim/DOF enabled
/// across all 5 `UI_StatusMenu` tabs while open, forcing [`InventoryBackdropParams::inventory()`]
/// on non-Inventory tabs (`Skills`, `Map`, `MissionLog`, `BadassRank`) so Inspect never lingers
/// (lane A6; **UNVERIFIED**).
pub fn inventory_backdrop_for_tab(
    view: Option<&InventoryOverlayView>,
    wants_inventory_3d_overlay: bool,
) -> InventoryBackdropParams {
    match view {
        None => InventoryBackdropParams::disabled(),
        Some(_) if !wants_inventory_3d_overlay => InventoryBackdropParams::inventory(),
        Some(v) => inventory_backdrop_for_view(Some(v)),
    }
}

/// Dimmed & blurred world backdrop (without cyan ECHO glass) applied behind native Scaleform
/// Vending Machine and Pause Menu screens (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host presentation).
pub const fn modal_menu_backdrop() -> InventoryBackdropParams {
    InventoryBackdropParams {
        enabled: true,
        glass_enabled: false,
        inspect_mode: false,
        world_gain: 0.48,
        desaturation: 0.35,
        vignette_strength: 0.50,
        glass_opacity: 0.0,
        blur_strength: 0.85,
    }
}

/// Subtle dark backdrop (without cyan ECHO glass or heavy blur) applied behind the native Pause Menu
/// so the paused world stays sharp and legible like `Borderlands2.exe` (`03_real_pause_menu.png`;
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host presentation).
pub const fn pause_menu_backdrop() -> InventoryBackdropParams {
    InventoryBackdropParams {
        enabled: true,
        glass_enabled: false,
        inspect_mode: false,
        world_gain: 0.54,
        desaturation: 0.22,
        vignette_strength: 0.34,
        glass_opacity: 0.0,
        blur_strength: 0.0,
    }
}

/// Moody stormy overcast vignette & subtle exposure trim (no blur, no cyan glass) applied behind
/// the transparent `Menumap` Front-End Main Menu so the rocky canyon matches `Borderlands2.exe`'s
/// dark atmospheric mood (`00b_menu.png`) and left-column menu items stay crisp and legible
/// (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host presentation).
pub const fn front_end_menu_backdrop() -> InventoryBackdropParams {
    InventoryBackdropParams {
        enabled: true,
        glass_enabled: false,
        inspect_mode: false,
        world_gain: 0.58,
        desaturation: 0.28,
        vignette_strength: 0.44,
        glass_opacity: 0.0,
        blur_strength: 0.0,
    }
}

/// 3rd-person Maya profile framing for Vending Machine & Fast Travel ECHO screens (standing in
/// profile on the right side of the curved blue ECHO glass, matching `02_real_fast_travel_menu.png`,
/// `04_real_vendor_ammo_buy.png`, and `05_real_vendor_weapons_buy.png`; Wave 2, AI-assisted
/// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host calibration).
pub const fn profile_maya_stage_config() -> MayaStageConfig {
    MayaStageConfig {
        screen_x: 0.895,
        head_top_screen_y: 0.13,
        distance_cm: 192.0,
        vfov_deg: 43.0,
        yaw_deg: 252.0,
        ink_strength: 0.62,
        rim_strength: 0.45,
    }
}


