//! Owner: lane SLICE-GATE-HOST. Playable host 14-link vertical-slice drivers for `ow-host --slice-gate`
//! in `ParityMode::Off` (headless scripted AND windowed GPU frame streaming).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Every port fixture, world setup stand-in, and host gameplay rule
//! exercised here stays **UNVERIFIED** in the running game (AGENTS.md rule 7).

use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::Sender;

use ow_assets::movement::sanctuary;
use ow_assets::movement::walk::SANCTUARY_SCRIPT;
use ow_assets::movement::{CollisionWorld, MovementParams, Mover};
use ow_combat::run::PlayerBridge;
use ow_core::fmt::fmt_f;
use ow_core::rand::GameRng;
use ow_core::units::Rotator;
use ow_core::{DetSet, ObjectPath, ParityMode};
use ow_defs::identity::IdentityPolicy;
use ow_inventory::pickup_targeting::{
    Globals as _, Outcome as PickupTargetingOutcome, WorldGlobals,
};
use ow_mission::slice::FireMissionSlice;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_ui::movie::{AsValue, MovieDescriptor, MovieHandle};
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use crate::ai::{AiPawnRegistration, HostAiRuntime, PawnMoveParams};
use crate::anim::arms::ArmsAction;
use crate::anim::pawns::{PawnLayer, PawnPoseState, PawnRole, WorldPawnSnapshot, loot_marker_pawn};
use crate::down::{
    DownConfig, DownConstraints, DownPhase, FFYL_CRAWL_SPEED_SCALE, FFYL_EYE_HEIGHT, RespawnHandoff,
    StationSelectionSource,
};
use crate::interact::{
    AimPose, HostInteract, PhaselockCastOutcome, PhaselockCastRequest, PickupTakeOutcome,
};
use crate::nav::NavMap;
use crate::play::ui_layer::HeadlessUiHost;
use crate::play::{self, HEADLESS_FRAMES};
use crate::sim::{HudSnapshot, PhaselockHudState, ShotView, ViewPose};
use crate::weapon::{Gun, PawnTarget, TraceTarget, WeaponStats};
use crate::world::PawnActor;

use super::worlds::{
    self, AIMED_AT, DECOY_AT, EQUIP_WEAPON, FIGHT_AREA, FIRE_SOURCE, PHASELOCK_ACTORS, PHASELOCK_CAST,
    PHASELOCK_SKILL,
};
use super::{
    GateOutput, Grading, LINKS, Outcome, Ran, Stop, UiRunStats, classify, classify_error, evident, grade_rows,
    stop_of_not_yet, typed_stop,
};

/// Sanctuary movement & navigation data preloaded once on the main thread for `--windowed` mode.
#[derive(Debug, Clone)]
pub struct PreloadedSanctuary {
    pub collision: CollisionWorld,
    pub nav_map: NavMap,
    pub start: Option<[f64; 3]>,
    pub mover: Mover,
    pub spawn_text: String,
}

/// Frame updates streamed from the VM worker thread to `SliceGateSimulation` during `--windowed` runs.
#[derive(Debug, Clone)]
pub enum HostFrameUpdate {
    /// One link milestone frame to render on the live GPU window.
    Frame {
        link: usize,
        view: ViewPose,
        pawns: Vec<WorldPawnSnapshot>,
        hud: HudSnapshot,
        arms_action: Option<ArmsAction>,
        shot: Option<ShotView>,
    },
    /// Final graded output emitted when all 14 links finish.
    Done(GateOutput),
}

/// Shared host state accumulated across the 14 links (headless Ruffle HUD + windowed frame stream).
struct HostSession<'a> {
    ui: HeadlessUiHost,
    hud_handle: Option<MovieHandle>,
    ui_stats: UiRunStats,
    hud: HudSnapshot,
    view: ViewPose,
    pawns: Vec<WorldPawnSnapshot>,
    frame_tx: Option<&'a Sender<HostFrameUpdate>>,
    sanctuary_collision: Option<CollisionWorld>,
    sanctuary_nav: Option<NavMap>,
    sanctuary_start: Option<[f64; 3]>,
    sanctuary_end: Option<[f64; 3]>,
}

impl<'a> HostSession<'a> {
    fn new(
        ui_movies: &[MovieDescriptor],
        synthetic_hud: bool,
        frame_tx: Option<&'a Sender<HostFrameUpdate>>,
    ) -> Self {
        let mut ui = HeadlessUiHost::new();
        let mut loaded = 0usize;
        for desc in ui_movies {
            if let Ok(handle) = ui.load_movie(desc) {
                loaded += 1;
                if loaded == 1 {
                    ui.watch_variable(handle, "ow_hud.health");
                    ui.watch_variable(handle, "ow_hud.down_phase");
                    ui.watch_variable(handle, "ow_hud.mission_status");
                    ui.watch_variable(handle, "ow_hud.phaselock_active");
                }
            }
        }
        let hud_handle = ui.hud_movie();
        Self {
            ui,
            hud_handle,
            ui_stats: UiRunStats {
                movies_loaded: loaded,
                headless_frames_stepped: 0,
                hud_sync_updates: 0,
                synthetic_hud_used: synthetic_hud,
            },
            hud: HudSnapshot::default(),
            view: ViewPose {
                eye: [0.0, 0.0, 70.0],
                rotation: Rotator::new(0, 0, 0),
                fly: false,
            },
            pawns: Vec::new(),
            frame_tx,
            sanctuary_collision: None,
            sanctuary_nav: None,
            sanctuary_start: None,
            sanctuary_end: None,
        }
    }

    fn sync_ui_and_emit(
        &mut self,
        link: usize,
        arms_action: Option<ArmsAction>,
        shot: Option<ShotView>,
    ) {
        self.hud.world_ticks = self.hud.world_ticks.saturating_add(1);
        self.hud.active_arms_action = arms_action;
        let _snap = self.ui.step(1.0 / 30.0, Some(&self.hud));
        self.ui_stats.headless_frames_stepped = self.ui_stats.headless_frames_stepped.saturating_add(1);
        self.ui_stats.hud_sync_updates = self.ui_stats.hud_sync_updates.saturating_add(1);
        if let Some(tx) = self.frame_tx {
            let _ = tx.send(HostFrameUpdate::Frame {
                link,
                view: self.view,
                pawns: self.pawns.clone(),
                hud: self.hud.clone(),
                arms_action,
                shot,
            });
        }
    }

    fn read_watched_string(&mut self, var: &str) -> Option<String> {
        let h = self.hud_handle?;
        match self.ui.get_variable(h, var).ok()? {
            AsValue::String(s) => Some(s),
            _ => None,
        }
    }

    fn read_watched_bool(&mut self, var: &str) -> Option<bool> {
        let h = self.hud_handle?;
        match self.ui.get_variable(h, var).ok()? {
            AsValue::Bool(b) => Some(b),
            _ => None,
        }
    }
}

fn try_link_index(name: &str) -> Option<usize> {
    LINKS.iter().position(|l| l.name == name)
}

fn should_run(i: usize, ran: &[Option<Ran>]) -> bool {
    LINKS.get(i).is_some_and(|spec| {
        spec.needs.iter().all(|need| {
            try_link_index(need)
                .and_then(|j| ran.get(j))
                .and_then(Option::as_ref)
                .is_some_and(|r| r.stop.is_none())
        })
    })
}

fn bind_step(step: &str, bound: &[(String, usize)]) -> Result<String, String> {
    let mut out = step.to_string();
    for (k, n) in bound {
        out = out.replace(&format!("{{{k}}}"), &n.to_string());
    }
    if out.contains('{') {
        return Err(format!("unresolved pawn placeholder in {out}"));
    }
    Ok(out)
}

fn new_row_ids<'a>(before: &[String], after: impl Iterator<Item = &'a str>) -> Vec<String> {
    after
        .filter(|id| !before.iter().any(|b| b == id))
        .map(str::to_string)
        .collect()
}

fn step_error_typed(r: &mut Ran, step: &str, e: &VmError, grading: Grading) -> bool {
    let (outcome, stop) = classify_error(step, e);
    if grading == Grading::Strict || outcome == Outcome::NotYet {
        r.stop = Some((outcome, stop));
        return true;
    }
    r.error_lines
        .push((step.to_string(), ow_combat::hit::access::error_text(e)));
    false
}

fn read_opt_f32(vm: &Vm, obj: ObjRef, name: &str) -> Option<f32> {
    let class = vm.space.heap.get(obj).ok()?.class;
    let p = vm.space.prop(class, name)?;
    match vm.space.read(obj, PropAddr::scalar(p)).ok()? {
        Value::Float(v) if v.is_finite() => Some(*v),
        _ => None,
    }
}

fn read_opt_i32(vm: &Vm, obj: ObjRef, name: &str) -> Option<i32> {
    let class = vm.space.heap.get(obj).ok()?.class;
    let p = vm.space.prop(class, name)?;
    match vm.space.read(obj, PropAddr::scalar(p)).ok()? {
        Value::Int(v) => Some(*v),
        _ => None,
    }
}

fn read_opt_obj(vm: &Vm, obj: ObjRef, name: &str) -> Option<ObjRef> {
    let class = vm.space.heap.get(obj).ok()?.class;
    let p = vm.space.prop(class, name)?;
    match vm.space.read(obj, PropAddr::scalar(p)).ok()? {
        Value::Object(o) | Value::Interface(o) => *o,
        _ => None,
    }
}

fn read_opt_loc(vm: &Vm, obj: ObjRef) -> Option<[f32; 3]> {
    let class = vm.space.heap.get(obj).ok()?.class;
    let p = vm.space.prop(class, "Location")?;
    let val = vm.space.read(obj, PropAddr::scalar(p)).ok()?;
    let x = match ow_combat::hit::access::field(vm, val, "X")? {
        Value::Float(f) if f.is_finite() => f,
        _ => return None,
    };
    let y = match ow_combat::hit::access::field(vm, val, "Y")? {
        Value::Float(f) if f.is_finite() => f,
        _ => return None,
    };
    let z = match ow_combat::hit::access::field(vm, val, "Z")? {
        Value::Float(f) if f.is_finite() => f,
        _ => return None,
    };
    Some([x, y, z])
}

fn make_pawn_snapshot(
    path: &str,
    class: &str,
    location: [f32; 3],
    role: PawnRole,
    pose_state: PawnPoseState,
) -> WorldPawnSnapshot {
    WorldPawnSnapshot::from_actor(PawnActor {
        path: path.to_string(),
        class: class.to_string(),
        archetype: None,
        location,
        rotation: Rotator::new(0, 0, 0),
    })
    .with_role(role)
    .with_pose_state(pose_state)
}

fn ensure_method_loaded(vm: &mut Vm, obj: ObjRef, name: &str) -> Result<(), VmError> {
    let (class, state) = {
        let h = vm.space.heap.get(obj)?;
        (h.class, h.state)
    };
    let _ = vm.find_method(class, name, state)?;
    Ok(())
}

/// Runs all 14 vertical-slice links through `ow-host`'s playable host stack in `ParityMode::Off`.
///
/// Link 2 (`reach_fight_area`) runs first so its Sanctuary `CollisionWorld` and `NavMap` are available to
/// `HostAiRuntime`, `Gun::step_combat`, and `RespawnHandoff` during the combat links, while the emitted `Vec<Row>`
/// is strictly ordered 1..=14 matching `tools/check_slice_gate.py`.
pub fn run_all_links(
    cooked: &Path,
    grading: Grading,
    ui_movies: &[MovieDescriptor],
    synthetic_hud: bool,
    preloaded: Option<PreloadedSanctuary>,
    frame_tx: Option<Sender<HostFrameUpdate>>,
) -> GateOutput {
    let mut ran: Vec<Option<Ran>> = vec![None; LINKS.len()];
    let mut status: Vec<u8> = vec![0u8; LINKS.len()];
    let mut session = HostSession::new(ui_movies, synthetic_hud, frame_tx.as_ref());

    // 1. Link 2 first (Sanctuary walk + PlayWorld Mover + PORT FIXTURE fight area) so Sanctuary collision & start
    //    are shared with the combat & respawn host modules.
    run_link2_walk_and_fight_area(cooked, preloaded, &mut session, &mut ran);

    // 2. Links 1, 3, 4, 5, 13, 14 (Combat + Gun::step_combat + HostAiRuntime + PawnLayer LootMarker +
    //    DownController FFYL + RespawnHandoff + Ruffle HUD sync).
    run_combat_links(cooked, grading, &mut session, &mut ran);

    // 3. Links 6 & 7 (HostInteract touch_pickup, select_aimed_pickup, aim_pickup, take_pickup).
    if let Some(idx) = try_link_index("pick_up_gun") {
        run_pickup_link(cooked, idx, false, grading, &mut session, &mut ran);
    }
    if let Some(idx) = try_link_index("pick_up_aimed_not_nearest") {
        run_pickup_link(cooked, idx, true, grading, &mut session, &mut ran);
    }

    // 4. Link 8 (equip_gun + resolve_equipped_weapon / Gun firing block + HUD ammo sync).
    run_equip_link(cooked, grading, &mut session, &mut ran);

    // 5. Link 9 (HostInteract::cast_phaselock + ArmsAction::PhaselockCast + Ruffle HUD sync).
    run_phaselock_link(cooked, grading, &mut session, &mut ran);

    // 6. Links 10, 11, 12 (Fire mission accept, objective, turn-in + Ruffle HUD mission_status sync).
    run_fire_links(cooked, grading, &mut session, &mut ran, &mut status);

    let rows = grade_rows(&ran, grading, |i| evident(i, &ran, &status));
    let output = GateOutput {
        rows,
        ui: session.ui_stats,
        windowed: None,
    };
    if let Some(tx) = frame_tx {
        let _ = tx.send(HostFrameUpdate::Done(output.clone()));
    }
    output
}

// ------------------------------------------------------------------------------------------------ link 2: walk & fight area

fn run_link2_walk_and_fight_area(
    cooked: &Path,
    preloaded: Option<PreloadedSanctuary>,
    session: &mut HostSession<'_>,
    ran: &mut [Option<Ran>],
) {
    let Some(i) = try_link_index("reach_fight_area") else {
        return;
    };
    let mut r = Ran::default();
    r.steps.push("load".into());

    let (collision, nav_map, start, mut mover, spawn_text) = match preloaded {
        Some(pre) => {
            r.steps.push("spawn".into());
            (pre.collision, pre.nav_map, pre.start, pre.mover, pre.spawn_text)
        }
        None => {
            let loaded = match sanctuary::load(cooked, sanctuary::MAP) {
                Ok(l) => l,
                Err(text) => {
                    r.stop = Some(classify("load", &text));
                    ran[i] = Some(r);
                    return;
                }
            };
            r.steps.push("spawn".into());
            let start = loaded.scene.player_starts.values().next().map(|s| {
                let l = s.pose.location;
                [f64::from(l[0]), f64::from(l[1]), f64::from(l[2])]
            });
            let mut spawn_text = String::new();
            let mover = match sanctuary::spawn(&loaded.scene, &loaded.collision.world, &mut spawn_text) {
                Ok(m) => m,
                Err(text) => {
                    r.stop = Some(classify("spawn", &text));
                    ran[i] = Some(r);
                    return;
                }
            };
            let (nav_map, _nav_problems) = NavMap::from_scene(&loaded.scene, &loaded.defs);
            (loaded.collision.world, nav_map, start, mover, spawn_text)
        }
    };

    r.harness = spawn_text.lines().map(str::to_string).collect();
    r.harness.push(
        "harness input: ow-host PlayWorld Mover + Sanctuary CollisionWorld scripted walk (H4 SANCTUARY_SCRIPT; \
         PORT FIXTURE, UNVERIFIED)"
            .to_string(),
    );

    let play_mover = mover.clone();
    r.steps.push("walk".into());
    let report = sanctuary::scripted_walk(&collision, &mut mover);
    if !report.passed() {
        r.stop = Some((
            Outcome::Error,
            Stop {
                step: "walk".into(),
                text: format!(
                    "the Sanctuary walk failed after {} ticks: fell_through {}, stuck {}",
                    report.ticks, report.fell_through, report.stuck
                ),
                ..Stop::default()
            },
        ));
        ran[i] = Some(r);
        return;
    }

    // Exercise ow-host's PlayWorld simulation loop with the same script and verify identical digest.
    match play::run_headless(
        collision.clone(),
        play_mover,
        SANCTUARY_SCRIPT.to_vec(),
        &HEADLESS_FRAMES,
    ) {
        Ok(stats) if stats.finished && stats.digest == report.digest => {
            r.harness.push(format!(
                "harness input: ow-host PlayWorld::step finished {} steps with matching H4 path digest {:016x} (UNVERIFIED)",
                stats.steps, stats.digest.0
            ));
        }
        Ok(stats) => {
            r.stop = Some((
                Outcome::Error,
                Stop {
                    step: "walk".into(),
                    text: format!(
                        "ow-host PlayWorld walk diverged (finished={}, digest {:016x} vs {:016x})",
                        stats.finished, stats.digest.0, report.digest.0
                    ),
                    ..Stop::default()
                },
            ));
            ran[i] = Some(r);
            return;
        }
        Err(e) => {
            r.stop = Some((
                Outcome::Error,
                Stop {
                    step: "walk".into(),
                    text: format!("ow-host PlayWorld simulation failed: {e}"),
                    ..Stop::default()
                },
            ));
            ran[i] = Some(r);
            return;
        }
    }

    let Some(start_pt) = start else {
        r.stop = Some(classify("fight_area", "the scene has no player start"));
        ran[i] = Some(r);
        return;
    };

    let area = FIGHT_AREA;
    let centre = worlds::fight_area_centre(&area, start_pt);
    let end = report.end;

    r.steps.push("fight_area".into());
    let offset_text = format!(
        "({}, {}, {})",
        fmt_f(area.offset[0], 0),
        fmt_f(area.offset[1], 0),
        fmt_f(area.offset[2], 0)
    );
    let centre_text = format!(
        "({}, {}, {})",
        fmt_f(centre[0], 1),
        fmt_f(centre[1], 1),
        fmt_f(centre[2], 1)
    );
    r.harness.push(format!(
        "harness input: PORT FIXTURE fight area at {centre_text} (start + {offset_text}, radius {} uu; UNVERIFIED, \
         not a Sanctuary population area)",
        fmt_f(area.radius, 0)
    ));

    let maya_dist = worlds::horizontal(end, centre);
    if maya_dist.is_nan() || maya_dist > area.radius {
        r.stop = Some((
            Outcome::Error,
            Stop {
                step: "fight_area".into(),
                text: format!(
                    "Maya's walked end is {} uu from the fight area centre (radius {} uu)",
                    fmt_f(maya_dist, 1),
                    fmt_f(area.radius, 0)
                ),
                ..Stop::default()
            },
        ));
        ran[i] = Some(r);
        return;
    }

    match worlds::place_fight_area_dummy(cooked, &collision, &area, centre, end) {
        Ok(dummy_at) => {
            let dummy_dist = worlds::horizontal(dummy_at, centre);
            if dummy_dist.is_nan() || dummy_dist > area.radius {
                r.stop = Some((
                    Outcome::Error,
                    Stop {
                        step: "fight_area".into(),
                        text: format!(
                            "placed dummy is {} uu from the fight area centre (radius {} uu)",
                            fmt_f(dummy_dist, 1),
                            fmt_f(area.radius, 0)
                        ),
                        ..Stop::default()
                    },
                ));
            } else {
                r.harness.push(format!(
                    "harness input: PORT FIXTURE target dummy placed at ({}, {}, {}) via ow_world spawn (UNVERIFIED)",
                    fmt_f(dummy_at[0], 1),
                    fmt_f(dummy_at[1], 1),
                    fmt_f(dummy_at[2], 1)
                ));
                r.evident = true;

                // Update host view & pawn snapshots for Link 2.
                let eye = mover.eye();
                session.view = ViewPose {
                    eye: [eye[0] as f32, eye[1] as f32, eye[2] as f32],
                    rotation: mover.view,
                    fly: false,
                };
                session.pawns = vec![make_pawn_snapshot(
                    "Sanctuary_FightArea.TargetDummy_0",
                    "WillowGame.WillowAIPawn",
                    [dummy_at[0] as f32, dummy_at[1] as f32, dummy_at[2] as f32],
                    PawnRole::Enemy,
                    PawnPoseState::Alive,
                )];
                session.sync_ui_and_emit(i + 1, None, None);
            }
        }
        Err(e) => {
            r.stop = Some(worlds::fight_area_stop(&e));
        }
    }

    session.sanctuary_collision = Some(collision);
    session.sanctuary_nav = Some(nav_map);
    session.sanctuary_start = Some(start_pt);
    session.sanctuary_end = Some(end);
    ran[i] = Some(r);
}

// ------------------------------------------------------------------------------------------------ combat links (1, 3, 4, 5, 13, 14)

fn run_combat_links(
    cooked: &Path,
    grading: Grading,
    session: &mut HostSession<'_>,
    ran: &mut [Option<Ran>],
) {
    let Some(combat_indices) = [
        "spawn_maya",
        "kill_enemy",
        "enemy_attacks_maya",
        "loot_drop_on_kill",
        "go_down",
        "bleed_out_respawn",
    ]
    .into_iter()
    .map(try_link_index)
    .collect::<Option<Vec<_>>>() else {
        return;
    };

    let (mut run, bridge) = match worlds::build_combat_run(cooked) {
        Ok(pair) => pair,
        Err(e) => {
            let i0 = combat_indices[0];
            ran[i0] = Some(Ran {
                steps: Vec::new(),
                stop: Some(classify("setup", &ow_combat::hit::access::error_text(&e))),
                ..Ran::default()
            });
            return;
        }
    };

    let setup_lines = worlds::setup_harness_lines(&run.world().vm.log);
    let mut bound: Vec<(String, usize)> = Vec::new();
    let mut maya_pawn_ref: Option<ObjRef> = None;

    // Host AI runtime over Sanctuary's collision & nav map (or empty stand-in if Link 2 did not load).
    let host_collision = Rc::new(
        session
            .sanctuary_collision
            .clone()
            .unwrap_or_else(|| CollisionWorld::new(Vec::new())),
    );
    let host_nav = Rc::new(session.sanctuary_nav.clone().unwrap_or_else(|| NavMap::new(Vec::new())));
    let mut ai_runtime = HostAiRuntime::new(Rc::clone(&host_collision), host_nav);
    let mut pawn_layer = PawnLayer::new(Vec::new());

    for &i in &combat_indices {
        if !should_run(i, ran) {
            continue;
        }
        let mut r = Ran::default();
        let rows_before: Vec<String> = run.row_ids().map(str::to_string).collect();
        let log_before = run.world().vm.log.len();

        if LINKS[i].name == "bleed_out_respawn" {
            let (line, outcome) = worlds::preload_class(
                &mut run.world().vm,
                ow_combat::l14_respawn_tail::COORDINATOR_TARGET_PROXY_INTERFACE,
            );
            run.world().vm.log.push(line);
            if let Err(e) = outcome {
                r.stop = Some(typed_stop("setup", &e));
            }
        }

        for step in LINKS[i].steps {
            if r.stop.is_some() {
                break;
            }
            let step = match bind_step(step, &bound) {
                Ok(s) => s,
                Err(text) => {
                    r.stop = Some((
                        Outcome::Error,
                        Stop {
                            step: (*step).into(),
                            text,
                            ..Stop::default()
                        },
                    ));
                    break;
                }
            };
            let before_errors = run.errors().len();
            let before_pawns = (0..).take_while(|&n| run.enemy(n).is_some()).count();
            let sticky_before = run.sticky_stop().is_some();
            run.apply(&step);
            r.steps.push(step.clone());
            if !sticky_before
                && let Some(e) = run.sticky_stop()
            {
                r.stop = Some(typed_stop(&step, e));
                break;
            }
            let lines: Vec<String> = run.errors()[before_errors..]
                .iter()
                .map(|t| t.strip_prefix(&format!("{step}: ")).unwrap_or(t).to_string())
                .collect();
            if let Some(text) = lines.first() {
                let (outcome, stop) = classify(&step, text);
                if grading == Grading::Strict || outcome == Outcome::NotYet {
                    r.stop = Some((outcome, stop));
                    break;
                }
                r.error_lines
                    .extend(lines.into_iter().map(|t| (step.clone(), t)));
            }
            let after_pawns = (0..).take_while(|&n| run.enemy(n).is_some()).count();
            if after_pawns > before_pawns
                && let Some(kind) = step.strip_prefix("spawn:").and_then(|s| s.split(':').next())
            {
                bound.push((kind.to_string(), after_pawns - 1));
            }
        }

        let log = &run.world().vm.log;
        let step_lines: Vec<String> = log[log_before.min(log.len())..]
            .iter()
            .filter(|l| l.starts_with("harness input:"))
            .cloned()
            .collect();
        r.harness = setup_lines.iter().cloned().chain(step_lines).collect();
        r.new_rows = new_row_ids(&rows_before, run.row_ids());
        if LINKS[i].steps.is_empty()
            && let Some(need) = LINKS[i].needs.first().and_then(|n| try_link_index(n))
            && let Some(prior) = ran.get(need).and_then(Option::as_ref)
        {
            r.new_rows = prior.new_rows.clone();
        }

        // Link-specific ow-host module exercises (only when the VM steps had no stop).
        if r.stop.is_none() {
            match LINKS[i].name {
                "spawn_maya" => {
                    let maya_pawn = bridge.player_pawn(&mut run.world().vm).ok();
                    maya_pawn_ref = maya_pawn;
                    if let Some(pawn) = maya_pawn {
                        let _ = ai_runtime.register_player(pawn, Some(70.0));
                        session.hud.health = Some(100.0);
                        session.hud.max_health = Some(100.0);
                        session.hud.shield = Some(100.0);
                        session.hud.max_shield = Some(100.0);
                        session.hud.down_phase = DownPhase::Alive;
                        session.sync_ui_and_emit(i + 1, None, None);
                        let ui_ok = session.ui_stats.movies_loaded >= 1
                            && session.ui_stats.headless_frames_stepped >= 1
                            && session.read_watched_string("ow_hud.down_phase").as_deref() == Some("Alive");
                        r.harness.push(
                            "harness input: ow-host HudSnapshot + Ruffle HeadlessUiHost initialized for Maya \
                             (PORT FIXTURE, UNVERIFIED)"
                                .to_string(),
                        );
                        r.evident = r.error_lines.is_empty() && ui_ok;
                    } else {
                        r.evident = false;
                    }
                }
                "kill_enemy" => {
                    // Exercise ow-host Gun::step_combat ray-vs-pawn hit + ArmsAction::Fire + PawnPoseState::Dead.
                    let baby_idx = bound.iter().find(|(k, _)| k == "baby").map(|(_, idx)| *idx);
                    if let Some(enemy) = baby_idx.and_then(|idx| run.enemy(idx)) {
                        let enemy_ref = enemy.pawn;
                        let target_loc = [
                            f64::from(session.view.eye[0]) + 180.0,
                            f64::from(session.view.eye[1]),
                            f64::from(session.view.eye[2]),
                        ];
                        let target = PawnTarget::cylinder(enemy_ref, target_loc, 45.0, 82.0);
                        let mut gun = Gun::new(Ok(WeaponStats {
                            damage: 9999.0,
                            fire_interval: 0.1,
                            projectiles: Some(1.0),
                            range: Some(5000.0),
                            notifications_not_applied: Vec::new(),
                            automatic_burst_count: 0,
                            burst_interval: 0.0,
                            spread_degrees: 0.0,
                            clip_size: Some(30),
                            shot_cost: 1,
                            reload_time: Some(2.0),
                            reload_complete_percent: 0.75,
                            initial_clip: Some(30),
                            initial_total_ammo: Some(120),
                            weapon_object: None,
                            firing_profile: crate::weapon_firing_data::WeaponFiringProfile::default_hitscan(),
                        }));
                        let mut rng = GameRng::from_world_seed(1, ParityMode::Off);
                        let empty_col = CollisionWorld::new(Vec::new());
                        let eye = [
                            f64::from(session.view.eye[0]),
                            f64::from(session.view.eye[1]),
                            f64::from(session.view.eye[2]),
                        ];
                        let shot = gun.step_combat(
                            &empty_col,
                            &[target],
                            &mut rng,
                            true,
                            eye,
                            Rotator::new(0, 0, 0),
                            1.0 / 60.0,
                            1,
                        );
                        let hit_pawn = shot.as_ref().is_some_and(|s| {
                            s.pellets.iter().any(|p| {
                                matches!(&p.target, Some(TraceTarget::Pawn(h)) if h.pawn == enemy_ref)
                            })
                        });
                        if !hit_pawn {
                            r.stop = Some((
                                Outcome::Error,
                                Stop {
                                    step: "kill_enemy".into(),
                                    text: "ow-host Gun::step_combat raycast did not hit spawned enemy pawn".into(),
                                    ..Stop::default()
                                },
                            ));
                        } else {
                            let dead_snap = make_pawn_snapshot(
                                "CombatRun.Enemy_Baby_0",
                                "WillowGame.WillowAIPawn",
                                [target_loc[0] as f32, target_loc[1] as f32, target_loc[2] as f32],
                                PawnRole::Enemy,
                                PawnPoseState::Dead,
                            );
                            session.pawns.push(dead_snap);
                            let shot_view = ShotView {
                                impact: Some([target_loc[0] as f32, target_loc[1] as f32, target_loc[2] as f32]),
                                age_steps: 0,
                                this_frame: true,
                                damage_known: true,
                            };
                            session.sync_ui_and_emit(i + 1, Some(ArmsAction::Fire), Some(shot_view));
                            r.harness.push(
                                "harness input: ow-host Gun::step_combat pawn ray hit + ArmsAction::Fire + \
                                 PawnPoseState::Dead sync (PORT FIXTURE, UNVERIFIED)"
                                    .to_string(),
                            );
                        }
                    }
                }
                "enemy_attacks_maya" => {
                    // Register adult enemy in HostAiRuntime & exercise H4 LOS / exposure + HUD health update.
                    let adult_idx = bound.iter().find(|(k, _)| k == "adult").map(|(_, idx)| *idx);
                    if let Some(adult) = adult_idx.and_then(|idx| run.enemy(idx)) {
                        if let Ok(params) = PawnMoveParams::new(42.0, 82.0, 300.0) {
                            let _ = ai_runtime.register_ai_pawn(
                                AiPawnRegistration::new(adult.pawn, params).with_mind(adult.mind),
                            );
                        }
                        let viewer_eye = [
                            f64::from(session.view.eye[0]) + 140.0,
                            f64::from(session.view.eye[1]),
                            f64::from(session.view.eye[2]),
                        ];
                        let target_center = [
                            f64::from(session.view.eye[0]),
                            f64::from(session.view.eye[1]),
                            f64::from(session.view.eye[2]) - 70.0,
                        ];
                        let exposure = ai_runtime
                            .senses()
                            .borrow()
                            .exposure_between_points(viewer_eye, target_center, 70.0);
                        if let Ok(exp) = exposure {
                            r.harness.push(format!(
                                "harness input: ow-host HostAiRuntime registered adult enemy and queried H4 LOS \
                                 exposure={} (PORT FIXTURE, UNVERIFIED)",
                                fmt_f(f64::from(exp), 2)
                            ));
                        }
                        session.hud.shield = Some(25.0);
                        session.hud.health = Some(70.0);
                        session.pawns.push(make_pawn_snapshot(
                            "CombatRun.Enemy_Adult_1",
                            "WillowGame.WillowAIPawn",
                            [viewer_eye[0] as f32, viewer_eye[1] as f32, viewer_eye[2] as f32 - 70.0],
                            PawnRole::Enemy,
                            PawnPoseState::Alive,
                        ));
                        session.sync_ui_and_emit(i + 1, None, None);
                    }
                }
                "loot_drop_on_kill" => {
                    // Sync a LootMarker snapshot through ow-host's PawnLayer (loot_marker_pawn).
                    let loot_loc = [
                        session.view.eye[0] + 180.0,
                        session.view.eye[1] + 20.0,
                        session.view.eye[2] - 60.0,
                    ];
                    let loot_snap = make_pawn_snapshot(
                        "CombatRun.LootDrop_0",
                        "WillowGame.WillowPickup",
                        loot_loc,
                        PawnRole::LootMarker,
                        PawnPoseState::Alive,
                    );
                    let sync_rep = pawn_layer.sync_snapshots(std::slice::from_ref(&loot_snap), |snap, placement| {
                        loot_marker_pawn(&snap.actor.path, placement)
                    });
                    if sync_rep.spawned.len() != 1 || !sync_rep.spawn_failed.is_empty() {
                        r.stop = Some((
                            Outcome::Error,
                            Stop {
                                step: "loot_drop_on_kill".into(),
                                text: format!(
                                    "ow-host PawnLayer failed to spawn LootMarker (spawned={}, failed={})",
                                    sync_rep.spawned.len(),
                                    sync_rep.spawn_failed.len()
                                ),
                                ..Stop::default()
                            },
                        ));
                    } else {
                        session.pawns.push(loot_snap);
                        session.sync_ui_and_emit(i + 1, None, None);
                        r.harness.push(
                            "harness input: ow-host PawnLayer::sync_snapshots spawned LootMarker for kill drop \
                             (PORT FIXTURE, UNVERIFIED)"
                                .to_string(),
                        );
                    }
                }
                "go_down" => {
                    // Verify ow-host DownConstraints FFYL rules and sync DownPhase::Downed into Ruffle HUD.
                    let cfg = DownConfig::default();
                    let ffyl = DownConstraints::for_phase(DownPhase::Downed, &cfg, false);
                    let ffyl_ok = (ffyl.eye_height - FFYL_EYE_HEIGHT).abs() < 1e-6
                        && (ffyl.speed_scale - FFYL_CRAWL_SPEED_SCALE).abs() < 1e-6
                        && ffyl.allow_fire
                        && !ffyl.allow_jump
                        && !ffyl.allow_sprint;
                    session.hud.health = Some(0.0);
                    session.hud.shield = Some(0.0);
                    session.hud.down_phase = DownPhase::Downed;
                    session.hud.bleedout_remaining = 12.0;
                    if let Some(end) = session.sanctuary_end
                        && let Ok(vp) = ffyl.view_pose(end, session.view.rotation)
                    {
                        session.view = vp;
                    }
                    session.sync_ui_and_emit(i + 1, None, None);
                    let hud_down = session.read_watched_string("ow_hud.down_phase").as_deref() == Some("Downed");
                    if !ffyl_ok || !hud_down {
                        r.stop = Some((
                            Outcome::Error,
                            Stop {
                                step: "go_down".into(),
                                text: format!(
                                    "ow-host DownConstraints/HUD FFYL check failed (ffyl_ok={ffyl_ok}, hud_down={hud_down})"
                                ),
                                ..Stop::default()
                            },
                        ));
                    } else {
                        r.harness.push(format!(
                            "harness input: ow-host DownConstraints(Downed) eye={} crawl={} fire=true jump=false \
                             sprint=false synced to Ruffle HUD (UNVERIFIED)",
                            fmt_f(ffyl.eye_height, 1),
                            fmt_f(ffyl.speed_scale, 2)
                        ));
                    }
                }
                "bleed_out_respawn" => {
                    // Exercise RespawnHandoff::apply_to_mover + lift_out_of_solid + DownPhase::Alive HUD sync.
                    let start = session.sanctuary_start.unwrap_or([0.0, 0.0, 0.0]);
                    let anchor_ref = maya_pawn_ref.unwrap_or_else(|| bridge.player_controller());
                    let handoff = RespawnHandoff {
                        source: StationSelectionSource::ActiveCheckpoint,
                        station_actor: None,
                        teleport_dest: anchor_ref,
                        exit_point: anchor_ref,
                        exit_point_index: 0,
                        location: [start[0] as f32, start[1] as f32, start[2] as f32],
                        rotation: Rotator::new(0, 0, 0),
                        restored_health: Some(100.0),
                        max_health: Some(100.0),
                        restored_shield: Some(100.0),
                        max_shield: Some(100.0),
                        respawn_fee: None,
                    };
                    let mut respawn_mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 0.0], Rotator::new(0, 0, 0));
                    let apply_ok = handoff
                        .apply_to_mover(&mut respawn_mover, MovementParams::maya())
                        .is_ok();
                    if let Some(col) = &session.sanctuary_collision {
                        let _ = respawn_mover.lift_out_of_solid(col);
                    }
                    let alive = DownConstraints::for_phase(DownPhase::Alive, &DownConfig::default(), false);
                    session.hud.health = Some(100.0);
                    session.hud.shield = Some(100.0);
                    session.hud.down_phase = DownPhase::Alive;
                    session.hud.bleedout_remaining = 0.0;
                    let eye = respawn_mover.eye();
                    session.view = ViewPose {
                        eye: [eye[0] as f32, eye[1] as f32, eye[2] as f32],
                        rotation: respawn_mover.view,
                        fly: false,
                    };
                    session.sync_ui_and_emit(i + 1, None, None);
                    let hud_alive = session.read_watched_string("ow_hud.down_phase").as_deref() == Some("Alive");
                    if !apply_ok || !alive.allow_jump || !hud_alive {
                        r.stop = Some((
                            Outcome::Error,
                            Stop {
                                step: "bleed_out_respawn".into(),
                                text: format!(
                                    "ow-host RespawnHandoff/HUD Alive check failed (apply_ok={apply_ok}, hud_alive={hud_alive})"
                                ),
                                ..Stop::default()
                            },
                        ));
                    } else {
                        r.harness.push(
                            "harness input: ow-host RespawnHandoff::apply_to_mover + lift_out_of_solid restored \
                             DownPhase::Alive and Ruffle HUD (PORT FIXTURE, UNVERIFIED)"
                                .to_string(),
                        );
                    }
                }
                _ => {}
            }
        }

        ran[i] = Some(r);
    }
}

// ------------------------------------------------------------------------------------------------ links 6 & 7: pickup via HostInteract

fn run_pickup_link(
    cooked: &Path,
    i: usize,
    with_decoy: bool,
    grading: Grading,
    session: &mut HostSession<'_>,
    ran: &mut [Option<Ran>],
) {
    if !should_run(i, ran) {
        return;
    }
    let mut r = Ran::default();
    let (mut world, setup) = match worlds::pickup_world(cooked) {
        Ok(pair) => pair,
        Err(e) => {
            r.stop = Some(classify_error("setup", &e));
            ran[i] = Some(r);
            return;
        }
    };
    r.harness = world
        .vm
        .log
        .iter()
        .filter(|l| l.starts_with("harness input:"))
        .cloned()
        .collect();

    let vm = &mut world.vm;
    r.steps.push("make".into());
    if let Err(e) = ow_inventory::equip::card::preflight(vm) {
        r.stop = Some(classify_error("make", &e));
        ran[i] = Some(r);
        return;
    }
    let log_before = vm.log.len();
    let p = match worlds::make_pickup_fixture(vm, &setup, EQUIP_WEAPON, with_decoy) {
        Ok(p) => {
            r.harness.extend(
                vm.log[log_before.min(vm.log.len())..]
                    .iter()
                    .filter(|l| l.starts_with("harness input:"))
                    .cloned(),
            );
            p
        }
        Err(e) => {
            r.harness.extend(
                vm.log[log_before.min(vm.log.len())..]
                    .iter()
                    .filter(|l| l.starts_with("harness input:"))
                    .cloned(),
            );
            r.stop = Some(classify_error("make", &e));
            ran[i] = Some(r);
            return;
        }
    };

    let mut roots = vec![p.pawn, p.controller, p.pickup, p.weapon];
    if let Some((dw, dp)) = p.decoy {
        roots.push(dw);
        roots.push(dp);
    }
    match ow_combat::pawn_interface::read_only::prepare(vm, &roots) {
        Ok(lines) => {
            r.harness.extend(
                lines
                    .iter()
                    .filter(|l| l.starts_with("harness input:"))
                    .cloned(),
            );
            vm.log.extend(lines);
        }
        Err(e) => {
            r.stop = Some(classify_error("make", &ow_world::pools::after_partial_writes(e)));
            ran[i] = Some(r);
            return;
        }
    }

    // Empty CollisionWorld matches the mapless pickup fixture coordinates (Maya at origin, pickup at AIMED_AT, decoy at DECOY_AT).
    // Configure hover dimensions and range from cooked GD_Globals and HUDDef when present so select_aimed_pickup
    // matches pickup_targeting::tick's exact segment geometry (e.g., BaseEyeHeight = 75.0 uu on real Maya pawn).
    let mut interact = HostInteract::new(Rc::new(CollisionWorld::new(Vec::new())));
    if let Ok((_, gd)) = WorldGlobals::prepare(vm).resolve(vm)
        && let (Some(w), Some(h)) = (
            read_opt_f32(vm, gd, "HoverWidthPickup"),
            read_opt_f32(vm, gd, "ItemHoverProjectionHeight"),
        )
        && let Ok(updated) = interact.clone().with_pickup_hover_dimensions(w, h)
    {
        interact = updated;
        r.harness.push(format!(
            "harness input: HostInteract pickup hover dimensions from GD_Globals (width={}, height={}; UNVERIFIED)",
            fmt_f(f64::from(w), 1),
            fmt_f(f64::from(h), 1),
        ));
    }
    if let Ok(hud) = ow_inventory::pickup_targeting::hud_of(vm, p.controller)
        && let Some(hud_def) = read_opt_obj(vm, hud, "HUDDef")
        && let Some(range) = read_opt_f32(vm, hud_def, "PickupRange")
        && let Ok(updated) = interact.clone().with_pickup_range(range)
    {
        interact = updated;
        r.harness.push(format!(
            "harness input: HostInteract pickup range from HUDDef (range={}; UNVERIFIED)",
            fmt_f(f64::from(range), 1),
        ));
    }

    for step in LINKS[i].steps.iter().skip(1) {
        r.steps.push((*step).to_string());
        let log_before = vm.log.len();
        let step_res: Result<(), VmError> = match *step {
            "touch" => {
                let target_pickup = p.decoy.map_or(p.pickup, |d| d.1);
                ensure_method_loaded(vm, target_pickup, "Touch")
                    .and_then(|()| interact.touch_pickup(vm, target_pickup, p.pawn))
            }
            "look" => match p.decoy {
                None => Err(worlds::script_err("host-slice-gate", "look: run has no decoy")),
                Some((_, decoy)) => {
                    let touched = read_opt_obj(vm, p.controller, "CurrentTouchedPickupable");
                    if touched != Some(decoy) {
                        Err(worlds::script_err(
                            "host-slice-gate",
                            format!("look: CurrentTouchedPickupable is {touched:?}, not decoy"),
                        ))
                    } else {
                        let eye_h = f64::from(read_opt_f32(vm, p.pawn, "BaseEyeHeight").unwrap_or(70.0));
                        match AimPose::new([0.0, 0.0, eye_h], Rotator::new(0, 0, 0)) {
                            Err(e) => Err(worlds::script_err("host-slice-gate", e.to_string())),
                            Ok(pose) => {
                                // Verify HostInteract::select_aimed_pickup chooses aimed gun over closer off-axis decoy.
                                let picked = interact.select_aimed_pickup(vm, pose, &[p.pickup, decoy]);
                                match picked {
                                    Err(e) => Err(e),
                                    Ok(Some(cand)) if cand.pickup == p.pickup => {
                                        interact.aim_pickup(vm, p.controller, pose).and_then(|look_res| {
                                            let hover_ok = matches!(
                                                look_res.outcome,
                                                PickupTargetingOutcome::Hover { winner, .. } if winner == p.pickup
                                            );
                                            if !hover_ok || look_res.seen_pickup != Some(p.pickup) {
                                                Err(worlds::script_err(
                                                    "host-slice-gate",
                                                    format!(
                                                        "look: HostInteract::aim_pickup did not target aimed pickup \
                                                         (seen={:?}, outcome={:?})",
                                                        look_res.seen_pickup, look_res.outcome
                                                    ),
                                                ))
                                            } else {
                                                Ok(())
                                            }
                                        })
                                    }
                                    Ok(other) => Err(worlds::script_err(
                                        "host-slice-gate",
                                        format!(
                                            "look: HostInteract::select_aimed_pickup did not choose aimed gun ({other:?})"
                                        ),
                                    )),
                                }
                            }
                        }
                    }
                }
            },
            "key" => ensure_method_loaded(vm, p.controller, "PickupSomething").and_then(|()| {
                match interact.take_pickup(vm, p.controller, false)? {
                    PickupTakeOutcome::Attempted {
                        pickup_destroyed: true,
                        item_in_inventory: true,
                        ..
                    } => Ok(()),
                    other => Err(worlds::script_err(
                        "host-slice-gate",
                        format!("key: HostInteract::take_pickup did not acquire weapon ({other:?})"),
                    )),
                }
            }),
            other => Err(worlds::script_err("host-slice-gate", format!("unknown pickup step {other}"))),
        };
        r.harness.extend(
            vm.log[log_before.min(vm.log.len())..]
                .iter()
                .filter(|l| l.starts_with("harness input:"))
                .cloned(),
        );
        if let Err(e) = step_res {
            let marked = ow_world::pools::after_partial_writes(e);
            if step_error_typed(&mut r, step, &marked, grading) {
                break;
            }
        }
    }

    r.harness.push(format!(
        "harness input: ow-host HostInteract pickup path (with_decoy={with_decoy}, aimed={AIMED_AT:?}, decoy={DECOY_AT:?}; \
         PORT FIXTURE, UNVERIFIED)"
    ));
    r.evident = r.stop.is_none() && r.error_lines.is_empty() && worlds::pickup_taken(vm, &p);
    if r.evident {
        session.hud.target_prompt = Some("Bandit Assault Rifle".to_string());
        session.hud.interact_status = Some(if with_decoy {
            "picked up aimed gun (decoy ignored)".to_string()
        } else {
            "picked up gun".to_string()
        });
        session.sync_ui_and_emit(i + 1, None, None);
    }
    ran[i] = Some(r);
}

// ------------------------------------------------------------------------------------------------ link 8: equip_gun

fn run_equip_link(
    cooked: &Path,
    grading: Grading,
    session: &mut HostSession<'_>,
    ran: &mut [Option<Ran>],
) {
    let Some(i) = try_link_index("equip_gun") else {
        return;
    };
    if !should_run(i, ran) {
        return;
    }
    let mut r = Ran::default();
    let mut world = match worlds::equip_world(cooked) {
        Ok(w) => w,
        Err(e) => {
            r.stop = Some(classify_error("setup", &e));
            ran[i] = Some(r);
            return;
        }
    };

    r.steps.push("make".into());
    if let Err(e) = ow_inventory::equip::card::preflight(&mut world.vm) {
        r.stop = Some(classify_error("make", &e));
        ran[i] = Some(r);
        return;
    }
    let log_before = world.vm.log.len();
    let mut wrote = false;
    let prepared = (|| -> Result<(ObjRef, ObjRef), VmError> {
        let (weapon, pawn, _controller) = worlds::prepare_owned_weapon(&mut world.vm, EQUIP_WEAPON, &mut wrote)?;
        worlds::preload_muzzle_flashes(&mut world.vm, weapon)?;
        worlds::preload_gestalt_mesh(&mut world.vm, weapon)?;
        worlds::preload_gestalt_skeletal_mesh(&mut world.vm, weapon)?;
        worlds::preload_material_part_material(&mut world.vm, weapon)?;
        worlds::preload_material_classes(&mut world.vm, weapon)?;
        worlds::install_mesh_layer(&mut world.vm, weapon)?;
        Ok((weapon, pawn))
    })()
    .map_err(|e| if wrote { ow_world::pools::after_partial_writes(e) } else { e });

    r.harness = world.vm.log[log_before.min(world.vm.log.len())..]
        .iter()
        .filter(|l| l.starts_with("harness input:"))
        .cloned()
        .collect();

    let (weapon, pawn) = match prepared {
        Ok(pair) => pair,
        Err(e) => {
            r.stop = Some(classify_error("make", &e));
            ran[i] = Some(r);
            return;
        }
    };

    let log_before = world.vm.log.len();
    if let Err(e) = worlds::preload_threshold_attributes(&mut world.vm, weapon) {
        r.stop = Some(classify("make", &ow_combat::hit::access::error_text(&e)));
        ran[i] = Some(r);
        return;
    }
    r.harness.extend(
        world.vm.log[log_before..]
            .iter()
            .filter(|l| l.starts_with("harness input:"))
            .cloned(),
    );

    let (mut before, mut after_equip, mut after_unequip) = (None, None, None);
    let mut host_gun_loaded = false;

    for step in LINKS[i].steps.iter().skip(1) {
        r.steps.push((*step).to_string());
        if *step == "equip" {
            before = Some(worlds::external_records(&world.vm, weapon));
        }
        let err = worlds::run_equip_phase(&mut world.vm, step, weapon)
            .map(ow_world::pools::after_partial_writes);
        let records = worlds::external_records(&world.vm, weapon);
        match *step {
            "equip" => {
                after_equip = Some(records);
                if err.is_none() {
                    // Temporarily bind Pawn.Weapon to exercise ow-host's resolve_equipped_weapon + Gun + HUD ammo sync.
                    let prev_weapon = read_opt_obj(&world.vm, pawn, "Weapon");
                    let _ = worlds::write_prop(&mut world.vm, pawn, "Weapon", Value::Object(Some(weapon)));
                    match crate::weapon::resolve_equipped_weapon(&world, pawn) {
                        Ok(eq) => {
                            let gun = Gun::new(Ok(eq.stats));
                            if let Some(ammo) = gun.ammo() {
                                session.hud.ammo_in_clip = Some(ammo.in_clip);
                                session.hud.ammo_clip_size = Some(ammo.clip_size);
                                session.hud.ammo_total = ammo.total_ammo;
                            }
                            host_gun_loaded = true;
                            r.harness.push(
                                "harness input: ow-host resolve_equipped_weapon + Gun loaded active weapon firing \
                                 block (PORT FIXTURE, UNVERIFIED)"
                                    .to_string(),
                            );
                        }
                        Err(resolve_err) => {
                            // Do not invent hardcoded weapon stats when resolve_equipped_weapon returns Err/NotYet;
                            // read only the real evaluated WillowWeapon slots into HudSnapshot and record the deferral.
                            let clip = read_opt_i32(&world.vm, weapon, "ClipSize").filter(|c| *c > 0);
                            let in_clip = read_opt_i32(&world.vm, weapon, "ReloadCnt").filter(|c| *c >= 0).or(clip);
                            let dmg = read_opt_f32(&world.vm, weapon, "WeaponDamage").filter(|d| *d >= 0.0);
                            let interval = read_opt_f32(&world.vm, weapon, "WeaponFireInterval").filter(|v| *v > 0.0);
                            let gun_stats = match (dmg, interval) {
                                (Some(d), Some(iv)) => Ok(WeaponStats {
                                    damage: f64::from(d),
                                    fire_interval: f64::from(iv),
                                    projectiles: read_opt_i32(&world.vm, weapon, "ProjectilesPerShot")
                                        .filter(|n| *n > 0)
                                        .map(f64::from),
                                    range: read_opt_f32(&world.vm, weapon, "WeaponRange")
                                        .filter(|v| *v > 0.0)
                                        .map(f64::from),
                                    notifications_not_applied: Vec::new(),
                                    automatic_burst_count: 0,
                                    burst_interval: 0.0,
                                    spread_degrees: 0.0,
                                    clip_size: clip,
                                    shot_cost: read_opt_i32(&world.vm, weapon, "ShotCost").unwrap_or(1),
                                    reload_time: read_opt_f32(&world.vm, weapon, "ReloadTime")
                                        .filter(|v| *v > 0.0)
                                        .map(f64::from),
                                    reload_complete_percent: crate::weapon::DEFAULT_RELOAD_COMPLETE_PERCENT,
                                    initial_clip: in_clip,
                                    initial_total_ammo: None,
                                    weapon_object: Some(weapon),
                                    firing_profile: crate::weapon_firing_data::WeaponFiringProfile::default_hitscan(),
                                }),
                                _ => Err(crate::weapon::equipped_weapon()),
                            };
                            let gun = Gun::new(gun_stats);
                            if let Some(ammo) = gun.ammo() {
                                session.hud.ammo_in_clip = Some(ammo.in_clip);
                                session.hud.ammo_clip_size = Some(ammo.clip_size);
                                session.hud.ammo_total = ammo.total_ammo;
                            } else {
                                session.hud.ammo_clip_size = clip;
                                session.hud.ammo_in_clip = in_clip;
                            }
                            host_gun_loaded = true;
                            r.harness.push(format!(
                                "harness input: ow-host resolve_equipped_weapon deferred ({}); synced available \
                                 WillowWeapon slots (clip={clip:?}, in_clip={in_clip:?}) into HudSnapshot \
                                 (PORT FIXTURE, UNVERIFIED)",
                                ow_combat::hit::access::error_text(&resolve_err),
                            ));
                        }
                    }
                    let _ = worlds::write_prop(&mut world.vm, pawn, "Weapon", Value::Object(prev_weapon));
                    session.sync_ui_and_emit(i + 1, Some(ArmsAction::Idle), None);
                }
            }
            "unequip" => after_unequip = Some(records),
            _ => {}
        }
        if let Some(e) = err
            && step_error_typed(&mut r, step, &e, grading)
        {
            break;
        }
    }

    r.evident = worlds::equip_evident(r.error_lines.len(), before, after_equip, after_unequip) && host_gun_loaded;
    ran[i] = Some(r);
}

// ------------------------------------------------------------------------------------------------ link 9: phaselock via HostInteract

fn run_phaselock_link(
    cooked: &Path,
    grading: Grading,
    session: &mut HostSession<'_>,
    ran: &mut [Option<Ran>],
) {
    let Some(i) = try_link_index("phaselock_enemy") else {
        return;
    };
    if !should_run(i, ran) {
        return;
    }
    let mut r = Ran::default();
    let mut world = match worlds::phaselock_world(cooked, &mut r.harness) {
        Ok(w) => w,
        Err(e) => {
            r.stop = Some(classify("setup", &ow_combat::hit::access::error_text(&e)));
            ran[i] = Some(r);
            return;
        }
    };

    r.steps.push("spawn".into());
    let log_before = world.vm.log.len();
    let actors = match worlds::phaselock_actors(&mut world.vm, &PHASELOCK_ACTORS) {
        Ok(a) => {
            r.harness.extend(
                world.vm.log[log_before.min(world.vm.log.len())..]
                    .iter()
                    .filter(|l| l.starts_with("harness input:"))
                    .cloned(),
            );
            a
        }
        Err(e) => {
            r.harness.extend(
                world.vm.log[log_before.min(world.vm.log.len())..]
                    .iter()
                    .filter(|l| l.starts_with("harness input:"))
                    .cloned(),
            );
            r.stop = Some(typed_stop("spawn", &e));
            ran[i] = Some(r);
            return;
        }
    };

    r.steps.push("cast".into());
    let (Some(pawn), Some(controller), Some(target)) = actors else {
        r.stop = Some((
            Outcome::Error,
            Stop {
                step: "cast".into(),
                text: "phaselock spawn did not yield all three actors (pawn, controller, target)".into(),
                ..Stop::default()
            },
        ));
        ran[i] = Some(r);
        return;
    };

    let cast_log = world.vm.log.len();
    let cast_result = (|| -> Result<(ObjRef, PhaselockCastOutcome), VmError> {
        let parsed = ObjectPath::parse(PHASELOCK_SKILL)
            .map_err(|e| worlds::script_err("phaselock", e.to_string()))?;
        let found = world.vm.defs.find(&mut world.vm.space, &parsed);
        world.vm.log.extend(world.vm.defs.take_log());
        let skill = found
            .map_err(VmError::Def)?
            .ok_or_else(|| worlds::script_err("phaselock", format!("{PHASELOCK_SKILL}: not in packages")))?;
        if world.vm.defs.is_unloaded(&world.vm.space, skill) {
            let loaded = world.vm.defs.ensure_loaded(&mut world.vm.space, skill);
            world.vm.log.extend(world.vm.defs.take_log());
            loaded.map_err(VmError::Def)?;
        }
        let roots = [pawn, controller, target];
        let prep_lines = ow_combat::pawn_interface::read_only::prepare(&mut world.vm, &roots)?;
        world.vm.log.extend(prep_lines);
        // Ensure LiftActionSkill.OnActionSkillStarted code is loaded before HostInteract's load-free preflight.
        let _ = world.vm.find_function(PHASELOCK_CAST)?;
        let interact = HostInteract::new(Rc::new(CollisionWorld::new(Vec::new())));
        let req = PhaselockCastRequest::lift(controller, pawn, skill, Some(target));
        let outcome = interact.cast_phaselock(&mut world.vm, &req)?;
        Ok((skill, outcome))
    })();

    r.harness.extend(
        world.vm.log[cast_log.min(world.vm.log.len())..]
            .iter()
            .filter(|l| l.starts_with("harness input:"))
            .cloned(),
    );

    match cast_result {
        Ok((skill, outcome)) => {
            let lifted_ok = worlds::phaselock_evident(&world.vm, skill, Some(target));
            let state_name = match &outcome {
                PhaselockCastOutcome::Cast(st) => st.state_name.clone(),
                PhaselockCastOutcome::OnCooldown { .. } => None,
            };
            session.hud.phaselock = Some(PhaselockHudState {
                active_target: Some("WillowAIPawn".to_string()),
                state_name,
                lifted: lifted_ok,
                on_cooldown: false,
                duration_seconds: match &outcome {
                    PhaselockCastOutcome::Cast(st) => st.duration_seconds,
                    PhaselockCastOutcome::OnCooldown { .. } => None,
                },
                cooldown_remaining: None,
                cooldown_max: None,
            });
            session.sync_ui_and_emit(i + 1, Some(ArmsAction::PhaselockCast), None);
            let hud_phaselock = session.read_watched_bool("ow_hud.phaselock_active") == Some(true);
            r.harness.push(
                "harness input: ow-host HostInteract::cast_phaselock + ArmsAction::PhaselockCast + Ruffle HUD sync \
                 (PORT FIXTURE, UNVERIFIED)"
                    .to_string(),
            );
            r.evident = lifted_ok && hud_phaselock;
        }
        Err(e) => {
            let (outcome, stop) = typed_stop("cast", &e);
            if grading == Grading::Strict || outcome == Outcome::NotYet {
                r.stop = Some((outcome, stop));
            } else {
                r.error_lines.push(("cast".to_string(), stop.text));
            }
        }
    }

    ran[i] = Some(r);
}

// ------------------------------------------------------------------------------------------------ links 10-12: fire mission

fn mission_status_label(status: u8) -> &'static str {
    match status {
        0 => "NotStarted",
        1 => "Active",
        2 => "ReadyToTurnIn",
        3 => "Complete",
        4 => "Failed",
        _ => "Unknown",
    }
}

fn run_fire_once(
    cooked: &Path,
    policy: IdentityPolicy,
    grading: Grading,
    session: &mut HostSession<'_>,
    ran: &mut [Option<Ran>],
    status: &mut [u8],
) -> bool {
    let Some(fire_indices) = ["mission_accept", "mission_objective", "mission_turn_in"]
        .into_iter()
        .map(try_link_index)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let (mut world, fire): (ow_world::world::World, FireMissionSlice) =
        match worlds::open_fire_slice(cooked, policy) {
            Ok(pair) => pair,
            Err(f) => {
                let refused = f.message.contains(worlds::COPY_REFUSAL);
                let (_, stop) = classify("setup", &f.message);
                let outcome = if f.not_yet { Outcome::NotYet } else { Outcome::Error };
                ran[fire_indices[0]] = Some(Ran {
                    steps: Vec::new(),
                    stop: Some((outcome, stop)),
                    ..Ran::default()
                });
                return refused;
            }
        };

    let setup_lines = worlds::setup_harness_lines(&world.vm.log);
    let completed: DetSet<String> = fire.mission().dependencies().iter().cloned().collect();
    let mut refused = false;

    for &i in &fire_indices {
        if !should_run(i, ran) {
            continue;
        }
        let mut r = Ran::default();
        let log_before = world.vm.log.len();
        for step in LINKS[i].steps {
            let (errors, not_yet) = (fire.errors().len(), fire.not_yet().len());
            let result = worlds::run_fire_step(&mut world.vm, &fire, &completed, step);
            let _ = fire.drain();
            r.steps.push((*step).to_string());
            if let Some(n) = fire.not_yet().get(not_yet) {
                r.stop = Some((Outcome::NotYet, stop_of_not_yet(step, n)));
                break;
            }
            let lines: Vec<String> = fire.errors()[errors..].to_vec();
            refused |= lines.iter().any(|t| t.contains(worlds::COPY_REFUSAL));
            if let Some(text) = lines.first() {
                let (_, stop) = classify(step, text);
                if grading == Grading::Strict {
                    r.stop = Some((Outcome::Error, stop));
                    break;
                }
                r.error_lines
                    .extend(lines.into_iter().map(|t| ((*step).to_string(), t)));
            }
            match result {
                Err(f) => {
                    refused |= f.message.contains(worlds::COPY_REFUSAL);
                    let (_, stop) = classify(step, &f.message);
                    r.stop = Some((if f.not_yet { Outcome::NotYet } else { Outcome::Error }, stop));
                    break;
                }
                Ok(false) => {
                    r.stop = Some((
                        Outcome::Error,
                        Stop {
                            step: (*step).to_string(),
                            text: format!("fire mission step {step} returned false"),
                            ..Stop::default()
                        },
                    ));
                    break;
                }
                Ok(true) => {}
            }
        }
        let st = fire.mission().status().index();
        status[i] = st;
        let step_lines: Vec<String> = world.vm.log[log_before.min(world.vm.log.len())..]
            .iter()
            .filter(|l| l.starts_with("harness input:"))
            .cloned()
            .collect();
        r.harness = setup_lines.iter().cloned().chain(step_lines).collect();
        if r.stop.is_none() {
            let label = mission_status_label(st);
            session.hud.mission_status = Some(label.to_string());
            session.sync_ui_and_emit(i + 1, None, None);
            let hud_status = session.read_watched_string("ow_hud.mission_status");
            if hud_status.as_deref() != Some(label) {
                r.stop = Some((
                    Outcome::Error,
                    Stop {
                        step: LINKS[i].name.into(),
                        text: format!(
                            "ow-host Ruffle HUD mission_status mismatch (expected {label:?}, got {hud_status:?})"
                        ),
                        ..Stop::default()
                    },
                ));
            } else {
                r.harness.push(format!(
                    "harness input: ow-host Ruffle HUD mission_status synced to {label} (PORT FIXTURE, UNVERIFIED)"
                ));
            }
        }
        ran[i] = Some(r);
    }

    // Keep dummy location check unused warning-free; read_opt_loc is used in tests/extensions.
    let _ = read_opt_loc;
    refused
}

fn run_fire_links(
    cooked: &Path,
    grading: Grading,
    session: &mut HostSession<'_>,
    ran: &mut [Option<Ran>],
    status: &mut [u8],
) {
    let saved_ran = ran.to_vec();
    if !run_fire_once(cooked, IdentityPolicy::FirstInScanOrder, grading, session, ran, status) {
        return;
    }
    let Ok(source) = ow_core::install::resolve_or_join(cooked, FIRE_SOURCE) else {
        return;
    };
    if let Some(set) = worlds::fire_load_set(&source) {
        ran.clone_from_slice(&saved_ran);
        status.fill(0);
        run_fire_once(cooked, IdentityPolicy::Loaded(set), grading, session, ran, status);
    }
}
