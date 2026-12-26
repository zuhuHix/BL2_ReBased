//! Owner: lane SLICE-GATE-HOST. Windowed GPU execution for `ow-host --slice-gate --windowed`:
//! opens a live `winit` + `wgpu` window with Sanctuary's `DrawPlan`, `PlayDrawer`, `PawnLayer`,
//! `RuffleMoviePlayer::new_wgpu`, and `UiCompositor`, streams all 14 vertical-slice link milestones
//! from a deep-stack VM worker thread, and closes cleanly once all 14 links finish.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Every visual stand-in and port fixture stays
//! **UNVERIFIED** in the running game (AGENTS.md rule 7).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use ow_assets::movement::sanctuary;
use ow_core::units::Rotator;
use ow_ui::movie::MovieDescriptor;

use crate::anim::arms::ArmsAction;
use crate::anim::pawns::{PawnLayer, WorldPawnSnapshot};
use crate::app::{self, Outcome as AppOutcome, RunOptions};
use crate::draw::DrawPlan;
use crate::lighting::SceneLights;
use crate::lightmap::{self, SceneLighting};
use crate::material::{MaterialLibrary, decode_texture};
use crate::nav::NavMap;
use crate::play::ui_layer::WindowedUiLayer;
use crate::play::{InputCollector, PlayDrawReport, PlayDrawer};
use crate::render::Lighting;
use crate::sim::{HostCommand, HudSnapshot, STUB_CLEAR, ShotView, SimError, Simulation, Snapshot, ViewPose};

use super::drivers::{self, HostFrameUpdate, PreloadedSanctuary};
use super::{Config, GateOutput, WindowedStats};

#[derive(Debug, Clone)]
struct QueuedFrame {
    view: ViewPose,
    pawns: Vec<WorldPawnSnapshot>,
    hud: HudSnapshot,
    arms_action: Option<ArmsAction>,
    shot: Option<ShotView>,
}

/// Event-loop-thread [`Simulation`] that drains [`HostFrameUpdate`] milestones from the deep-stack
/// slice-gate VM worker thread, presents each link's pose/pawns/HUD through `PlayDrawer`, and sets
/// `snapshot.finished = true` once all 14 links finish and queued frames have rendered.
pub struct SliceGateSimulation {
    rx: Receiver<HostFrameUpdate>,
    step: u64,
    sim_time: Duration,
    viewport: (u32, u32),
    view: ViewPose,
    pawns: Vec<WorldPawnSnapshot>,
    hud: HudSnapshot,
    pending_frames: VecDeque<QueuedFrame>,
    done_output: Option<GateOutput>,
    disconnected: bool,
    closed_early: bool,
    shared_output: Rc<RefCell<Option<GateOutput>>>,
    frames_applied: u64,
}

impl SliceGateSimulation {
    pub fn new(
        rx: Receiver<HostFrameUpdate>,
        initial_view: ViewPose,
        shared_output: Rc<RefCell<Option<GateOutput>>>,
    ) -> Self {
        Self {
            rx,
            step: 0,
            sim_time: Duration::ZERO,
            viewport: (0, 0),
            view: initial_view,
            pawns: Vec::new(),
            hud: HudSnapshot::default(),
            pending_frames: VecDeque::new(),
            done_output: None,
            disconnected: false,
            closed_early: false,
            shared_output,
            frames_applied: 0,
        }
    }

    pub fn frames_applied(&self) -> u64 {
        self.frames_applied
    }

    pub fn closed_early(&self) -> bool {
        self.closed_early
    }

    fn drain_channel(&mut self) {
        if self.disconnected {
            return;
        }
        /// Per-frame drain cap so a fast producer cannot starve the event loop (**UNVERIFIED**).
        const MAX_FRAME_UPDATES_PER_DRAIN: usize = 256;
        for _ in 0..MAX_FRAME_UPDATES_PER_DRAIN {
            match self.rx.try_recv() {
                Ok(HostFrameUpdate::Frame {
                    link: _,
                    view,
                    pawns,
                    hud,
                    arms_action,
                    shot,
                }) => {
                    self.pending_frames.push_back(QueuedFrame {
                        view,
                        pawns,
                        hud,
                        arms_action,
                        shot,
                    });
                }
                Ok(HostFrameUpdate::Done(output)) => {
                    self.done_output = Some(output);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.disconnected = true;
                    break;
                }
            }
        }
    }
}

impl Simulation for SliceGateSimulation {
    fn step(&mut self, commands: &[HostCommand], real_dt: Duration) -> Result<Snapshot, SimError> {
        for cmd in commands {
            match cmd {
                HostCommand::Resized { width, height } => self.viewport = (*width, *height),
                HostCommand::CloseRequested => self.closed_early = true,
                _ => {}
            }
        }
        self.step = self.step.saturating_add(1);
        self.sim_time = self.sim_time.saturating_add(real_dt);
        self.drain_channel();

        let (arms_action, shot) = if let Some(frame) = self.pending_frames.pop_front() {
            self.view = frame.view;
            self.pawns = frame.pawns;
            self.hud = frame.hud;
            self.frames_applied = self.frames_applied.saturating_add(1);
            (frame.arms_action, frame.shot)
        } else {
            (None, None)
        };

        let finished = self.closed_early
            || (self.pending_frames.is_empty() && (self.done_output.is_some() || self.disconnected));
        if finished
            && let Some(output) = self.done_output.as_ref()
            && self.shared_output.borrow().is_none()
        {
            *self.shared_output.borrow_mut() = Some(output.clone());
        }

        Ok(Snapshot {
            step: self.step,
            sim_time: self.sim_time,
            viewport: self.viewport,
            clear: STUB_CLEAR,
            view: Some(self.view),
            finished,
            shot,
            pawns: None,
            arms_action,
            pawn_snapshots: Some(self.pawns.clone()),
            hud: Some(self.hud.clone()),
            ui: None,
            diagnostics: Vec::new(),
            active_weapon_slot: None,
            weapon_feel_offset: ([0.0; 3], [0.0; 3]),
            shot_vfx: Vec::new(),
            phaselock_orb: None,
            loadout_hud: None,
            door_updates: Vec::new(),
            door_audio_cues: Vec::new(),
            interact_prompt: None,
            world_audio_cues: Vec::new(),
            loot_transform_updates: Vec::new(),
            loot_beams: Vec::new(),
            vendor_ui: None,
            inventory_ui: None,
            loadout_revision: 0,
            loadout_slots_sync: None,
            mission_log_view: None,
            mission_tracker: None,
            down_phase: crate::down::DownPhase::Alive,
            ffyl_remaining_ratio: None,
            second_wind_active: false,
            status_toast: None,
            ..Snapshot::default()
        })
    }
}

fn texture_or_lighting(
    defs: &ow_defs::DefStore,
    scene: &crate::scene::Scene,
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

/// Runs `ow-host --slice-gate --windowed`: loads Sanctuary once on the main thread, uploads it into
/// `PlayDrawer` with `PawnLayer` + `WindowedUiLayer` (`RuffleMoviePlayer::new_wgpu` + `UiCompositor`),
/// runs all 14 vertical-slice links on a deep-stack VM worker thread streaming live updates to the window,
/// and closes cleanly when all 14 links complete.
pub fn run_windowed(
    cooked: &Path,
    config: &Config,
    ui_movies: Vec<MovieDescriptor>,
    synthetic_hud: bool,
) -> Result<GateOutput, String> {
    let loaded = sanctuary::load(cooked, sanctuary::MAP)
        .map_err(|e| format!("loading {} for windowed slice-gate: {e}", sanctuary::MAP))?;
    let start = loaded.scene.player_starts.values().next().map(|s| {
        let l = s.pose.location;
        [f64::from(l[0]), f64::from(l[1]), f64::from(l[2])]
    });
    let mut spawn_text = String::new();
    let mover = sanctuary::spawn(&loaded.scene, &loaded.collision.world, &mut spawn_text)
        .map_err(|e| format!("spawning Maya in {} for windowed slice-gate: {e}", sanctuary::MAP))?;
    let (nav_map, _nav_problems) = NavMap::from_scene(&loaded.scene, &loaded.defs);

    let initial_eye = mover.eye();
    let initial_view = ViewPose {
        eye: [initial_eye[0] as f32, initial_eye[1] as f32, initial_eye[2] as f32],
        rotation: Rotator::new(mover.view.pitch, mover.view.yaw, 0),
        fly: false,
    };

    let preloaded = PreloadedSanctuary {
        collision: loaded.collision.world.clone(),
        nav_map,
        start,
        mover,
        spawn_text,
    };

    let sanctuary::Loaded {
        scene,
        mut defs,
        mut space,
        ..
    } = loaded;
    let mut library = MaterialLibrary::read(&mut defs, &mut space, &scene);
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let lighting = Lighting::from_scene(&lights);
    let baked = SceneLighting::read(&defs, &scene, lights.sun.as_ref().and_then(|s| s.light_guid));
    let mut terrains = scene.decode_terrains(&defs);
    library.prepare_terrain_textures(&mut defs, &mut space, &scene, &mut terrains.meshes);
    let bsp = scene.decode_bsp_batches(&defs, &ow_assets::bsp::BspBatchOptions::default());
    let bsp_materials = library.prepare_bsp_materials(&mut defs, &mut space, &scene, &bsp.batches);
    let post_process = lights.post_process.clone();
    let post_process_lut = post_process
        .as_ref()
        .and_then(|pp| crate::lighting::decode_color_grading_lut(&defs, &scene, pp).ok().flatten());
    let dynamic_lights = lights.dynamic_lights;
    let plan = DrawPlan::build_lit(&scene, Some(&library), Some(&baked));
    let textures = Box::new(move |path: &str| texture_or_lighting(&defs, &scene, &library, &baked, path));

    let draw_report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let drawer = PlayDrawer::new(
        plan,
        lighting,
        textures,
        config.size,
        None,
        None,
        Rc::clone(&draw_report),
    )
    .with_post_process(post_process, post_process_lut)
    .with_dynamic_lights(dynamic_lights)
    .with_terrain(terrains.meshes)
    .with_bsp(bsp.batches, bsp_materials)
    .with_pawns(Some(PawnLayer::new(Vec::new())))
    .with_ui(WindowedUiLayer::with_movies(ui_movies.clone()));

    let (tx, rx) = mpsc::channel::<HostFrameUpdate>();
    let cooked_worker = cooked.to_path_buf();
    let grading = config.grading;
    let worker = std::thread::Builder::new()
        .name("ow-host-slice-gate".into())
        .stack_size(ow_vm::interp::STACK_SIZE)
        .spawn(move || {
            drivers::run_all_links(
                &cooked_worker,
                grading,
                &ui_movies,
                synthetic_hud,
                Some(preloaded),
                Some(tx),
            )
        })
        .map_err(|e| format!("cannot start slice-gate VM thread: {e}"))?;

    let shared_output = Rc::new(RefCell::new(None));
    let sim = SliceGateSimulation::new(rx, initial_view, Rc::clone(&shared_output));
    let options = RunOptions {
        frames: None,
        vsync: config.vsync,
        time_limit: None,
    };
    let app_result = app::run_play(options, sim, Some(Box::new(drawer)), InputCollector::new(false));

    // Always join the worker thread so the process exits cleanly with the 14 graded rows.
    let worker_output = worker
        .join()
        .map_err(|_| "slice-gate VM worker thread panicked".to_string())?;
    let mut output = shared_output
        .borrow_mut()
        .take()
        .unwrap_or(worker_output);

    let dr = draw_report.borrow();
    let ui_wgpu_active = dr.ui.as_ref().is_some_and(|u| u.backend_wgpu && !u.movies.is_empty());
    let ui_compositor_frames = dr
        .ui
        .as_ref()
        .map_or(0, |u| u.movies.iter().map(|m| m.frames_stepped).sum());

    let mut stats = WindowedStats {
        presented_frames: 0,
        skipped_frames: 0,
        ui_wgpu_active,
        ui_compositor_frames,
        adapter_name: None,
        draw_calls: dr.draw.draw_calls,
        window_error: None,
    };

    match app_result {
        Ok(report) => {
            stats.presented_frames = report.presented;
            stats.skipped_frames = report.skipped;
            stats.adapter_name = report.adapter.map(|a| a.name);
            match report.outcome {
                AppOutcome::Completed => {}
                AppOutcome::Closed => {
                    stats.window_error = Some("window closed before all 14 links finished".to_string());
                }
                AppOutcome::Failed(msg) => {
                    stats.window_error = Some(msg);
                }
            }
        }
        Err(e) => {
            stats.window_error = Some(e);
        }
    }

    output.windowed = Some(stats);
    Ok(output)
}
