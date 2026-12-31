//! Synthetic unit tests for `ow_host::down` (AGENTS.md rule 9): invented classes, values, stations, and scripts only.
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::registry::AttributeSystem;
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough,
};
use ow_core::units::Rotator;
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
use ow_package::testkit::{Export, ints};
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::pools::{Counters, PoolRef};
use ow_world::world::{BalanceState, World};

use crate::movement::geom::ZERO;
use crate::movement::mover::{MoveInput, MovementParams, Mover, Physics};
use crate::sim::PlayInput;

use super::*;

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);
const DT: f64 = 1.0 / 60.0;

fn scratch_dir(label: &str) -> PathBuf {
    let n = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ow-host-down-test-{}-{n}-{label}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn default_balance() -> BalanceState {
    let snap = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::new(0).unwrap(),
        PlayerCount::SINGLE,
        ExpLevel::new(8),
        GameStage(8),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )
    .unwrap();
    BalanceState::new(snap)
}

struct ToyIds {
    vec_ty: StructId,
    rot_ty: StructId,
    pool_ref_ty: StructId,
    world_info_cls: ClassId,
    gri_cls: ClassId,
    pawn_cls: ClassId,
    controller_cls: ClassId,
    pri_cls: ClassId,
    pool_mgr_cls: ClassId,
    health_pool_cls: ClassId,
    shield_pool_cls: ClassId,
    travel_def_cls: ClassId,
    fast_station_cls: ClassId,
    resurrect_station_cls: ClassId,
    level_station_cls: ClassId,
    dest_cls: ClassId,
    exit_cls: ClassId,
    prop_cls: ClassId,
}

fn add_struct(space: &mut ObjectSpace, path: &str, fields: &[(&str, PropKind)]) -> StructId {
    let props = fields
        .iter()
        .map(|(name, kind)| PropertyDecl::new(space.names.intern(name), kind.clone()))
        .collect();
    space.classes.define_struct(path, None, props).unwrap()
}

fn add_class(
    space: &mut ObjectSpace,
    path: &str,
    super_cls: Option<ClassId>,
    props: &[(&str, PropKind)],
) -> ClassId {
    let decls = props
        .iter()
        .map(|(name, kind)| PropertyDecl::new(space.names.intern(name), kind.clone()))
        .collect();
    space.classes.define(path, super_cls, decls).unwrap()
}

fn build_toy_world(parity: ParityMode) -> (World, ToyIds) {
    let mut space = ObjectSpace::new();
    let obj_cls = add_class(&mut space, "Core.Object", None, &[]);
    let any_obj = PropKind::Object { class: obj_cls };

    let vec_ty = add_struct(
        &mut space,
        "Core.Object.Vector",
        &[("X", PropKind::Float), ("Y", PropKind::Float), ("Z", PropKind::Float)],
    );
    let rot_ty = add_struct(
        &mut space,
        "Core.Object.Rotator",
        &[("Pitch", PropKind::Int), ("Yaw", PropKind::Int), ("Roll", PropKind::Int)],
    );
    let pool_ref_ty = add_struct(
        &mut space,
        "Engine.ResourcePoolReference",
        &[
            ("PoolManager", any_obj.clone()),
            ("PoolIndexInManager", PropKind::Byte { enum_: None }),
            ("PoolGUID", PropKind::Byte { enum_: None }),
            ("Data", any_obj.clone()),
        ],
    );

    let actor_cls = add_class(
        &mut space,
        "Engine.Actor",
        Some(obj_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("Rotation", PropKind::Struct(rot_ty)),
            ("bDeleteMe", PropKind::Bool),
            ("Role", PropKind::Byte { enum_: None }),
        ],
    );
    let gri_cls = add_class(
        &mut space,
        "WillowGame.WillowGameReplicationInfo",
        Some(actor_cls),
        &[("ActiveRespawnCheckpointTeleportActor", any_obj.clone())],
    );
    let world_info_cls = add_class(
        &mut space,
        "Engine.WorldInfo",
        Some(actor_cls),
        &[
            ("TimeSeconds", PropKind::Float),
            ("DeltaSeconds", PropKind::Float),
            ("GRI", PropKind::Object { class: gri_cls }),
        ],
    );
    let pool_cls = add_class(
        &mut space,
        "Engine.ResourcePool",
        Some(obj_cls),
        &[
            ("Definition", any_obj.clone()),
            ("CurrentValue", PropKind::Float),
            ("MaxValue", PropKind::Float),
            ("MinValue", PropKind::Float),
            ("LastValue", PropKind::Float),
            ("LastMaxValue", PropKind::Float),
            ("LastMinValue", PropKind::Float),
            ("PoolIdleDelayStartTime", PropKind::Float),
            ("PoolGUID", PropKind::Byte { enum_: None }),
            ("bIsAuthoritative", PropKind::Bool),
            ("bIntegerOnlyUpdates", PropKind::Bool),
            ("bEnableAutoClamp", PropKind::Bool),
            ("bIsCreatedAndNotModified", PropKind::Bool),
        ],
    );
    let health_pool_cls = add_class(&mut space, "WillowGame.HealthResourcePool", Some(pool_cls), &[]);
    let shield_pool_cls = add_class(&mut space, "WillowGame.ShieldResourcePool", Some(pool_cls), &[]);
    let pool_mgr_cls = {
        let name = space.names.intern("ResourcePools");
        space
            .classes
            .define(
                "Engine.ResourcePoolManager",
                Some(actor_cls),
                vec![PropertyDecl::new(name, PropKind::Object { class: pool_cls }).with_array_dim(16)],
            )
            .unwrap()
    };
    let pri_cls = add_class(
        &mut space,
        "WillowGame.WillowPlayerReplicationInfo",
        Some(actor_cls),
        &[("RevivePct", PropKind::Float)],
    );
    let controller_cls = add_class(
        &mut space,
        "WillowGame.WillowPlayerController",
        Some(actor_cls),
        &[
            ("Pawn", any_obj.clone()),
            ("PlayerReplicationInfo", PropKind::Object { class: pri_cls }),
            ("ResourcePoolManager", PropKind::Object { class: pool_mgr_cls }),
        ],
    );
    let base_pawn_cls = add_class(
        &mut space,
        "Engine.Pawn",
        Some(actor_cls),
        &[
            ("Controller", PropKind::Object { class: controller_cls }),
            ("PlayerReplicationInfo", PropKind::Object { class: pri_cls }),
            ("bIsInjured", PropKind::Bool),
            ("bIsDead", PropKind::Bool),
            ("HealthPool", PropKind::Struct(pool_ref_ty)),
            ("ShieldPool", PropKind::Struct(pool_ref_ty)),
        ],
    );
    let willow_pawn_cls = add_class(
        &mut space,
        "WillowGame.WillowPawn",
        Some(base_pawn_cls),
        &[
            ("InjuredState", PropKind::Byte { enum_: None }),
            ("InjuredDeadState", PropKind::Byte { enum_: None }),
            ("SecondWindReason", PropKind::Byte { enum_: None }),
            ("TotalBleedoutTime", PropKind::Float),
            ("flInjuredTargetedTime", PropKind::Float),
            ("NumSuccessiveInjuries", PropKind::Int),
        ],
    );
    let pawn_cls = add_class(
        &mut space,
        "WillowGame.WillowPlayerPawn",
        Some(willow_pawn_cls),
        &[("bInjuredDeadCameraActive", PropKind::Bool)],
    );

    let travel_def_cls = add_class(
        &mut space,
        "WillowGame.FastTravelStationDefinition",
        Some(obj_cls),
        &[("bInitiallyActive", PropKind::Bool)],
    );
    let dest_cls = add_class(
        &mut space,
        "WillowGame.StationTeleporterDestination",
        Some(actor_cls),
        &[
            ("ExitPoints", PropKind::Array(Box::new(any_obj))),
            ("ExitPointsCounter", PropKind::Int),
        ],
    );
    let exit_cls = add_class(
        &mut space,
        "WillowGame.ExitPoint",
        Some(actor_cls),
        &[("bVehicleExitPoint", PropKind::Bool)],
    );
    let travel_station_cls = add_class(
        &mut space,
        "WillowGame.TravelStation",
        Some(actor_cls),
        &[
            ("TeleportDest", PropKind::Object { class: dest_cls }),
            ("TravelDefinition", PropKind::Object { class: travel_def_cls }),
            ("StationDefinition", PropKind::Object { class: travel_def_cls }),
            ("bIsCurrentlyActive", PropKind::Bool),
            ("bShouldBeActive", PropKind::Bool),
        ],
    );
    let fast_station_cls = add_class(&mut space, "WillowGame.FastTravelStation", Some(travel_station_cls), &[]);
    let resurrect_station_cls = add_class(&mut space, "WillowGame.ResurrectTravelStation", Some(travel_station_cls), &[]);
    let level_station_cls = add_class(&mut space, "WillowGame.LevelTravelStation", Some(travel_station_cls), &[]);
    let prop_cls = add_class(&mut space, "WillowGame.PlainProp", Some(actor_cls), &[]);

    let sys = Rc::new(AttributeSystem::standard().unwrap());
    let vm = Vm::new(space, DefStore::new_empty(), sys, parity);
    let mut world = World::new(vm, default_balance(), &[]).unwrap();
    // Register ResetIdleTimerOff / ShieldPostStampHookOff as benign no-ops in tests so ShieldResourcePool
    // SetCurrentValue works cleanly without requiring full combat-state fixtures.
    if parity == ParityMode::Off {
        world
            .vm
            .add_service(ow_world::pools::ResetIdleTimerOff(|_, _| Ok(())))
            .unwrap();
        world
            .vm
            .add_service(ow_world::pools::ShieldPostStampHookOff(|_, _| Ok(())))
            .unwrap();
    }

    let ids = ToyIds {
        vec_ty,
        rot_ty,
        pool_ref_ty,
        world_info_cls,
        gri_cls,
        pawn_cls,
        controller_cls,
        pri_cls,
        pool_mgr_cls,
        health_pool_cls,
        shield_pool_cls,
        travel_def_cls,
        fast_station_cls,
        resurrect_station_cls,
        level_station_cls,
        dest_cls,
        exit_cls,
        prop_cls,
    };
    (world, ids)
}

fn write_prop(world: &mut World, o: ObjRef, name: &str, v: Value) {
    let class = world.vm.space.heap.get(o).unwrap().class;
    let p = world.vm.space.prop(class, name).unwrap_or_else(|| panic!("no prop {name}"));
    world.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn vec_val(ty: StructId, loc: [f32; 3]) -> Value {
    Value::structure(ty, vec![Value::Float(loc[0]), Value::Float(loc[1]), Value::Float(loc[2])])
}

fn rot_val(ty: StructId, rot: Rotator) -> Value {
    Value::structure(ty, vec![Value::Int(rot.pitch), Value::Int(rot.yaw), Value::Int(rot.roll)])
}

fn alloc_actor(world: &mut World, cls: ClassId, name: &str, loc: [f32; 3], rot: Rotator, ids: &ToyIds) -> ObjRef {
    let o = world.vm.space.alloc(cls, name, None, Origin::Runtime).unwrap();
    write_prop(world, o, "Location", vec_val(ids.vec_ty, loc));
    write_prop(world, o, "Rotation", rot_val(ids.rot_ty, rot));
    world.actors().borrow_mut().place(o).unwrap();
    o
}

fn make_pool(world: &mut World, cls: ClassId, name: &str, current: f32, max: f32, guid: u8) -> ObjRef {
    let p = world.vm.space.alloc(cls, name, None, Origin::Runtime).unwrap();
    write_prop(world, p, "CurrentValue", Value::Float(current));
    write_prop(world, p, "MaxValue", Value::Float(max));
    write_prop(world, p, "MinValue", Value::Float(0.0));
    write_prop(world, p, "LastValue", Value::Float(current));
    write_prop(world, p, "LastMaxValue", Value::Float(max));
    write_prop(world, p, "PoolGUID", Value::Byte(guid));
    write_prop(world, p, "bIsAuthoritative", Value::Bool(true));
    write_prop(world, p, "bEnableAutoClamp", Value::Bool(true));
    p
}

fn spawn_player(
    world: &mut World,
    ids: &ToyIds,
    loc: [f32; 3],
    health: (f32, f32),
    shield: Option<(f32, f32)>,
) -> (ObjRef, ObjRef, ObjRef, ObjRef, Option<ObjRef>) {
    let wi = world
        .vm
        .space
        .alloc(ids.world_info_cls, "WorldInfo_0", None, Origin::Runtime)
        .unwrap();
    write_prop(world, wi, "TimeSeconds", Value::Float(100.0));
    world.actors().borrow_mut().place_world_info(wi).unwrap();

    let pri = alloc_actor(world, ids.pri_cls, "PRI_0", ZERO.map(|x| x as f32), Rotator::default(), ids);
    let mgr = alloc_actor(world, ids.pool_mgr_cls, "PoolMgr_0", [0.0; 3], Rotator::default(), ids);
    let ctrl = alloc_actor(world, ids.controller_cls, "PC_0", loc, Rotator::default(), ids);
    let pawn = alloc_actor(world, ids.pawn_cls, "PlayerPawn_0", loc, Rotator::default(), ids);

    let h_pool = make_pool(world, ids.health_pool_cls, "HealthPool_0", health.0, health.1, 1);
    let p_pools = world.vm.space.prop(ids.pool_mgr_cls, "ResourcePools").unwrap();
    world
        .vm
        .space
        .write(mgr, PropAddr { prop: p_pools, index: 0 }, Value::Object(Some(h_pool)))
        .unwrap();
    let s_pool = shield.map(|(cur, max)| {
        let sp = make_pool(world, ids.shield_pool_cls, "ShieldPool_0", cur, max, 2);
        world
            .vm
            .space
            .write(mgr, PropAddr { prop: p_pools, index: 1 }, Value::Object(Some(sp)))
            .unwrap();
        sp
    });

    write_prop(world, ctrl, "Pawn", Value::Object(Some(pawn)));
    write_prop(world, ctrl, "PlayerReplicationInfo", Value::Object(Some(pri)));
    write_prop(world, ctrl, "ResourcePoolManager", Value::Object(Some(mgr)));
    write_prop(world, pawn, "Controller", Value::Object(Some(ctrl)));
    write_prop(world, pawn, "PlayerReplicationInfo", Value::Object(Some(pri)));

    let href = ow_world::pools::ref_value(
        &world.vm.space,
        ids.pool_ref_ty,
        PoolRef::new(Some(mgr), 0, 1, Some(h_pool)),
    )
    .unwrap();
    write_prop(world, pawn, "HealthPool", href);

    if let Some(sp) = s_pool {
        let sref = ow_world::pools::ref_value(
            &world.vm.space,
            ids.pool_ref_ty,
            PoolRef::new(Some(mgr), 1, 2, Some(sp)),
        )
        .unwrap();
        write_prop(world, pawn, "ShieldPool", sref);
    }

    (wi, ctrl, pri, pawn, s_pool)
}

fn add_exit_point(
    world: &mut World,
    ids: &ToyIds,
    name: &str,
    loc: [f32; 3],
    rot: Rotator,
    vehicle: bool,
) -> ObjRef {
    let e = alloc_actor(world, ids.exit_cls, name, loc, rot, ids);
    write_prop(world, e, "bVehicleExitPoint", Value::Bool(vehicle));
    e
}

fn add_station(
    world: &mut World,
    ids: &ToyIds,
    cls: ClassId,
    name: &str,
    loc: [f32; 3],
    exits: &[ObjRef],
    active: bool,
    initially_active: Option<bool>,
) -> (ObjRef, ObjRef) {
    let dest = alloc_actor(world, ids.dest_cls, &format!("{name}_Dest"), loc, Rotator::default(), ids);
    let arr: Vec<Value> = exits.iter().map(|&e| Value::Object(Some(e))).collect();
    write_prop(world, dest, "ExitPoints", Value::array(arr));
    write_prop(world, dest, "ExitPointsCounter", Value::Int(0));

    let station = alloc_actor(world, cls, name, loc, Rotator::default(), ids);
    write_prop(world, station, "TeleportDest", Value::Object(Some(dest)));
    write_prop(world, station, "bIsCurrentlyActive", Value::Bool(active));
    if let Some(init) = initially_active {
        let def = world
            .vm
            .space
            .alloc(ids.travel_def_cls, &format!("{name}_Def"), None, Origin::Runtime)
            .unwrap();
        write_prop(world, def, "bInitiallyActive", Value::Bool(init));
        write_prop(world, station, "TravelDefinition", Value::Object(Some(def)));
    }
    (station, dest)
}

// ---------------------------------------------------------------------------------------------------------------
// 1. Config & input/camera gating validation
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn config_validation_rejects_non_finite_and_out_of_range_inputs() {
    assert!(DownConfig::default().validate().is_ok());
    assert!(DownController::new(DownConfig::default()).is_ok());

    let mut bad_cfg = DownConfig::default();
    bad_cfg.ffyl_eye_height = f64::NAN;
    assert!(DownController::new(bad_cfg).is_err());

    let mut bad_cfg = DownConfig::default();
    bad_cfg.ffyl_crawl_speed_scale = 0.0;
    assert!(DownController::new(bad_cfg).is_err());

    let mut bad_cfg = DownConfig::default();
    bad_cfg.ffyl_crawl_speed_scale = 1.5;
    assert!(DownController::new(bad_cfg).is_err());

    let mut bad_cfg = DownConfig::default();
    bad_cfg.ffyl_pitch_min = 5000;
    bad_cfg.ffyl_pitch_max = -5000;
    assert!(DownController::new(bad_cfg).is_err());

    let mut bad_cfg = DownConfig::default();
    bad_cfg.respawn_hold_duration = -0.1;
    assert!(DownController::new(bad_cfg).is_err());

    let mut bad_cfg = DownConfig::default();
    bad_cfg.respawn_health_fraction = 0.0;
    assert!(DownController::new(bad_cfg).is_err());
}

// ---------------------------------------------------------------------------------------------------------------
// 2. Link 13: Alive -> Downed camera/crawl/input gating (firing still allowed)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn alive_to_downed_gates_camera_crawl_and_input_while_allowing_fire() {
    let (mut world, ids) = build_toy_world(ParityMode::Off);
    let (_wi, ctrl, _pri, pawn, _sp) =
        spawn_player(&mut world, &ids, [100.0, 200.0, 50.0], (200.0, 200.0), Some((100.0, 100.0)));
    let mut down = DownController::default();

    // Alive step: normal eye height, full speed, jump/sprint/fire allowed.
    let rep_alive = down.step(&mut world, pawn, Some(ctrl), DT).unwrap();
    assert_eq!(rep_alive.state.phase, DownPhase::Alive);
    assert!(rep_alive.events.is_empty());
    assert_eq!(rep_alive.constraints.eye_height, STANDING_EYE_HEIGHT);
    assert_eq!(rep_alive.constraints.speed_scale, 1.0);
    assert!(rep_alive.constraints.allow_move);
    assert!(rep_alive.constraints.allow_look);
    assert!(rep_alive.constraints.allow_jump);
    assert!(rep_alive.constraints.allow_sprint);
    assert!(rep_alive.constraints.allow_fire);

    // Transition pawn into FFYL (`bIsInjured = true`, targeted state 2, 3s elapsed of 12s bleed-out).
    write_prop(&mut world, pawn, "bIsInjured", Value::Bool(true));
    write_prop(&mut world, pawn, "InjuredState", Value::Byte(2));
    write_prop(&mut world, pawn, "TotalBleedoutTime", Value::Float(12.0));
    write_prop(&mut world, pawn, "flInjuredTargetedTime", Value::Float(3.0));
    write_prop(&mut world, pawn, "NumSuccessiveInjuries", Value::Int(1));

    let rep_down = down.step(&mut world, pawn, Some(ctrl), DT).unwrap();
    assert_eq!(rep_down.state.phase, DownPhase::Downed);
    assert_eq!(rep_down.state.down_count, 1);
    assert!((rep_down.state.bleedout_remaining() - 9.0).abs() < 1e-5);
    assert!((rep_down.state.bleedout_fraction() - 0.75).abs() < 1e-5);
    assert_eq!(
        rep_down.events,
        vec![DownEvent::EnteredDown {
            down_number: 1,
            total_bleedout: 12.0,
            successive_injuries: 1,
        }]
    );

    // Verify FFYL constraints: lowered eye height, reduced crawl speed, jump/sprint disabled, fire allowed.
    let c = rep_down.constraints;
    assert_eq!(c.eye_height, FFYL_EYE_HEIGHT);
    assert_eq!(c.speed_scale, FFYL_CRAWL_SPEED_SCALE);
    assert!(c.allow_move);
    assert!(c.allow_look);
    assert!(!c.allow_jump);
    assert!(!c.allow_sprint);
    assert!(c.allow_fire);
    assert!(!c.pawn_hidden);

    // Verify PlayInput gating drops jump/sprint while preserving crawl, look, fire, and toggle_fly.
    let raw_play = PlayInput {
        forward: true,
        back: false,
        left: false,
        right: true,
        up: false,
        down: false,
        fast: true,
        jump: true,
        toggle_fly: true,
        fire: true,
        yaw: 400,
        pitch: -200,
    };
    let gated_play = c.gate_play_input(raw_play);
    assert!(gated_play.forward && gated_play.right);
    assert!(!gated_play.jump, "jump must be disabled in FFYL");
    assert!(!gated_play.fast, "sprint must be disabled in FFYL");
    assert!(gated_play.fire, "firing must stay allowed in FFYL for Second Wind");
    assert!(gated_play.toggle_fly);
    assert_eq!((gated_play.yaw, gated_play.pitch), (400, -200));

    // Verify MoveInput gating and non-finite rejection.
    let gated_move = c.gate_move_input(MoveInput::new(1.0, -0.5, true, 120, 80)).unwrap();
    assert_eq!((gated_move.forward, gated_move.strafe), (1.0, -0.5));
    assert!(!gated_move.jump);
    assert_eq!((gated_move.yaw, gated_move.pitch), (120, 80));
    assert!(c.gate_move_input(MoveInput::new(f64::NAN, 0.0, false, 0, 0)).is_err());

    // Verify MovementParams & ViewPose application.
    let maya_down = c.apply_to_movement_params(MovementParams::maya());
    assert_eq!(maya_down.base_eye_height, FFYL_EYE_HEIGHT);
    assert!((maya_down.speed_fraction - FFYL_CRAWL_SPEED_SCALE).abs() < 1e-12);
    assert_eq!(maya_down.view_pitch_min, FFYL_CAMERA_PITCH_MIN);
    assert_eq!(maya_down.view_pitch_max, FFYL_CAMERA_PITCH_MAX);

    let pose = c.view_pose([100.0, 200.0, 50.0], Rotator::new(15000, 8192, 999)).unwrap();
    assert_eq!(pose.eye, [100.0, 200.0, (50.0 + FFYL_EYE_HEIGHT) as f32]);
    assert_eq!(pose.rotation, Rotator::new(FFYL_CAMERA_PITCH_MAX, 8192, 0));
    assert!(c.camera_eye([f64::INFINITY, 0.0, 0.0]).is_err());
}

// ---------------------------------------------------------------------------------------------------------------
// 3. Link 13: Second Wind recovery back to normal state
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn second_wind_recovery_restores_standing_camera_and_input() {
    let (mut world, ids) = build_toy_world(ParityMode::Off);
    let (_wi, ctrl, _pri, pawn, sp) = spawn_player(&mut world, &ids, [0.0, 0.0, 0.0], (0.0, 200.0), Some((0.0, 100.0)));
    let sp = sp.unwrap();
    let mut down = DownController::default();

    // Enter FFYL.
    write_prop(&mut world, pawn, "bIsInjured", Value::Bool(true));
    write_prop(&mut world, pawn, "InjuredState", Value::Byte(2));
    write_prop(&mut world, pawn, "TotalBleedoutTime", Value::Float(12.0));
    let r1 = down.step(&mut world, pawn, Some(ctrl), DT).unwrap();
    assert_eq!(r1.state.phase, DownPhase::Downed);
    assert!(!r1.constraints.allow_jump);

    // Player gets a Second Wind kill (reason 1 = KilledEnemy): bIsInjured clears, health 25%, shield 90%.
    write_prop(&mut world, pawn, "SecondWindReason", Value::Byte(1));
    write_prop(&mut world, pawn, "bIsInjured", Value::Bool(false));
    write_prop(&mut world, pawn, "InjuredState", Value::Byte(0));
    let h_pool = ow_world::pools::health_pool(&world.vm.space, pawn).unwrap().unwrap();
    write_prop(&mut world, h_pool, "CurrentValue", Value::Float(200.0 * SECOND_WIND_HEALTH_FRACTION));
    write_prop(&mut world, sp, "CurrentValue", Value::Float(100.0 * SECOND_WIND_SHIELD_FRACTION));

    let r2 = down.step(&mut world, pawn, Some(ctrl), DT).unwrap();
    assert_eq!(r2.state.phase, DownPhase::Alive);
    assert_eq!(r2.state.second_wind_count, 1);
    assert_eq!(r2.state.respawn_count, 0);
    assert!(r2.handoff.is_none());
    assert_eq!(
        r2.events,
        vec![DownEvent::SecondWindRecovered {
            reason: 1,
            restored_health: Some(50.0),
            restored_shield: Some(90.0),
        }]
    );
    assert_eq!(r2.constraints.eye_height, STANDING_EYE_HEIGHT);
    assert_eq!(r2.constraints.speed_scale, 1.0);
    assert!(r2.constraints.allow_jump);
    assert!(r2.constraints.allow_sprint);
    assert!(r2.constraints.allow_fire);
}

// ---------------------------------------------------------------------------------------------------------------
// 4. Link 14: Downed -> BleedOut -> RespawnHandoff at New-U station transform
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn downed_bleedout_and_station_respawn_handoff_resets_pose_and_pools() {
    let (mut world, ids) = build_toy_world(ParityMode::Off);
    let (wi, ctrl, _pri, pawn, sp) =
        spawn_player(&mut world, &ids, [50.0, 60.0, 70.0], (0.0, 200.0), Some((0.0, 120.0)));
    let sp = sp.unwrap();

    // New-U station with exit 0 = vehicle exit (skipped on pass 1) and exit 1 = walking exit.
    let exit_veh = add_exit_point(&mut world, &ids, "ExitVeh", [999.0, 999.0, 999.0], Rotator::new(0, 0, 0), true);
    let exit_walk = add_exit_point(
        &mut world,
        &ids,
        "ExitWalk",
        [1200.0, -450.0, 128.0],
        Rotator::new(0, 16384, 0),
        false,
    );
    let (station, dest) = add_station(
        &mut world,
        &ids,
        ids.resurrect_station_cls,
        "NewU_0",
        [1150.0, -450.0, 128.0],
        &[exit_veh, exit_walk],
        false,
        None,
    );

    let mut down = DownController::default();

    // Enter FFYL.
    write_prop(&mut world, pawn, "bIsInjured", Value::Bool(true));
    write_prop(&mut world, pawn, "InjuredState", Value::Byte(2));
    write_prop(&mut world, pawn, "TotalBleedoutTime", Value::Float(12.0));
    write_prop(&mut world, pawn, "NumSuccessiveInjuries", Value::Int(2));
    let r_down = down.step(&mut world, pawn, Some(ctrl), DT).unwrap();
    assert_eq!(r_down.state.phase, DownPhase::Downed);

    // Bleed-out expires: death camera begins (`InjuredDeadState = 1`, `bInjuredDeadCameraActive = true`).
    write_prop(&mut world, wi, "TimeSeconds", Value::Float(115.0));
    write_prop(&mut world, pawn, "InjuredDeadState", Value::Byte(1));
    write_prop(&mut world, pawn, "bInjuredDeadCameraActive", Value::Bool(true));
    let r_bleed = down.step(&mut world, pawn, Some(ctrl), DT).unwrap();
    assert_eq!(r_bleed.state.phase, DownPhase::BleedingOut);
    assert!(r_bleed.handoff.is_none());
    assert!(r_bleed.events.contains(&DownEvent::BleedOutStarted { injured_dead_state: 1 }));
    // All input disabled during bleed-out death camera.
    assert!(!r_bleed.constraints.allow_move);
    assert!(!r_bleed.constraints.allow_look);
    assert!(!r_bleed.constraints.allow_jump);
    assert!(!r_bleed.constraints.allow_sprint);
    assert!(!r_bleed.constraints.allow_fire);
    let gated = r_bleed.constraints.gate_play_input(PlayInput {
        forward: true,
        jump: true,
        fast: true,
        fire: true,
        yaw: 500,
        pitch: 300,
        ..PlayInput::default()
    });
    assert!(!gated.forward && !gated.jump && !gated.fast && !gated.fire && gated.yaw == 0 && gated.pitch == 0);

    // Death camera finishes (`bInjuredDeadCameraActive = false`): station respawn resolves and commits handoff.
    write_prop(&mut world, wi, "TimeSeconds", Value::Float(120.76));
    write_prop(&mut world, pawn, "bInjuredDeadCameraActive", Value::Bool(false));
    let r_respawn = down.step(&mut world, pawn, Some(ctrl), DT).unwrap();
    assert_eq!(r_respawn.state.phase, DownPhase::Respawning);
    assert_eq!(r_respawn.state.respawn_count, 1);
    assert!(r_respawn.constraints.pawn_hidden, "pawn is hidden during holding-cell window");
    assert!(!r_respawn.constraints.allow_move && !r_respawn.constraints.allow_fire);
    assert!(r_respawn.events.contains(&DownEvent::DeathCameraEnded));

    let handoff = r_respawn.handoff.expect("respawn handoff emitted");
    assert_eq!(handoff.source, StationSelectionSource::NearestCapableStation);
    assert_eq!(handoff.station_actor, Some(station));
    assert_eq!(handoff.teleport_dest, dest);
    assert_eq!(handoff.exit_point, exit_walk);
    assert_eq!(handoff.exit_point_index, 1);
    assert_eq!(handoff.location, [1200.0, -450.0, 128.0]);
    assert_eq!(handoff.rotation, Rotator::new(0, 16384, 0));
    assert_eq!(handoff.restored_health, Some(200.0));
    assert_eq!(handoff.max_health, Some(200.0));
    assert_eq!(handoff.restored_shield, Some(120.0));
    assert_eq!(handoff.max_shield, Some(120.0));

    // Verify VM pawn & station state were updated cleanly.
    let (_, _, pawn_loc) = read_location(&world.vm, pawn, "test").unwrap();
    assert_eq!(pawn_loc, [1200.0, -450.0, 128.0]);
    assert!(!read_bool_req(&world.vm, pawn, "bIsInjured", "test").unwrap().1);
    assert_eq!(read_byte_opt(&world.vm, pawn, "InjuredDeadState", "test").unwrap().unwrap().1, 0);
    assert_eq!(read_numeric_count_opt(&world.vm, pawn, "NumSuccessiveInjuries", "test").unwrap().unwrap().2, 0);
    assert_eq!(read_int_opt(&world.vm, dest, "ExitPointsCounter", "test").unwrap().unwrap().1, 0);
    let h_pool = ow_world::pools::health_pool(&world.vm.space, pawn).unwrap().unwrap();
    assert_eq!(read_finite_float_opt(&world.vm, h_pool, "CurrentValue", "test").unwrap().unwrap().1, 200.0);
    assert_eq!(read_finite_float_opt(&world.vm, sp, "CurrentValue", "test").unwrap().unwrap().1, 120.0);

    // Apply handoff to host Mover and verify pose/camera reset.
    let mut mover = Mover::spawn(MovementParams::maya(), [50.0, 60.0, 70.0], Rotator::new(3000, 1000, 0));
    mover.velocity = [100.0, -200.0, 50.0];
    mover.physics = Physics::Walking;
    handoff.apply_to_mover(&mut mover, MovementParams::maya()).unwrap();
    assert_eq!(mover.location, [1200.0, -450.0, 128.0]);
    assert_eq!(mover.velocity, ZERO);
    assert_eq!(mover.physics, Physics::Falling);
    assert_eq!(mover.view, Rotator::new(0, 16384, 0));
    assert_eq!(mover.params.base_eye_height, STANDING_EYE_HEIGHT);

    let pose = handoff.view_pose(STANDING_EYE_HEIGHT).unwrap();
    assert_eq!(pose.eye, [1200.0, -450.0, 198.0]);
    assert_eq!(pose.rotation, Rotator::new(0, 16384, 0));

    // Advance past holding-cell + reveal window (still locked until input return at 3.0 + 6.8 = 9.8s).
    write_prop(&mut world, wi, "TimeSeconds", Value::Float(120.76 + 5.0));
    let r_mid = down.step(&mut world, pawn, Some(ctrl), DT).unwrap();
    assert_eq!(r_mid.state.phase, DownPhase::Respawning);
    assert!(!r_mid.constraints.pawn_hidden, "unhidden after hold + reveal delay");
    assert!(!r_mid.constraints.allow_move, "input stays locked until input-return delay");

    // Advance past input return (3.0 + 6.8 = 9.8s): returns cleanly to Alive.
    write_prop(&mut world, wi, "TimeSeconds", Value::Float(120.76 + 10.0));
    let r_done = down.step(&mut world, pawn, Some(ctrl), DT).unwrap();
    assert_eq!(r_done.state.phase, DownPhase::Alive);
    assert_eq!(r_done.events, vec![DownEvent::RespawnInputRestored]);
    assert!(r_done.constraints.allow_move && r_done.constraints.allow_jump && r_done.constraints.allow_fire);
}

// ---------------------------------------------------------------------------------------------------------------
// 5. Station selection order (Checkpoint > ActiveStation > NearestCapable) & round-robin exits
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn station_selection_order_and_round_robin_exit_points() {
    let (mut world, ids) = build_toy_world(ParityMode::Off);
    let (wi, ctrl, _pri, pawn, _sp) = spawn_player(&mut world, &ids, [0.0, 0.0, 0.0], (100.0, 100.0), None);

    // LevelTravelStation (never eligible) right next to player.
    let e_lvl = add_exit_point(&mut world, &ids, "ExitLvl", [10.0, 0.0, 0.0], Rotator::default(), false);
    add_station(&mut world, &ids, ids.level_station_cls, "Lvl_0", [10.0, 0.0, 0.0], &[e_lvl], true, None);

    // Inactive FastTravelStation with bInitiallyActive = false (not eligible).
    let e_inact = add_exit_point(&mut world, &ids, "ExitInact", [20.0, 0.0, 0.0], Rotator::default(), false);
    add_station(&mut world, &ids, ids.fast_station_cls, "FastInact", [20.0, 0.0, 0.0], &[e_inact], false, Some(false));

    // Farther ResurrectTravelStation vs nearer initially-active FastTravelStation.
    let e_far = add_exit_point(&mut world, &ids, "ExitFar", [500.0, 0.0, 0.0], Rotator::default(), false);
    add_station(&mut world, &ids, ids.resurrect_station_cls, "NewU_Far", [500.0, 0.0, 0.0], &[e_far], false, None);

    let e_near0 = add_exit_point(&mut world, &ids, "ExitNear0", [200.0, 0.0, 0.0], Rotator::new(0, 100, 0), false);
    let e_near1 = add_exit_point(&mut world, &ids, "ExitNear1", [250.0, 0.0, 0.0], Rotator::new(0, 200, 0), false);
    let (fast_near, _dest_near) = add_station(
        &mut world,
        &ids,
        ids.fast_station_cls,
        "FastNearInit",
        [200.0, 0.0, 0.0],
        &[e_near0, e_near1],
        false,
        Some(true),
    );

    // Tier 3: NearestCapableStation picks FastNearInit (distance 200 < 500).
    let r_tier3 = resolve_respawn_station(&world, pawn, Some(ctrl)).unwrap();
    assert_eq!(r_tier3.source, StationSelectionSource::NearestCapableStation);
    assert_eq!(r_tier3.station_actor, Some(fast_near));
    assert_eq!(r_tier3.exit_point, e_near0);
    assert_eq!(r_tier3.next_exit_counter, 1);

    // Commit twice to verify round-robin exit rotation (0 -> 1 -> 0).
    let mut down = DownController::default();
    let h1 = down.complete_station_respawn(&mut world, pawn, Some(ctrl)).unwrap();
    assert_eq!(h1.exit_point, e_near0);
    let h2 = down.complete_station_respawn(&mut world, pawn, Some(ctrl)).unwrap();
    assert_eq!(h2.exit_point, e_near1);
    let h3 = down.complete_station_respawn(&mut world, pawn, Some(ctrl)).unwrap();
    assert_eq!(h3.exit_point, e_near0);

    // Tier 2: Active station (even if farther away) beats nearer inactive capable station.
    let e_act = add_exit_point(&mut world, &ids, "ExitAct", [900.0, 0.0, 0.0], Rotator::default(), false);
    let (fast_active, _dest_act) = add_station(
        &mut world,
        &ids,
        ids.fast_station_cls,
        "FastActiveFar",
        [900.0, 0.0, 0.0],
        &[e_act],
        true,
        Some(false),
    );
    let r_tier2 = resolve_respawn_station(&world, pawn, Some(ctrl)).unwrap();
    assert_eq!(r_tier2.source, StationSelectionSource::ActiveStation);
    assert_eq!(r_tier2.station_actor, Some(fast_active));
    assert_eq!(r_tier2.exit_point, e_act);

    // Tier 1: `WorldInfo.GRI.ActiveRespawnCheckpointTeleportActor` (`WillowGameReplicationInfo`) wins over active stations.
    let e_ckpt = add_exit_point(&mut world, &ids, "ExitCkpt", [-300.0, 400.0, 64.0], Rotator::new(0, -8192, 0), false);
    let ckpt_dest = alloc_actor(&mut world, ids.dest_cls, "CkptDest", [-300.0, 400.0, 64.0], Rotator::default(), &ids);
    write_prop(&mut world, ckpt_dest, "ExitPoints", Value::array(vec![Value::Object(Some(e_ckpt))]));
    let gri = alloc_actor(&mut world, ids.gri_cls, "GRI_0", [0.0; 3], Rotator::default(), &ids);
    write_prop(&mut world, gri, "ActiveRespawnCheckpointTeleportActor", Value::Object(Some(ckpt_dest)));
    write_prop(&mut world, wi, "GRI", Value::Object(Some(gri)));

    let r_tier1 = resolve_respawn_station(&world, pawn, Some(ctrl)).unwrap();
    assert_eq!(r_tier1.source, StationSelectionSource::ActiveCheckpoint);
    assert_eq!(r_tier1.station_actor, None);
    assert_eq!(r_tier1.teleport_dest, ckpt_dest);
    assert_eq!(r_tier1.exit_point, e_ckpt);
    assert_eq!(r_tier1.location, [-300.0, 400.0, 64.0]);
}

// ---------------------------------------------------------------------------------------------------------------
// 6. Missing-station / empty-exits / unloaded-def refusal with ZERO partial writes (rule R3)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn missing_station_and_empty_exits_refuse_write_free_without_partial_writes() {
    let (mut world, ids) = build_toy_world(ParityMode::Off);
    let (_wi, ctrl, _pri, pawn, _sp) = spawn_player(&mut world, &ids, [10.0, 20.0, 30.0], (0.0, 100.0), None);
    write_prop(&mut world, pawn, "bIsInjured", Value::Bool(true));
    write_prop(&mut world, pawn, "InjuredDeadState", Value::Byte(1));
    write_prop(&mut world, pawn, "bInjuredDeadCameraActive", Value::Bool(false));

    let mut down = DownController::default();

    // Case A: No stations in world at all -> NotYet::NotRead, zero writes, no partial-writes prefix,
    // and `DownController` state stays completely unchanged across repeated retries.
    let before = Counters::read(&world.vm);
    let state_before = down.state().clone();
    let err_res = resolve_respawn_station(&world, pawn, Some(ctrl)).unwrap_err();
    match &err_res {
        VmError::NotYet(ny) => {
            assert_eq!(ny.missing, Missing::NotRead);
            assert!(!ny.what.starts_with("stopped after partial writes: "), "{}", ny.what);
            assert_eq!(ny.what.as_ref(), NO_STATION_REFUSAL);
        }
        other => panic!("expected NotYet::NotRead, got {other:?}"),
    }
    let err_commit = down.complete_station_respawn(&mut world, pawn, Some(ctrl)).unwrap_err();
    assert!(matches!(
        &err_commit,
        VmError::NotYet(ny) if ny.missing == Missing::NotRead && !ny.what.starts_with("stopped after partial writes: ")
    ));
    let err_step1 = down.step(&mut world, pawn, Some(ctrl), DT).unwrap_err();
    let err_step2 = down.step(&mut world, pawn, Some(ctrl), DT).unwrap_err();
    for err_step in [&err_step1, &err_step2] {
        assert!(matches!(
            err_step,
            VmError::NotYet(ny) if ny.missing == Missing::NotRead && !ny.what.starts_with("stopped after partial writes: ")
        ));
    }
    assert_eq!(
        down.state(),
        &state_before,
        "failed step must not mutate DownController state or increment down_count on retries"
    );
    assert_eq!(down.state().down_count, 0);
    assert_eq!(down.state().phase, DownPhase::Alive);
    assert_eq!(Counters::read(&world.vm), before, "missing station must cause zero writes/loads/draws");
    assert!(read_bool_req(&world.vm, pawn, "bIsInjured", "test").unwrap().1);
    assert_eq!(read_location(&world.vm, pawn, "test").unwrap().2, [10.0, 20.0, 30.0]);

    // Case B: Station with empty ExitPoints -> NotYet::NotRead, zero writes.
    let (station_empty, _dest_empty) = add_station(
        &mut world,
        &ids,
        ids.resurrect_station_cls,
        "NewU_Empty",
        [500.0, 0.0, 0.0],
        &[],
        false,
        None,
    );
    let before_empty = Counters::read(&world.vm);
    let err_empty = down.complete_station_respawn(&mut world, pawn, Some(ctrl)).unwrap_err();
    match &err_empty {
        VmError::NotYet(ny) => {
            assert_eq!(ny.missing, Missing::NotRead);
            assert!(!ny.what.starts_with("stopped after partial writes: "));
            assert_eq!(ny.what.as_ref(), EMPTY_EXIT_POINTS_REFUSAL);
        }
        other => panic!("expected NotYet::NotRead for empty exits, got {other:?}"),
    }
    assert_eq!(Counters::read(&world.vm), before_empty);

    // Case C: Station with TeleportDest == None -> NotYet::NotRead, zero writes.
    write_prop(&mut world, station_empty, "TeleportDest", Value::Object(None));
    let before_nodest = Counters::read(&world.vm);
    let err_nodest = down.complete_station_respawn(&mut world, pawn, Some(ctrl)).unwrap_err();
    assert!(matches!(
        &err_nodest,
        VmError::NotYet(ny) if ny.missing == Missing::NotRead && ny.what.as_ref() == MISSING_TELEPORT_DEST_REFUSAL
    ));
    assert_eq!(Counters::read(&world.vm), before_nodest);
}

#[test]
fn unloaded_travel_definition_refuses_without_loading_or_writing() {
    let (mut world, ids) = build_toy_world(ParityMode::Off);
    let (_wi, ctrl, _pri, pawn, _sp) = spawn_player(&mut world, &ids, [0.0, 0.0, 0.0], (0.0, 100.0), None);

    let e = add_exit_point(&mut world, &ids, "Exit0", [300.0, 0.0, 0.0], Rotator::default(), false);
    let (station, _dest) = add_station(
        &mut world,
        &ids,
        ids.fast_station_cls,
        "FastCold",
        [300.0, 0.0, 0.0],
        &[e],
        false,
        None,
    );
    // Attach an unloaded Resource stand-in handle (slotless Resource origin) as TravelDefinition.
    let cold_def = world
        .vm
        .space
        .alloc_stand_in(
            ids.travel_def_cls,
            "ColdTravelDef",
            Origin::Resource {
                package: 0,
                index: 1,
            },
        )
        .unwrap();
    write_prop(&mut world, station, "TravelDefinition", Value::Object(Some(cold_def)));

    let before = Counters::read(&world.vm);
    let err = resolve_respawn_station(&world, pawn, Some(ctrl)).unwrap_err();
    match &err {
        VmError::NotYet(ny) => {
            assert_eq!(ny.missing, Missing::NotRead);
            assert!(!ny.what.starts_with("stopped after partial writes: "));
        }
        other => panic!("expected NotYet::NotRead for unloaded TravelDefinition, got {other:?}"),
    }
    assert_eq!(Counters::read(&world.vm), before, "must never load or write on cold definition");
}

// ---------------------------------------------------------------------------------------------------------------
// 7. Script `injured` state: load-free preflight & `"stopped after partial writes: "` tagging
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn script_injured_tick_unloaded_code_preflight_and_partial_writes_tagging() {
    let dir = scratch_dir("script-injured");
    let pkg = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "Function",
            "State",
            "BoolProperty",
            "ByteProperty",
            "FloatProperty",
            "ObjectProperty",
        ]);
        let actor = t.class("Actor", 0);
        let _p_del = t.prop("Bool", actor, "bDeleteMe", 0, 0);
        let pawn = t.class("Pawn", actor);
        let _p_inj = t.prop("Bool", pawn, "bIsInjured", 0, 0);
        let p_tgt = t.prop("Float", pawn, "flInjuredTargetedTime", 0, 0);
        let _p_ds = t.prop("Byte", pawn, "InjuredDeadState", 0, 0);
        let player_pawn = t.class("PlayerPawnToy", pawn);

        // Native function called AFTER writing `flInjuredTargetedTime = 1.5`.
        let unread_native = t.function(
            player_pawn,
            "UnreadCameraHook",
            &[],
            None,
            &[],
            &FunctionSpec::new(0x400, "UnreadCameraHook"),
            |_| None,
        );

        let mut st = Export::new(t.import("State"), "injured", ints(&[0, 0, 0, 0]));
        st.outer = player_pawn;
        let injured_state = t.p.add_export_with(st);

        t.function(
            injured_state,
            "Tick",
            &[Param::new("Float", "DeltaTime")],
            None,
            &[],
            &FunctionSpec::new(0, "Tick"),
            |_| {
                let mut a = Asm::new();
                // EX_Let (0x0F), EX_InstanceVariable (0x01) p_tgt, EX_FloatConst (0x1E) 1.5f
                a.stmt().raw(&[0x0F, 0x01]).reference(p_tgt).raw(&[0x1E]).raw(&1.5f32.to_le_bytes());
                // EX_FinalFunction (0x1C) unread_native, EX_EndFunctionParms (0x16)
                a.stmt().raw(&[0x1C]).reference(unread_native.function).raw(&[0x16]);
                // EX_Return (0x04) EX_Nothing (0x0B)
                a.stmt().raw(&[0x04, 0x0B]);
                a.end();
                Some(a)
            },
        );
        t.build()
    };

    let files = [("Engine.upk", pkg.as_slice())];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let sys = Rc::new(AttributeSystem::standard().unwrap());
    let mut vm = Vm::new(ObjectSpace::new(), defs, sys, ParityMode::Off);
    ow_vm::natives_core::register(&mut vm).unwrap();
    let mut world = World::new(vm, default_balance(), &[]).unwrap();

    // Define class layout ONLY (code NOT loaded yet).
    let cls_id = {
        let (code, store) = world.vm.defs.code_mut();
        let key = code.find_class(store, "Engine.PlayerPawnToy").unwrap();
        code.define_layout(store, &mut world.vm.space.names, &mut world.vm.space.classes, key)
            .unwrap()
    };
    let pawn_obj = world.vm.space.alloc(cls_id, "ToyPlayer_0", None, Origin::Runtime).unwrap();
    let injured_name = world.vm.space.names.intern("injured");
    world.vm.space.heap.get_mut(pawn_obj).unwrap().state = Some(injured_name);
    write_prop(&mut world, pawn_obj, "bIsInjured", Value::Bool(true));

    let mut down = DownController::default();

    // 1. Before class code is loaded, `step` refuses write-free & load-free (NO partial-writes prefix).
    let before_cold = Counters::read(&world.vm);
    let err_cold = down.step(&mut world, pawn_obj, None, DT).unwrap_err();
    match &err_cold {
        VmError::NotYet(ny) => {
            assert_eq!(ny.missing, Missing::NotRead);
            assert!(!ny.what.starts_with("stopped after partial writes: "), "{}", ny.what);
        }
        other => panic!("expected unloaded code NotYet::NotRead, got {other:?}"),
    }
    assert_eq!(Counters::read(&world.vm), before_cold, "cold code refusal must not load or write");

    // 2. Load class code explicitly, bind `UnreadCameraHook` to return `NotYet::not_read`, and call `step`:
    //    `Tick` mutates `flInjuredTargetedTime = 1.5` before the refusal, so `step` tags `"stopped after partial writes: "`.
    world.vm.find_class("Engine.PlayerPawnToy").unwrap();
    world
        .vm
        .register_native(
            "PlayerPawnToy.UnreadCameraHook()",
            Rc::new(|_| Err(NotYet::not_read("PlayerPawnToy.UnreadCameraHook: unread native", RECORD).into())),
        )
        .unwrap();

    let err_partial = down.step(&mut world, pawn_obj, None, DT).unwrap_err();
    match &err_partial {
        VmError::NotYet(ny) => {
            assert_eq!(ny.missing, Missing::NotRead);
            assert!(
                ny.what.starts_with("stopped after partial writes: "),
                "expected partial-writes prefix after Tick mutated heap, got: {}",
                ny.what
            );
        }
        other => panic!("expected partial-writes NotYet, got {other:?}"),
    }
    assert_eq!(
        read_finite_float_opt(&world.vm, pawn_obj, "flInjuredTargetedTime", "test").unwrap().unwrap().1,
        1.5,
        "Tick's heap write occurred before the refusal"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------------------------------------------
// 8. Strict scalar/finite validation rejects malformed properties & inputs write-free
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn strict_scalar_and_finite_validation_rejects_malformed_fields() {
    let (mut world, ids) = build_toy_world(ParityMode::Off);
    let (_wi, ctrl, _pri, pawn, _sp) = spawn_player(&mut world, &ids, [0.0, 0.0, 0.0], (100.0, 100.0), None);
    let mut down = DownController::default();

    // Bad dt (NaN, Inf, 0.0, negative) -> VmError::Script, zero writes.
    let before = Counters::read(&world.vm);
    for bad_dt in [f64::NAN, f64::INFINITY, 0.0, -0.016] {
        assert!(matches!(down.step(&mut world, pawn, Some(ctrl), bad_dt), Err(VmError::Script { .. })));
    }
    assert_eq!(Counters::read(&world.vm), before);

    // Non-finite TotalBleedoutTime -> VmError::Script.
    write_prop(&mut world, pawn, "TotalBleedoutTime", Value::Float(f32::NAN));
    assert!(matches!(down.observe(&world, pawn), Err(VmError::Script { .. })));
    write_prop(&mut world, pawn, "TotalBleedoutTime", Value::Float(12.0));

    // Non-finite Location.X -> VmError::Script on resolve_respawn_station.
    write_prop(&mut world, pawn, "Location", vec_val(ids.vec_ty, [f32::INFINITY, 0.0, 0.0]));
    assert!(matches!(resolve_respawn_station(&world, pawn, Some(ctrl)), Err(VmError::Script { .. })));
    write_prop(&mut world, pawn, "Location", vec_val(ids.vec_ty, [0.0, 0.0, 0.0]));

    // Non-pawn actor -> VmError::Script.
    let prop = alloc_actor(&mut world, ids.prop_cls, "Prop_0", [0.0; 3], Rotator::default(), &ids);
    assert!(matches!(down.observe(&world, prop), Err(VmError::Script { .. })));
    assert!(matches!(resolve_respawn_station(&world, prop, None), Err(VmError::Script { .. })));

    // Static array `bIsInjured[2]` on a malformed Pawn subclass -> VmError::Script.
    let base_pawn = world.vm.space.classes.by_path("Engine.Pawn").unwrap();
    let n_inj = world.vm.space.names.intern("bIsInjured");
    let bad_pawn_cls = world
        .vm
        .space
        .classes
        .define("WillowGame.BadArrayPawn", Some(base_pawn), vec![PropertyDecl::new(n_inj, PropKind::Bool).with_array_dim(2)])
        .unwrap();
    let bad_pawn = world.vm.space.alloc(bad_pawn_cls, "BadPawn_0", None, Origin::Runtime).unwrap();
    assert!(matches!(down.observe(&world, bad_pawn), Err(VmError::Script { .. })));

    // Wrong property kind `InjuredState: Int` instead of `Byte` -> VmError::Script.
    let n_state = world.vm.space.names.intern("InjuredState");
    let bad_kind_cls = world
        .vm
        .space
        .classes
        .define("WillowGame.BadKindPawn", Some(base_pawn), vec![PropertyDecl::new(n_state, PropKind::Int)])
        .unwrap();
    let bad_kind_pawn = world.vm.space.alloc(bad_kind_cls, "BadKindPawn_0", None, Origin::Runtime).unwrap();
    assert!(matches!(down.observe(&world, bad_kind_pawn), Err(VmError::Script { .. })));
}

// ---------------------------------------------------------------------------------------------------------------
// 9. ParityMode::Reference invariance (write-free & load-free across every VM-facing entry point)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn parity_mode_reference_invariance_is_write_free() {
    let (mut world, ids) = build_toy_world(ParityMode::Reference);
    let (_wi, ctrl, _pri, pawn, _sp) = spawn_player(&mut world, &ids, [0.0, 0.0, 0.0], (0.0, 100.0), Some((0.0, 50.0)));
    let exit = add_exit_point(&mut world, &ids, "ExitRef", [400.0, 0.0, 0.0], Rotator::default(), false);
    add_station(&mut world, &ids, ids.resurrect_station_cls, "NewU_Ref", [400.0, 0.0, 0.0], &[exit], true, None);
    write_prop(&mut world, pawn, "bIsInjured", Value::Bool(true));
    write_prop(&mut world, pawn, "InjuredDeadState", Value::Byte(1));

    let mut down = DownController::default();
    let before = Counters::read(&world.vm);

    for res in [
        down.observe(&world, pawn).map(|_| ()),
        resolve_respawn_station(&world, pawn, Some(ctrl)).map(|_| ()),
        down.complete_station_respawn(&mut world, pawn, Some(ctrl)).map(|_| ()),
        down.step(&mut world, pawn, Some(ctrl), DT).map(|_| ()),
    ] {
        match res {
            Err(VmError::NotYet(ny)) => {
                assert_eq!(ny.missing, Missing::NotRead);
                assert!(!ny.what.starts_with("stopped after partial writes: "), "{}", ny.what);
            }
            other => panic!("expected write-free NotYet::NotRead in Reference, got {other:?}"),
        }
    }

    assert_eq!(Counters::read(&world.vm), before, "Reference mode must incur zero writes/loads/draws");
    assert_eq!(down.state().phase, DownPhase::Alive);
    assert_eq!(down.state().down_count, 0);
    assert_eq!(down.state().respawn_count, 0);
}

#[test]
fn missing_shield_hook_refuses_respawn_before_any_pawn_or_station_writes() {
    // Build a standalone Off world without `ShieldPostStampHookOff` so `ShieldResourcePool::SetCurrentValue` refuses.
    let mut space = ObjectSpace::new();
    let obj_cls = add_class(&mut space, "Core.Object", None, &[]);
    let any_obj = PropKind::Object { class: obj_cls };
    let vec_ty = add_struct(
        &mut space,
        "Core.Object.Vector",
        &[("X", PropKind::Float), ("Y", PropKind::Float), ("Z", PropKind::Float)],
    );
    let rot_ty = add_struct(
        &mut space,
        "Core.Object.Rotator",
        &[("Pitch", PropKind::Int), ("Yaw", PropKind::Int), ("Roll", PropKind::Int)],
    );
    let pool_ref_ty = add_struct(
        &mut space,
        "Engine.ResourcePoolReference",
        &[
            ("PoolManager", any_obj.clone()),
            ("PoolIndexInManager", PropKind::Byte { enum_: None }),
            ("PoolGUID", PropKind::Byte { enum_: None }),
            ("Data", any_obj.clone()),
        ],
    );
    let actor_cls = add_class(
        &mut space,
        "Engine.Actor",
        Some(obj_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("Rotation", PropKind::Struct(rot_ty)),
            ("bDeleteMe", PropKind::Bool),
        ],
    );
    let wi_cls = add_class(&mut space, "Engine.WorldInfo", Some(actor_cls), &[("TimeSeconds", PropKind::Float)]);
    let pool_cls = add_class(
        &mut space,
        "Engine.ResourcePool",
        Some(obj_cls),
        &[
            ("Definition", any_obj.clone()),
            ("CurrentValue", PropKind::Float),
            ("MaxValue", PropKind::Float),
            ("MinValue", PropKind::Float),
            ("PoolIdleDelayStartTime", PropKind::Float),
            ("PoolGUID", PropKind::Byte { enum_: None }),
            ("bIsAuthoritative", PropKind::Bool),
        ],
    );
    let shield_cls = add_class(&mut space, "WillowGame.ShieldResourcePool", Some(pool_cls), &[]);
    let mgr_cls = {
        let name = space.names.intern("ResourcePools");
        space
            .classes
            .define(
                "Engine.ResourcePoolManager",
                Some(actor_cls),
                vec![PropertyDecl::new(name, PropKind::Object { class: pool_cls }).with_array_dim(16)],
            )
            .unwrap()
    };
    let pawn_cls = add_class(
        &mut space,
        "Engine.Pawn",
        Some(actor_cls),
        &[
            ("bIsInjured", PropKind::Bool),
            ("ShieldPool", PropKind::Struct(pool_ref_ty)),
        ],
    );
    let dest_cls = add_class(
        &mut space,
        "WillowGame.StationTeleporterDestination",
        Some(actor_cls),
        &[
            ("ExitPoints", PropKind::Array(Box::new(any_obj))),
            ("ExitPointsCounter", PropKind::Int),
        ],
    );
    let station_cls = add_class(
        &mut space,
        "WillowGame.ResurrectTravelStation",
        Some(actor_cls),
        &[("TeleportDest", PropKind::Object { class: dest_cls })],
    );
    let vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::standard().unwrap()), ParityMode::Off);
    let mut w = World::new(vm, default_balance(), &[]).unwrap();

    let wi = w.vm.space.alloc(wi_cls, "WI", None, Origin::Runtime).unwrap();
    w.actors().borrow_mut().place_world_info(wi).unwrap();

    let mgr = w.vm.space.alloc(mgr_cls, "Mgr", None, Origin::Runtime).unwrap();
    let sp = w.vm.space.alloc(shield_cls, "SP", None, Origin::Runtime).unwrap();
    write_prop(&mut w, sp, "CurrentValue", Value::Float(0.0));
    write_prop(&mut w, sp, "MaxValue", Value::Float(100.0));
    write_prop(&mut w, sp, "MinValue", Value::Float(0.0));
    write_prop(&mut w, sp, "PoolGUID", Value::Byte(1));
    write_prop(&mut w, sp, "bIsAuthoritative", Value::Bool(true));
    let p_pools = w.vm.space.prop(mgr_cls, "ResourcePools").unwrap();
    w.vm.space.write(mgr, PropAddr { prop: p_pools, index: 0 }, Value::Object(Some(sp))).unwrap();

    let pawn = w.vm.space.alloc(pawn_cls, "P", None, Origin::Runtime).unwrap();
    write_prop(&mut w, pawn, "Location", vec_val(vec_ty, [1.0, 2.0, 3.0]));
    write_prop(&mut w, pawn, "Rotation", rot_val(rot_ty, Rotator::default()));
    write_prop(&mut w, pawn, "bIsInjured", Value::Bool(true));
    let sref = ow_world::pools::ref_value(&w.vm.space, pool_ref_ty, PoolRef::new(Some(mgr), 0, 1, Some(sp))).unwrap();
    write_prop(&mut w, pawn, "ShieldPool", sref);
    w.actors().borrow_mut().place(pawn).unwrap();

    let exit = w.vm.space.alloc(actor_cls, "Exit", None, Origin::Runtime).unwrap();
    write_prop(&mut w, exit, "Location", vec_val(vec_ty, [500.0, 600.0, 700.0]));
    write_prop(&mut w, exit, "Rotation", rot_val(rot_ty, Rotator::new(0, 4096, 0)));
    w.actors().borrow_mut().place(exit).unwrap();
    let dest = w.vm.space.alloc(dest_cls, "Dest", None, Origin::Runtime).unwrap();
    write_prop(&mut w, dest, "ExitPoints", Value::array(vec![Value::Object(Some(exit))]));
    write_prop(&mut w, dest, "ExitPointsCounter", Value::Int(0));
    w.actors().borrow_mut().place(dest).unwrap();
    let st = w.vm.space.alloc(station_cls, "St", None, Origin::Runtime).unwrap();
    write_prop(&mut w, st, "Location", vec_val(vec_ty, [500.0, 600.0, 700.0]));
    write_prop(&mut w, st, "TeleportDest", Value::Object(Some(dest)));
    w.actors().borrow_mut().place(st).unwrap();

    let mut down = DownController::default();
    let before = Counters::read(&w.vm);
    let err = down.complete_station_respawn(&mut w, pawn, None).unwrap_err();
    match err {
        VmError::NotYet(ny) => {
            assert_eq!(ny.missing, Missing::NotRead);
            assert!(!ny.what.starts_with("stopped after partial writes: "), "{}", ny.what);
        }
        other => panic!("expected write-free NotYet::NotRead, got {other:?}"),
    }
    assert_eq!(Counters::read(&w.vm), before, "must refuse before moving pawn or advancing ExitPointsCounter");
    assert_eq!(read_location(&w.vm, pawn, "test").unwrap().2, [1.0, 2.0, 3.0]);
    assert!(read_bool_req(&w.vm, pawn, "bIsInjured", "test").unwrap().1);
    assert_eq!(read_int_opt(&w.vm, dest, "ExitPointsCounter", "test").unwrap().unwrap().1, 0);
}

#[test]
fn respawn_dialog_fee_fires_at_dialog_delay_after_input_returns() {
    let dir = scratch_dir("respawn-dialog-fee");
    let pkg = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "Function",
            "BoolProperty",
            "ByteProperty",
            "IntProperty",
            "FloatProperty",
            "ObjectProperty",
        ]);
        let actor = t.class("Actor", 0);
        let _p_del = t.prop("Bool", actor, "bDeleteMe", 0, 0);
        let pawn = t.class("Pawn", actor);
        let _p_inj = t.prop("Bool", pawn, "bIsInjured", 0, 0);
        let _p_pri = t.prop("Object", pawn, "PlayerReplicationInfo", 0, actor);
        let _p_ctrl = t.prop("Object", pawn, "Controller", 0, actor);
        let player_pawn = t.class("RespawnFeePawn", pawn);
        t.function(
            player_pawn,
            "ShowRespawnDialog",
            &[],
            None,
            &[],
            &FunctionSpec::new(0x400, "ShowRespawnDialog"),
            |_| None,
        );
        t.build()
    };

    let files = [("Engine.upk", pkg.as_slice())];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let sys = Rc::new(AttributeSystem::standard().unwrap());
    let mut vm = Vm::new(ObjectSpace::new(), defs, sys, ParityMode::Off);
    ow_vm::natives_core::register(&mut vm).unwrap();
    let mut world = World::new(vm, default_balance(), &[]).unwrap();

    // Load `Engine.RespawnFeePawn` and define minimal companion classes for Location, Rotation, PRI, and station.
    let pawn_cls = world.vm.find_class("Engine.RespawnFeePawn").unwrap();
    let actor_cls = world.vm.space.classes.by_path("Engine.Actor").unwrap();
    let vec_ty = add_struct(
        &mut world.vm.space,
        "Core.Object.Vector",
        &[("X", PropKind::Float), ("Y", PropKind::Float), ("Z", PropKind::Float)],
    );
    let rot_ty = add_struct(
        &mut world.vm.space,
        "Core.Object.Rotator",
        &[("Pitch", PropKind::Int), ("Yaw", PropKind::Int), ("Roll", PropKind::Int)],
    );
    let curr_ty = add_struct(&mut world.vm.space, "WillowGame.CurrencyState", &[("CurrentAmount", PropKind::Int)]);
    let wi_cls = add_class(&mut world.vm.space, "Engine.WorldInfo", Some(actor_cls), &[("TimeSeconds", PropKind::Float)]);
    let pri_cls = {
        let name = world.vm.space.names.intern("Currency");
        world
            .vm
            .space
            .classes
            .define(
                "WillowGame.FeePRI",
                Some(actor_cls),
                vec![PropertyDecl::new(name, PropKind::Struct(curr_ty)).with_array_dim(13)],
            )
            .unwrap()
    };
    let sub_pawn_cls = add_class(
        &mut world.vm.space,
        "WillowGame.FeePlayerPawn",
        Some(pawn_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("Rotation", PropKind::Struct(rot_ty)),
        ],
    );
    let dest_cls = add_class(
        &mut world.vm.space,
        "WillowGame.StationTeleporterDestination",
        Some(actor_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("Rotation", PropKind::Struct(rot_ty)),
            ("ExitPoints", PropKind::Array(Box::new(PropKind::Object { class: actor_cls }))),
            ("ExitPointsCounter", PropKind::Int),
        ],
    );
    let exit_cls = add_class(
        &mut world.vm.space,
        "WillowGame.FeeExit",
        Some(actor_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("Rotation", PropKind::Struct(rot_ty)),
        ],
    );
    let st_cls = add_class(
        &mut world.vm.space,
        "WillowGame.ResurrectTravelStation",
        Some(actor_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("TeleportDest", PropKind::Object { class: dest_cls }),
        ],
    );

    let wi = world.vm.space.alloc(wi_cls, "WI", None, Origin::Runtime).unwrap();
    write_prop(&mut world, wi, "TimeSeconds", Value::Float(100.0));
    world.actors().borrow_mut().place_world_info(wi).unwrap();

    let pri = world.vm.space.alloc(pri_cls, "PRI", None, Origin::Runtime).unwrap();
    ow_combat::down::set_currency_on_hand(&mut world.vm, pri, 0, 3000).unwrap();

    let pawn = world.vm.space.alloc(sub_pawn_cls, "P", None, Origin::Runtime).unwrap();
    write_prop(&mut world, pawn, "Location", vec_val(vec_ty, [0.0, 0.0, 0.0]));
    write_prop(&mut world, pawn, "Rotation", rot_val(rot_ty, Rotator::default()));
    write_prop(&mut world, pawn, "PlayerReplicationInfo", Value::Object(Some(pri)));
    world.actors().borrow_mut().place(pawn).unwrap();

    let exit = world.vm.space.alloc(exit_cls, "E0", None, Origin::Runtime).unwrap();
    write_prop(&mut world, exit, "Location", vec_val(vec_ty, [250.0, 0.0, 0.0]));
    write_prop(&mut world, exit, "Rotation", rot_val(rot_ty, Rotator::default()));
    world.actors().borrow_mut().place(exit).unwrap();

    let dest = world.vm.space.alloc(dest_cls, "D0", None, Origin::Runtime).unwrap();
    write_prop(&mut world, dest, "ExitPoints", Value::array(vec![Value::Object(Some(exit))]));
    world.actors().borrow_mut().place(dest).unwrap();

    let st = world.vm.space.alloc(st_cls, "S0", None, Origin::Runtime).unwrap();
    write_prop(&mut world, st, "Location", vec_val(vec_ty, [250.0, 0.0, 0.0]));
    write_prop(&mut world, st, "TeleportDest", Value::Object(Some(dest)));
    world.actors().borrow_mut().place(st).unwrap();

    // Bind `ShowRespawnDialog` to deduct the 7% fee (210 credits from 3000 -> 2790).
    world
        .vm
        .register_native(
            "RespawnFeePawn.ShowRespawnDialog()",
            Rc::new(move |c| {
                ow_combat::down::set_currency_on_hand(c.vm, pri, 0, 2790)?;
                Ok(Value::None)
            }),
        )
        .unwrap();

    let mut down = DownController::default();
    let _handoff = down.complete_station_respawn(&mut world, pawn, None).unwrap();

    // At +9.9 s: input restores (phase -> Alive), fee has NOT fired yet (dialog is at +11.8 s).
    write_prop(&mut world, wi, "TimeSeconds", Value::Float(109.9));
    let r_unlock = down.step(&mut world, pawn, None, DT).unwrap();
    assert_eq!(r_unlock.state.phase, DownPhase::Alive);
    assert_eq!(r_unlock.events, vec![DownEvent::RespawnInputRestored]);
    assert_eq!(ow_combat::down::currency_on_hand(&mut world.vm, pri, 0).unwrap(), 3000);

    // At +11.9 s (after returning to Alive): `ShowRespawnDialog` fires and emits `RespawnFeeCharged`.
    write_prop(&mut world, wi, "TimeSeconds", Value::Float(111.9));
    let r_fee = down.step(&mut world, pawn, None, DT).unwrap();
    assert_eq!(r_fee.state.phase, DownPhase::Alive);
    assert_eq!(r_fee.events, vec![DownEvent::RespawnFeeCharged { before: 3000, charged: 210 }]);
    assert_eq!(
        r_fee.state.active_respawn_handoff.as_ref().and_then(|h| h.respawn_fee),
        Some(210)
    );
    assert_eq!(ow_combat::down::currency_on_hand(&mut world.vm, pri, 0).unwrap(), 2790);

    // Next step does NOT charge again.
    write_prop(&mut world, wi, "TimeSeconds", Value::Float(113.0));
    let r_after = down.step(&mut world, pawn, None, DT).unwrap();
    assert!(r_after.events.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unloaded_gri_refuses_station_resolution_write_free() {
    let (mut world, ids) = build_toy_world(ParityMode::Off);
    let (wi, ctrl, _pri, pawn, _sp) = spawn_player(&mut world, &ids, [0.0, 0.0, 0.0], (0.0, 100.0), None);
    let e = add_exit_point(&mut world, &ids, "Exit0", [300.0, 0.0, 0.0], Rotator::default(), false);
    add_station(&mut world, &ids, ids.resurrect_station_cls, "NewU_0", [300.0, 0.0, 0.0], &[e], true, None);

    let cold_gri = world
        .vm
        .space
        .alloc_stand_in(ids.gri_cls, "ColdGRI", Origin::Resource { package: 0, index: 2 })
        .unwrap();
    write_prop(&mut world, wi, "GRI", Value::Object(Some(cold_gri)));

    let before = Counters::read(&world.vm);
    let err = resolve_respawn_station(&world, pawn, Some(ctrl)).unwrap_err();
    match err {
        VmError::NotYet(ny) => {
            assert_eq!(ny.missing, Missing::NotRead);
            assert!(!ny.what.starts_with("stopped after partial writes: "), "{}", ny.what);
        }
        other => panic!("expected write-free NotYet::NotRead for unloaded GRI, got {other:?}"),
    }
    assert_eq!(Counters::read(&world.vm), before, "unloaded GRI must not load or write");
}

#[test]
fn respawn_dialog_timer_fires_once_without_double_charging_fee() {
    let dir = scratch_dir("respawn-dialog-timer-once");
    let pkg = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "Function",
            "BoolProperty",
            "ByteProperty",
            "IntProperty",
            "FloatProperty",
            "ObjectProperty",
        ]);
        let actor = t.class("Actor", 0);
        let _p_del = t.prop("Bool", actor, "bDeleteMe", 0, 0);
        let pawn = t.class("Pawn", actor);
        let _p_inj = t.prop("Bool", pawn, "bIsInjured", 0, 0);
        let _p_pri = t.prop("Object", pawn, "PlayerReplicationInfo", 0, actor);
        let _p_ctrl = t.prop("Object", pawn, "Controller", 0, actor);
        let player_pawn = t.class("TimerFeePawn", pawn);
        t.function(
            player_pawn,
            "ShowRespawnDialog",
            &[],
            None,
            &[],
            &FunctionSpec::new(0x400, "ShowRespawnDialog"),
            |_| None,
        );
        t.build()
    };

    let files = [("Engine.upk", pkg.as_slice())];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let sys = Rc::new(AttributeSystem::standard().unwrap());
    let mut vm = Vm::new(ObjectSpace::new(), defs, sys, ParityMode::Off);
    ow_vm::natives_core::register(&mut vm).unwrap();
    let mut world = World::new(vm, default_balance(), &[]).unwrap();

    let pawn_cls = world.vm.find_class("Engine.TimerFeePawn").unwrap();
    let actor_cls = world.vm.space.classes.by_path("Engine.Actor").unwrap();
    let vec_ty = add_struct(
        &mut world.vm.space,
        "Core.Object.Vector",
        &[("X", PropKind::Float), ("Y", PropKind::Float), ("Z", PropKind::Float)],
    );
    let rot_ty = add_struct(
        &mut world.vm.space,
        "Core.Object.Rotator",
        &[("Pitch", PropKind::Int), ("Yaw", PropKind::Int), ("Roll", PropKind::Int)],
    );
    let curr_ty = add_struct(&mut world.vm.space, "WillowGame.CurrencyState", &[("CurrentAmount", PropKind::Int)]);
    let wi_cls = add_class(&mut world.vm.space, "Engine.WorldInfo", Some(actor_cls), &[("TimeSeconds", PropKind::Float)]);
    let pri_cls = {
        let name = world.vm.space.names.intern("Currency");
        world
            .vm
            .space
            .classes
            .define(
                "WillowGame.TimerFeePRI",
                Some(actor_cls),
                vec![PropertyDecl::new(name, PropKind::Struct(curr_ty)).with_array_dim(13)],
            )
            .unwrap()
    };
    let sub_pawn_cls = add_class(
        &mut world.vm.space,
        "WillowGame.TimerFeePlayerPawn",
        Some(pawn_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("Rotation", PropKind::Struct(rot_ty)),
        ],
    );
    let dest_cls = add_class(
        &mut world.vm.space,
        "WillowGame.StationTeleporterDestination",
        Some(actor_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("Rotation", PropKind::Struct(rot_ty)),
            ("ExitPoints", PropKind::Array(Box::new(PropKind::Object { class: actor_cls }))),
            ("ExitPointsCounter", PropKind::Int),
        ],
    );
    let exit_cls = add_class(
        &mut world.vm.space,
        "WillowGame.TimerFeeExit",
        Some(actor_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("Rotation", PropKind::Struct(rot_ty)),
        ],
    );
    let st_cls = add_class(
        &mut world.vm.space,
        "WillowGame.ResurrectTravelStation",
        Some(actor_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("TeleportDest", PropKind::Object { class: dest_cls }),
        ],
    );

    let wi = world.vm.space.alloc(wi_cls, "WI", None, Origin::Runtime).unwrap();
    write_prop(&mut world, wi, "TimeSeconds", Value::Float(100.0));
    world.actors().borrow_mut().place_world_info(wi).unwrap();

    let pri = world.vm.space.alloc(pri_cls, "PRI", None, Origin::Runtime).unwrap();
    ow_combat::down::set_currency_on_hand(&mut world.vm, pri, 0, 3000).unwrap();

    let pawn = world.vm.space.alloc(sub_pawn_cls, "P", None, Origin::Runtime).unwrap();
    write_prop(&mut world, pawn, "Location", vec_val(vec_ty, [0.0, 0.0, 0.0]));
    write_prop(&mut world, pawn, "Rotation", rot_val(rot_ty, Rotator::default()));
    write_prop(&mut world, pawn, "PlayerReplicationInfo", Value::Object(Some(pri)));
    world.actors().borrow_mut().place(pawn).unwrap();

    let exit = world.vm.space.alloc(exit_cls, "E0", None, Origin::Runtime).unwrap();
    write_prop(&mut world, exit, "Location", vec_val(vec_ty, [250.0, 0.0, 0.0]));
    write_prop(&mut world, exit, "Rotation", rot_val(rot_ty, Rotator::default()));
    world.actors().borrow_mut().place(exit).unwrap();

    let dest = world.vm.space.alloc(dest_cls, "D0", None, Origin::Runtime).unwrap();
    write_prop(&mut world, dest, "ExitPoints", Value::array(vec![Value::Object(Some(exit))]));
    world.actors().borrow_mut().place(dest).unwrap();

    let st = world.vm.space.alloc(st_cls, "S0", None, Origin::Runtime).unwrap();
    write_prop(&mut world, st, "Location", vec_val(vec_ty, [250.0, 0.0, 0.0]));
    write_prop(&mut world, st, "TeleportDest", Value::Object(Some(dest)));
    world.actors().borrow_mut().place(st).unwrap();

    let calls = Rc::new(std::cell::Cell::new(0u32));
    let calls_cb = Rc::clone(&calls);
    world
        .vm
        .register_native(
            "TimerFeePawn.ShowRespawnDialog()",
            Rc::new(move |c| {
                calls_cb.set(calls_cb.get() + 1);
                let cur = ow_combat::down::currency_on_hand(c.vm, pri, 0)?;
                ow_combat::down::set_currency_on_hand(c.vm, pri, 0, cur - 210)?;
                Ok(Value::None)
            }),
        )
        .unwrap();

    let mut down = DownController::default();
    let _handoff = down.complete_station_respawn(&mut world, pawn, None).unwrap();

    // Arm a one-shot 2.0 s `ShowRespawnDialog` timer on `pawn` (matching script `NotifyTeleported`).
    let fn_name = world.vm.space.names.intern("ShowRespawnDialog");
    ow_world::timers::timers_of(&world.vm)
        .unwrap()
        .borrow_mut()
        .set(pawn, 2.0, false, fn_name, pawn);

    // At +12.0 s (past 11.8 s fallback) with dt=1.0 s: timer is active (count=1.0 <= 2.0), so neither timer nor fallback fires.
    write_prop(&mut world, wi, "TimeSeconds", Value::Float(112.0));
    let r1 = down.step(&mut world, pawn, None, 1.0).unwrap();
    assert_eq!(calls.get(), 0, "active timer suppresses fallback");
    assert!(!r1.events.iter().any(|e| matches!(e, DownEvent::RespawnFeeCharged { .. })));

    // Next step with dt=1.5 s (count=2.5 > 2.0): timer fires ONCE inside `update_pass` and removes itself;
    // the 11.8 s fallback MUST NOT fire a second time on this step or any subsequent step.
    write_prop(&mut world, wi, "TimeSeconds", Value::Float(113.5));
    let r2 = down.step(&mut world, pawn, None, 1.5).unwrap();
    assert_eq!(calls.get(), 1, "ShowRespawnDialog timer must fire exactly once");
    assert_eq!(ow_combat::down::currency_on_hand(&mut world.vm, pri, 0).unwrap(), 2790);
    assert_eq!(
        r2.events.iter().filter(|e| matches!(e, DownEvent::RespawnFeeCharged { .. })).count(),
        1
    );
    assert!(r2.events.contains(&DownEvent::RespawnFeeCharged { before: 3000, charged: 210 }));
    assert_eq!(
        r2.state.active_respawn_handoff.as_ref().and_then(|h| h.respawn_fee),
        Some(210)
    );

    // Another step afterwards: still 1 call, no double charge.
    write_prop(&mut world, wi, "TimeSeconds", Value::Float(115.0));
    let r3 = down.step(&mut world, pawn, None, DT).unwrap();
    assert_eq!(calls.get(), 1);
    assert_eq!(ow_combat::down::currency_on_hand(&mut world.vm, pri, 0).unwrap(), 2790);
    assert!(r3.events.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn view_pose_guards_inverted_pitch_and_f32_overflow_without_panicking() {
    let mut inverted = DownConstraints::for_phase(DownPhase::Downed, &DownConfig::default(), false);
    inverted.pitch_min = 5000;
    inverted.pitch_max = -5000;
    assert!(matches!(
        inverted.view_pose([0.0, 0.0, 0.0], Rotator::default()),
        Err(DownHostError::InvalidInput(_))
    ));
    let safe_params = inverted.apply_to_movement_params(MovementParams::maya());
    assert!(safe_params.view_pitch_min <= safe_params.view_pitch_max);

    let normal = DownConstraints::for_phase(DownPhase::Alive, &DownConfig::default(), false);
    assert!(matches!(
        normal.view_pose([1.0e300, 0.0, 0.0], Rotator::default()),
        Err(DownHostError::InvalidInput(_))
    ));

    let (mut world, ids) = build_toy_world(ParityMode::Off);
    let (_wi, _ctrl, _pri, pawn, _sp) = spawn_player(&mut world, &ids, [0.0, 0.0, 0.0], (100.0, 100.0), None);
    let handoff = RespawnHandoff {
        source: StationSelectionSource::ActiveCheckpoint,
        station_actor: None,
        teleport_dest: pawn,
        exit_point: pawn,
        exit_point_index: 0,
        location: [0.0, 0.0, 100.0],
        rotation: Rotator::default(),
        restored_health: Some(100.0),
        max_health: Some(100.0),
        restored_shield: None,
        max_shield: None,
        respawn_fee: None,
    };
    assert!(matches!(
        handoff.view_pose(1.0e300),
        Err(DownHostError::InvalidInput(_))
    ));
}

fn build_toy_world_with_successive_kind(parity: ParityMode, successive_kind: PropKind) -> (World, ToyIds) {
    let mut space = ObjectSpace::new();
    let obj_cls = add_class(&mut space, "Core.Object", None, &[]);
    let any_obj = PropKind::Object { class: obj_cls };

    let vec_ty = add_struct(
        &mut space,
        "Core.Object.Vector",
        &[("X", PropKind::Float), ("Y", PropKind::Float), ("Z", PropKind::Float)],
    );
    let rot_ty = add_struct(
        &mut space,
        "Core.Object.Rotator",
        &[("Pitch", PropKind::Int), ("Yaw", PropKind::Int), ("Roll", PropKind::Int)],
    );
    let pool_ref_ty = add_struct(
        &mut space,
        "Engine.ResourcePoolReference",
        &[
            ("PoolManager", any_obj.clone()),
            ("PoolIndexInManager", PropKind::Byte { enum_: None }),
            ("PoolGUID", PropKind::Byte { enum_: None }),
            ("Data", any_obj.clone()),
        ],
    );

    let actor_cls = add_class(
        &mut space,
        "Engine.Actor",
        Some(obj_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("Rotation", PropKind::Struct(rot_ty)),
            ("bDeleteMe", PropKind::Bool),
            ("Role", PropKind::Byte { enum_: None }),
        ],
    );
    let gri_cls = add_class(
        &mut space,
        "WillowGame.WillowGameReplicationInfo",
        Some(actor_cls),
        &[("ActiveRespawnCheckpointTeleportActor", any_obj.clone())],
    );
    let world_info_cls = add_class(
        &mut space,
        "Engine.WorldInfo",
        Some(actor_cls),
        &[
            ("TimeSeconds", PropKind::Float),
            ("DeltaSeconds", PropKind::Float),
            ("GRI", PropKind::Object { class: gri_cls }),
        ],
    );
    let pool_cls = add_class(
        &mut space,
        "Engine.ResourcePool",
        Some(obj_cls),
        &[
            ("Definition", any_obj.clone()),
            ("CurrentValue", PropKind::Float),
            ("MaxValue", PropKind::Float),
            ("MinValue", PropKind::Float),
            ("LastValue", PropKind::Float),
            ("LastMaxValue", PropKind::Float),
            ("LastMinValue", PropKind::Float),
            ("PoolIdleDelayStartTime", PropKind::Float),
            ("PoolGUID", PropKind::Byte { enum_: None }),
            ("bIsAuthoritative", PropKind::Bool),
            ("bIntegerOnlyUpdates", PropKind::Bool),
            ("bEnableAutoClamp", PropKind::Bool),
            ("bIsCreatedAndNotModified", PropKind::Bool),
        ],
    );
    let health_pool_cls = add_class(&mut space, "WillowGame.HealthResourcePool", Some(pool_cls), &[]);
    let shield_pool_cls = add_class(&mut space, "WillowGame.ShieldResourcePool", Some(pool_cls), &[]);
    let pool_mgr_cls = {
        let name = space.names.intern("ResourcePools");
        space
            .classes
            .define(
                "Engine.ResourcePoolManager",
                Some(actor_cls),
                vec![PropertyDecl::new(name, PropKind::Object { class: pool_cls }).with_array_dim(16)],
            )
            .unwrap()
    };
    let pri_cls = add_class(
        &mut space,
        "WillowGame.WillowPlayerReplicationInfo",
        Some(actor_cls),
        &[("RevivePct", PropKind::Float)],
    );
    let controller_cls = add_class(
        &mut space,
        "WillowGame.WillowPlayerController",
        Some(actor_cls),
        &[
            ("Pawn", any_obj.clone()),
            ("PlayerReplicationInfo", PropKind::Object { class: pri_cls }),
            ("ResourcePoolManager", PropKind::Object { class: pool_mgr_cls }),
        ],
    );
    let base_pawn_cls = add_class(
        &mut space,
        "Engine.Pawn",
        Some(actor_cls),
        &[
            ("Controller", PropKind::Object { class: controller_cls }),
            ("PlayerReplicationInfo", PropKind::Object { class: pri_cls }),
            ("bIsInjured", PropKind::Bool),
            ("bIsDead", PropKind::Bool),
            ("HealthPool", PropKind::Struct(pool_ref_ty)),
            ("ShieldPool", PropKind::Struct(pool_ref_ty)),
        ],
    );
    let willow_pawn_cls = add_class(
        &mut space,
        "WillowGame.WillowPawn",
        Some(base_pawn_cls),
        &[
            ("InjuredState", PropKind::Byte { enum_: None }),
            ("InjuredDeadState", PropKind::Byte { enum_: None }),
            ("SecondWindReason", PropKind::Byte { enum_: None }),
            ("TotalBleedoutTime", PropKind::Float),
            ("flInjuredTargetedTime", PropKind::Float),
            ("NumSuccessiveInjuries", successive_kind),
        ],
    );
    let pawn_cls = add_class(
        &mut space,
        "WillowGame.WillowPlayerPawn",
        Some(willow_pawn_cls),
        &[("bInjuredDeadCameraActive", PropKind::Bool)],
    );
    let travel_def_cls = add_class(
        &mut space,
        "WillowGame.FastTravelStationDefinition",
        Some(obj_cls),
        &[("bInitiallyActive", PropKind::Bool)],
    );
    let dest_cls = add_class(
        &mut space,
        "WillowGame.StationTeleporterDestination",
        Some(actor_cls),
        &[
            ("ExitPoints", PropKind::Array(Box::new(any_obj))),
            ("ExitPointsCounter", PropKind::Int),
        ],
    );
    let exit_cls = add_class(
        &mut space,
        "WillowGame.ExitPoint",
        Some(actor_cls),
        &[("bVehicleExitPoint", PropKind::Bool)],
    );
    let travel_station_cls = add_class(
        &mut space,
        "WillowGame.TravelStation",
        Some(actor_cls),
        &[
            ("TeleportDest", PropKind::Object { class: dest_cls }),
            ("TravelDefinition", PropKind::Object { class: travel_def_cls }),
            ("StationDefinition", PropKind::Object { class: travel_def_cls }),
            ("bIsCurrentlyActive", PropKind::Bool),
            ("bShouldBeActive", PropKind::Bool),
        ],
    );
    let fast_station_cls = add_class(&mut space, "WillowGame.FastTravelStation", Some(travel_station_cls), &[]);
    let resurrect_station_cls = add_class(&mut space, "WillowGame.ResurrectTravelStation", Some(travel_station_cls), &[]);
    let level_station_cls = add_class(&mut space, "WillowGame.LevelTravelStation", Some(travel_station_cls), &[]);
    let prop_cls = add_class(&mut space, "WillowGame.PlainProp", Some(actor_cls), &[]);

    let sys = Rc::new(AttributeSystem::standard().unwrap());
    let vm = Vm::new(space, DefStore::new_empty(), sys, parity);
    let mut world = World::new(vm, default_balance(), &[]).unwrap();
    if parity == ParityMode::Off {
        world.vm.add_service(ow_world::pools::ResetIdleTimerOff(|_, _| Ok(()))).unwrap();
        world.vm.add_service(ow_world::pools::ShieldPostStampHookOff(|_, _| Ok(()))).unwrap();
    }
    let ids = ToyIds {
        vec_ty,
        rot_ty,
        pool_ref_ty,
        world_info_cls,
        gri_cls,
        pawn_cls,
        controller_cls,
        pri_cls,
        pool_mgr_cls,
        health_pool_cls,
        shield_pool_cls,
        travel_def_cls,
        fast_station_cls,
        resurrect_station_cls,
        level_station_cls,
        dest_cls,
        exit_cls,
        prop_cls,
    };
    (world, ids)
}

#[test]
fn num_successive_injuries_supports_float_attribute_and_byte_kinds_in_observe_and_respawn() {
    let cases = [
        (PropKind::Float, Value::Float(2.0), Value::Float(0.0), 2),
        (PropKind::FloatAttribute, Value::Float(3.0), Value::Float(0.0), 3),
        (PropKind::IntAttribute, Value::Int(4), Value::Int(0), 4),
        (PropKind::Byte { enum_: None }, Value::Byte(2), Value::Byte(0), 2),
        (PropKind::ByteAttribute { enum_: None }, Value::Byte(5), Value::Byte(0), 5),
    ];

    for (kind, initial_val, expected_zero, expected_count) in cases {
        let (mut world, ids) = build_toy_world_with_successive_kind(ParityMode::Off, kind.clone());
        let (_wi, ctrl, _pri, pawn, _sp) = spawn_player(&mut world, &ids, [0.0, 0.0, 0.0], (90.4, 90.4), None);
        let exit = add_exit_point(&mut world, &ids, "Exit0", [100.0, 200.0, 300.0], Rotator::default(), false);
        let _ = add_station(
            &mut world,
            &ids,
            ids.resurrect_station_cls,
            "Station0",
            [100.0, 200.0, 300.0],
            &[exit],
            true,
            None,
        );

        write_prop(&mut world, pawn, "NumSuccessiveInjuries", initial_val);
        let mut down = DownController::default();
        let obs = down.observe(&world, pawn).unwrap();
        assert_eq!(obs.num_successive_injuries, expected_count, "observe failed for {kind:?}");
        assert_eq!(obs.health, Some(90.4));
        assert_eq!(obs.max_health, Some(90.4));

        // Respawn commit must reset NumSuccessiveInjuries using the property's declared zero value.
        let _handoff = down.complete_station_respawn(&mut world, pawn, Some(ctrl)).unwrap();
        let cls = world.vm.space.heap.get(pawn).unwrap().class;
        let prop = world.vm.space.prop(cls, "NumSuccessiveInjuries").unwrap();
        assert_eq!(
            *world.vm.space.read(pawn, PropAddr::scalar(prop)).unwrap(),
            expected_zero,
            "respawn zero mismatch for {kind:?}"
        );
        assert_eq!(down.observe(&world, pawn).unwrap().num_successive_injuries, 0);
    }

    // Non-finite and out-of-i32-range Float values refuse write-free.
    let (mut world, ids) = build_toy_world_with_successive_kind(ParityMode::Off, PropKind::Float);
    let (_wi, _ctrl, _pri, pawn, _sp) = spawn_player(&mut world, &ids, [0.0, 0.0, 0.0], (90.4, 90.4), None);
    let down = DownController::default();
    for bad_f in [f32::NAN, f32::INFINITY, 1.0e20] {
        write_prop(&mut world, pawn, "NumSuccessiveInjuries", Value::Float(bad_f));
        let before = Counters::read(&world.vm);
        let err = down.observe(&world, pawn).unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "expected script error for {bad_f}, got {err:?}");
        assert_eq!(Counters::read(&world.vm), before, "refusal must be write-free");
    }

    // ParityMode::Reference remains strictly refused write-free even with Float NumSuccessiveInjuries.
    let (mut ref_world, ref_ids) = build_toy_world_with_successive_kind(ParityMode::Reference, PropKind::Float);
    let (_wi, _ctrl, _pri, ref_pawn, _sp) = spawn_player(&mut ref_world, &ref_ids, [0.0; 3], (90.4, 90.4), None);
    let before = Counters::read(&ref_world.vm);
    let err = down.observe(&ref_world, ref_pawn).unwrap_err();
    let VmError::NotYet(ny) = err else {
        panic!("expected NotYet in Reference, got {err:?}");
    };
    assert!(matches!(ny.missing, Missing::NotRead));
    assert_eq!(Counters::read(&ref_world.vm), before);
}

// ---------------------------------------------------------------------------------------------------------------
// HostPlayDownRuntime unit tests (lane SL2-PLAY-FFYL-RESPAWN-HUD; synthetic values only)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn host_play_down_shield_absorption_health_spill_and_ffyl_entry() {
    let mut rt = HostPlayDownRuntime::new(HostPlayDownConfig::default());
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert_eq!(rt.ffyl_remaining_ratio(), None);
    assert_eq!(rt.respawn_count(), 0);
    assert_eq!(rt.second_wind_flash_sec(), 0.0);

    let mut shield = 80.0_f32;
    let mut health = 120.0_f32;

    // Damage fully absorbed by shield leaves health untouched.
    let ev1 = rt.apply_incoming_damage(50.0, &mut shield, &mut health, 120.0);
    assert_eq!(ev1, HostPlayDownEvent::default());
    assert!((shield - 30.0).abs() < 1e-5);
    assert!((health - 120.0).abs() < 1e-5);
    assert_eq!(rt.phase(), DownPhase::Alive);

    // Damage spills past remaining shield into health without downing the player.
    let ev2 = rt.apply_incoming_damage(70.0, &mut shield, &mut health, 120.0);
    assert_eq!(ev2, HostPlayDownEvent::default());
    assert_eq!(shield, 0.0);
    assert!((health - 80.0).abs() < 1e-5);
    assert_eq!(rt.phase(), DownPhase::Alive);

    // Lethal damage clamps health to 0.0 and enters FFYL at full 1.0 ratio.
    let ev3 = rt.apply_incoming_damage(150.0, &mut shield, &mut health, 120.0);
    assert!(ev3.entered_ffyl);
    assert_eq!(ev3.second_wind, None);
    assert!(!ev3.bled_out);
    assert_eq!(ev3.respawn_handoff, None);
    assert_eq!(shield, 0.0);
    assert_eq!(health, 0.0);
    assert_eq!(rt.phase(), DownPhase::Downed);
    assert_eq!(rt.ffyl_remaining_ratio(), Some(1.0));

    // Additional damage while already Downed is ignored.
    let ev4 = rt.apply_incoming_damage(50.0, &mut shield, &mut health, 120.0);
    assert_eq!(ev4, HostPlayDownEvent::default());
    assert_eq!(rt.phase(), DownPhase::Downed);
}

#[test]
fn host_play_down_second_wind_recovery_and_flash_decay() {
    let mut rt = HostPlayDownRuntime::new(HostPlayDownConfig::default());
    // Kill while Alive is a no-op.
    assert_eq!(rt.notify_enemy_killed(), HostPlayDownEvent::default());

    let mut health = 100.0_f32;
    let down_ev = rt.force_down(&mut health);
    assert!(down_ev.entered_ffyl);
    assert_eq!(health, 0.0);
    assert_eq!(rt.phase(), DownPhase::Downed);

    // Step halfway through FFYL before scoring a Second Wind kill.
    let mid = rt.step(6.0);
    assert!(!mid.bled_out);
    assert!((rt.ffyl_remaining_ratio().unwrap() - 0.5).abs() < 1e-5);

    let sw = rt.notify_enemy_killed();
    assert!(!sw.entered_ffyl);
    assert!(!sw.bled_out);
    assert_eq!(sw.respawn_handoff, None);
    assert_eq!(
        sw.second_wind,
        Some((SECOND_WIND_HEALTH_FRACTION, SECOND_WIND_SHIELD_FRACTION))
    );
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert_eq!(rt.ffyl_remaining_ratio(), None);
    assert!((rt.second_wind_flash_sec() - HOST_PLAY_SECOND_WIND_FLASH_SEC).abs() < 1e-5);

    // Flash timer decays cleanly to 0.0.
    let _ = rt.step(1.0);
    assert!((rt.second_wind_flash_sec() - 1.5).abs() < 1e-5);
    let _ = rt.step(2.0);
    assert_eq!(rt.second_wind_flash_sec(), 0.0);

    // Second Wind kill while Alive again is a no-op.
    assert_eq!(rt.notify_enemy_killed(), HostPlayDownEvent::default());
}

#[test]
fn host_play_down_diminishing_ffyl_timer_and_decay_reset() {
    let mut rt = HostPlayDownRuntime::new(HostPlayDownConfig::default());
    let mut health = 100.0_f32;

    // Expected durations across consecutive downs: 12.0, 9.5, 7.0, 4.5, 4.0 (clamped), 4.0 (clamped).
    for expected_dur in [12.0_f32, 9.5, 7.0, 4.5, 4.0, 4.0] {
        let ev = rt.force_down(&mut health);
        assert!(ev.entered_ffyl);
        assert_eq!(rt.phase(), DownPhase::Downed);
        // Step by half the expected duration and check ratio == 0.5.
        let _ = rt.step(expected_dur * 0.5);
        let ratio = rt.ffyl_remaining_ratio().unwrap();
        assert!(
            (ratio - 0.5).abs() < 1e-4,
            "expected ratio 0.5 for duration {expected_dur}, got {ratio}"
        );
        // Recover via Second Wind so consecutive down count stays elevated.
        let sw = rt.notify_enemy_killed();
        assert!(sw.second_wind.is_some());
    }

    // Staying upright less than ffyl_decay_reset_sec (45.0s) keeps decay active (still clamped to 4.0s).
    let _ = rt.step(20.0);
    let _ = rt.force_down(&mut health);
    let _ = rt.step(2.0);
    assert!((rt.ffyl_remaining_ratio().unwrap() - 0.5).abs() < 1e-4);
    let _ = rt.notify_enemy_killed();

    // Staying upright for >= ffyl_decay_reset_sec (45.0s) resets FFYL duration back to 12.0s.
    let _ = rt.step(45.0);
    let _ = rt.force_down(&mut health);
    let _ = rt.step(6.0);
    assert!((rt.ffyl_remaining_ratio().unwrap() - 0.5).abs() < 1e-4);
}

#[test]
fn host_play_down_bleed_out_to_respawn_handoff_and_mover_apply() {
    let station_loc = [1250.0_f64, -640.0, 180.0];
    let station_rot = Rotator::new(0, 16384, 0);
    let mut cfg = HostPlayDownConfig::default();
    cfg.respawn_station_location = [10.0, 20.0, 30.0];
    let mut rt = HostPlayDownRuntime::new(cfg);
    rt.set_respawn_station(station_loc, station_rot);

    let mut health = 100.0_f32;
    assert!(rt.force_down(&mut health).entered_ffyl);
    assert_eq!(rt.phase(), DownPhase::Downed);

    // Force down again while Downed is a no-op.
    assert_eq!(rt.force_down(&mut health), HostPlayDownEvent::default());

    // Bleed out across the 12.0s FFYL timer.
    let _ = rt.step(11.5);
    assert_eq!(rt.phase(), DownPhase::Downed);
    let bleed_ev = rt.step(0.6);
    assert!(bleed_ev.bled_out);
    assert_eq!(bleed_ev.respawn_handoff, None);
    assert_eq!(rt.phase(), DownPhase::BleedingOut);
    assert_eq!(rt.ffyl_remaining_ratio(), None);

    // Enemy kills during BleedingOut cannot trigger Second Wind.
    assert_eq!(rt.notify_enemy_killed(), HostPlayDownEvent::default());

    // Advance through bleed_out_anim_sec (1.2s) -> Respawning.
    let _ = rt.step(0.6);
    assert_eq!(rt.phase(), DownPhase::BleedingOut);
    let anim_done = rt.step(0.6);
    assert!(!anim_done.bled_out);
    assert_eq!(anim_done.respawn_handoff, None);
    assert_eq!(rt.phase(), DownPhase::Respawning);

    // Advance through respawn_hold_sec (3.0s) -> Alive + RespawnHandoff.
    let _ = rt.step(2.5);
    assert_eq!(rt.phase(), DownPhase::Respawning);
    let respawn_ev = rt.step(0.5);
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert_eq!(rt.respawn_count(), 1);
    let handoff = respawn_ev.respawn_handoff.expect("expected RespawnHandoff");
    assert_eq!(handoff.location, [1250.0, -640.0, 180.0]);
    assert_eq!(handoff.rotation, station_rot);
    assert_eq!(handoff.restored_health, Some(RESPAWN_HEALTH_FRACTION));
    assert_eq!(handoff.max_health, Some(1.0));
    assert_eq!(handoff.restored_shield, Some(RESPAWN_SHIELD_FRACTION));
    assert_eq!(handoff.max_shield, Some(1.0));

    // Handoff applies cleanly to host Mover and builds valid ViewPose.
    let mut mover = Mover::spawn(MovementParams::maya(), [0.0; 3], Rotator::default());
    handoff.apply_to_mover(&mut mover, MovementParams::maya()).unwrap();
    assert_eq!(mover.location, station_loc);
    assert_eq!(mover.physics, Physics::Falling);
    let vp = handoff.view_pose(STANDING_EYE_HEIGHT).unwrap();
    assert_eq!(vp.eye, [1250.0, -640.0, 180.0 + STANDING_EYE_HEIGHT as f32]);

    // Respawn also resets consecutive down decay back to fresh 12.0s.
    assert!(rt.force_down(&mut health).entered_ffyl);
    let _ = rt.step(6.0);
    assert!((rt.ffyl_remaining_ratio().unwrap() - 0.5).abs() < 1e-4);
}

#[test]
fn host_play_down_constraints_match_down_config_for_every_phase() {
    let cfg = HostPlayDownConfig::default();
    let down_cfg = cfg.down_config;
    let mut rt = HostPlayDownRuntime::new(cfg);

    // Alive
    assert_eq!(rt.constraints(), DownConstraints::for_phase(DownPhase::Alive, &down_cfg, false));
    assert!(rt.constraints().allow_move && rt.constraints().allow_jump && rt.constraints().allow_fire);

    // Downed
    let mut hp = 100.0;
    let _ = rt.force_down(&mut hp);
    assert_eq!(rt.constraints(), DownConstraints::for_phase(DownPhase::Downed, &down_cfg, false));
    assert!(rt.constraints().allow_move && rt.constraints().allow_fire);
    assert!(!rt.constraints().allow_jump && !rt.constraints().allow_sprint);
    assert_eq!(rt.constraints().eye_height, FFYL_EYE_HEIGHT);

    // BleedingOut
    let _ = rt.step(12.0);
    assert_eq!(rt.phase(), DownPhase::BleedingOut);
    assert_eq!(rt.constraints(), DownConstraints::for_phase(DownPhase::BleedingOut, &down_cfg, false));
    assert!(!rt.constraints().allow_move && !rt.constraints().allow_look && !rt.constraints().allow_fire);

    // Respawning
    let _ = rt.step(HOST_PLAY_BLEED_OUT_ANIM_SEC);
    assert_eq!(rt.phase(), DownPhase::Respawning);
    assert_eq!(rt.constraints(), DownConstraints::for_phase(DownPhase::Respawning, &down_cfg, true));
    assert!(rt.constraints().pawn_hidden);
    assert!(!rt.constraints().allow_move && !rt.constraints().allow_fire);
}

#[test]
fn host_play_down_sanitizes_nan_inf_and_negative_inputs() {
    let mut bad_cfg = HostPlayDownConfig {
        base_ffyl_duration_sec: f32::NAN,
        min_ffyl_duration_sec: -5.0,
        ffyl_decay_per_down_sec: f32::INFINITY,
        ffyl_decay_reset_sec: -10.0,
        ffyl_grace_downs: 0,
        bleed_out_anim_sec: f32::NEG_INFINITY,
        respawn_hold_sec: f32::NAN,
        rerez_duration_sec: f32::NAN,
        second_wind_flash_sec: -1.0,
        respawn_station_location: [f64::NAN, f64::INFINITY, -f64::INFINITY],
        respawn_station_rotation: Rotator::new(0, 1024, 0),
        down_config: DownConfig {
            ffyl_crawl_speed_scale: f64::NAN,
            ..DownConfig::default()
        },
    };
    let mut rt = HostPlayDownRuntime::new(bad_cfg.clone());
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert_eq!(rt.constraints().speed_scale, 1.0);

    // Invalid station coordinates are ignored; valid ones are accepted.
    rt.set_respawn_station([100.0, 200.0, 300.0], Rotator::new(0, 500, 0));
    rt.set_respawn_station([f64::NAN, 0.0, 0.0], Rotator::new(0, 9999, 0));
    rt.set_respawn_station([1e300, 0.0, 0.0], Rotator::new(0, 9999, 0));

    // Non-finite and non-positive damage and dt are ignored cleanly.
    let mut shield = 50.0_f32;
    let mut health = 100.0_f32;
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -25.0] {
        assert_eq!(
            rt.apply_incoming_damage(bad, &mut shield, &mut health, 100.0),
            HostPlayDownEvent::default()
        );
        assert_eq!(rt.step(bad), HostPlayDownEvent::default());
    }
    assert_eq!(shield, 50.0);
    assert_eq!(health, 100.0);

    // Non-finite shield / negative shield does not amplify damage or produce NaN.
    let mut nan_shield = f32::NAN;
    let mut ok_health = 100.0_f32;
    let _ = rt.apply_incoming_damage(20.0, &mut nan_shield, &mut ok_health, f32::NAN);
    assert_eq!(nan_shield, 0.0);
    assert!((ok_health - 80.0).abs() < 1e-5);

    // Complete a full bleed-out cycle with sanitized defaults and verify the valid station stayed intact.
    assert!(rt.force_down(&mut ok_health).entered_ffyl);
    assert!(rt.step(12.0).bled_out);
    let _ = rt.step(HOST_PLAY_BLEED_OUT_ANIM_SEC);
    let handoff = rt.step(RESPAWN_HOLD_DURATION as f32).respawn_handoff.unwrap();
    assert_eq!(handoff.location, [100.0, 200.0, 300.0]);
    assert_eq!(handoff.rotation, Rotator::new(0, 500, 0));

    // Base duration smaller than min duration is clamped up to min duration.
    bad_cfg = HostPlayDownConfig {
        base_ffyl_duration_sec: 2.0,
        min_ffyl_duration_sec: 5.0,
        ..HostPlayDownConfig::default()
    };
    let mut rt_clamped = HostPlayDownRuntime::new(bad_cfg);
    let mut hp2 = 50.0;
    assert!(rt_clamped.force_down(&mut hp2).entered_ffyl);
    let _ = rt_clamped.step(2.5);
    assert!((rt_clamped.ffyl_remaining_ratio().unwrap() - 0.5).abs() < 1e-4);
}

#[test]
fn host_play_down_large_dt_and_zero_duration_phases_carry_overshoot_cleanly() {
    // 1. Single large dt (20.0s) traverses Downed (12.0s) -> BleedingOut (1.2s) -> Respawning (3.0s) -> Alive.
    let mut cfg = HostPlayDownConfig::default();
    cfg.respawn_station_location = [420.0, -180.0, 90.0];
    let mut rt = HostPlayDownRuntime::new(cfg);
    let mut hp = 100.0;
    assert!(rt.force_down(&mut hp).entered_ffyl);
    let ev = rt.step(20.0);
    assert!(ev.bled_out);
    assert!(ev.respawn_handoff.is_some());
    assert_eq!(
        ev.respawn_restore_fractions,
        Some((RESPAWN_HEALTH_FRACTION, RESPAWN_SHIELD_FRACTION))
    );
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert_eq!(rt.respawn_count(), 1);

    // 2. Zero-duration BleedingOut and Respawning complete on the exact tick FFYL expires.
    let zero_cfg = HostPlayDownConfig {
        base_ffyl_duration_sec: 4.0,
        min_ffyl_duration_sec: 4.0,
        bleed_out_anim_sec: 0.0,
        respawn_hold_sec: 0.0,
        ..HostPlayDownConfig::default()
    };
    let mut rt_zero = HostPlayDownRuntime::new(zero_cfg);
    let mut hp_z = 50.0;
    assert!(rt_zero.force_down(&mut hp_z).entered_ffyl);
    let ev_z = rt_zero.step(4.0);
    assert!(ev_z.bled_out);
    assert!(ev_z.respawn_handoff.is_some());
    assert_eq!(rt_zero.phase(), DownPhase::Alive);
    assert_eq!(rt_zero.respawn_count(), 1);
}

// ---------------------------------------------------------------------------------------------------------------
// Lane FFYL-1 unit tests: New-U fee, BL2 live timings, Give Up, post-process curves, camera overlay
// (AI-assisted (Antigravity / Gemini 4 Neon); synthetic values only)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn compute_new_u_fee_rounds_half_up_and_never_overflows() {
    assert_eq!(NEW_U_FEE_PERCENT, 7);
    assert_eq!(compute_new_u_fee(0), 0);
    assert_eq!(compute_new_u_fee(7), 0); // 7 * 7 = 49 -> rounds down
    assert_eq!(compute_new_u_fee(8), 1); // 8 * 7 = 56 -> rounds half-up to 1
    assert_eq!(compute_new_u_fee(100), 7);
    // Synthetic rule check values from COMBAT_DOWN_RESPAWN.md (0.07 rounded half-up).
    assert_eq!(compute_new_u_fee(3000), 210);
    assert_eq!(compute_new_u_fee(2410), 169);
    assert_eq!(compute_new_u_fee(1620), 113);
    assert_eq!(compute_new_u_fee(1507), 105);
    // Overflow safety at u32::MAX.
    let max_fee = compute_new_u_fee(u32::MAX);
    assert_eq!(max_fee, ((u64::from(u32::MAX) * 7 + 50) / 100) as u32);
    assert!(max_fee <= u32::MAX);
}

#[test]
fn bl2_live_timings_preset_preserves_default_and_runs_live_windows() {
    // Existing default preset stays untouched for backward compatibility.
    let def = HostPlayDownConfig::default();
    assert_eq!(def.base_ffyl_duration_sec, HOST_PLAY_BASE_FFYL_DURATION_SEC);
    assert_eq!(def.min_ffyl_duration_sec, HOST_PLAY_MIN_FFYL_DURATION_SEC);
    assert_eq!(def.ffyl_decay_per_down_sec, HOST_PLAY_FFYL_DECAY_PER_DOWN_SEC);
    assert_eq!(def.ffyl_decay_reset_sec, HOST_PLAY_FFYL_DECAY_RESET_SEC);
    assert_eq!(def.ffyl_grace_downs, 0);
    assert_eq!(def.bleed_out_anim_sec, HOST_PLAY_BLEED_OUT_ANIM_SEC);
    assert_eq!(def.second_wind_flash_sec, HOST_PLAY_SECOND_WIND_FLASH_SEC);

    // Live-measured preset from COMBAT_DOWN_RESPAWN.md (`12/12/8` live + `4/1` UNVERIFIED floor).
    let live = HostPlayDownConfig::bl2_live_timings();
    assert_eq!(live.base_ffyl_duration_sec, 12.0);
    assert_eq!(live.min_ffyl_duration_sec, 1.0);
    assert_eq!(live.ffyl_decay_per_down_sec, 4.0);
    assert_eq!(live.ffyl_decay_reset_sec, 30.0);
    assert_eq!(live.ffyl_grace_downs, 1);
    assert_eq!(live.bleed_out_anim_sec, HOST_PLAY_DEATH_CAM_SEC);
    assert!((HOST_PLAY_DEATH_CAM_SEC - 5.76).abs() < 1e-6);
    assert_eq!(live.respawn_hold_sec, RESPAWN_HOLD_DURATION as f32);

    let mut rt = HostPlayDownRuntime::new(live);
    let mut hp = 100.0;
    for expected in [12.0_f32, 12.0, 8.0, 4.0, 1.0, 1.0] {
        assert!(rt.force_down(&mut hp).entered_ffyl);
        assert!((rt.ffyl_total_sec() - expected).abs() < 1e-5);
        assert!((rt.ffyl_remaining_sec() - expected).abs() < 1e-5);
        assert!(rt.notify_enemy_killed().second_wind.is_some());
    }
    // 30s recovery window resets decay back to 12.0s.
    let _ = rt.step(30.0);
    assert!(rt.force_down(&mut hp).entered_ffyl);
    assert!((rt.ffyl_total_sec() - 12.0).abs() < 1e-5);

    // Bleed out into 5.76s death camera and 3.0s holding cell.
    assert!(rt.step(12.0).bled_out);
    assert_eq!(rt.phase(), DownPhase::BleedingOut);
    let _ = rt.step(5.70);
    assert_eq!(rt.phase(), DownPhase::BleedingOut);
    let _ = rt.step(0.07); // 0.01s overshoot carried into Respawning
    assert_eq!(rt.phase(), DownPhase::Respawning);
    let ev = rt.step(RESPAWN_HOLD_DURATION as f32); // 0.01s overshoot carried into respawn_flash_sec
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert!(ev.respawn_handoff.is_some());
    assert!((rt.respawn_flash_sec() - (HOST_PLAY_RESPAWN_FLASH_SEC - 0.01)).abs() < 1e-4);
}

#[test]
fn host_play_down_give_up_hold_release_trigger_and_sanitization() {
    let mut rt = HostPlayDownRuntime::new(HostPlayDownConfig::default());
    // Outside Downed, update_give_up is a no-op with 0 progress.
    assert_eq!(rt.give_up_progress(), 0.0);
    assert_eq!(rt.update_give_up(true, 1.0), HostPlayDownEvent::default());
    assert_eq!(rt.give_up_progress(), 0.0);

    let mut hp = 100.0;
    assert!(rt.force_down(&mut hp).entered_ffyl);

    // Non-finite and <= 0 dt are ignored.
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -0.5] {
        assert_eq!(rt.update_give_up(true, bad_dt), HostPlayDownEvent::default());
        assert_eq!(rt.give_up_progress(), 0.0);
    }

    // Hold halfway (0.75s of 1.5s) -> progress == 0.5, still Downed.
    assert_eq!(rt.update_give_up(true, 0.75), HostPlayDownEvent::default());
    assert_eq!(rt.phase(), DownPhase::Downed);
    assert!((rt.give_up_progress() - 0.5).abs() < 1e-5);

    // Release decays at 3.0 * dt (0.15s release drops hold by 0.45s -> 0.30s / 1.5s = 0.2).
    assert_eq!(rt.update_give_up(false, 0.15), HostPlayDownEvent::default());
    assert!((rt.give_up_progress() - 0.2).abs() < 1e-5);

    // Further release clamps cleanly to 0.0.
    assert_eq!(rt.update_give_up(false, 1.0), HostPlayDownEvent::default());
    assert_eq!(rt.give_up_progress(), 0.0);

    // Second Wind resets partial Give Up progress.
    let _ = rt.update_give_up(true, 0.9);
    assert!(rt.give_up_progress() > 0.5);
    assert!(rt.notify_enemy_killed().second_wind.is_some());
    assert_eq!(rt.give_up_progress(), 0.0);

    // Hold full HOST_PLAY_GIVE_UP_HOLD_SEC immediately transitions Downed -> BleedingOut.
    assert!(rt.force_down(&mut hp).entered_ffyl);
    let _ = rt.step(1.0);
    assert!((rt.phase_elapsed_sec() - 1.0).abs() < 1e-5);
    let ev = rt.update_give_up(true, HOST_PLAY_GIVE_UP_HOLD_SEC);
    assert!(ev.bled_out);
    assert_eq!(rt.phase(), DownPhase::BleedingOut);
    assert_eq!(rt.ffyl_remaining_sec(), 0.0);
    assert_eq!(rt.phase_elapsed_sec(), 0.0);
    assert_eq!(rt.give_up_progress(), 0.0);

    // Holding during BleedingOut / Respawning stays a no-op.
    assert_eq!(rt.update_give_up(true, 2.0), HostPlayDownEvent::default());
    assert_eq!(rt.give_up_progress(), 0.0);
}

#[test]
fn host_play_down_post_process_params_cover_every_phase_and_sanitize() {
    use crate::postprocess::DownPostProcessParams;

    let mut rt = HostPlayDownRuntime::new(HostPlayDownConfig::bl2_live_timings());

    // 1. Healthy Alive: neutral / inactive.
    let alive_pp = rt.down_post_process_params(1.0);
    assert_eq!(alive_pp, DownPostProcessParams::default());
    assert!(!alive_pp.is_active());
    assert_eq!(rt.phase_progress(), 0.0);

    // 2. Downed intro ramp (0.0s -> 0.175s -> 0.35s) and progressive FFYL worsening.
    let mut hp = 100.0;
    assert!(rt.force_down(&mut hp).entered_ffyl);
    let t0 = rt.down_post_process_params(0.0);
    assert_eq!(t0.desaturation, 0.0);
    assert_eq!(t0.world_gain, 1.0);

    let _ = rt.step(0.175);
    let mid_intro = rt.down_post_process_params(0.175);
    assert!(mid_intro.is_active());
    assert!(mid_intro.desaturation > 0.25 && mid_intro.desaturation < 0.5);

    let _ = rt.step(0.175); // total elapsed = 0.35s (intro complete)
    let early_ffyl = rt.down_post_process_params(0.35);
    assert!(early_ffyl.desaturation >= 0.65 && early_ffyl.desaturation < 0.72);
    assert!(early_ffyl.tunnel_vignette >= 0.38 && early_ffyl.tunnel_vignette < 0.45);
    assert!(early_ffyl.world_gain <= 0.86 && early_ffyl.world_gain > 0.80);
    assert!(early_ffyl.blur_strength >= 0.08 && early_ffyl.blur_strength < 0.12);
    assert_eq!(early_ffyl.edge_tint_rgb, [0.55, 0.04, 0.04]);

    // Advance deep into FFYL (remaining < 0.20): desat, tunnel, blur rise; gain drops; heartbeat intensifies.
    let _ = rt.step(9.65); // 10.0s elapsed of 12.0s (remaining ~ 0.167)
    let late_ffyl = rt.down_post_process_params(10.0);
    assert!(late_ffyl.desaturation > early_ffyl.desaturation + 0.2);
    assert!(late_ffyl.tunnel_vignette > early_ffyl.tunnel_vignette + 0.4);
    assert!(late_ffyl.world_gain < early_ffyl.world_gain - 0.4);
    assert!(late_ffyl.blur_strength > early_ffyl.blur_strength + 0.15);

    // Holding Give Up further darkens world_gain and adds black flash fade.
    let _ = rt.update_give_up(true, 0.75);
    let giving_up = rt.down_post_process_params(10.0);
    assert!(giving_up.world_gain < late_ffyl.world_gain);
    assert!(giving_up.tunnel_vignette >= late_ffyl.tunnel_vignette);
    assert!(giving_up.flash_alpha > 0.2);
    assert_eq!(giving_up.flash_rgb, [0.0, 0.0, 0.0]);

    // 3. Second Wind pulse while Alive: crisp cyan-white flash in first 0.6s, then neutral.
    assert!(rt.notify_enemy_killed().second_wind.is_some());
    let sw0 = rt.down_post_process_params(10.0);
    assert!(sw0.is_active());
    assert!(sw0.flash_alpha > 0.4);
    assert!(sw0.flash_rgb[2] >= sw0.flash_rgb[0]); // cyan-white
    let _ = rt.step(0.3);
    let sw_mid = rt.down_post_process_params(10.3);
    assert!(sw_mid.is_active());
    assert!(sw_mid.flash_alpha < sw0.flash_alpha);
    let _ = rt.step(0.35); // elapsed 0.65s > 0.6s screen flash window, banner timer still > 0
    assert!(rt.second_wind_flash_sec() > 0.0);
    let sw_done = rt.down_post_process_params(10.65);
    assert_eq!(sw_done, DownPostProcessParams::default());

    // 4. BleedingOut death cam: full greyscale, progressive tunnel 0.50 -> 0.94, readable gain
    //    0.56 -> 0.22 over first 70%, then fade to black over final 30%.
    let _ = rt.step(35.0); // reset decay
    assert!(rt.force_down(&mut hp).entered_ffyl);
    assert!(rt.step(12.0).bled_out);
    assert_eq!(rt.phase(), DownPhase::BleedingOut);
    let bleed_start = rt.down_post_process_params(0.0);
    assert_eq!(bleed_start.desaturation, 1.0);
    assert!((bleed_start.tunnel_vignette - 0.50).abs() < 1e-5);
    assert!((bleed_start.world_gain - 0.56).abs() < 1e-5);
    assert_eq!(bleed_start.flash_alpha, 0.0);

    // At 50% of BleedingOut: 3rd-person death camera remains clearly readable, black fade not started yet.
    let _ = rt.step(HOST_PLAY_DEATH_CAM_SEC * 0.50);
    let bleed_mid = rt.down_post_process_params(1.0);
    assert!(bleed_mid.world_gain < bleed_start.world_gain && bleed_mid.world_gain > 0.22);
    assert!(bleed_mid.tunnel_vignette > bleed_start.tunnel_vignette);
    assert_eq!(bleed_mid.flash_alpha, 0.0);

    // At 90% of BleedingOut (inside last 30%): deep fade-to-black active.
    let _ = rt.step(HOST_PLAY_DEATH_CAM_SEC * 0.40);
    let bleed_end = rt.down_post_process_params(2.0);
    assert!(bleed_end.world_gain < 0.08);
    assert!(bleed_end.flash_alpha > 0.6 && bleed_end.flash_alpha <= 0.94);

    // 5. Respawning New-U wormhole tunnel: smooth ramp in to full 1.0 replacement, monotonic
    //    tunnel time, and smooth exit bloom over the final 0.22 s.
    let _ = rt.step(HOST_PLAY_DEATH_CAM_SEC * 0.10 + 0.01);
    assert_eq!(rt.phase(), DownPhase::Respawning);
    assert_eq!(rt.respawn_stage(), RespawnStage::Tunnel);
    let rez_start = rt.down_post_process_params(0.0);
    assert!(rez_start.new_u_tunnel_alpha < 0.25);
    assert_eq!(rez_start.rerez_flash_alpha, 0.0);

    let _ = rt.step(1.2); // middle of 3.0s holding cell
    let rez_mid = rt.down_post_process_params(12.5);
    assert!(
        rez_mid.new_u_tunnel_alpha >= 0.99,
        "mid-tunnel must reach full wormhole replacement, got {}",
        rez_mid.new_u_tunnel_alpha
    );
    assert!((rez_mid.new_u_tunnel_time - 12.5).abs() < 1e-5);
    assert_eq!(rez_mid.rerez_flash_alpha, 0.0);

    let _ = rt.step(1.65); // ~2.86s into 3.0s (inside final 0.22s exit ramp)
    let rez_late = rt.down_post_process_params(14.15);
    assert!(rez_late.new_u_tunnel_alpha < 0.99);
    assert!(rez_late.rerez_flash_alpha > 0.05 && rez_late.rerez_flash_alpha <= 0.55);

    // 6. Alive right after Respawn enters ReMaterializing: tunnel off, crisp full-color rotunda,
    //    localized electric-blue digistruct aura (`rerez_flash_alpha`) active across materialization
    //    (~0.82 -> ~0.23) and clearing cleanly once ReMaterializing finishes.
    let rez_ev = rt.step(0.16);
    assert!(rez_ev.respawn_handoff.is_some());
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert!(matches!(rt.respawn_stage(), RespawnStage::ReMaterializing { .. }));
    let post_rez_0 = rt.down_post_process_params(15.0);
    assert!(post_rez_0.is_active());
    assert_eq!(post_rez_0.new_u_tunnel_alpha, 0.0);
    assert_eq!(post_rez_0.desaturation, 0.0);
    assert_eq!(post_rez_0.world_gain, 1.0);
    assert!(post_rez_0.rerez_flash_alpha > 0.70 && post_rez_0.rerez_flash_alpha <= 0.85);

    let _ = rt.step(HOST_PLAY_REREZ_DURATION_SEC * 0.5);
    let post_rez_mid = rt.down_post_process_params(16.75);
    assert!(post_rez_mid.is_active());
    assert!(post_rez_mid.rerez_flash_alpha < post_rez_0.rerez_flash_alpha);
    assert!(post_rez_mid.rerez_flash_alpha > 0.20);

    let _ = rt.step(HOST_PLAY_REREZ_DURATION_SEC);
    let post_rez_clear = rt.down_post_process_params(20.25);
    assert_eq!(post_rez_clear, DownPostProcessParams::default());

    // 7. Large single-tick overshoot across Respawning -> ReMaterializing -> PostArrivalCostNotice -> None
    //    decays respawn_flash_sec cleanly back to 0.0 and clears post-process to default.
    assert!(rt.force_down(&mut hp).entered_ffyl);
    let big_ev = rt.step(100.0);
    assert!(big_ev.respawn_handoff.is_some());
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert_eq!(rt.respawn_stage(), RespawnStage::None);
    assert_eq!(rt.respawn_flash_sec(), 0.0);
    assert_eq!(rt.down_post_process_params(120.0), DownPostProcessParams::default());

    // 8. Monotonic heartbeat phase stays independent of large session sim_time_sec (no FM strobing)
    //    and non-finite sim_time_sec stays completely finite and clamped.
    assert!(rt.force_down(&mut hp).entered_ffyl);
    let _ = rt.step(9.5); // deep inside urgency window (< 0.35 remaining)
    let hb_t0 = rt.down_post_process_params(0.0);
    let hb_t300 = rt.down_post_process_params(300.0);
    assert!((hb_t0.edge_tint_strength - hb_t300.edge_tint_strength).abs() < 1e-6);
    let nan_pp = rt.down_post_process_params(f32::NAN);
    assert!(nan_pp.desaturation.is_finite() && (0.0..=1.0).contains(&nan_pp.desaturation));
    assert!(nan_pp.edge_tint_strength.is_finite() && (0.0..=1.0).contains(&nan_pp.edge_tint_strength));
}

#[test]
fn host_play_down_camera_overlay_tracks_drop_roll_and_death_cam_pullback() {
    let mut cfg = HostPlayDownConfig::bl2_live_timings();
    // Use a short 1.0s FFYL duration to verify knock-down 0..0.35s drop works cleanly even on short downs.
    cfg.base_ffyl_duration_sec = 1.0;
    let mut rt = HostPlayDownRuntime::new(cfg);

    // Alive: standing eye height, all offsets zero.
    let alive = rt.camera_overlay(0.0);
    assert_eq!(alive.eye_height_uu, STANDING_EYE_HEIGHT);
    assert_eq!(alive.roll_radians, 0.0);
    assert_eq!(alive.pull_back_uu, 0.0);
    assert_eq!(alive.pull_up_uu, 0.0);
    assert_eq!(alive.orbit_yaw_radians, 0.0);

    // Downed at t=0: starts smoothly at standing eye height with zero roll snap.
    let mut hp = 100.0;
    assert!(rt.force_down(&mut hp).entered_ffyl);
    let down0 = rt.camera_overlay(0.0);
    assert!((down0.eye_height_uu - STANDING_EYE_HEIGHT).abs() < 1e-6);
    assert_eq!(down0.roll_radians, 0.0);
    assert_eq!(down0.pull_back_uu, 0.0);

    // Downed mid-drop (0.175s): smoothly between standing and FFYL height.
    let _ = rt.step(0.175);
    let down_mid = rt.camera_overlay(0.175);
    assert!(down_mid.eye_height_uu < STANDING_EYE_HEIGHT && down_mid.eye_height_uu > FFYL_EYE_HEIGHT);
    assert!(down_mid.roll_radians > 0.0);
    assert_eq!(down_mid.pull_back_uu, 0.0);
    assert_eq!(down_mid.pull_up_uu, 0.0);
    assert_eq!(down_mid.orbit_yaw_radians, 0.0);

    // Downed settled (>= 0.35s): at FFYL eye height with subtle Dutch roll (~0.065 rad) + breathing sway.
    let _ = rt.step(0.20); // elapsed = 0.375s
    let down_settled_a = rt.camera_overlay(0.0);
    let down_settled_b = rt.camera_overlay(0.55);
    assert!((down_settled_a.eye_height_uu - FFYL_EYE_HEIGHT).abs() < 1e-6);
    assert!((down_settled_a.roll_radians - 0.065).abs() < 1e-5);
    assert!((down_settled_b.roll_radians - down_settled_a.roll_radians).abs() > 1e-3);
    assert_eq!(down_settled_a.pull_back_uu, 0.0);

    // BleedingOut: stays at FFYL eye height, roll fades toward 0, 3rd-person pull-back eases 0 -> (210, 145, 0.45).
    assert!(rt.step(0.70).bled_out); // enters BleedingOut with 0.075s overshoot
    assert_eq!(rt.phase(), DownPhase::BleedingOut);
    let bleed_early = rt.camera_overlay(1.0);
    assert_eq!(bleed_early.eye_height_uu, FFYL_EYE_HEIGHT);
    assert!(bleed_early.roll_radians > 0.05 && bleed_early.roll_radians <= 0.065);
    assert!(bleed_early.pull_back_uu >= 0.0 && bleed_early.pull_back_uu < 20.0);

    let _ = rt.step(HOST_PLAY_DEATH_CAM_SEC * 0.50);
    let bleed_mid = rt.camera_overlay(4.0);
    assert_eq!(bleed_mid.eye_height_uu, FFYL_EYE_HEIGHT);
    assert!(bleed_mid.roll_radians < bleed_early.roll_radians);
    assert!(bleed_mid.pull_back_uu > 80.0 && bleed_mid.pull_back_uu < 160.0);
    assert!(bleed_mid.pull_up_uu > 55.0 && bleed_mid.pull_up_uu < 110.0);
    assert!(bleed_mid.orbit_yaw_radians > 0.15 && bleed_mid.orbit_yaw_radians < 0.35);

    let _ = rt.step(HOST_PLAY_DEATH_CAM_SEC * 0.48); // near end (~99%)
    let bleed_late = rt.camera_overlay(6.0);
    assert!(bleed_late.roll_radians < 0.005);
    assert!(bleed_late.pull_back_uu > 205.0 && bleed_late.pull_back_uu <= 210.0);
    assert!(bleed_late.pull_up_uu > 140.0 && bleed_late.pull_up_uu <= 145.0);
    assert!(bleed_late.orbit_yaw_radians > 0.43 && bleed_late.orbit_yaw_radians <= 0.45);

    // Respawning: back to standing eye height, zeros for roll/pull/orbit.
    let _ = rt.step(HOST_PLAY_DEATH_CAM_SEC * 0.10);
    assert_eq!(rt.phase(), DownPhase::Respawning);
    let rez = rt.camera_overlay(7.0);
    assert_eq!(rez.eye_height_uu, STANDING_EYE_HEIGHT);
    assert_eq!(rez.roll_radians, 0.0);
    assert_eq!(rez.pull_back_uu, 0.0);
    assert_eq!(rez.pull_up_uu, 0.0);
    assert_eq!(rez.orbit_yaw_radians, 0.0);

    // Non-finite sim_time_sec stays finite.
    let nan_cam = rt.camera_overlay(f32::NAN);
    assert!(nan_cam.eye_height_uu.is_finite() && nan_cam.roll_radians.is_finite());
}

// ---------------------------------------------------------------------------------------------------------------
// Lane P2-NEWU-RESPAWN-TUNNEL-AND-REREZ unit tests (AI-assisted (Antigravity / Gemini 4 Neon); synthetic only)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn respawn_stage_timeline_rerez_progress_zoom_blend_and_cost_notice() {
    let mut cfg = HostPlayDownConfig::bl2_live_timings();
    cfg.rerez_duration_sec = 4.0;
    let mut rt = HostPlayDownRuntime::new(cfg);
    rt.set_respawn_cash_before_fee(1000);

    assert_eq!(rt.respawn_stage(), RespawnStage::None);
    assert_eq!(rt.rerez_progress(), 0.0);
    assert_eq!(rt.take_respawn_cost_notice(), None);

    // Go down -> bleed out -> enter 3.0 s Tunnel.
    let mut hp = 100.0;
    assert!(rt.force_down(&mut hp).entered_ffyl);
    assert!(rt.step(12.0).bled_out);
    assert_eq!(rt.respawn_stage(), RespawnStage::None);
    let _ = rt.step(HOST_PLAY_DEATH_CAM_SEC);
    assert_eq!(rt.phase(), DownPhase::Respawning);
    assert_eq!(rt.respawn_stage(), RespawnStage::Tunnel);
    assert_eq!(rt.rerez_progress(), 0.0);

    // Finish 3.0 s Tunnel -> enters ReMaterializing at progress = 0.0, camera_zoom_blend = 0.0.
    let ev = rt.step(RESPAWN_HOLD_DURATION as f32);
    assert!(ev.respawn_handoff.is_some());
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert_eq!(
        rt.respawn_stage(),
        RespawnStage::ReMaterializing {
            progress: 0.0,
            camera_zoom_blend: 0.0,
        }
    );
    assert_eq!(rt.rerez_progress(), 0.0);
    assert_eq!(rt.take_respawn_cost_notice(), None);

    // Advance halfway (2.0 s of 4.0 s): progress == 0.5, zoom not started yet (final 0.5 s).
    let _ = rt.step(2.0);
    assert_eq!(
        rt.respawn_stage(),
        RespawnStage::ReMaterializing {
            progress: 0.5,
            camera_zoom_blend: 0.0,
        }
    );
    assert!((rt.rerez_progress() - 0.5).abs() < 1e-5);

    // Advance into final 0.5 s zoom window (3.75 s of 4.0 s -> halfway through 0.5 s zoom).
    let _ = rt.step(1.75);
    match rt.respawn_stage() {
        RespawnStage::ReMaterializing {
            progress,
            camera_zoom_blend,
        } => {
            assert!((progress - 0.9375).abs() < 1e-4);
            assert!((camera_zoom_blend - 0.5).abs() < 1e-4);
        }
        other => panic!("expected ReMaterializing in zoom window, got {other:?}"),
    }

    // Complete ReMaterializing (final 0.25 s) -> PostArrivalCostNotice (7.0 s) + one-shot notice!
    let _ = rt.step(0.25);
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert_eq!(rt.respawn_stage(), RespawnStage::PostArrivalCostNotice);
    assert_eq!(rt.rerez_progress(), 0.0);

    let notice = rt.take_respawn_cost_notice().expect("expected one-shot RespawnCostNotice");
    assert_eq!(notice.fee, 70);
    assert_eq!(notice.remaining_cash, 930);
    assert_eq!(notice.title, "Reconstruction");
    assert!(notice.body.contains("$70"), "body={:?}", notice.body);
    assert!((notice.duration_sec - HOST_PLAY_COST_NOTICE_DURATION_SEC).abs() < 1e-5);
    // Second call returns None (one-shot).
    assert_eq!(rt.take_respawn_cost_notice(), None);

    // Stays in PostArrivalCostNotice for 7.0 s, then clears to None.
    let _ = rt.step(6.5);
    assert_eq!(rt.respawn_stage(), RespawnStage::PostArrivalCostNotice);
    let _ = rt.step(0.6);
    assert_eq!(rt.respawn_stage(), RespawnStage::None);

    // Zero cash emits fee-waived notice cleanly.
    rt.set_respawn_cash_before_fee(0);
    rt.force_rerez_stage();
    assert!(matches!(rt.respawn_stage(), RespawnStage::ReMaterializing { .. }));
    let _ = rt.step(4.0);
    let waived = rt.take_respawn_cost_notice().expect("expected fee-waived notice");
    assert_eq!(waived.fee, 0);
    assert_eq!(waived.remaining_cash, 0);
    assert!(waived.body.contains("waived"), "waived body={:?}", waived.body);
}

#[test]
fn rerez_camera_pose_frames_station_and_zooms_smoothly_to_eye_with_finite_bounds() {
    let mut cfg = HostPlayDownConfig::bl2_live_timings();
    cfg.rerez_duration_sec = 3.5;
    let mut rt = HostPlayDownRuntime::new(cfg);

    let station = [1000.0_f32, 200.0, 100.0];
    let exit = [1120.0_f32, 200.0, 100.0]; // +X outward from station
    let exit_yaw = 0.0_f32;
    let eye = [1120.0_f32, 200.0, 170.0];

    // Outside ReMaterializing, returns None.
    assert_eq!(rt.rerez_camera_pose(station, exit, exit_yaw, eye), None);

    // Enter ReMaterializing via force_rerez_stage().
    rt.force_rerez_stage();
    let (cam0, yaw0, pitch0) = rt
        .rerez_camera_pose(station, exit, exit_yaw, eye)
        .expect("expected 3rd-person pose at start of ReMaterializing");
    assert!(cam0.iter().all(|v| v.is_finite()) && yaw0.is_finite() && pitch0.is_finite());
    // Camera is out in front of Maya (+X > exit.x) looking back toward Maya/station (|yaw0| near PI).
    assert!(cam0[0] > exit[0] + 150.0, "expected camera in front of exit, got {cam0:?}");
    assert!(yaw0.abs() > 2.5, "expected camera yaw looking back toward Maya/station, got {yaw0}");
    assert!(pitch0 < 0.0 && pitch0 > -1.2, "expected slight downward pitch onto Maya, got {pitch0}");

    // Advance to 99% through ReMaterializing (inside final 0.5 s zoom-in): approaches eye & exit_yaw.
    let _ = rt.step(3.49);
    let (cam_end, yaw_end, pitch_end) = rt
        .rerez_camera_pose(station, exit, exit_yaw, eye)
        .expect("expected zoomed-in pose near end of ReMaterializing");
    let dx = f64::from(cam_end[0] - eye[0]);
    let dy = f64::from(cam_end[1] - eye[1]);
    let dz = f64::from(cam_end[2] - eye[2]);
    let dist_to_eye = ow_core::num::sqrt_f64(dx * dx + dy * dy + dz * dz);
    assert!(dist_to_eye < 5.0, "expected camera zoomed close to eye, dist={dist_to_eye}");
    assert!(yaw_end.abs() < 0.15, "expected yaw blended toward exit_yaw=0, got {yaw_end}");
    assert!(pitch_end.abs() < 0.10, "expected pitch blended toward 0, got {pitch_end}");

    // Coincident station and exit falls back to exit_yaw cleanly without NaN.
    let (cam_same, yaw_same, pitch_same) = rt
        .rerez_camera_pose(exit, exit, 1.0, eye)
        .expect("coincident station/exit must fall back cleanly");
    assert!(cam_same.iter().all(|v| v.is_finite()) && yaw_same.is_finite() && pitch_same.is_finite());

    // Non-finite inputs return None cleanly.
    assert_eq!(rt.rerez_camera_pose([f32::NAN, 0.0, 0.0], exit, exit_yaw, eye), None);
    assert_eq!(rt.rerez_camera_pose(station, exit, f32::INFINITY, eye), None);
    assert_eq!(rt.rerez_camera_pose(station, exit, exit_yaw, [0.0, f32::NEG_INFINITY, 0.0]), None);
}

#[test]
fn compute_respawn_ammo_refill_matches_bl2_single_precision_32_percent_rule() {
    // Exact multiples of 25 verify single-precision script arithmetic (COMBAT_DOWN_RESPAWN.md).
    assert_eq!(HostPlayDownRuntime::compute_respawn_ammo_refill(0, 25), 8);
    assert_eq!(HostPlayDownRuntime::compute_respawn_ammo_refill(0, 50), 16);
    assert_eq!(HostPlayDownRuntime::compute_respawn_ammo_refill(0, 100), 32);
    assert_eq!(compute_respawn_ammo_refill(10, 200), 74); // 10 + 64
    // Non-multiples truncate toward zero.
    assert_eq!(compute_respawn_ammo_refill(0, 80), 25); // 0.32 * 80 = 25.6 -> 25
    assert_eq!(compute_respawn_ammo_refill(10, 72), 33); // 10 + 23.04 = 33.04 -> 33
    // Capped at max.
    assert_eq!(compute_respawn_ammo_refill(180, 200), 200);
    // Never lowers a pool already at or above max, and handles non-positive inputs safely.
    assert_eq!(compute_respawn_ammo_refill(200, 200), 200);
    assert_eq!(compute_respawn_ammo_refill(240, 200), 240);
    assert_eq!(compute_respawn_ammo_refill(-5, 100), 32);
    assert_eq!(compute_respawn_ammo_refill(15, 0), 15);
    assert_eq!(compute_respawn_ammo_refill(15, -10), 15);
}

#[test]
fn load_respawn_localization_reads_synthetic_utf8_and_utf16_ini_with_clean_fallback() {
    // 1. Absent directory returns clean-room neutral fallback.
    let missing_dir = scratch_dir("loc-missing");
    let fb = HostPlayDownRuntime::load_respawn_localization(&missing_dir);
    assert!(!fb.from_game_install);
    assert_eq!(fb.title, "Reconstruction");
    assert!(fb.format_body(123).contains("$123"));
    assert!(fb.format_body(0).contains("waived"));
    let _ = std::fs::remove_dir_all(&missing_dir);

    // 2. Synthetic UTF-8 WillowGame.int with invented strings (AGENTS.md rule 9).
    let utf8_dir = scratch_dir("loc-utf8");
    let int_dir = utf8_dir.join("WillowGame").join("Localization").join("INT");
    std::fs::create_dir_all(&int_dir).unwrap();
    std::fs::write(
        int_dir.join("WillowGame.int"),
        "[OtherSection]\nRespawnDialogTitleString=Wrong\n\n[WillowHUD]\n\
         RespawnDialogTitleString=\"Synth Rebuilder\"\n\
         RespawnDialogString=\"Synth charge of %c applied.\"\n\
         RespawnDialogFeeWaivedString=\"Synth fee waived today.\"\n",
    )
    .unwrap();
    let loaded_utf8 = load_respawn_localization(&utf8_dir);
    assert!(loaded_utf8.from_game_install);
    assert_eq!(loaded_utf8.title, "Synth Rebuilder");
    assert_eq!(loaded_utf8.format_body(42), "Synth charge of $42 applied.");
    assert_eq!(loaded_utf8.format_body(0), "Synth fee waived today.");
    let _ = std::fs::remove_dir_all(&utf8_dir);

    // 3. Synthetic UTF-16 LE BOM WillowGame.int (the real BL2 encoding) with invented strings.
    let utf16_dir = scratch_dir("loc-utf16");
    let int_dir16 = utf16_dir.join("WillowGame").join("Localization").join("INT");
    std::fs::create_dir_all(&int_dir16).unwrap();
    let body_text = "[WillowHUD]\r\n\
        RespawnDialogTitleString=Synth U16 Header\r\n\
        RespawnDialogString=\"Fee: $%c\\n\\nU16 debit complete.\"\r\n\
        RespawnDialogFeeWaivedString=\"U16 no charge.\\nWelcome back.\"\r\n";
    let mut bytes = vec![0xFFu8, 0xFEu8];
    for u in body_text.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    std::fs::write(int_dir16.join("WillowGame.int"), &bytes).unwrap();
    let loaded_u16 = load_respawn_localization(&utf16_dir);
    assert!(loaded_u16.from_game_install);
    assert_eq!(loaded_u16.title, "Synth U16 Header");
    assert_eq!(loaded_u16.format_body(88), "Fee: $88\n\nU16 debit complete.");
    assert_eq!(loaded_u16.format_body(0), "U16 no charge.\nWelcome back.");
    let _ = std::fs::remove_dir_all(&utf16_dir);
}

// ---------------------------------------------------------------------------------------------------------------
// Lane Q3-FAST-WARP-RESPAWN-MODE unit tests (AI-assisted (Antigravity / Gemini 4 Neon); synthetic only)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn fast_warp_mode_completes_full_respawn_under_2_5s_with_tunnel_rerez_and_fee_notice() {
    // Default mode stays ClassicBl2; travel tunnel durations match each mode.
    assert_eq!(RespawnSpeedMode::default(), RespawnSpeedMode::ClassicBl2);
    assert!((RespawnSpeedMode::ClassicBl2.travel_tunnel_duration_sec() - CLASSIC_TRAVEL_TUNNEL_SEC).abs() < 1e-6);
    assert!((RespawnSpeedMode::FastWarp.travel_tunnel_duration_sec() - FAST_WARP_TRAVEL_TUNNEL_SEC).abs() < 1e-6);
    assert_eq!(
        HostPlayDownConfig::for_speed_mode(RespawnSpeedMode::ClassicBl2),
        HostPlayDownConfig::bl2_live_timings()
    );
    assert_eq!(
        HostPlayDownConfig::for_speed_mode(RespawnSpeedMode::FastWarp),
        HostPlayDownConfig::fast_warp()
    );

    // FastWarp config preserves BL2's 12/12/8 FFYL curve & 1.0/1.0 respawn restore fractions
    // while substituting snappy UNVERIFIED custom cinematic durations totaling 2.40 s.
    let fw = HostPlayDownConfig::fast_warp();
    let live = HostPlayDownConfig::bl2_live_timings();
    assert_eq!(fw.base_ffyl_duration_sec, live.base_ffyl_duration_sec);
    assert_eq!(fw.min_ffyl_duration_sec, live.min_ffyl_duration_sec);
    assert_eq!(fw.ffyl_decay_per_down_sec, live.ffyl_decay_per_down_sec);
    assert_eq!(fw.ffyl_decay_reset_sec, live.ffyl_decay_reset_sec);
    assert_eq!(fw.ffyl_grace_downs, live.ffyl_grace_downs);
    assert_eq!(fw.down_config.respawn_health_fraction, RESPAWN_HEALTH_FRACTION);
    assert_eq!(fw.down_config.respawn_shield_fraction, RESPAWN_SHIELD_FRACTION);
    assert!((fw.bleed_out_anim_sec - FAST_WARP_DEATH_CAM_SEC).abs() < 1e-6);
    assert!((fw.respawn_hold_sec - FAST_WARP_TUNNEL_SEC).abs() < 1e-6);
    assert!((fw.rerez_duration_sec - FAST_WARP_REREZ_SEC).abs() < 1e-6);
    let total_cinematic = fw.bleed_out_anim_sec + fw.respawn_hold_sec + fw.rerez_duration_sec;
    assert!((total_cinematic - 2.40).abs() < 1e-5 && total_cinematic <= 2.5);

    let mut rt = HostPlayDownRuntime::new(fw);
    assert_eq!(rt.speed_mode(), RespawnSpeedMode::FastWarp);
    rt.set_respawn_station([500.0, -300.0, 120.0], Rotator::new(0, 8192, 0));
    rt.set_respawn_cash_before_fee(2000);

    // 1. Downed -> bleed out across 12.0 s FFYL timer.
    let mut hp = 100.0;
    assert!(rt.force_down(&mut hp).entered_ffyl);
    assert_eq!(rt.phase(), DownPhase::Downed);
    assert!(rt.step(12.0).bled_out);
    assert_eq!(rt.phase(), DownPhase::BleedingOut);

    let mut elapsed_after_bleedout = 0.0_f32;

    // 2. Death camera (0.85 s) -> Tunnel.
    let _ = rt.step(0.45);
    elapsed_after_bleedout += 0.45;
    assert_eq!(rt.phase(), DownPhase::BleedingOut);
    let _ = rt.step(0.405);
    elapsed_after_bleedout += 0.405;
    assert_eq!(rt.phase(), DownPhase::Respawning);
    assert_eq!(rt.respawn_stage(), RespawnStage::Tunnel);

    // 3. Mid-Tunnel (~0.325 s of 0.65 s): new_u_tunnel_alpha > 0.5 and 2.2x visual warp speed.
    let _ = rt.step(0.32);
    elapsed_after_bleedout += 0.32;
    assert_eq!(rt.phase(), DownPhase::Respawning);
    assert_eq!(rt.respawn_stage(), RespawnStage::Tunnel);
    let tunnel_pp = rt.down_post_process_params(10.0);
    assert!(
        tunnel_pp.new_u_tunnel_alpha > 0.5,
        "expected FastWarp mid-tunnel alpha > 0.5, got {}",
        tunnel_pp.new_u_tunnel_alpha
    );
    assert!(
        (tunnel_pp.new_u_tunnel_time - 10.0 * FAST_WARP_TUNNEL_VISUAL_SPEED).abs() < 1e-4,
        "expected 2.2x FastWarp tunnel visual speed, got {}",
        tunnel_pp.new_u_tunnel_time
    );

    // 4. Finish Tunnel (remaining ~0.325 s) -> Alive(ReMaterializing) with valid 3rd-person camera pose.
    let arrival = rt.step(0.33);
    elapsed_after_bleedout += 0.33;
    assert!(arrival.respawn_handoff.is_some());
    assert_eq!(
        arrival.respawn_restore_fractions,
        Some((RESPAWN_HEALTH_FRACTION, RESPAWN_SHIELD_FRACTION))
    );
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert!(matches!(rt.respawn_stage(), RespawnStage::ReMaterializing { .. }));

    let station = [500.0_f32, -300.0, 120.0];
    let exit = [620.0_f32, -300.0, 120.0];
    let eye = [620.0_f32, -300.0, 190.0];
    let (cam, yaw, pitch) = rt
        .rerez_camera_pose(station, exit, 0.0, eye)
        .expect("expected valid rerez_camera_pose during FastWarp ReMaterializing");
    assert!(cam.iter().all(|v| v.is_finite()) && yaw.is_finite() && pitch.is_finite());

    // 5. Finish ReMaterializing (0.90 s) -> PostArrivalCostNotice with exact 7% fee ($140 of $2000).
    let _ = rt.step(0.90);
    elapsed_after_bleedout += 0.90;
    assert!(
        elapsed_after_bleedout <= 2.5,
        "FastWarp death-to-control must finish in <= 2.5 s, took {elapsed_after_bleedout}"
    );
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert_eq!(rt.respawn_stage(), RespawnStage::PostArrivalCostNotice);
    assert_eq!(rt.respawn_count(), 1);

    let notice = rt.take_respawn_cost_notice().expect("expected 7% RespawnCostNotice");
    assert_eq!(notice.fee, 140);
    assert_eq!(notice.remaining_cash, 1860);
    assert_eq!(notice.title, "Reconstruction");
    assert!(notice.body.contains("$140"), "body={:?}", notice.body);
}

#[test]
fn fast_warp_set_and_toggle_speed_mode_preserves_session_state() {
    let mut rt = HostPlayDownRuntime::new(HostPlayDownConfig::bl2_live_timings());
    assert_eq!(rt.speed_mode(), RespawnSpeedMode::ClassicBl2);

    let custom_loc = [910.0_f64, -420.0, 215.0];
    let custom_rot = Rotator::new(0, 12288, 0);
    rt.set_respawn_station(custom_loc, custom_rot);
    rt.set_respawn_cash_before_fee(1500);
    rt.set_respawn_localization(RespawnDialogStrings {
        title: "Synth Station".to_string(),
        fee_body_template: "Synth fee %c deducted.".to_string(),
        fee_waived_body: "Synth fee waived.".to_string(),
        from_game_install: true,
    });

    // Complete one ClassicBl2 respawn so respawn_count == 1.
    let mut hp = 100.0;
    assert!(rt.force_down(&mut hp).entered_ffyl);
    let _ = rt.step(12.0 + HOST_PLAY_DEATH_CAM_SEC + RESPAWN_HOLD_DURATION as f32 + HOST_PLAY_REREZ_DURATION_SEC);
    assert_eq!(rt.respawn_count(), 1);
    let first_notice = rt.take_respawn_cost_notice().expect("first notice");
    assert_eq!(first_notice.title, "Synth Station");
    assert_eq!(first_notice.fee, 105);

    // Live switch to FastWarp via toggle_speed_mode: must preserve count, strings, station, and cash.
    assert_eq!(rt.toggle_speed_mode(), RespawnSpeedMode::FastWarp);
    assert_eq!(rt.speed_mode(), RespawnSpeedMode::FastWarp);
    assert_eq!(rt.respawn_count(), 1);
    assert!((rt.rerez_duration_sec() - FAST_WARP_REREZ_SEC).abs() < 1e-6);

    // Run a FastWarp respawn and confirm preserved station, cash, and localization all fire cleanly.
    let _ = rt.step(10.0); // finish prior cost notice
    assert!(rt.force_down(&mut hp).entered_ffyl);
    assert!(rt.step(12.0).bled_out);
    let _ = rt.step(FAST_WARP_DEATH_CAM_SEC);
    assert_eq!(rt.phase(), DownPhase::Respawning);
    let handoff = rt
        .step(FAST_WARP_TUNNEL_SEC)
        .respawn_handoff
        .expect("FastWarp handoff");
    assert_eq!(handoff.location, [910.0, -420.0, 215.0]);
    assert_eq!(handoff.rotation, custom_rot);
    assert_eq!(rt.respawn_count(), 2);

    let _ = rt.step(FAST_WARP_REREZ_SEC);
    let second_notice = rt
        .take_respawn_cost_notice()
        .expect("preserved strings & cash must emit notice");
    assert_eq!(second_notice.title, "Synth Station");
    assert_eq!(second_notice.body, "Synth fee $105 deducted.");
    assert_eq!(second_notice.fee, 105);
    assert_eq!(second_notice.remaining_cash, 1395);

    // Switch back to ClassicBl2 via set_speed_mode: restores authentic durations without wiping state.
    rt.set_speed_mode(RespawnSpeedMode::ClassicBl2);
    assert_eq!(rt.speed_mode(), RespawnSpeedMode::ClassicBl2);
    assert_eq!(rt.respawn_count(), 2);
    assert!((rt.rerez_duration_sec() - HOST_PLAY_REREZ_DURATION_SEC).abs() < 1e-6);

    // ClassicBl2 tunnel uses 1.0x visual time scale again.
    let _ = rt.step(10.0);
    assert!(rt.force_down(&mut hp).entered_ffyl);
    assert!(rt.step(12.0).bled_out);
    let _ = rt.step(HOST_PLAY_DEATH_CAM_SEC);
    assert_eq!(rt.phase(), DownPhase::Respawning);
    let _ = rt.step(1.0);
    let classic_pp = rt.down_post_process_params(10.0);
    assert!((classic_pp.new_u_tunnel_time - 10.0).abs() < 1e-5);
}

#[test]
fn fast_warp_rerez_zoom_blend_holds_first_half_and_reaches_one_at_completion() {
    let mut rt = HostPlayDownRuntime::new(HostPlayDownConfig::fast_warp());
    rt.force_rerez_stage();

    let station = [1000.0_f32, 200.0, 100.0];
    let exit = [1120.0_f32, 200.0, 100.0];
    let eye = [1120.0_f32, 200.0, 170.0];

    // At t = 0.0 s: zoom_blend == 0.0.
    assert_eq!(
        rt.respawn_stage(),
        RespawnStage::ReMaterializing {
            progress: 0.0,
            camera_zoom_blend: 0.0,
        }
    );

    // At t = 0.45 s (exact 50% of 0.90 s): still in the 55% 3rd-person showcase window -> zoom_blend == 0.0.
    let _ = rt.step(0.45);
    match rt.respawn_stage() {
        RespawnStage::ReMaterializing {
            progress,
            camera_zoom_blend,
        } => {
            assert!((progress - 0.5).abs() < 1e-5, "progress={progress}");
            assert_eq!(camera_zoom_blend, 0.0, "zoom must stay 0.0 across first half of 0.90s Re-Rez");
        }
        other => panic!("expected ReMaterializing at 0.45s, got {other:?}"),
    }

    // Zoom window is min(0.5, 0.90 * 0.45) = 0.405 s -> starts at 0.495 s, midpoint at 0.6975 s.
    let _ = rt.step(0.2475);
    let mid_blend = match rt.respawn_stage() {
        RespawnStage::ReMaterializing {
            camera_zoom_blend, ..
        } => camera_zoom_blend,
        other => panic!("expected ReMaterializing at 0.6975s, got {other:?}"),
    };
    assert!(
        (mid_blend - 0.5).abs() < 1e-4,
        "expected zoom_blend ~0.5 at zoom midpoint, got {mid_blend}"
    );

    // Near completion (t = 0.899 s of 0.90 s): zoom_blend smoothly approaches 1.0 and camera nears eye.
    let _ = rt.step(0.2015);
    let late_blend = match rt.respawn_stage() {
        RespawnStage::ReMaterializing {
            camera_zoom_blend, ..
        } => camera_zoom_blend,
        other => panic!("expected ReMaterializing at 0.899s, got {other:?}"),
    };
    assert!(
        late_blend > 0.99 && late_blend <= 1.0,
        "expected zoom_blend near 1.0 at completion, got {late_blend}"
    );
    let (cam_end, yaw_end, pitch_end) = rt
        .rerez_camera_pose(station, exit, 0.0, eye)
        .expect("expected late ReMaterializing camera pose");
    let dx = f64::from(cam_end[0] - eye[0]);
    let dy = f64::from(cam_end[1] - eye[1]);
    let dz = f64::from(cam_end[2] - eye[2]);
    let dist = ow_core::num::sqrt_f64(dx * dx + dy * dy + dz * dz);
    assert!(dist < 1.0, "expected camera converged to eye, dist={dist}");
    assert!(yaw_end.abs() < 0.05 && pitch_end.abs() < 0.05);

    // Final 0.002 s completes ReMaterializing cleanly into PostArrivalCostNotice.
    let _ = rt.step(0.002);
    assert_eq!(rt.respawn_stage(), RespawnStage::PostArrivalCostNotice);
}

// ---------------------------------------------------------------------------------------------------------------
// Lane WD-5 unit tests: Alive combat screen feedback, BL2 Health Gate, self-damage scaling, FFYL polish
// (AI-assisted (Antigravity / Gemini 4 Neon); synthetic fixtures only)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn combat_screen_feedback_low_hp_crimson_pulse_heartbeat_heal_and_second_wind_reset() {
    let mut fb = CombatScreenFeedbackState::new();

    // Full HP, 50% HP, and exact 30% boundary stay completely neutral.
    for hp in [1.0_f32, 0.50, COMBAT_LOW_HP_THRESHOLD] {
        let out = fb.step(0.05, hp, 1.0, false);
        assert_eq!(out.low_hp_red_alpha, 0.0, "expected 0 low-HP alpha at hp={hp:?}");
        assert!(!out.heartbeat_pulse_due);
        assert_eq!(out.heartbeat_hz, 0.0);
        assert!(!out.is_active());
    }

    // Moderate low HP (0.24 < 0.30, >= 0.15): rhythmic pulse activates and emits discrete heartbeat triggers.
    let mut mod_fb = CombatScreenFeedbackState::new();
    let mut mod_beats = 0u32;
    let mut mod_min = f32::INFINITY;
    let mut mod_max = 0.0_f32;
    let mut mod_hz = 0.0_f32;
    for _ in 0..300 {
        // 300 * 0.016 = 4.8 s
        let out = mod_fb.step(0.016, 0.24, 0.0, false);
        assert!(out.low_hp_red_alpha.is_finite() && out.low_hp_red_alpha > 0.0);
        assert!(out.is_active());
        mod_min = mod_min.min(out.low_hp_red_alpha);
        mod_max = mod_max.max(out.low_hp_red_alpha);
        mod_hz = out.heartbeat_hz;
        if out.heartbeat_pulse_due {
            mod_beats += 1;
        }
    }
    assert!(
        mod_hz >= COMBAT_HEARTBEAT_MIN_HZ && mod_hz <= COMBAT_HEARTBEAT_MAX_HZ,
        "moderate low-HP heartbeat_hz={mod_hz:?} must stay in 1.1..=1.6 Hz"
    );
    assert!(
        mod_beats >= 4 && mod_beats <= 8,
        "expected discrete heartbeat triggers over 4.8 s, got {mod_beats:?}"
    );
    assert!(
        mod_max > mod_min + 0.01,
        "low_hp_red_alpha must oscillate rhythmically: min={mod_min:?}, max={mod_max:?}"
    );

    // Critical HP (0.08 < 0.15): strictly stronger crimson vignette AND faster heartbeat than at 0.24 HP.
    let mut crit_fb = CombatScreenFeedbackState::new();
    let mut crit_beats = 0u32;
    let mut crit_min = f32::INFINITY;
    let mut crit_max = 0.0_f32;
    let mut crit_hz = 0.0_f32;
    for _ in 0..300 {
        let out = crit_fb.step(0.016, 0.08, 0.0, false);
        assert!(out.low_hp_red_alpha.is_finite() && out.low_hp_red_alpha > 0.0);
        crit_min = crit_min.min(out.low_hp_red_alpha);
        crit_max = crit_max.max(out.low_hp_red_alpha);
        crit_hz = out.heartbeat_hz;
        if out.heartbeat_pulse_due {
            crit_beats += 1;
        }
    }
    assert!(
        crit_hz > mod_hz && crit_hz <= COMBAT_HEARTBEAT_MAX_HZ,
        "critical HP must beat faster: crit_hz={crit_hz:?}, mod_hz={mod_hz:?}"
    );
    assert!(
        crit_beats > mod_beats,
        "critical HP must emit more beats over 4.8 s: crit={crit_beats:?}, mod={mod_beats:?}"
    );
    assert!(
        crit_min > mod_max,
        "critical HP (<15%) crimson intensity must exceed moderate low HP: crit_min={crit_min:?}, mod_max={mod_max:?}"
    );

    // Healing above 30% clears low-HP pulse & heartbeat cleanly.
    let healed = crit_fb.step(0.016, 0.45, 0.5, false);
    assert_eq!(healed.low_hp_red_alpha, 0.0);
    assert!(!healed.heartbeat_pulse_due);
    assert_eq!(healed.heartbeat_hz, 0.0);

    // FFYL suppresses alive combat alerts cleanly.
    crit_fb.notify_player_hit(0.6, Some(ScreenFeedbackElement::Fire));
    crit_fb.notify_shield_break();
    crit_fb.trigger_health_gate_invuln();
    let ffyl_out = crit_fb.step(0.016, 0.0, 0.0, true);
    assert_eq!(ffyl_out, CombatVignetteOutput::default());
    assert!(!crit_fb.is_health_gate_invulnerable());

    // Second Wind resets all active combat alerts cleanly.
    crit_fb.notify_player_hit(0.5, Some(ScreenFeedbackElement::Slag));
    crit_fb.notify_shield_break();
    crit_fb.trigger_health_gate_invuln();
    let _ = crit_fb.step(0.016, 0.12, 0.0, false);
    assert!(crit_fb.current_output().is_active());
    crit_fb.on_second_wind();
    assert_eq!(crit_fb.current_output(), CombatVignetteOutput::default());
    assert!(!crit_fb.is_health_gate_invulnerable());
}

#[test]
fn combat_screen_feedback_shield_break_cyan_flash_edge_detection_and_monotonic_decay() {
    // Starting with 0 shield must NOT false-trigger shield break.
    let mut no_shield_fb = CombatScreenFeedbackState::new();
    let initial = no_shield_fb.step(0.016, 1.0, 0.0, false);
    assert_eq!(initial.shield_break_cyan_alpha, 0.0);
    assert!(!initial.shield_break_sfx_due);

    // Automatic edge detection: > 0.0 -> 0.0 fires peak cyan flash + one-shot SFX and decays monotonically over ~0.55 s.
    let mut fb = CombatScreenFeedbackState::new();
    let armed = fb.step(0.016, 1.0, 0.75, false);
    assert_eq!(armed.shield_break_cyan_alpha, 0.0);
    assert!(!armed.shield_break_sfx_due);

    let broken = fb.step(0.016, 0.90, 0.0, false);
    assert!(broken.shield_break_sfx_due, "shield transition >0 -> 0 must emit shield_break_sfx_due");
    assert!(
        (broken.shield_break_cyan_alpha - COMBAT_SHIELD_BREAK_PEAK_ALPHA).abs() < 1e-5,
        "expected peak cyan alpha on break tick, got {:?}",
        broken.shield_break_cyan_alpha
    );

    let mut prev_alpha = broken.shield_break_cyan_alpha;
    let mut elapsed = 0.0_f32;
    let dt = 0.05_f32;
    while elapsed < COMBAT_SHIELD_BREAK_FLASH_SEC + 0.10 {
        let out = fb.step(dt, 0.90, 0.0, false);
        elapsed += dt;
        assert!(!out.shield_break_sfx_due, "shield_break_sfx_due must be one-shot");
        assert!(
            out.shield_break_cyan_alpha <= prev_alpha,
            "cyan flash must decay monotonically: prev={prev_alpha:?}, cur={:?}",
            out.shield_break_cyan_alpha
        );
        if elapsed < COMBAT_SHIELD_BREAK_FLASH_SEC - 1e-4 {
            assert!(
                out.shield_break_cyan_alpha > 0.0 && out.shield_break_cyan_alpha < prev_alpha,
                "cyan flash must stay active and strictly decrease before 0.55 s: t={elapsed:?}, alpha={:?}",
                out.shield_break_cyan_alpha
            );
        }
        prev_alpha = out.shield_break_cyan_alpha;
    }
    assert_eq!(prev_alpha, 0.0, "cyan flash must reach 0.0 after ~0.55 s");

    // Explicit notify_shield_break() delivers SFX once and does not double-fire when step observes shield == 0.0.
    let mut manual_fb = CombatScreenFeedbackState::new();
    let _ = manual_fb.step(0.016, 1.0, 0.5, false);
    manual_fb.notify_shield_break();
    let peak = manual_fb.current_output().shield_break_cyan_alpha;
    assert!((peak - COMBAT_SHIELD_BREAK_PEAK_ALPHA).abs() < 1e-5);

    let s1 = manual_fb.step(0.10, 0.85, 0.0, false);
    assert!(s1.shield_break_sfx_due, "explicit notify_shield_break must emit SFX on next step");
    assert!(s1.shield_break_cyan_alpha > 0.0 && s1.shield_break_cyan_alpha < peak);
    let s2 = manual_fb.step(0.10, 0.85, 0.0, false);
    assert!(!s2.shield_break_sfx_due, "must not double-fire on subsequent 0-shield tick");
    assert!(s2.shield_break_cyan_alpha < s1.shield_break_cyan_alpha);
    let s3 = manual_fb.step(0.40, 0.85, 0.0, false);
    assert_eq!(s3.shield_break_cyan_alpha, 0.0);

    // Recharging shield above 0 and breaking again re-triggers cleanly.
    let _ = manual_fb.step(0.05, 0.85, 0.35, false);
    let re_broken = manual_fb.step(0.05, 0.80, 0.0, false);
    assert!(re_broken.shield_break_sfx_due);
    assert!(re_broken.shield_break_cyan_alpha > 0.5);
}

#[test]
fn combat_screen_feedback_elemental_vignettes_distinct_finite_rgb_and_clean_decay() {
    let mut observed_rgbs: Vec<(ScreenFeedbackElement, [f32; 3])> = Vec::new();

    for elem in ScreenFeedbackElement::ALL {
        let mut fb = CombatScreenFeedbackState::new();
        fb.notify_player_hit_directional(0.45, Some(elem), Some(1.25));

        let s0 = fb.step(0.016, 0.75, 0.5, false);
        assert!(s0.hit_flash_alpha > 0.25 && s0.hit_flash_alpha <= COMBAT_HIT_FLASH_MAX_ALPHA);
        assert_eq!(s0.hit_direction_rad, Some(1.25));
        assert_eq!(s0.active_element, Some(elem));
        assert!(
            s0.element_vignette_alpha > 0.20 && s0.element_vignette_alpha <= COMBAT_ELEMENT_MAX_ALPHA,
            "element={elem:?} alpha={:?}",
            s0.element_vignette_alpha
        );
        for c in s0.element_vignette_rgb {
            assert!(c.is_finite() && (0.0..=1.0).contains(&c));
        }
        assert_eq!(s0.element_vignette_rgb, elem.tint_rgb());
        observed_rgbs.push((elem, s0.element_vignette_rgb));

        // After 0.35 s, the short crimson hit spike has finished while the elemental vignette still lingers.
        let s_mid = fb.step(0.35, 0.75, 0.5, false);
        assert_eq!(s_mid.hit_flash_alpha, 0.0);
        assert_eq!(s_mid.hit_direction_rad, None);
        assert_eq!(s_mid.active_element, Some(elem));
        assert!(
            s_mid.element_vignette_alpha > 0.0 && s_mid.element_vignette_alpha < s0.element_vignette_alpha,
            "element={elem:?} must linger and decay monotonically"
        );

        // Verify post-process merge produces active, finite DownPostProcessParams while Alive.
        let merged = s_mid.apply_to_post_process(crate::postprocess::DownPostProcessParams::default());
        assert!(merged.is_active());
        assert_eq!(merged.edge_tint_rgb, elem.tint_rgb());
        assert!((merged.edge_tint_strength - s_mid.element_vignette_alpha).abs() < 1e-5);

        // Step past element duration (~1.6..3.0 s): clears cleanly to zero.
        let mut prev = s_mid.element_vignette_alpha;
        for _ in 0..32 {
            let next = fb.step(0.10, 0.75, 0.5, false);
            assert!(next.element_vignette_alpha <= prev);
            prev = next.element_vignette_alpha;
        }
        let s_end = fb.current_output();
        assert_eq!(s_end.element_vignette_alpha, 0.0);
        assert_eq!(s_end.element_vignette_rgb, [0.0, 0.0, 0.0]);
        assert_eq!(s_end.active_element, None);
    }

    // Verify each element has its thematic dominant colour channel and pairwise distinct RGBs.
    let fire = ScreenFeedbackElement::Fire.tint_rgb();
    let shock = ScreenFeedbackElement::Shock.tint_rgb();
    let corrosive = ScreenFeedbackElement::Corrosive.tint_rgb();
    let slag = ScreenFeedbackElement::Slag.tint_rgb();
    assert!(fire[0] > fire[1] && fire[1] > fire[2], "Fire must be scorching orange-red: {fire:?}");
    assert!(shock[2] > shock[1] && shock[1] > shock[0], "Shock must be electric blue: {shock:?}");
    assert!(corrosive[1] > corrosive[0] && corrosive[1] > corrosive[2], "Corrosive must be toxic green: {corrosive:?}");
    assert!(slag[0] > slag[1] && slag[2] > slag[1], "Slag must be vivid purple: {slag:?}");

    for i in 0..observed_rgbs.len() {
        for j in (i + 1)..observed_rgbs.len() {
            let a = observed_rgbs[i].1;
            let b = observed_rgbs[j].1;
            let dist_sq = (a[0] - b[0]) * (a[0] - b[0])
                + (a[1] - b[1]) * (a[1] - b[1])
                + (a[2] - b[2]) * (a[2] - b[2]);
            assert!(
                dist_sq > 0.25,
                "element tints {:?} and {:?} must be clearly distinct (dist_sq={dist_sq:?})",
                observed_rgbs[i].0,
                observed_rgbs[j].0
            );
        }
    }

    // Overlapping elemental hits blend cleanly into finite RGBs, and non-finite inputs stay sanitized.
    let mut blend_fb = CombatScreenFeedbackState::new();
    blend_fb.notify_player_hit(0.5, Some(ScreenFeedbackElement::Fire));
    blend_fb.notify_player_hit(0.5, Some(ScreenFeedbackElement::Shock));
    blend_fb.notify_player_hit(f32::NAN, Some(ScreenFeedbackElement::Corrosive));
    blend_fb.notify_player_hit(-1.0, Some(ScreenFeedbackElement::Slag));
    let blended = blend_fb.step(f32::NAN, f32::NAN, f32::INFINITY, false);
    assert!(blended.element_vignette_alpha.is_finite() && blended.element_vignette_alpha > 0.0);
    assert!(blended.element_vignette_rgb.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c)));
    assert!(blended.low_hp_red_alpha == 0.0 && blended.shield_break_cyan_alpha == 0.0);
}

#[test]
fn bl2_health_gate_saves_above_50_percent_drops_below_50_percent_and_grants_invuln_window() {
    // Iconic BL2 Health Gate: 60% HP survives 9999 damage at max(1.0, max_hp * 0.01) = 1.0 HP.
    let saved_100 = apply_bl2_health_gate(60.0, 100.0, 9999.0);
    assert!((saved_100 - 1.0).abs() < 1e-5, "60/100 HP must survive at 1.0 sliver, got {saved_100:?}");

    // Scales cleanly to 1% sliver for larger max HP pools (600/1000 -> 10.0 HP).
    let saved_1000 = apply_bl2_health_gate(600.0, 1000.0, 99_999.0);
    assert!((saved_1000 - 10.0).abs() < 1e-5, "600/1000 HP must survive at 10.0 sliver, got {saved_1000:?}");

    // 40% HP and exact 50% HP drop straight to 0.0 (FFYL) normally!
    assert_eq!(apply_bl2_health_gate(40.0, 100.0, 9999.0), 0.0);
    assert_eq!(apply_bl2_health_gate(50.0, 100.0, 9999.0), 0.0);

    // Non-lethal hits above 50% apply normal subtraction without clamping.
    assert!((apply_bl2_health_gate(80.0, 100.0, 25.0) - 55.0).abs() < 1e-5);
    assert!((apply_bl2_health_gate(80.0, 100.0, 70.0) - 10.0).abs() < 1e-5);

    // Sanitization: non-finite / non-positive inputs never produce NaN or heal above current HP.
    assert_eq!(apply_bl2_health_gate(60.0, 100.0, f32::NAN), 60.0);
    assert_eq!(apply_bl2_health_gate(60.0, 100.0, -50.0), 60.0);
    assert_eq!(apply_bl2_health_gate(f32::NAN, 100.0, 50.0), 0.0);
    assert_eq!(apply_bl2_health_gate(0.8, 1.0, 50.0), 0.8);

    // Stateful ~1.5 s health-gate invulnerability window blocks follow-up hits until expiry.
    let mut fb = CombatScreenFeedbackState::new();
    let hp1 = fb.apply_health_gated_damage(60.0, 100.0, 9999.0);
    assert!((hp1 - 1.0).abs() < 1e-5);
    assert!(fb.is_health_gate_invulnerable());
    assert!((fb.health_gate_invuln_remaining_sec() - BL2_HEALTH_GATE_INVULN_SEC).abs() < 1e-5);

    // Follow-up massive hits at t = 0.5 s and 1.0 s stay protected during the 1.5 s window.
    let out_mid = fb.step(0.5, hp1 / 100.0, 0.0, false);
    assert!(out_mid.health_gate_invuln_active);
    assert!((fb.apply_health_gated_damage(hp1, 100.0, 5000.0) - 1.0).abs() < 1e-5);

    let _ = fb.step(0.5, hp1 / 100.0, 0.0, false);
    assert!(fb.is_health_gate_invulnerable());
    assert!((fb.apply_health_gated_damage(hp1, 100.0, 5000.0) - 1.0).abs() < 1e-5);

    // After 1.5 s expires, a follow-up hit while at 1% HP drops to 0.0 (FFYL).
    let out_expired = fb.step(0.55, hp1 / 100.0, 0.0, false);
    assert!(!out_expired.health_gate_invuln_active);
    assert!(!fb.is_health_gate_invulnerable());
    assert_eq!(fb.apply_health_gated_damage(hp1, 100.0, 50.0), 0.0);
}

#[test]
fn self_damage_scaling_bounded_non_nan_respects_health_gate_and_ffyl_polish() {
    // Attenuated self-damage helper: rocket/grenade (0.25x) < weapon self-splash (0.40x) < raw.
    let grenade_scaled = scale_player_self_damage(200.0, true);
    let weapon_scaled = scale_player_self_damage(200.0, false);
    assert!((grenade_scaled - 50.0).abs() < 1e-5, "grenade_scaled={grenade_scaled:?}");
    assert!((weapon_scaled - 80.0).abs() < 1e-5, "weapon_scaled={weapon_scaled:?}");
    assert!(grenade_scaled < weapon_scaled && weapon_scaled < 200.0);

    // Non-finite, non-positive, and extreme finite inputs stay bounded and non-NaN.
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -100.0] {
        assert_eq!(scale_player_self_damage(bad, true), 0.0);
        assert_eq!(scale_player_self_damage(bad, false), 0.0);
    }
    let huge = scale_player_self_damage(f32::MAX, true);
    assert!(huge.is_finite() && huge > 0.0 && huge <= f32::MAX);

    // Runtime self-splash respects BL2 Health Gate (full-HP player survives massive close-quarters blast!).
    let mut rt = HostPlayDownRuntime::new(HostPlayDownConfig::combat_polish_ffyl_curve());
    let mut shield = 40.0_f32;
    let mut health = 100.0_f32;
    let ev_blast = rt.apply_player_self_splash_damage(10_000.0, true, &mut shield, &mut health, 100.0);
    assert!(!ev_blast.entered_ffyl, "full-HP self-splash must respect BL2 Health Gate");
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert_eq!(shield, 0.0);
    assert!((health - 1.0).abs() < 1e-5, "expected health-gate sliver 1.0, got {health:?}");
    assert!(rt.combat_feedback().is_health_gate_invulnerable());

    // Step combat feedback once: shield-break cyan SFX & flash + hit flash + low-HP crimson are all active!
    let vis = rt.step_combat_feedback(0.016, health / 100.0, 0.0);
    assert!(vis.shield_break_sfx_due);
    assert!(vis.shield_break_cyan_alpha > 0.5);
    assert!(vis.hit_flash_alpha > 0.4);
    assert!(vis.low_hp_red_alpha > 0.25);
    assert!(vis.health_gate_invuln_active);
    let combined_alive = rt.combined_post_process_params(1.0, &vis);
    assert!(combined_alive.is_active());
    assert!(combined_alive.edge_tint_strength > 0.4);

    // Expire the 1.5 s invuln window; now at 1% HP (<= 50%), a second self-splash downs into FFYL.
    let _ = rt.step_combat_feedback(BL2_HEALTH_GATE_INVULN_SEC + 0.1, health / 100.0, 0.0);
    assert!(!rt.combat_feedback().is_health_gate_invulnerable());
    let ev_down = rt.apply_player_self_splash_damage(500.0, false, &mut shield, &mut health, 100.0);
    assert!(ev_down.entered_ffyl);
    assert_eq!(health, 0.0);
    assert_eq!(rt.phase(), DownPhase::Downed);
    // FFYL cleared combat feedback and leaves FFYL post-process untouched by alive feedback.
    assert_eq!(rt.combat_feedback().current_output(), CombatVignetteOutput::default());
    let ffyl_vis = rt.step_combat_feedback(0.016, 0.0, 0.0);
    assert_eq!(ffyl_vis, CombatVignetteOutput::default());
    let _ = rt.step(0.5);
    assert_eq!(
        rt.combined_post_process_params(1.5, &ffyl_vis),
        rt.down_post_process_params(1.5)
    );

    // Verify polished FFYL diminishing curve: 12.0 -> 9.0 -> 6.0 -> 3.0 -> 3.0 floor within 60 s,
    // Second Wind cleanly resets combat alerts, and staying upright 60 s recovers full 12.0 s duration!
    assert!((rt.ffyl_total_sec() - 12.0).abs() < 1e-5);
    // Arm an alert before Second Wind to prove notify_enemy_killed clears all combat alerts.
    rt.combat_feedback_mut().notify_player_hit(0.6, Some(ScreenFeedbackElement::Corrosive));
    let sw1 = rt.notify_enemy_killed();
    assert!(sw1.second_wind.is_some());
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert_eq!(rt.combat_feedback().current_output(), CombatVignetteOutput::default());
    assert_eq!(rt.recent_downs(), 1);
    assert!((rt.next_ffyl_duration_sec() - 9.0).abs() < 1e-5);

    for expected_dur in [9.0_f32, 6.0, 3.0, 3.0] {
        // Stay upright for 20 s (< 60 s reset window): decay must remain active.
        let _ = rt.step(20.0);
        assert!(rt.recent_downs() > 0);
        let mut hp_tmp = 100.0;
        assert!(rt.force_down(&mut hp_tmp).entered_ffyl);
        assert!(
            (rt.ffyl_total_sec() - expected_dur).abs() < 1e-5,
            "expected FFYL duration {expected_dur:?}, got {:?}",
            rt.ffyl_total_sec()
        );
        assert!(rt.notify_enemy_killed().second_wind.is_some());
    }

    // Staying upright for 60 s recovers full 12.0 s FFYL duration.
    let _ = rt.step(HOST_PLAY_POLISH_FFYL_DECAY_RESET_SEC);
    assert_eq!(rt.recent_downs(), 0);
    assert_eq!(rt.time_since_last_down_sec(), 0.0);
    assert!((rt.next_ffyl_duration_sec() - 12.0).abs() < 1e-5);
    let mut hp_recovered = 100.0;
    assert!(rt.force_down(&mut hp_recovered).entered_ffyl);
    assert!((rt.ffyl_total_sec() - 12.0).abs() < 1e-5);
}
