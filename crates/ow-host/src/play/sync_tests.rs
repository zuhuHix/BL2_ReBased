//! Owner: lane H-PLAY-SYNC. Synthetic Wave-2 integration tests for `PlayWorld` + `GameplayWorld` +
//! `GameplayWorldLink` + `HeadlessUiHost` + `PawnLayer::sync_snapshots` + `parse_play_script` +
//! `InputCollector`/`ActionBridge` + `overlay::rects_with_hud`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Invented synthetic worlds, classes, geometry, and SWFs only
//! (AGENTS.md rule 9; zero game bytes).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_attr::registry::AttributeSystem;
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough,
};
use ow_core::ObjectPath;
use ow_core::ParityMode;
use ow_core::units::Rotator;
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_ui::movie::{AsValue, MovieDescriptor, MovieService};
use ow_vm::api::{FunctionDecl, NativeCall, Vm};
use ow_vm::error::VmError;
use ow_world::pools::{Counters, PoolRef};
use ow_world::world::{BalanceState, World};
use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};
use winit::keyboard::KeyCode;

use super::*;
use crate::anim::arms::ArmsAction;
use crate::anim::pawns::{PawnLayer, PawnPoseState, PawnRole, loot_marker_pawn};
use crate::down::{
    DownConfig, DownConstraints, DownPhase, FFYL_CRAWL_SPEED_SCALE, FFYL_EYE_HEIGHT, HostDownState, RespawnHandoff,
    StationSelectionSource,
};
use crate::frame::Mat4;
use crate::movement::collide::{Brush, CollisionWorld};
use crate::movement::geom::ZERO;
use crate::movement::mover::{MovementParams, Mover};
use crate::movement::walk::{self, SANCTUARY_SCRIPT};
use crate::nav::NavMap;
use crate::overlay;
use crate::play::script::{PlayScript, parse_play_script};
use crate::play::ui_layer::{HeadlessUiHost, install_headless_movie_service};
use crate::play::world_sync::{
    AUTHORITATIVE_TELEPORT_EPSILON, GameplayStep, GameplayStepReply, GameplayStepRequest, GameplayWorld,
    GameplayWorldLink, HostProjectileDamage, PAWN_HIT_BRUSH_SENTINEL,
};
use crate::sim::{HostCommand, HudSnapshot, PlayActions, PlayInput, Simulation};
use crate::weapon::{Gun, WeaponStats};
use crate::world::{LoadSummary, WorldFrame};

const FRAME_60: Duration = Duration::from_micros(16_667);

fn rot_zero() -> Rotator {
    Rotator::new(0, 0, 0)
}

fn empty_nav() -> NavMap {
    NavMap::new(Vec::new())
}

fn cuboid(lo: V3, hi: V3, source: u32) -> Brush {
    let mut points = Vec::new();
    for i in 0..8 {
        points.push([
            if i & 4 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 1 == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&points, &[], source).expect("synthetic cuboid brush")
}

fn flat_arena() -> CollisionWorld {
    CollisionWorld::new(vec![
        cuboid([-5000.0, -5000.0, -100.0], [5000.0, 5000.0, 0.0], 0),
        cuboid([900.0, -5000.0, 0.0], [1000.0, 5000.0, 400.0], 1),
    ])
}

fn maya_mover(loc: V3, rot: Rotator) -> Mover {
    Mover::spawn(MovementParams::maya(), loc, rot)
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

fn write_prop(world: &mut World, o: ObjRef, name: &str, v: Value) {
    let class = world.vm.space.heap.get(o).unwrap().class;
    let p = world.vm.space.prop(class, name).unwrap_or_else(|| panic!("no prop {name}"));
    world.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn read_vec(world: &World, o: ObjRef, name: &str) -> [f32; 3] {
    let class = world.vm.space.heap.get(o).unwrap().class;
    let p = world.vm.space.prop(class, name).unwrap();
    let Value::Struct(sv) = world.vm.space.read(o, PropAddr::scalar(p)).unwrap() else {
        panic!("expected vector struct");
    };
    let f = |v: &Value| match *v {
        Value::Float(x) => x,
        _ => panic!("expected float"),
    };
    [f(&sv.fields[0]), f(&sv.fields[1]), f(&sv.fields[2])]
}

fn vec_val(ty: StructId, loc: [f32; 3]) -> Value {
    Value::structure(ty, vec![Value::Float(loc[0]), Value::Float(loc[1]), Value::Float(loc[2])])
}

fn rot_val(ty: StructId, rot: Rotator) -> Value {
    Value::structure(ty, vec![Value::Int(rot.pitch), Value::Int(rot.yaw), Value::Int(rot.roll)])
}

struct ToyIds {
    vec_ty: StructId,
    rot_ty: StructId,
    pool_ref_ty: StructId,
    world_info_cls: ClassId,
    controller_cls: ClassId,
    player_pawn_cls: ClassId,
    enemy_pawn_cls: ClassId,
    weapon_cls: ClassId,
    pickup_cls: ClassId,
    pool_cls: ClassId,
    health_pool_cls: ClassId,
    shield_pool_cls: ClassId,
    pool_mgr_cls: ClassId,
    cyl_cls: ClassId,
    skill_cls: ClassId,
}

fn build_synthetic_world(parity: ParityMode) -> (World, ToyIds) {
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

    let cyl_cls = add_class(
        &mut space,
        "Engine.CylinderComponent",
        Some(obj_cls),
        &[
            ("CollisionRadius", PropKind::Float),
            ("CollisionHeight", PropKind::Float),
        ],
    );
    let actor_cls = add_class(
        &mut space,
        "Engine.Actor",
        Some(obj_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("Rotation", PropKind::Struct(rot_ty)),
            ("Velocity", PropKind::Struct(vec_ty)),
            ("CollisionComponent", PropKind::Object { class: cyl_cls }),
            ("Components", PropKind::Array(Box::new(any_obj.clone()))),
            ("bDeleteMe", PropKind::Bool),
            ("Role", PropKind::Byte { enum_: None }),
        ],
    );
    let world_info_cls = add_class(
        &mut space,
        "Engine.WorldInfo",
        Some(actor_cls),
        &[
            ("TimeSeconds", PropKind::Float),
            ("DeltaSeconds", PropKind::Float),
        ],
    );
    let pool_cls = add_class(
        &mut space,
        "Engine.ResourcePool",
        Some(obj_cls),
        &[
            ("CurrentValue", PropKind::Float),
            ("MaxValue", PropKind::Float),
            ("MinValue", PropKind::Float),
            ("LastValue", PropKind::Float),
            ("LastMaxValue", PropKind::Float),
            ("LastMinValue", PropKind::Float),
            ("PoolGUID", PropKind::Byte { enum_: None }),
            ("bIsAuthoritative", PropKind::Bool),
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
    let weapon_cls = add_class(
        &mut space,
        "WillowGame.WillowWeapon",
        Some(actor_cls),
        &[
            ("InstantHitDamage", PropKind::Float),
            ("FireInterval", PropKind::Float),
            ("ClipSize", PropKind::Int),
            ("ShotCost", PropKind::Int),
            ("ReloadTime", PropKind::Float),
            ("ReloadCnt", PropKind::Int),
            ("ProjectilesPerShot", PropKind::Int),
            ("Spread", PropKind::Float),
        ],
    );
    let pickup_cls = add_class(
        &mut space,
        "WillowGame.WillowPickup",
        Some(actor_cls),
        &[
            ("bPickupable", PropKind::Bool),
            ("Inventory", any_obj.clone()),
        ],
    );
    let skill_cls = add_class(
        &mut space,
        "WillowGame.PhaselockSkill",
        Some(actor_cls),
        &[
            ("LiftedPawn", any_obj.clone()),
            ("SkillDuration", PropKind::Float),
        ],
    );
    let base_controller_cls = add_class(&mut space, "Engine.Controller", Some(actor_cls), &[]);
    let controller_cls = add_class(
        &mut space,
        "WillowGame.WillowPlayerController",
        Some(base_controller_cls),
        &[
            ("Pawn", any_obj.clone()),
            ("ResourcePoolManager", PropKind::Object { class: pool_mgr_cls }),
            ("CurrentSeenPickupable", PropKind::Object { class: pickup_cls }),
            ("CurrentTouchedPickupable", PropKind::Object { class: pickup_cls }),
            ("myHUD", any_obj.clone()),
            ("ActionSkillCooldownPool", PropKind::Object { class: pool_cls }),
        ],
    );
    let base_pawn_cls = add_class(
        &mut space,
        "Engine.Pawn",
        Some(actor_cls),
        &[
            ("Controller", PropKind::Object { class: controller_cls }),
            ("Weapon", PropKind::Object { class: weapon_cls }),
            ("bIsInjured", PropKind::Bool),
            ("bIsDead", PropKind::Bool),
            ("HealthPool", PropKind::Struct(pool_ref_ty)),
            ("ShieldPool", PropKind::Struct(pool_ref_ty)),
            ("MaxHealth", PropKind::Int),
            ("Health", PropKind::Int),
        ],
    );
    let willow_pawn_cls = add_class(&mut space, "WillowGame.WillowPawn", Some(base_pawn_cls), &[]);
    let player_pawn_cls = add_class(&mut space, "WillowGame.WillowPlayerPawn", Some(willow_pawn_cls), &[]);
    let enemy_pawn_cls = add_class(&mut space, "WillowGame.WillowAIPawn", Some(willow_pawn_cls), &[]);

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
        controller_cls,
        player_pawn_cls,
        enemy_pawn_cls,
        weapon_cls,
        pickup_cls,
        pool_cls,
        health_pool_cls,
        shield_pool_cls,
        pool_mgr_cls,
        cyl_cls,
        skill_cls,
    };
    (world, ids)
}

fn alloc_world_info(world: &mut World, ids: &ToyIds) -> ObjRef {
    let wi = world
        .vm
        .space
        .alloc(ids.world_info_cls, "WorldInfo_0", None, Origin::Runtime)
        .unwrap();
    write_prop(world, wi, "TimeSeconds", Value::Float(10.0));
    world.actors().borrow_mut().place_world_info(wi).unwrap();
    wi
}

fn alloc_actor(world: &mut World, cls: ClassId, name: &str, loc: [f32; 3], rot: Rotator, ids: &ToyIds) -> ObjRef {
    let o = world.vm.space.alloc(cls, name, None, Origin::Runtime).unwrap();
    write_prop(world, o, "Location", vec_val(ids.vec_ty, loc));
    write_prop(world, o, "Rotation", rot_val(ids.rot_ty, rot));
    write_prop(world, o, "Velocity", vec_val(ids.vec_ty, [0.0, 0.0, 0.0]));
    world.actors().borrow_mut().place(o).unwrap();
    o
}

fn attach_cylinder(world: &mut World, actor: ObjRef, radius: f32, half_height: f32, ids: &ToyIds) -> ObjRef {
    let cyl = world.vm.space.alloc(ids.cyl_cls, "Cyl_0", None, Origin::Runtime).unwrap();
    write_prop(world, cyl, "CollisionRadius", Value::Float(radius));
    write_prop(world, cyl, "CollisionHeight", Value::Float(half_height));
    write_prop(world, actor, "CollisionComponent", Value::Object(Some(cyl)));
    cyl
}

fn attach_pool(
    world: &mut World,
    mgr: ObjRef,
    index: u32,
    guid: u8,
    pawn: ObjRef,
    field: &str,
    pool_cls: ClassId,
    cur: f32,
    max: f32,
    ids: &ToyIds,
) -> ObjRef {
    let pool_name = format!("{field}_Pool_{index}");
    let pool = world.vm.space.alloc(pool_cls, &pool_name, None, Origin::Runtime).unwrap();
    write_prop(world, pool, "CurrentValue", Value::Float(cur));
    write_prop(world, pool, "MaxValue", Value::Float(max));
    write_prop(world, pool, "MinValue", Value::Float(0.0));
    write_prop(world, pool, "LastValue", Value::Float(cur));
    write_prop(world, pool, "LastMaxValue", Value::Float(max));
    write_prop(world, pool, "PoolGUID", Value::Byte(guid));
    write_prop(world, pool, "bIsAuthoritative", Value::Bool(true));
    write_prop(world, pool, "bEnableAutoClamp", Value::Bool(true));
    let p_pools = world.vm.space.prop(ids.pool_mgr_cls, "ResourcePools").unwrap();
    world
        .vm
        .space
        .write(mgr, PropAddr { prop: p_pools, index }, Value::Object(Some(pool)))
        .unwrap();
    let pool_ref = ow_world::pools::ref_value(
        &world.vm.space,
        ids.pool_ref_ty,
        PoolRef::new(Some(mgr), index as u8, guid, Some(pool)),
    )
    .unwrap();
    write_prop(world, pawn, field, pool_ref);
    pool
}

/// Builds a tiny synthetic AVM1 SWF in memory that sets `bootTag = "ok"` and fires
/// `getURL("fscommand:hud_ping", "1")` on frame 1 (zero game bytes).
fn build_synthetic_hud_swf() -> Vec<u8> {
    let mut actions = Vec::new();
    // OP_PUSH (0x96): two string literals ("bootTag", "ok")
    let mut push_payload = Vec::new();
    push_payload.push(0x00);
    push_payload.extend_from_slice(b"bootTag\0");
    push_payload.push(0x00);
    push_payload.extend_from_slice(b"ok\0");
    actions.push(0x96);
    actions.extend_from_slice(&(push_payload.len() as u16).to_le_bytes());
    actions.extend_from_slice(&push_payload);
    // OP_SET_VARIABLE (0x1D)
    actions.push(0x1D);
    // OP_GET_URL (0x83): "fscommand:hud_ping\0" + "1\0"
    let mut url_payload = Vec::new();
    url_payload.extend_from_slice(b"fscommand:hud_ping\0");
    url_payload.extend_from_slice(b"1\0");
    actions.push(0x83);
    actions.extend_from_slice(&(url_payload.len() as u16).to_le_bytes());
    actions.extend_from_slice(&url_payload);
    // OP_END (0x00)
    actions.push(0x00);

    let header = Header {
        compression: Compression::None,
        version: 8,
        stage_size: Rectangle {
            x_min: Twips::ZERO,
            x_max: Twips::from_pixels(320.0),
            y_min: Twips::ZERO,
            y_max: Twips::from_pixels(240.0),
        },
        frame_rate: Fixed8::from_f32(60.0),
        num_frames: 1,
    };
    let tags = vec![
        Tag::FileAttributes(FileAttributes::empty()),
        Tag::DoAction(&actions),
        Tag::ShowFrame,
    ];
    let mut out = Vec::new();
    swf::write_swf(&header, &tags, &mut out).expect("synthetic SWF write");
    out
}

fn synthetic_gun_stats() -> WeaponStats {
    WeaponStats {
        damage: 40.0,
        fire_interval: 0.25,
        projectiles: Some(1.0),
        range: Some(5000.0),
        notifications_not_applied: Vec::new(),
        automatic_burst_count: 0,
        burst_interval: 0.0,
        spread_degrees: 0.0,
        clip_size: Some(4),
        shot_cost: 1,
        reload_time: Some(0.5),
        reload_complete_percent: 1.0,
        initial_clip: Some(4),
        initial_total_ammo: Some(40),
        weapon_object: None,
        firing_profile: crate::weapon_firing_data::WeaponFiringProfile::default_hitscan(),
    }
}

// ------------------------------------------------------------------------------------------------------ tests

#[test]
fn parse_play_script_matches_walk_parser_and_parses_extended_actions() {
    let legacy_text = "\
        # Standard walk script\n\
        0.5 0 0 0 0 settle\n\
        1.0 1 0 j 0 jump_run\n\
        0.5 1 0 f 100 fire_walk\n\
    ";
    let legacy = walk::parse_script(legacy_text).unwrap();
    let parsed = parse_play_script(legacy_text).unwrap();
    assert_eq!(parsed.segments, legacy);
    assert!(parsed.actions.iter().all(|a| !a.any()));

    let from_sanctuary = PlayScript::from_segments(SANCTUARY_SCRIPT.to_vec());
    assert_eq!(from_sanctuary.segments.len(), SANCTUARY_SCRIPT.len());
    assert_eq!(from_sanctuary.actions.len(), SANCTUARY_SCRIPT.len());

    let extended = "\
        # Wave-2 play script\n\
        wait 0.25\n\
        1.0 0 0 interact 0\n\
        reload 0.5\n\
        phaselock\n\
        0.5 1 0 f,e,r,p 0 combo\n\
    ";
    let ps = parse_play_script(extended).unwrap();
    assert_eq!(ps.segments.len(), 5);
    assert_eq!(ps.actions.len(), 5);
    assert_eq!(ps.segments[0].name, "wait");
    assert!(!ps.actions[0].any());
    assert!(ps.actions[1].interact && !ps.actions[1].reload && !ps.actions[1].phaselock);
    assert!(ps.actions[2].reload && !ps.actions[2].interact);
    assert!(ps.actions[3].phaselock && !ps.actions[3].interact);
    assert!(ps.segments[4].fire && ps.actions[4].interact && ps.actions[4].reload && ps.actions[4].phaselock);
    assert_eq!(ps.segments[4].name, "combo");

    // Empty script matches walk::parse_script (0 segments); malformed lines fail cleanly.
    assert!(parse_play_script("").unwrap().segments.is_empty());
    assert!(parse_play_script("wait -1.0").is_err());
    assert!(parse_play_script("0.5 1 0 z_unknown 0").is_err());
}

#[test]
fn input_collector_and_action_bridge_wire_e_r_f_without_breaking_fly_camera() {
    let bridge = ActionBridge::default();
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());

    // Pressing E sets BOTH fly-camera up AND latches interact (ignoring repeat and synthetic press).
    input.key(KeyCode::KeyE, true, false, false);
    input.key(KeyCode::KeyR, true, false, false);
    input.key(KeyCode::KeyF, true, false, false);
    let msg = input.take();
    assert!(msg.up, "E must remain fly-camera up");
    let actions = bridge.take();
    assert!(actions.interact && actions.reload && actions.phaselock);

    // Auto-repeat and synthetic presses do not re-latch one-shot actions.
    input.key(KeyCode::KeyE, true, true, false);
    input.key(KeyCode::KeyR, true, false, true);
    input.key(KeyCode::KeyF, true, true, false);
    let _ = input.take();
    assert!(!bridge.take().any());

    // Focus lost clears pending actions.
    let mut direct = InputCollector::new(true);
    direct.key(KeyCode::KeyE, true, false, false);
    direct.key(KeyCode::KeyR, true, false, false);
    direct.key(KeyCode::KeyF, true, false, false);
    direct.focus_lost();
    assert!(!direct.take_actions().any());
}

#[test]
fn gameplay_world_and_headless_ui_refuse_parity_mode_reference_write_free() {
    let (mut ref_world, _ids) = build_synthetic_world(ParityMode::Reference);
    let before = Counters::read(&ref_world.vm);
    assert!(ref_world.vm.service::<MovieService>().is_none());

    // install_headless_movie_service must be a write-free no-op in ParityMode::Reference.
    install_headless_movie_service(&mut ref_world.vm).unwrap();
    assert!(ref_world.vm.service::<MovieService>().is_none());
    let mid = Counters::read(&ref_world.vm);
    assert_eq!(mid, before);

    // GameplayWorld::new refuses ParityMode::Reference write-free with NotYet.
    let err = match GameplayWorld::new(
        ref_world,
        flat_arena(),
        empty_nav(),
        Gun::new(Ok(synthetic_gun_stats())),
        true,
    ) {
        Ok(_) => panic!("GameplayWorld::new must refuse ParityMode::Reference"),
        Err(e) => e,
    };
    assert!(matches!(err, VmError::NotYet(_)), "expected NotYet, got {err:?}");
}

#[test]
fn play_world_pushes_mover_pose_and_pulls_back_authoritative_world_teleport() {
    let (mut world, ids) = build_synthetic_world(ParityMode::Off);
    let _wi = alloc_world_info(&mut world, &ids);
    let ctrl = alloc_actor(&mut world, ids.controller_cls, "WillowPC_0", [0.0; 3], rot_zero(), &ids);
    let pawn = alloc_actor(&mut world, ids.player_pawn_cls, "MayaPawn_0", [0.0, 0.0, 90.0], rot_zero(), &ids);
    write_prop(&mut world, ctrl, "Pawn", Value::Object(Some(pawn)));
    write_prop(&mut world, pawn, "Controller", Value::Object(Some(ctrl)));

    let gw = GameplayWorld::new(
        world,
        flat_arena(),
        empty_nav(),
        Gun::new(Ok(synthetic_gun_stats())),
        true,
    )
    .unwrap()
    .with_player_handles(Some(ctrl), Some(pawn));

    // Wrap GameplayWorld so we can inspect pushed world pawn pose and inject an authoritative teleport.
    struct TeleportSpy {
        inner: GameplayWorld,
        pawn: ObjRef,
        vec_ty: StructId,
        saw_pushed_x: Rc<RefCell<Option<f32>>>,
        trigger_teleport_at: u64,
    }
    impl GameplayStep for TeleportSpy {
        fn step_gameplay(&mut self, req: &GameplayStepRequest) -> GameplayStepReply {
            let mut reply = self.inner.step_gameplay(req);
            let pushed = read_vec(self.inner.world(), self.pawn, "Location");
            *self.saw_pushed_x.borrow_mut() = Some(pushed[0]);
            if req.step == self.trigger_teleport_at {
                // Authoritative server/world teleport far from pushed mover location.
                let dest = [450.0f32, -120.0, 90.0];
                let dest_rot = Rotator::new(0, 16384, 0);
                write_prop(self.inner.world_mut(), self.pawn, "Location", vec_val(self.vec_ty, dest));
                assert!((dest[0] - pushed[0]).abs() > AUTHORITATIVE_TELEPORT_EPSILON);
                reply.authoritative_teleport = Some((dest, dest_rot));
            }
            reply
        }
        fn initial_frame(&self) -> WorldFrame {
            self.inner.initial_frame()
        }
        fn initial_pawn_snapshots(&self) -> Vec<WorldPawnSnapshot> {
            self.inner.initial_pawn_snapshots()
        }
        fn initial_down_constraints(&self) -> DownConstraints {
            self.inner.initial_down_constraints()
        }
        fn initial_hud(&self) -> HudSnapshot {
            self.inner.initial_hud()
        }
        fn initial_ui(&self) -> Option<UiSnapshot> {
            self.inner.initial_ui()
        }
    }

    let saw_pushed_x = Rc::new(RefCell::new(None));
    let spy = TeleportSpy {
        inner: gw,
        pawn,
        vec_ty: ids.vec_ty,
        saw_pushed_x: Rc::clone(&saw_pushed_x),
        trigger_teleport_at: 6,
    };

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 90.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_gameplay_world(Box::new(spy));

    // Walk forward for 5 steps: mover X increases and is pushed to world Maya pawn BEFORE tick.
    let forward = PlayInput { forward: true, ..PlayInput::default() };
    for _ in 0..5 {
        sim.step(&[HostCommand::Play(forward)], FRAME_60).unwrap();
    }
    let pushed_x = saw_pushed_x.borrow().expect("pose must be pushed");
    assert!(pushed_x > 1.0, "expected pushed pawn X > 1, got {pushed_x}");
    assert!(
        (pushed_x - sim.mover().location[0] as f32).abs() < 1e-3,
        "pushed X {pushed_x} must match mover X {}",
        sim.mover().location[0]
    );

    // Step 6 triggers authoritative world teleport to [450, -120, 90].
    let snap = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    assert!((sim.mover().location[0] - 450.0).abs() < 1e-3);
    assert!((sim.mover().location[1] - (-120.0)).abs() < 1e-3);
    assert_eq!(sim.mover().velocity, ZERO);
    let view = snap.view.expect("play snapshot must carry view");
    assert!((view.eye[0] - 450.0).abs() < 1e-2);
    assert_eq!(view.rotation.yaw, 16384);
}

#[test]
fn play_world_weapon_combat_hits_enemy_pawn_reloads_and_triggers_arms_actions() {
    let (mut world, ids) = build_synthetic_world(ParityMode::Off);
    let _wi = alloc_world_info(&mut world, &ids);
    let ctrl = alloc_actor(&mut world, ids.controller_cls, "WillowPC_0", [0.0; 3], rot_zero(), &ids);
    let maya = alloc_actor(&mut world, ids.player_pawn_cls, "MayaPawn_0", [0.0, 0.0, 82.0], rot_zero(), &ids);
    let enemy = alloc_actor(&mut world, ids.enemy_pawn_cls, "Bandit_0", [300.0, 0.0, 82.0], rot_zero(), &ids);
    let weapon = alloc_actor(&mut world, ids.weapon_cls, "Pistol_0", [0.0; 3], rot_zero(), &ids);

    write_prop(&mut world, weapon, "InstantHitDamage", Value::Float(35.0));
    write_prop(&mut world, weapon, "FireInterval", Value::Float(0.2));
    write_prop(&mut world, weapon, "ClipSize", Value::Int(4));
    write_prop(&mut world, weapon, "ShotCost", Value::Int(1));
    write_prop(&mut world, weapon, "ReloadTime", Value::Float(0.5));
    write_prop(&mut world, weapon, "ReloadCnt", Value::Int(4));
    write_prop(&mut world, weapon, "ProjectilesPerShot", Value::Int(1));
    write_prop(&mut world, weapon, "Spread", Value::Float(0.0));

    let mgr = alloc_actor(&mut world, ids.pool_mgr_cls, "PoolMgr_0", [0.0; 3], rot_zero(), &ids);
    write_prop(&mut world, ctrl, "ResourcePoolManager", Value::Object(Some(mgr)));
    write_prop(&mut world, ctrl, "Pawn", Value::Object(Some(maya)));
    write_prop(&mut world, maya, "Controller", Value::Object(Some(ctrl)));
    write_prop(&mut world, maya, "Weapon", Value::Object(Some(weapon)));
    let _maya_hp = attach_pool(&mut world, mgr, 0, 1, maya, "HealthPool", ids.health_pool_cls, 120.0, 120.0, &ids);
    let _maya_sh = attach_pool(&mut world, mgr, 1, 2, maya, "ShieldPool", ids.shield_pool_cls, 60.0, 60.0, &ids);
    let _enemy_hp = attach_pool(&mut world, mgr, 2, 3, enemy, "HealthPool", ids.health_pool_cls, 100.0, 100.0, &ids);
    write_prop(&mut world, enemy, "Health", Value::Int(100));
    write_prop(&mut world, enemy, "MaxHealth", Value::Int(100));

    // weapon_override = false so GameplayWorld auto-resolves Pistol_0 from Maya's equipped Weapon slot!
    let gw = GameplayWorld::new(
        world,
        flat_arena(),
        empty_nav(),
        Gun::new(Err(crate::weapon::equipped_weapon())),
        false,
    )
    .unwrap()
    .with_player_handles(Some(ctrl), Some(maya));

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 82.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_gameplay_world(Box::new(gw));

    // Fire at the enemy straight ahead along +X.
    let fire = PlayInput { fire: true, ..PlayInput::default() };
    let snap = sim.step(&[HostCommand::Play(fire)], FRAME_60).unwrap();
    assert_eq!(snap.arms_action, Some(ArmsAction::Fire));
    let hud = snap.hud.as_ref().expect("hud must be populated");
    assert_eq!(hud.health, Some(120.0));
    assert_eq!(hud.shield, Some(60.0));
    assert_eq!(hud.ammo_in_clip, Some(3));
    assert_eq!(hud.ammo_clip_size, Some(4));

    {
        let stats_ref = stats.borrow();
        let shots = &stats_ref.shots;
        assert_eq!(shots.len(), 1);
        let hit = shots[0].0.hit.expect("shot must strike the enemy pawn");
        assert_eq!(hit.brush, PAWN_HIT_BRUSH_SENTINEL);
        assert!(shots[0].1.contains("Bandit_0"), "unexpected shot label: {}", shots[0].1);
    }

    // Press R to reload: emits ArmsAction::Reload and HUD reports reloading.
    let reload_snap = sim
        .step(
            &[
                HostCommand::Play(PlayInput::default()),
                HostCommand::PlayActions(PlayActions::new(false, true, false)),
            ],
            FRAME_60,
        )
        .unwrap();
    assert_eq!(reload_snap.arms_action, Some(ArmsAction::Reload));
    assert!(reload_snap.hud.as_ref().unwrap().reloading);
}

#[test]
fn play_world_interact_prompt_and_phaselock_and_pawn_snapshots_work_together() {
    let (mut world, ids) = build_synthetic_world(ParityMode::Off);
    let _wi = alloc_world_info(&mut world, &ids);
    let ctrl = alloc_actor(&mut world, ids.controller_cls, "WillowPC_0", [0.0; 3], rot_zero(), &ids);
    let maya = alloc_actor(&mut world, ids.player_pawn_cls, "MayaPawn_0", [0.0, 0.0, 82.0], rot_zero(), &ids);
    let _enemy = alloc_actor(&mut world, ids.enemy_pawn_cls, "Raider_0", [260.0, 0.0, 82.0], rot_zero(), &ids);
    let pickup = alloc_actor(&mut world, ids.pickup_cls, "LootBox_0", [120.0, 0.0, 140.0], rot_zero(), &ids);
    attach_cylinder(&mut world, pickup, 24.0, 24.0, &ids);
    let skill = alloc_actor(&mut world, ids.skill_cls, "Phaselock_0", [0.0; 3], rot_zero(), &ids);
    let cd_pool = world.vm.space.alloc(ids.pool_cls, "CooldownPool_0", None, Origin::Runtime).unwrap();
    write_prop(&mut world, cd_pool, "CurrentValue", Value::Float(0.0));
    write_prop(&mut world, cd_pool, "MaxValue", Value::Float(13.0));
    write_prop(&mut world, pickup, "bPickupable", Value::Bool(true));
    write_prop(&mut world, ctrl, "Pawn", Value::Object(Some(maya)));
    write_prop(&mut world, ctrl, "CurrentSeenPickupable", Value::Object(Some(pickup)));
    write_prop(&mut world, ctrl, "ActionSkillCooldownPool", Value::Object(Some(cd_pool)));
    write_prop(&mut world, maya, "Controller", Value::Object(Some(ctrl)));

    let gw = GameplayWorld::new(
        world,
        flat_arena(),
        empty_nav(),
        Gun::new(Ok(synthetic_gun_stats())),
        true,
    )
    .unwrap()
    .with_player_handles(Some(ctrl), Some(maya))
    .with_phaselock(Some(skill), Some(cd_pool));

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 82.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_gameplay_world(Box::new(gw));

    // First idle step: aimed pickup prompt and pawn snapshots (hidden Maya, visible Raider, LootBox marker).
    let snap = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    let hud = snap.hud.as_ref().unwrap();
    assert!(
        hud.target_prompt.as_deref().is_some_and(|p| p.contains("LootBox_0")),
        "expected LootBox_0 prompt, got {:?}",
        hud.target_prompt
    );
    let snaps = snap.pawn_snapshots.as_ref().expect("pawn_snapshots must be populated");
    assert!(snaps.iter().any(|s| s.actor.path.contains("MayaPawn_0") && s.visible == Some(false)));
    assert!(
        snaps
            .iter()
            .any(|s| s.actor.path.contains("Raider_0") && s.visible != Some(false) && s.pose_state == PawnPoseState::Alive)
    );
    assert!(snaps.iter().any(|s| s.actor.path.contains("LootBox_0") && s.role == PawnRole::LootMarker));

    // Sync those snapshots into PawnLayer: enemy and loot marker spawn cleanly; hidden Maya stays invisible.
    let mut layer = PawnLayer::new(Vec::new());
    let report = layer.sync_snapshots(snaps, |s, placement| loot_marker_pawn(&s.actor.path, placement));
    assert_eq!(report.spawn_failed.len(), 0);
    assert_eq!(report.spawned.len(), snaps.len());
    assert_eq!(layer.len(), snaps.len());

    // Pressing E and F invokes HostInteract without panicking and surfaces any NotYet honestly on diagnostics.
    let after = sim
        .step(
            &[
                HostCommand::Play(PlayInput::default()),
                HostCommand::PlayActions(PlayActions::new(true, false, true)),
            ],
            FRAME_60,
        )
        .unwrap();
    let any_feedback = stats.borrow().interact_uses > 0
        || stats.borrow().phaselock_casts > 0
        || !after.diagnostics.is_empty();
    assert!(any_feedback, "E/F interaction must either succeed or surface an explicit diagnostic");
}

#[test]
fn gameplay_world_phaselock_refuses_friendly_sanctuary_npc_and_empty_air() {
    let (mut world, ids) = build_synthetic_world(ParityMode::Off);
    let _wi = alloc_world_info(&mut world, &ids);
    let ctrl = alloc_actor(&mut world, ids.controller_cls, "WillowPC_0", [0.0; 3], rot_zero(), &ids);
    let maya = alloc_actor(&mut world, ids.player_pawn_cls, "MayaPawn_0", [0.0, 0.0, 82.0], rot_zero(), &ids);
    // Friendly Sanctuary NPC (`WillowAIPawn` named `Marcus_0`) standing directly in front of Maya.
    let _marcus = alloc_actor(&mut world, ids.enemy_pawn_cls, "Marcus_0", [260.0, 0.0, 82.0], rot_zero(), &ids);
    let skill = alloc_actor(&mut world, ids.skill_cls, "Phaselock_0", [0.0; 3], rot_zero(), &ids);
    let cd_pool = world.vm.space.alloc(ids.pool_cls, "CooldownPool_0", None, Origin::Runtime).unwrap();
    write_prop(&mut world, cd_pool, "CurrentValue", Value::Float(0.0));
    write_prop(&mut world, cd_pool, "MaxValue", Value::Float(13.0));
    write_prop(&mut world, ctrl, "Pawn", Value::Object(Some(maya)));
    write_prop(&mut world, ctrl, "ActionSkillCooldownPool", Value::Object(Some(cd_pool)));
    write_prop(&mut world, maya, "Controller", Value::Object(Some(ctrl)));

    let gw = GameplayWorld::new(
        world,
        flat_arena(),
        empty_nav(),
        Gun::new(Ok(synthetic_gun_stats())),
        true,
    )
    .unwrap()
    .with_player_handles(Some(ctrl), Some(maya))
    .with_phaselock(Some(skill), Some(cd_pool));

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 82.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_gameplay_world(Box::new(gw));

    // Marcus must be classified as non-enemy (PawnRole::Pawn) and pressing F must NOT phaselock him or trigger cooldown.
    let snap = sim
        .step(
            &[
                HostCommand::Play(PlayInput::default()),
                HostCommand::PlayActions(PlayActions::new(false, false, true)),
            ],
            FRAME_60,
        )
        .unwrap();
    let snaps = snap.pawn_snapshots.as_ref().expect("pawn_snapshots");
    assert!(
        snaps.iter().any(|s| s.actor.path.contains("Marcus_0") && s.role == PawnRole::Pawn),
        "friendly Sanctuary NPC must not be classified as PawnRole::Enemy: {snaps:?}"
    );
    assert_eq!(stats.borrow().phaselock_casts, 0, "friendly Sanctuary NPC must never be phaselocked");
    assert!(snap.phaselock_orb.is_none());
    assert!(snap.interact_prompt.is_none(), "no NO TARGET banner on miss");
    assert_eq!(
        snap.arms_action,
        Some(ArmsAction::PhaselockMiss),
        "GameplayWorld Phaselock miss must trigger ArmsAction::PhaselockMiss"
    );
    let pl_hud = snap.hud.as_ref().and_then(|h| h.phaselock.as_ref()).expect("Fizzled HUD state");
    assert_eq!(pl_hud.state_name.as_deref(), Some("Fizzled"));
    assert!(!pl_hud.lifted && pl_hud.on_cooldown);
    assert_eq!(pl_hud.cooldown_remaining, Some(13.0));
    assert_eq!(pl_hud.cooldown_max, Some(13.0));

    // Mid-fizzle (0.5 s = 30 ticks): pool drains at 1.0 /s to ~12.5 s and re-pressing F is blocked!
    let mut mid = snap;
    for _ in 0..30 {
        mid = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    }
    let mid_pl = mid.hud.as_ref().and_then(|h| h.phaselock.as_ref()).expect("mid-fizzle HUD state");
    assert_eq!(mid_pl.state_name.as_deref(), Some("Fizzled"));
    assert!(!mid_pl.lifted && mid_pl.on_cooldown);
    assert!(
        mid_pl.cooldown_remaining.is_some_and(|r| (r - 12.5).abs() < 0.05),
        "expected ~12.5 s remaining at t=0.5 s, got {:?}",
        mid_pl.cooldown_remaining
    );
    let blocked_repress = sim
        .step(
            &[
                HostCommand::Play(PlayInput::default()),
                HostCommand::PlayActions(PlayActions::new(false, false, true)),
            ],
            FRAME_60,
        )
        .unwrap();
    assert_ne!(
        blocked_repress.arms_action,
        Some(ArmsAction::PhaselockMiss),
        "re-pressing F during 1.0 s ReleaseBufferTime fizzle must be blocked"
    );

    // At t >= 1.0 s (30 more ticks = 61 ticks total): EndSkill snaps cooldown immediately back to ready (None).
    let mut later = blocked_repress;
    for _ in 0..30 {
        later = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    }
    assert!(
        later.hud.as_ref().and_then(|h| h.phaselock.as_ref()).is_none(),
        "Fizzled cooldown must snap back to ready after 1.0 s ReleaseBufferTime, got {:?}",
        later.hud.as_ref().and_then(|h| h.phaselock.as_ref())
    );
}

#[test]
fn gameplay_world_phaselock_cooldown_not_clobbered_by_empty_press_and_fov_alignment() {
    let (mut world, ids) = build_synthetic_world(ParityMode::Off);
    let _wi = alloc_world_info(&mut world, &ids);
    let ctrl = alloc_actor(&mut world, ids.controller_cls, "WillowPC_0", [0.0; 3], rot_zero(), &ids);
    let maya = alloc_actor(&mut world, ids.player_pawn_cls, "MayaPawn_0", [0.0, 0.0, 82.0], rot_zero(), &ids);
    let skill = alloc_actor(&mut world, ids.skill_cls, "Phaselock_0", [0.0; 3], rot_zero(), &ids);
    let cd_pool = world.vm.space.alloc(ids.pool_cls, "CooldownPool_0", None, Origin::Runtime).unwrap();
    // Seed active cooldown (8.0 / 13.0 s remaining) with zero enemies in the world.
    write_prop(&mut world, cd_pool, "CurrentValue", Value::Float(8.0));
    write_prop(&mut world, cd_pool, "MaxValue", Value::Float(13.0));
    write_prop(&mut world, ctrl, "Pawn", Value::Object(Some(maya)));
    write_prop(&mut world, ctrl, "ActionSkillCooldownPool", Value::Object(Some(cd_pool)));
    write_prop(&mut world, maya, "Controller", Value::Object(Some(ctrl)));

    let gw = GameplayWorld::new(
        world,
        flat_arena(),
        empty_nav(),
        Gun::new(Ok(synthetic_gun_stats())),
        true,
    )
    .unwrap()
    .with_player_handles(Some(ctrl), Some(maya))
    .with_phaselock(Some(skill), Some(cd_pool))
    .with_fov_deg(crate::play::PLAY_DEFAULT_FOV_DEG);

    // Medium 1: GameplayWorld's HostInteract matches PlayWorld's 90 deg FOV and GD_Autoaim.Default parameters.
    assert!(
        (gw.interact().vertical_fov_deg() - crate::play::vertical_fov_deg_for(90.0)).abs() < 1e-6,
        "GameplayWorld vertical FOV must match vertical_fov_deg_for(90.0)"
    );
    assert_eq!(gw.interact().phaselock_auto_aim(), crate::loadout::phaselock_auto_aim());

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 82.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_gameplay_world(Box::new(gw));

    // Medium 2: pressing F into empty air while on cooldown must preserve real cooldown HUD state,
    // never emit PhaselockMiss, and never snap cooldown to 0.0 after 1.0 s!
    let snap = sim
        .step(
            &[
                HostCommand::Play(PlayInput::default()),
                HostCommand::PlayActions(PlayActions::new(false, false, true)),
            ],
            FRAME_60,
        )
        .unwrap();
    assert_ne!(snap.arms_action, Some(ArmsAction::PhaselockMiss));
    let pl_hud = snap
        .hud
        .as_ref()
        .and_then(|h| h.phaselock.as_ref())
        .expect("cooldown HUD state preserved");
    assert!(pl_hud.on_cooldown, "cooldown flag must remain true when pressing F into empty air");
    assert_ne!(
        pl_hud.state_name.as_deref(),
        Some("Fizzled"),
        "pressing F on real cooldown must not clobber HUD state with Fizzled"
    );
    assert!(
        pl_hud.cooldown_remaining.is_some_and(|r| r > 7.0 && r <= 8.0),
        "expected preserved cooldown remaining in (7.0, 8.0], got {:?}",
        pl_hud.cooldown_remaining
    );
    assert_eq!(stats.borrow().phaselock_casts, 0);

    // Advancing 1.1 s (66 ticks) must keep the real cooldown active (never snapping to 0.0 after 1.0 s)!
    let mut later = snap;
    for _ in 0..66 {
        later = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    }
    let later_pl = later
        .hud
        .as_ref()
        .and_then(|h| h.phaselock.as_ref())
        .expect("real cooldown must still be active after 1.1 s");
    assert!(later_pl.on_cooldown);
    assert!(
        later_pl.cooldown_remaining.is_some_and(|r| r > 6.5 && r <= 8.0),
        "real cooldown must stay active in (6.5, 8.0] and never snap to 0.0, got {:?}",
        later_pl.cooldown_remaining
    );
}

#[test]
fn play_world_down_constraints_gate_ffyl_and_apply_respawn_handoff() {
    // Scripted GameplayStep simulating Alive -> Downed (FFYL) -> BleedingOut -> RespawnHandoff.
    struct DownScript {
        cfg: DownConfig,
        phase: DownPhase,
        handoff_at: u64,
        dest_ref: ObjRef,
        exit_ref: ObjRef,
        last_req_fire: Rc<RefCell<bool>>,
        last_req_interact: Rc<RefCell<bool>>,
        last_req_phaselock: Rc<RefCell<bool>>,
    }

    impl GameplayStep for DownScript {
        fn step_gameplay(&mut self, req: &GameplayStepRequest) -> GameplayStepReply {
            *self.last_req_fire.borrow_mut() = req.fire_held;
            *self.last_req_interact.borrow_mut() = req.interact_pressed;
            *self.last_req_phaselock.borrow_mut() = req.phaselock_pressed;

            let mut handoff = None;
            if req.step == 1 {
                self.phase = DownPhase::Downed;
            } else if req.step == 3 {
                self.phase = DownPhase::BleedingOut;
            } else if req.step == self.handoff_at {
                self.phase = DownPhase::Alive;
                handoff = Some(RespawnHandoff {
                    source: StationSelectionSource::ActiveStation,
                    station_actor: None,
                    teleport_dest: self.dest_ref,
                    exit_point: self.exit_ref,
                    exit_point_index: 0,
                    location: [777.0, 222.0, 95.0],
                    rotation: Rotator::new(0, 8192, 0),
                    restored_health: Some(120.0),
                    max_health: Some(120.0),
                    restored_shield: Some(60.0),
                    max_shield: Some(60.0),
                    respawn_fee: Some(0),
                });
            }
            let constraints = DownConstraints::for_phase(self.phase, &self.cfg, false);
            GameplayStepReply {
                down_state: HostDownState { phase: self.phase, ..HostDownState::default() },
                down_constraints: constraints,
                respawn_handoff: handoff,
                hud: HudSnapshot { down_phase: self.phase, ..HudSnapshot::default() },
                ..GameplayStepReply::default()
            }
        }

        fn initial_frame(&self) -> WorldFrame {
            WorldFrame::default()
        }
        fn initial_pawn_snapshots(&self) -> Vec<WorldPawnSnapshot> {
            Vec::new()
        }
        fn initial_down_constraints(&self) -> DownConstraints {
            DownConstraints::for_phase(DownPhase::Alive, &self.cfg, false)
        }
        fn initial_hud(&self) -> HudSnapshot {
            HudSnapshot::default()
        }
        fn initial_ui(&self) -> Option<UiSnapshot> {
            None
        }
    }

    let mut space = ObjectSpace::new();
    let obj_cls = add_class(&mut space, "Core.Object", None, &[]);
    let dest_ref = space.alloc(obj_cls, "NewU_Dest", None, Origin::Runtime).unwrap();
    let exit_ref = space.alloc(obj_cls, "NewU_Exit", None, Origin::Runtime).unwrap();

    let cfg = DownConfig::default();
    let last_fire = Rc::new(RefCell::new(false));
    let last_interact = Rc::new(RefCell::new(false));
    let last_phaselock = Rc::new(RefCell::new(false));
    let ds = DownScript {
        cfg: cfg.clone(),
        phase: DownPhase::Alive,
        handoff_at: 5,
        dest_ref,
        exit_ref,
        last_req_fire: Rc::clone(&last_fire),
        last_req_interact: Rc::clone(&last_interact),
        last_req_phaselock: Rc::clone(&last_phaselock),
    };

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 90.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_gameplay_world(Box::new(ds));

    // Step 1 transitions into Downed (FFYL).
    let s1 = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    assert_eq!(sim.down_constraints().phase, DownPhase::Downed);
    assert_eq!(sim.mover().params.base_eye_height, FFYL_EYE_HEIGHT);
    assert!(
        (sim.mover().params.speed_fraction - MovementParams::maya().speed_fraction * FFYL_CRAWL_SPEED_SCALE).abs()
            < 1e-6
    );
    assert_eq!(s1.hud.as_ref().unwrap().down_phase, DownPhase::Downed);

    // Step 2 (in FFYL): pitch is clamped, fire stays allowed, interact & phaselock are gated off.
    let extreme_pitch = PlayInput {
        forward: true,
        jump: true,
        fire: true,
        pitch: 20000,
        ..PlayInput::default()
    };
    let s2 = sim
        .step(
            &[
                HostCommand::Play(extreme_pitch),
                HostCommand::PlayActions(PlayActions::new(true, true, true)),
            ],
            FRAME_60,
        )
        .unwrap();
    assert!(*last_fire.borrow(), "firing must stay allowed in FFYL for Second Wind");
    assert!(!*last_interact.borrow(), "interact must be disabled in FFYL");
    assert!(!*last_phaselock.borrow(), "Phaselock must be disabled in FFYL");
    let v2 = s2.view.unwrap();
    assert!(
        (cfg.ffyl_pitch_min..=cfg.ffyl_pitch_max).contains(&v2.rotation.pitch),
        "FFYL pitch must be clamped to {}..={}, got {}",
        cfg.ffyl_pitch_min,
        cfg.ffyl_pitch_max,
        v2.rotation.pitch
    );

    // Step 3 enters BleedingOut; Step 4 verifies firing is blocked during BleedingOut.
    sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    assert_eq!(sim.down_constraints().phase, DownPhase::BleedingOut);
    sim.step(&[HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() })], FRAME_60)
        .unwrap();
    assert!(!*last_fire.borrow(), "firing must be locked during BleedingOut");

    // Step 5 triggers RespawnHandoff -> Mover & ViewPose snap to New-U exit point and standing params return.
    let s5 = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    assert_eq!(stats.borrow().respawns, 1);
    assert!((sim.mover().location[0] - 777.0).abs() < 1e-3);
    assert!((sim.mover().location[1] - 222.0).abs() < 1e-3);
    assert!((sim.mover().location[2] - 95.0).abs() < 1e-3);
    assert_eq!(sim.mover().params.base_eye_height, MovementParams::maya().base_eye_height);
    let v5 = s5.view.unwrap();
    assert!((v5.eye[0] - 777.0).abs() < 1e-2);
    assert_eq!(v5.rotation.yaw, 8192);
}

#[test]
fn headless_ruffle_ui_steps_with_play_world_and_syncs_hud_vars_and_overlay_fallback() {
    let (mut world, ids) = build_synthetic_world(ParityMode::Off);
    let _wi = alloc_world_info(&mut world, &ids);
    let ctrl = alloc_actor(&mut world, ids.controller_cls, "WillowPC_0", [0.0; 3], rot_zero(), &ids);
    let maya = alloc_actor(&mut world, ids.player_pawn_cls, "MayaPawn_0", [0.0, 0.0, 82.0], rot_zero(), &ids);
    let mgr = alloc_actor(&mut world, ids.pool_mgr_cls, "PoolMgr_0", [0.0; 3], rot_zero(), &ids);
    write_prop(&mut world, ctrl, "ResourcePoolManager", Value::Object(Some(mgr)));
    write_prop(&mut world, ctrl, "Pawn", Value::Object(Some(maya)));
    write_prop(&mut world, maya, "Controller", Value::Object(Some(ctrl)));
    let _hp = attach_pool(&mut world, mgr, 0, 1, maya, "HealthPool", ids.health_pool_cls, 95.0, 120.0, &ids);
    let _sh = attach_pool(&mut world, mgr, 1, 2, maya, "ShieldPool", ids.shield_pool_cls, 45.0, 60.0, &ids);

    let mut gw = GameplayWorld::new(
        world,
        flat_arena(),
        empty_nav(),
        Gun::new(Ok(synthetic_gun_stats())),
        true,
    )
    .unwrap()
    .with_player_handles(Some(ctrl), Some(maya));

    let swf_bytes = build_synthetic_hud_swf();
    let desc = MovieDescriptor::new("synthetic_hud", swf_bytes);
    let handle = gw.load_ui_movie(&desc).unwrap();
    gw.watch_ui_variable(handle, "bootTag");
    gw.watch_ui_variable(handle, "ow_hud.health");
    gw.watch_ui_variable(handle, "ow_hud.max_health");
    gw.watch_ui_variable(handle, "ow_hud.ammo_in_clip");

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 82.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_gameplay_world(Box::new(gw));

    let snap = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    let ui = snap.ui.as_ref().expect("ui snapshot must be present");
    assert_eq!(ui.movies.len(), 1);
    assert_eq!(ui.movies[0].path, "synthetic_hud");
    assert!(ui.movies[0].frames_stepped >= 1);
    assert!(ui.total_callbacks >= 1, "expected fscommand callback from synthetic SWF");
    assert_eq!(ui.variables.get("bootTag"), Some(&AsValue::String("ok".into())));
    assert_eq!(ui.variables.get("ow_hud.health"), Some(&AsValue::Number(95.0)));
    assert_eq!(ui.variables.get("ow_hud.max_health"), Some(&AsValue::Number(120.0)));
    assert_eq!(ui.variables.get("ow_hud.ammo_in_clip"), Some(&AsValue::Number(4.0)));

    // Verify overlay fallback rects: debug HUD bars when hud=Some(..), crosshair-only when hud=None.
    let hud = snap.hud.as_ref().unwrap();
    let ident = Mat4::IDENTITY;
    let base_rects = overlay::rects(1280, 720, None, &ident);
    let with_hud_rects = overlay::rects_with_hud(1280, 720, None, Some(hud), &ident);
    let crosshair_only = overlay::rects_with_hud(1280, 720, None, None, &ident);
    assert!(with_hud_rects.len() > crosshair_only.len(), "debug HUD bars should appear when hud is provided");
    assert_eq!(crosshair_only.len(), base_rects.len(), "crosshair-only when no debug HUD bars are requested");
    assert!(with_hud_rects.len() <= overlay::MAX_RECTS);

    // Standalone HeadlessUiHost works cleanly without GameplayWorld (--no-world --ui-swf).
    let mut standalone = HeadlessUiHost::new();
    let h2 = standalone.load_movie(&desc).unwrap();
    standalone.watch_variable(h2, "bootTag");
    let mut bare = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 82.0], rot_zero()),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_headless_ui(standalone);
    let bare_snap = bare.step(&[], FRAME_60).unwrap();
    assert_eq!(
        bare_snap.ui.as_ref().unwrap().variables.get("bootTag"),
        Some(&AsValue::String("ok".into()))
    );
}

#[test]
fn non_finite_gameplay_request_is_refused_write_free_and_threaded_link_runs_script() {
    let (mut world, ids) = build_synthetic_world(ParityMode::Off);
    let _wi = alloc_world_info(&mut world, &ids);
    let ctrl = alloc_actor(&mut world, ids.controller_cls, "WillowPC_0", [0.0; 3], rot_zero(), &ids);
    let maya = alloc_actor(&mut world, ids.player_pawn_cls, "MayaPawn_0", [0.0, 0.0, 82.0], rot_zero(), &ids);
    write_prop(&mut world, ctrl, "Pawn", Value::Object(Some(maya)));
    write_prop(&mut world, maya, "Controller", Value::Object(Some(ctrl)));

    let mut gw = GameplayWorld::new(
        world,
        flat_arena(),
        empty_nav(),
        Gun::new(Ok(synthetic_gun_stats())),
        true,
    )
    .unwrap()
    .with_player_handles(Some(ctrl), Some(maya));

    let bad_req = GameplayStepRequest {
        step: 1,
        dt: DEFAULT_STEP_SECONDS,
        mover_location: [f64::NAN, 0.0, 82.0],
        mover_rotation: rot_zero(),
        mover_velocity: ZERO,
        eye: [0.0, 0.0, 152.0],
        fire_held: false,
        reload_pressed: false,
        interact_pressed: false,
        phaselock_pressed: false,
        fly_active: false,
        swap_gun: None,
        collision_toggles: Vec::new(),
        host_projectile_hits: Vec::new(),
    };
    let reply = gw.step_gameplay(&bad_req);
    assert_eq!(reply.world_frame.ticks, 0, "non-finite input must be refused write-free");
    assert!(!reply.diagnostics.is_empty());

    // Non-finite, negative, f32-overflowing, or empty-path host_projectile_hits must all be refused write-free.
    for (label, bad_hit) in [
        (
            "NaN damage",
            HostProjectileDamage {
                target_path: "Bandit_0".to_string(),
                damage: f64::NAN,
                is_crit: false,
                element: crate::weapon_firing_data::DamageElement::Fire,
            },
        ),
        (
            "infinite damage",
            HostProjectileDamage {
                target_path: "Bandit_0".to_string(),
                damage: f64::INFINITY,
                is_crit: false,
                element: crate::weapon_firing_data::DamageElement::Normal,
            },
        ),
        (
            "negative damage",
            HostProjectileDamage {
                target_path: "Bandit_0".to_string(),
                damage: -5.0,
                is_crit: false,
                element: crate::weapon_firing_data::DamageElement::Shock,
            },
        ),
        (
            "f32-overflowing damage",
            HostProjectileDamage {
                target_path: "Bandit_0".to_string(),
                damage: 1.0e300,
                is_crit: false,
                element: crate::weapon_firing_data::DamageElement::Explosive,
            },
        ),
        (
            "empty target_path",
            HostProjectileDamage {
                target_path: "   ".to_string(),
                damage: 25.0,
                is_crit: false,
                element: crate::weapon_firing_data::DamageElement::Normal,
            },
        ),
    ] {
        let bad_proj_req = GameplayStepRequest {
            step: 1,
            dt: DEFAULT_STEP_SECONDS,
            mover_location: [0.0, 0.0, 82.0],
            mover_rotation: rot_zero(),
            mover_velocity: ZERO,
            eye: [0.0, 0.0, 152.0],
            fire_held: false,
            reload_pressed: false,
            interact_pressed: false,
            phaselock_pressed: false,
            fly_active: false,
            swap_gun: None,
            collision_toggles: Vec::new(),
            host_projectile_hits: vec![bad_hit],
        };
        let bad_proj_reply = gw.step_gameplay(&bad_proj_req);
        assert_eq!(
            bad_proj_reply.world_frame.ticks, 0,
            "{label} in host_projectile_hits must be refused write-free"
        );
        assert!(
            !bad_proj_reply.diagnostics.is_empty(),
            "{label} in host_projectile_hits must emit preflight diagnostic"
        );
    }

    // Threaded GameplayWorldLink round-trips an extended PlayScript cleanly across the Send boundary.
    let (link, _summary): (GameplayWorldLink, LoadSummary) = GameplayWorldLink::spawn(Box::new(move || {
        let (mut w, ids) = build_synthetic_world(ParityMode::Off);
        let _wi = alloc_world_info(&mut w, &ids);
        let ctrl = alloc_actor(&mut w, ids.controller_cls, "WillowPC_0", [0.0; 3], rot_zero(), &ids);
        let maya = alloc_actor(&mut w, ids.player_pawn_cls, "MayaPawn_0", [0.0, 0.0, 82.0], rot_zero(), &ids);
        write_prop(&mut w, ctrl, "Pawn", Value::Object(Some(maya)));
        write_prop(&mut w, maya, "Controller", Value::Object(Some(ctrl)));
        let gw = GameplayWorld::new(
            w,
            flat_arena(),
            empty_nav(),
            Gun::new(Ok(synthetic_gun_stats())),
            true,
        )
        .map_err(|e| e.to_string())?
        .with_player_handles(Some(ctrl), Some(maya));
        Ok((gw, LoadSummary::default()))
    }))
    .unwrap();
    assert_eq!(link.initial_down_constraints().phase, DownPhase::Alive);

    let play_script = parse_play_script(
        "wait 0.1\n\
         0.2 1 0 f 0 shoot\n\
         reload 0.1\n",
    )
    .unwrap();
    let stats = run_headless_gameplay(
        flat_arena(),
        maya_mover([0.0, 0.0, 82.0], rot_zero()),
        play_script,
        &HEADLESS_FRAMES,
        Gun::new(Ok(synthetic_gun_stats())),
        Vec::new(),
        Some(Box::new(link)),
        None,
    )
    .unwrap();
    assert!(stats.finished);
    assert!(stats.steps > 0);
    assert!(!stats.shots.is_empty(), "expected at least one shot in scripted gameplay run");
    let text = stats_text(&stats);
    assert!(text.contains("play gameplay:"), "{text}");
}

#[test]
fn dead_and_non_resident_pawns_do_not_block_or_disable_shots_at_live_enemy() {
    let (mut world, ids) = build_synthetic_world(ParityMode::Off);
    let _wi = alloc_world_info(&mut world, &ids);
    let mgr = alloc_actor(&mut world, ids.pool_mgr_cls, "PoolMgr_0", [0.0; 3], rot_zero(), &ids);
    let ctrl = alloc_actor(&mut world, ids.controller_cls, "WillowPC_0", [0.0; 3], rot_zero(), &ids);
    let maya = alloc_actor(&mut world, ids.player_pawn_cls, "MayaPawn_0", [0.0, 0.0, 82.0], rot_zero(), &ids);

    // Three dead/deleting pawns directly in front of Maya along +X.
    let dead_flag = alloc_actor(&mut world, ids.enemy_pawn_cls, "CorpseFlag_0", [140.0, 0.0, 82.0], rot_zero(), &ids);
    write_prop(&mut world, dead_flag, "bIsDead", Value::Bool(true));
    let _ = attach_pool(&mut world, mgr, 0, 1, dead_flag, "HealthPool", ids.health_pool_cls, 50.0, 100.0, &ids);

    let zero_hp = alloc_actor(&mut world, ids.enemy_pawn_cls, "CorpseZeroHp_0", [190.0, 0.0, 82.0], rot_zero(), &ids);
    let _ = attach_pool(&mut world, mgr, 1, 2, zero_hp, "HealthPool", ids.health_pool_cls, 0.0, 100.0, &ids);

    let deleting = alloc_actor(&mut world, ids.enemy_pawn_cls, "CorpseDelete_0", [240.0, 0.0, 82.0], rot_zero(), &ids);
    write_prop(&mut world, deleting, "bDeleteMe", Value::Bool(true));
    let _ = attach_pool(&mut world, mgr, 2, 3, deleting, "HealthPool", ids.health_pool_cls, 100.0, 100.0, &ids);

    // One non-resident stand-in pawn (non-Runtime origin with cleared slots -> check_resident_read_only returns NotYet).
    let standin = world
        .vm
        .space
        .alloc(
            ids.enemy_pawn_cls,
            "NonResidentStandIn_0",
            None,
            Origin::Default { class: ids.enemy_pawn_cls },
        )
        .unwrap();
    world.vm.space.heap.get_mut(standin).unwrap().slots.clear();
    world.actors().borrow_mut().place(standin).unwrap();

    // Live enemy behind all three corpses along +X.
    let live = alloc_actor(&mut world, ids.enemy_pawn_cls, "LiveBandit_0", [350.0, 0.0, 82.0], rot_zero(), &ids);
    let _ = attach_pool(&mut world, mgr, 3, 4, live, "HealthPool", ids.health_pool_cls, 100.0, 100.0, &ids);

    write_prop(&mut world, ctrl, "ResourcePoolManager", Value::Object(Some(mgr)));
    write_prop(&mut world, ctrl, "Pawn", Value::Object(Some(maya)));
    write_prop(&mut world, maya, "Controller", Value::Object(Some(ctrl)));

    let gw = GameplayWorld::new(
        world,
        flat_arena(),
        empty_nav(),
        Gun::new(Ok(synthetic_gun_stats())),
        true,
    )
    .unwrap()
    .with_player_handles(Some(ctrl), Some(maya));

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 82.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_gameplay_world(Box::new(gw));

    let snap = sim
        .step(&[HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() })], FRAME_60)
        .unwrap();

    // Non-resident pawn is surfaced honestly in diagnostics without disabling shooting at live enemies.
    assert!(
        snap.diagnostics.iter().any(|d| d.subsystem == "weapon_targets" && d.not_yet),
        "expected weapon_targets NotYet diagnostic for non-resident pawn, got {:?}",
        snap.diagnostics
    );
    let stats_ref = stats.borrow();
    assert_eq!(stats_ref.shots.len(), 1);
    let hit = stats_ref.shots[0].0.hit.expect("shot must pass through corpses and hit live enemy");
    assert_eq!(hit.brush, PAWN_HIT_BRUSH_SENTINEL);
    assert!(
        stats_ref.shots[0].1.contains("LiveBandit_0"),
        "dead/deleting pawns must not absorb hits; got label {:?}",
        stats_ref.shots[0].1
    );
}

#[test]
fn interact_without_hud_takes_aimed_pickup_instead_of_touched_decoy() {
    let (mut world, ids) = build_synthetic_world(ParityMode::Off);
    let _wi = alloc_world_info(&mut world, &ids);
    let ctrl = alloc_actor(&mut world, ids.controller_cls, "WillowPC_0", [0.0; 3], rot_zero(), &ids);
    let maya = alloc_actor(&mut world, ids.player_pawn_cls, "MayaPawn_0", [0.0, 0.0, 82.0], rot_zero(), &ids);
    let decoy = alloc_actor(&mut world, ids.pickup_cls, "DecoyLoot_0", [-100.0, 0.0, 82.0], rot_zero(), &ids);
    let aimed = alloc_actor(&mut world, ids.pickup_cls, "AimedLoot_0", [120.0, 0.0, 140.0], rot_zero(), &ids);
    attach_cylinder(&mut world, decoy, 24.0, 24.0, &ids);
    attach_cylinder(&mut world, aimed, 24.0, 24.0, &ids);
    write_prop(&mut world, decoy, "bPickupable", Value::Bool(true));
    write_prop(&mut world, aimed, "bPickupable", Value::Bool(true));

    // Link 7 scenario without myHUD: myHUD = None, CurrentSeenPickupable = None, CurrentTouchedPickupable = decoy.
    write_prop(&mut world, ctrl, "Pawn", Value::Object(Some(maya)));
    write_prop(&mut world, ctrl, "myHUD", Value::Object(None));
    write_prop(&mut world, ctrl, "CurrentSeenPickupable", Value::Object(None));
    write_prop(&mut world, ctrl, "CurrentTouchedPickupable", Value::Object(Some(decoy)));
    write_prop(&mut world, maya, "Controller", Value::Object(Some(ctrl)));

    // Register synthetic `WillowPlayerController.PickupSomething(bEquip)` that honors CurrentSeenPickupable over
    // CurrentTouchedPickupable, marks the chosen pickup destroyed, and records which ObjRef was taken.
    let taken_ref: Rc<RefCell<Option<ObjRef>>> = Rc::new(RefCell::new(None));
    let taken_capture = Rc::clone(&taken_ref);
    {
        let key = "test.WillowGame.WillowPlayerController.PickupSomething".to_string();
        let mut decl = FunctionDecl::script(
            ObjectPath::parse("WillowGame.WillowPlayerController.PickupSomething").expect("func path"),
        );
        decl.owner = Some(ids.controller_cls);
        decl.native_key = Some(key.clone());
        let param_name = world.vm.space.names.intern("bEquip");
        decl.params.push(PropertyDecl::new(param_name, PropKind::Bool));
        let fid = world.vm.declare_function(decl).unwrap();
        world
            .vm
            .register_native(
                &key,
                Rc::new(move |c: &mut NativeCall<'_>| {
                    let pc = c.this.expect("controller");
                    let cls = c.vm.space.heap.get(pc)?.class;
                    let read_slot = |vm: &Vm, field: &str| -> Option<ObjRef> {
                        let p = vm.space.prop(cls, field)?;
                        match vm.space.read(pc, PropAddr::scalar(p)).ok()? {
                            Value::Object(r) => *r,
                            _ => None,
                        }
                    };
                    let chosen = read_slot(c.vm, "CurrentSeenPickupable")
                        .or_else(|| read_slot(c.vm, "CurrentTouchedPickupable"));
                    *taken_capture.borrow_mut() = chosen;
                    if let Some(p) = chosen {
                        let p_cls = c.vm.space.heap.get(p)?.class;
                        if let Some(del) = c.vm.space.prop(p_cls, "bDeleteMe") {
                            c.vm.space.write(p, PropAddr::scalar(del), Value::Bool(true))?;
                        }
                        if let Some(pick) = c.vm.space.prop(p_cls, "bPickupable") {
                            c.vm.space.write(p, PropAddr::scalar(pick), Value::Bool(false))?;
                        }
                    }
                    Ok(Value::None)
                }),
            )
            .unwrap();
        world.vm.declare_method(ids.controller_cls, "PickupSomething", None, fid).unwrap();
    }

    let gw = GameplayWorld::new(
        world,
        flat_arena(),
        empty_nav(),
        Gun::new(Ok(synthetic_gun_stats())),
        true,
    )
    .unwrap()
    .with_player_handles(Some(ctrl), Some(maya));

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 82.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_gameplay_world(Box::new(gw));

    // Press E while looking straight at AimedLoot_0: must take AimedLoot_0, NOT DecoyLoot_0.
    let snap = sim
        .step(
            &[
                HostCommand::Play(PlayInput::default()),
                HostCommand::PlayActions(PlayActions::new(true, false, false)),
            ],
            FRAME_60,
        )
        .unwrap();

    assert_eq!(
        *taken_ref.borrow(),
        Some(aimed),
        "E without myHUD must take aimed pickup over touched decoy; diagnostics={:?}",
        snap.diagnostics
    );
    assert_eq!(stats.borrow().interact_uses, 1);
    let status = snap.hud.as_ref().and_then(|h| h.interact_status.as_deref()).unwrap_or("");
    assert!(status.contains("AimedLoot_0"), "expected AimedLoot_0 in interact_status, got {status:?}");
}

#[test]
fn respawn_handoff_and_authoritative_teleport_lift_out_of_solid_on_floor_resting_exit() {
    struct FloorExitScript {
        cfg: DownConfig,
        dest_ref: ObjRef,
        exit_ref: ObjRef,
    }

    impl GameplayStep for FloorExitScript {
        fn step_gameplay(&mut self, req: &GameplayStepRequest) -> GameplayStepReply {
            // Exact floor_z (0.0) + Maya half_height (80.0) = 80.0, which CollisionWorld::trace treats as start_solid.
            let respawn_handoff = if req.step == 1 {
                Some(RespawnHandoff {
                    source: StationSelectionSource::ActiveStation,
                    station_actor: None,
                    teleport_dest: self.dest_ref,
                    exit_point: self.exit_ref,
                    exit_point_index: 0,
                    location: [400.0, 50.0, 80.0],
                    rotation: Rotator::new(0, 0, 0),
                    restored_health: Some(120.0),
                    max_health: Some(120.0),
                    restored_shield: Some(60.0),
                    max_shield: Some(60.0),
                    respawn_fee: Some(0),
                })
            } else {
                None
            };
            let authoritative_teleport = if req.step == 8 {
                Some(([600.0f32, -50.0, 80.0], Rotator::new(0, 0, 0)))
            } else {
                None
            };
            GameplayStepReply {
                down_constraints: DownConstraints::for_phase(DownPhase::Alive, &self.cfg, false),
                respawn_handoff,
                authoritative_teleport,
                ..GameplayStepReply::default()
            }
        }
        fn initial_frame(&self) -> WorldFrame {
            WorldFrame::default()
        }
        fn initial_pawn_snapshots(&self) -> Vec<WorldPawnSnapshot> {
            Vec::new()
        }
        fn initial_down_constraints(&self) -> DownConstraints {
            DownConstraints::for_phase(DownPhase::Alive, &self.cfg, false)
        }
        fn initial_hud(&self) -> HudSnapshot {
            HudSnapshot::default()
        }
        fn initial_ui(&self) -> Option<UiSnapshot> {
            None
        }
    }

    let mut space = ObjectSpace::new();
    let obj_cls = add_class(&mut space, "Core.Object", None, &[]);
    let dest_ref = space.alloc(obj_cls, "NewU_Dest", None, Origin::Runtime).unwrap();
    let exit_ref = space.alloc(obj_cls, "NewU_Exit", None, Origin::Runtime).unwrap();
    let script = FloorExitScript { cfg: DownConfig::default(), dest_ref, exit_ref };

    let arena = flat_arena();
    let shape = MovementParams::maya().shape;
    // Confirm z = 80.0 (floor_z + Maya half_height 80.0) is indeed start_solid against the z = 0.0 floor.
    assert!(arena.trace(&shape, [400.0, 50.0, 80.0], [400.0, 50.0, 80.0]).start_solid);

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 90.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_gameplay_world(Box::new(script));

    // Step 1: RespawnHandoff at floor-resting z = 80.0 must lift out of solid so Maya is not pinned.
    sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    assert!(
        sim.mover().location[2] > 80.0,
        "respawn must lift above floor-resting z=80.0, got {}",
        sim.mover().location[2]
    );
    assert!(
        !arena.trace(&shape, sim.mover().location, sim.mover().location).start_solid,
        "mover must not remain in start_solid after respawn"
    );

    // Steps 2..=7: walking forward moves cleanly along +X (not pinned).
    let start_x = sim.mover().location[0];
    let forward = PlayInput { forward: true, ..PlayInput::default() };
    for _ in 0..6 {
        sim.step(&[HostCommand::Play(forward)], FRAME_60).unwrap();
    }
    assert!(
        sim.mover().location[0] > start_x + 2.0,
        "mover should walk freely after respawn lift; start={start_x}, now={}",
        sim.mover().location[0]
    );

    // Step 8: authoritative_teleport to floor-resting [600, -50, 80] must also lift out of solid.
    sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    assert!(
        sim.mover().location[2] > 80.0,
        "authoritative_teleport must lift above floor-resting z=80.0, got {}",
        sim.mover().location[2]
    );
    assert!(
        !arena.trace(&shape, sim.mover().location, sim.mover().location).start_solid,
        "mover must not remain in start_solid after authoritative_teleport"
    );
    let tp_x = sim.mover().location[0];
    for _ in 0..6 {
        sim.step(&[HostCommand::Play(forward)], FRAME_60).unwrap();
    }
    assert!(
        sim.mover().location[0] > tp_x + 2.0,
        "mover should walk freely after authoritative_teleport lift; start={tp_x}, now={}",
        sim.mover().location[0]
    );
}

#[test]
fn g4_loadout_switching_firing_phaselock_and_script_directives() {
    use crate::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
    use crate::sim::LoadoutHudView;

    let make_slot = |title: &str, mfg: &str, fam: WeaponFamily, clip: i32| {
        let mut ws = WeaponStats::new(25.0, 0.1, Some(1.0), Some(4000.0));
        ws.clip_size = Some(clip);
        ws.initial_clip = Some(clip);
        ws.reload_time = Some(1.2);
        LoadoutSlot::new(title, mfg, fam, "Rare", 8, ws, GestaltParts::default())
    };

    let loadout = PlayLoadout::new(vec![
        make_slot("Test Pistol", "Vladof", WeaponFamily::Pistol, 12),
        make_slot("Test SMG", "Dahl", WeaponFamily::Smg, 24),
        make_slot("Test Rifle", "Jakobs", WeaponFamily::AssaultRifle, 16),
        make_slot("Test Shotgun", "Tediore", WeaponFamily::Shotgun, 6),
    ]);

    // 1. Extended play script parser supports `slot <1-4>` and `fire`.
    let parsed = parse_play_script(
        "\
        slot 2 0.05 equip smg
        fire 0.05 shoot smg
        slot 4 0.05 equip shotgun
        phaselock 0.05 cast orb
        ",
    )
    .expect("parse extended g4 play script");
    assert_eq!(parsed.segments.len(), 4);
    assert_eq!(parsed.actions_for(0).slot_select, Some(2));
    assert!(parsed.segments[1].fire);
    assert_eq!(parsed.actions_for(2).slot_select, Some(4));
    assert!(parsed.actions_for(3).phaselock);

    // 2. Scripted PlayWorld with loadout switches slots, fires (emitting ShotVfxEvent + recoil), and casts Phaselock
    //    against a hostile enemy in clear view (never spawning a fake mid-air orb when empty).
    let enemy_snap = WorldPawnSnapshot::from_actor(crate::world::PawnActor {
        path: "TestArena.TheWorld.PersistentLevel.BanditRaider_0".to_string(),
        class: "WillowGame.WillowAIPawn".to_string(),
        archetype: None,
        location: [600.0, 0.0, 90.0],
        rotation: rot_zero(),
    })
    .with_role(PawnRole::Enemy)
    .with_pose_state(PawnPoseState::Alive);
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 90.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_loadout(loadout.clone())
    .with_pawn_snapshots(vec![enemy_snap])
    .with_play_script(parsed);

    let mut saw_slot_2 = false;
    let mut saw_shot_vfx = false;
    let mut saw_feel = false;
    let mut saw_slot_4 = false;
    let mut saw_orb = false;
    let mut last_hud: Option<LoadoutHudView> = None;
    for _ in 0..40 {
        let snap = sim.step(&[], FRAME_60).unwrap();
        if snap.active_weapon_slot == Some(1) {
            saw_slot_2 = true;
        }
        if snap.active_weapon_slot == Some(3) {
            saw_slot_4 = true;
        }
        if !snap.shot_vfx.is_empty() {
            saw_shot_vfx = true;
        }
        if snap.weapon_feel_offset != ([0.0; 3], [0.0; 3]) {
            saw_feel = true;
        }
        if snap.phaselock_orb.is_some() {
            saw_orb = true;
        }
        if snap.loadout_hud.is_some() {
            last_hud = snap.loadout_hud.clone();
        }
        if snap.finished {
            break;
        }
    }
    assert!(saw_slot_2, "scripted `slot 2` must select index 1");
    assert!(saw_shot_vfx, "scripted `fire` must emit ShotVfxEvent");
    assert!(saw_feel, "firing / switching must drive WeaponFeel offset");
    assert!(saw_slot_4, "scripted `slot 4` must select index 3");
    assert!(saw_orb, "scripted `phaselock` must spawn PhaselockOrb in Snapshot");
    let hud_view = last_hud.expect("loadout HUD view");
    assert_eq!(hud_view.slot_index, 3);
    assert_eq!(hud_view.slot_count, 4);
    assert_eq!(hud_view.weapon_family, WeaponFamily::Shotgun);
    assert!(hud_view.phaselock_label.contains("ACTIVE"));
    assert!(hud_view.phaselock.lifted, "LoadoutHudView must mirror live Phaselock active state");

    // Firing widens crosshair bloom on LoadoutHudView and switching slots resets it.
    let bl2_state = crate::hud_movie::Bl2HudState::from_play_snapshots(None, Some(&hud_view));
    assert_eq!(bl2_state.weapon_family, WeaponFamily::Shotgun);
    assert!(bl2_state.skill_active_remaining.is_some());
    assert_eq!(bl2_state.skill_cooldown_remaining, 1.0);

    // 3. Interactive InputCollector captures Digit1..Digit4 and mouse wheel scroll through ActionBridge.
    let bridge = ActionBridge::default();
    let mut collector = InputCollector::new(true).with_action_bridge(bridge.clone());
    collector.set_look(true);
    collector.key(KeyCode::Digit3, true, false, false);
    let _ = collector.take();
    let actions = bridge.take();
    assert_eq!(actions.slot_select, Some(3));
    assert_eq!(actions.slot_cycle, 0);

    collector.window_event(&winit::event::WindowEvent::MouseWheel {
        device_id: winit::event::DeviceId::dummy(),
        delta: winit::event::MouseScrollDelta::LineDelta(0.0, -1.0),
        phase: winit::event::TouchPhase::Moved,
    });
    let _ = collector.take();
    let wheel_actions = bridge.take();
    assert_eq!(wheel_actions.slot_cycle, 1);

    // 4. First-person overlay omits the grey placeholder block when 3D viewmodels are active and renders compact HUD.
    let vp = Mat4::IDENTITY;
    let rects = overlay::rects_first_person(1280, 720, None, None, Some(&hud_view), true, false, &vp);
    assert!(rects.len() > 20, "compact HUD text + crosshair should emit rects, got {}", rects.len());
    assert!(
        !rects.iter().any(|r| r.srgb == [70, 72, 76, 255]),
        "grey placeholder gun body must be omitted when 3D viewmodels are active"
    );

    // 5. Fallback overlay is completely suppressed when BL2's real Scaleform HUD is active.
    assert!(
        overlay::rects_first_person_gated(1280, 720, None, None, Some(&hud_view), true, true, false, &vp).is_empty()
    );
}

#[test]
fn u4_play_loadout_drives_crosshair_bloom_and_windowed_ui_bl2_hud_state() {
    use crate::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
    use crate::play::ui_layer::WindowedUiLayer;
    use ow_ui::movie::MovieDescriptor;

    let make_slot = |title: &str, fam: WeaponFamily, clip: i32| {
        let mut ws = WeaponStats::new(25.0, 0.1, Some(1.0), Some(4000.0));
        ws.clip_size = Some(clip);
        ws.initial_clip = Some(clip);
        ws.reload_time = Some(1.0);
        LoadoutSlot::new(title, "Vladof", fam, "Rare", 8, ws, GestaltParts::default())
    };
    let loadout = PlayLoadout::new(vec![
        make_slot("Bloom Pistol", WeaponFamily::Pistol, 12),
        make_slot("Bloom Shotgun", WeaponFamily::Shotgun, 6),
    ]);
    let script = parse_play_script("fire 0.15\nwait 0.25\nslot 2 0.10\n").unwrap();
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 90.0], rot_zero()),
        None,
        stats,
    )
        .with_loadout(loadout)
        .with_play_script(script);

    let mut peak_bloom = 0.0f32;
    let mut bloom_after_wait = 1.0f32;
    let mut bloom_after_swap = 1.0f32;
    let mut ammo_dropped = false;
    for _ in 0..40 {
        let snap = sim.step(&[], FRAME_60).unwrap();
        if let Some(lh) = &snap.loadout_hud {
            if lh.slot_index == 0 {
                if lh.crosshair_bloom > peak_bloom {
                    peak_bloom = lh.crosshair_bloom;
                }
                if lh.ammo_in_clip.is_some_and(|c| c < 12) {
                    ammo_dropped = true;
                }
                bloom_after_wait = lh.crosshair_bloom;
            } else if lh.slot_index == 1 {
                bloom_after_swap = lh.crosshair_bloom;
            }
        }
        if snap.finished {
            break;
        }
    }
    assert!(ammo_dropped, "firing pistol must decrement ammo_in_clip on LoadoutHudView");
    assert!(peak_bloom > 0.3, "firing must widen crosshair_bloom, got {peak_bloom}");
    assert!(bloom_after_wait < peak_bloom, "crosshair_bloom must decay after firing");
    assert_eq!(bloom_after_swap, 0.0, "switching weapon slots must reset crosshair_bloom");

    // Pre-attach WindowedUiLayer queued with a BL2 HUD descriptor reports queued state cleanly.
    let layer = WindowedUiLayer::with_bl2_hud_movie(
        MovieDescriptor::new("UI_HUD/HUD.swf", b"FWS\x09\x08\x00\x00\x00".to_vec()),
        std::collections::BTreeMap::new(),
    );
    assert!(layer.has_bl2_hud());
    assert!(layer.has_active_movies());
    assert!(!layer.is_bl2_hud_ready(), "not ready before GPU attach + movie boot");
}

#[test]
fn gameplay_world_binds_blink_and_leviathan_gate_in_off_and_populates_initial_hud_health() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};

    let (mut world, ids) = build_synthetic_world(ParityMode::Off);
    let _wi = alloc_world_info(&mut world, &ids);
    let ctrl = alloc_actor(&mut world, ids.controller_cls, "PC_0", [0.0, 0.0, 90.0], rot_zero(), &ids);
    let pawn = alloc_actor(&mut world, ids.player_pawn_cls, "Maya_0", [0.0, 0.0, 90.0], rot_zero(), &ids);
    let mgr = alloc_actor(&mut world, ids.pool_mgr_cls, "RPM_0", [0.0, 0.0, 90.0], rot_zero(), &ids);
    write_prop(&mut world, ctrl, "Pawn", Value::Object(Some(pawn)));
    write_prop(&mut world, ctrl, "ResourcePoolManager", Value::Object(Some(mgr)));
    write_prop(&mut world, pawn, "Controller", Value::Object(Some(ctrl)));
    attach_pool(&mut world, mgr, 0, 1, pawn, "HealthPool", ids.health_pool_cls, 90.4, 90.4, &ids);

    let gw = GameplayWorld::new(
        world,
        flat_arena(),
        NavMap::new(Vec::new()),
        Gun::new(Ok(WeaponStats::new(10.0, 0.1, Some(1.0), Some(1000.0)))),
        true,
    )
    .expect("GameplayWorld::new in Off")
    .with_player_handles(Some(ctrl), Some(pawn));

    // 1. Both presentation/offline-telemetry natives are bound in Off.
    assert!(gw.world().vm.is_bound_in("Engine", "SkeletalMeshComponent.Blink(float,float)"));
    assert!(gw.world().vm.is_bound_in("WillowGame", "WillowLeviathanService.IsLeviathanEnabled()"));

    // 2. Live player pawn health/shield is populated on frame 0 (`initial_hud()`), before step 1.
    let init_hud = gw.initial_hud();
    assert_eq!(init_hud.health, Some(90.4));
    assert_eq!(init_hud.max_health, Some(90.4));
    assert_eq!(init_hud.shield, None);

    // 3. Direct invocation of Blink and IsLeviathanEnabled through synthetic packages.
    let mut engine = ScriptToy::with_imports(&["Class", "Function", "FloatProperty", "BoolProperty"]);
    let obj = engine.class("Object", 0);
    let _actor = engine.class("Actor", obj);
    let skel = engine.class("SkeletalMeshComponent", obj);
    const FUNC_NATIVE: u32 = 0x0400;
    engine.function(
        skel,
        "Blink",
        &[Param::new("Float", "CloseTime"), Param::new("Float", "OpenTime")],
        None,
        &[],
        &FunctionSpec::new(FUNC_NATIVE, "Blink"),
        |_| None,
    );
    let mut willow = ScriptToy::with_imports(&["Class", "Function", "BoolProperty"]);
    let w_obj = willow.class("Object", 0);
    let lev = willow.class("WillowLeviathanService", w_obj);
    willow.function(
        lev,
        "IsLeviathanEnabled",
        &[],
        Some(("Bool", 0)),
        &[],
        &FunctionSpec::new(FUNC_NATIVE, "IsLeviathanEnabled"),
        |_| None,
    );

    let dir = std::env::temp_dir().join(format!("ow-host-p1-live-tick-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let eng_bytes = engine.build();
    let wil_bytes = willow.build();
    let files = [
        ("Engine.upk", eng_bytes.as_slice()),
        ("WillowGame.upk", wil_bytes.as_slice()),
    ];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let sys = Rc::new(AttributeSystem::standard().unwrap());
    let vm = Vm::new(ObjectSpace::new(), defs, sys, ParityMode::Off);
    let w2 = World::new(vm, default_balance(), &[]).unwrap();
    let mut gw2 = GameplayWorld::new(
        w2,
        flat_arena(),
        NavMap::new(Vec::new()),
        Gun::new(Ok(WeaponStats::new(10.0, 0.1, Some(1.0), Some(1000.0)))),
        true,
    )
    .unwrap();

    let skel_cls = gw2.world_mut().vm.find_class("Engine.SkeletalMeshComponent").unwrap();
    let skel_obj = gw2.world_mut().vm.space.alloc(skel_cls, "Skel_0", None, Origin::Runtime).unwrap();
    let blink_fn = gw2.world_mut().vm.find_function("Engine.SkeletalMeshComponent.Blink").unwrap();
    let res = gw2
        .world_mut()
        .vm
        .call(blink_fn, Some(skel_obj), vec![Value::Float(0.125), Value::Float(0.083)])
        .unwrap();
    assert_eq!(res.ret, Value::None);

    // Non-finite Blink arg refuses cleanly as Script error.
    let bad_err = gw2
        .world_mut()
        .vm
        .call(blink_fn, Some(skel_obj), vec![Value::Float(f32::NAN), Value::Float(0.083)])
        .unwrap_err();
    assert!(matches!(bad_err, VmError::Script { .. }), "{bad_err:?}");

    // IsLeviathanEnabled returns false in offline host.
    let lev_cls = gw2.world_mut().vm.find_class("WillowGame.WillowLeviathanService").unwrap();
    let lev_obj = gw2.world_mut().vm.space.alloc(lev_cls, "Lev_0", None, Origin::Runtime).unwrap();
    let lev_fn = gw2
        .world_mut()
        .vm
        .find_function("WillowGame.WillowLeviathanService.IsLeviathanEnabled")
        .unwrap();
    let lev_res = gw2.world_mut().vm.call(lev_fn, Some(lev_obj), Vec::new()).unwrap();
    assert_eq!(lev_res.ret, Value::Bool(false));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_hud_snapshot_reads_live_pri_exp_level_across_numeric_kinds() {
    for (kind, value, expected) in [
        (PropKind::Int, Value::Int(1), Some(1)),
        (PropKind::IntAttribute, Value::Int(14), Some(14)),
        (PropKind::Float, Value::Float(7.0), Some(7)),
        (PropKind::FloatAttribute, Value::Float(50.4), Some(50)),
        (PropKind::Float, Value::Float(f32::NAN), None),
    ] {
        let mut space = ObjectSpace::new();
        let obj_cls = add_class(&mut space, "Core.Object", None, &[]);
        let actor_cls = add_class(&mut space, "Engine.Actor", Some(obj_cls), &[]);
        let any_obj = PropKind::Object { class: obj_cls };
        let pri_cls = add_class(
            &mut space,
            "WillowGame.WillowPlayerReplicationInfo",
            Some(actor_cls),
            &[("ExpLevel", kind)],
        );
        let ctrl_cls = add_class(
            &mut space,
            "WillowGame.WillowPlayerController",
            Some(actor_cls),
            &[
                ("Pawn", any_obj.clone()),
                ("PlayerReplicationInfo", PropKind::Object { class: pri_cls }),
            ],
        );
        let pawn_cls = add_class(
            &mut space,
            "WillowGame.WillowPlayerPawn",
            Some(actor_cls),
            &[("PlayerReplicationInfo", PropKind::Object { class: pri_cls })],
        );
        let pri = space.alloc(pri_cls, "PRI_0", None, Origin::Runtime).unwrap();
        let ctrl = space.alloc(ctrl_cls, "PC_0", None, Origin::Runtime).unwrap();
        let pawn = space.alloc(pawn_cls, "Pawn_0", None, Origin::Runtime).unwrap();

        let defs = DefStore::new_empty();
        let sys = Rc::new(AttributeSystem::standard().unwrap());
        let vm = Vm::new(space, defs, sys, ParityMode::Off);
        let mut world = World::new(vm, default_balance(), &[]).unwrap();
        write_prop(&mut world, pri, "ExpLevel", value);
        write_prop(&mut world, ctrl, "PlayerReplicationInfo", Value::Object(Some(pri)));
        write_prop(&mut world, ctrl, "Pawn", Value::Object(Some(pawn)));

        let gw = GameplayWorld::new(
            world,
            flat_arena(),
            empty_nav(),
            Gun::new(Ok(WeaponStats::new(10.0, 0.1, Some(1.0), Some(1000.0)))),
            true,
        )
        .unwrap()
        .with_player_handles(Some(ctrl), Some(pawn));

        assert_eq!(gw.initial_hud().exp_level, expected);
    }
}

#[test]
fn play_world_interactive_door_prompt_open_walk_through_and_close() {
    use crate::doors::{DoorAudioCue, DoorsState};
    use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
    use ow_assets::movement::level::LevelCollision;
    use ow_assets::scene::{
        ActorPose, ComponentPose, ExportKey, HiddenFlags, MeshStatus, Placement as ScenePlacement, Pose, Scene,
        SceneAssets, SceneMesh,
    };
    use ow_core::DetMap;

    // Floor (source 0) + closed door barrier across x = 180..196 (source 77).
    let floor_brush = cuboid([-1000.0, -1000.0, -100.0], [2000.0, 1000.0, 0.0], 0);
    let door_brush = cuboid([180.0, -80.0, 0.0], [196.0, 80.0, 220.0], 77);
    let world = CollisionWorld::new(vec![floor_brush, door_brush]);

    let door_key = ExportKey { level: 0, export: 55 };
    let mut scene = Scene::empty("SynthDoor_P", SceneAssets::new("."));
    let mut lod = MeshLod::default();
    for i in 0..8 {
        let mut v = MeshVertex::default();
        v.position = [
            if i & 1 == 0 { 0.0 } else { 16.0 },
            if i & 2 == 0 { 0.0 } else { 160.0 },
            if i & 4 == 0 { 0.0 } else { 220.0 },
        ];
        v.normal = [-1.0, 0.0, 0.0];
        v.uvs = vec![[0.0, 0.0]];
        lod.vertices.push(v);
    }
    lod.indices = vec![0, 1, 2];
    let mut sec = MeshSection::default();
    sec.face_count = 1;
    sec.max_vertex = 2;
    lod.sections.push(sec);
    let mut asset = MeshAsset::default();
    asset.lods.push(lod);
    scene.meshes.insert(
        "Prop_Doors.Meshes.GenericDoor".into(),
        SceneMesh {
            holder: None,
            status: MeshStatus::Decoded(asset),
            section_materials: vec![None],
        },
    );
    scene.placements.insert(
        door_key,
        ScenePlacement {
            path: "TheWorld.PersistentLevel.InterpActor_1.StaticMeshComponent_0".into(),
            owner_class: "Engine.InterpActor".into(),
            mesh: "Prop_Doors.Meshes.GenericDoor".into(),
            pose: Pose::Attached {
                actor: ActorPose {
                    location: [180.0, -80.0, 0.0],
                    rotation: rot_zero(),
                    draw_scale: 1.0,
                    draw_scale3d: [1.0; 3],
                },
                component: ComponentPose {
                    translation: [0.0; 3],
                    rotation: rot_zero(),
                    scale: 1.0,
                    scale3d: [1.0; 3],
                },
            },
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        },
    );
    let mut placement_sources = DetMap::new();
    placement_sources.insert(door_key, 77);
    let level_col = LevelCollision::from_world(world.clone(), placement_sources);
    let doors = DoorsState::from_scene(&scene, &level_col);
    assert_eq!(doors.len(), 1);

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        world,
        maya_mover([0.0, 0.0, 90.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_doors(doors);

    // 1. Settle on floor facing the closed door: prompt appears and walking forward is blocked before x = 180.
    let mut forward = PlayInput::default();
    forward.forward = true;
    for _ in 0..45 {
        sim.step(&[HostCommand::Play(forward)], FRAME_60).unwrap();
    }
    assert!(
        sim.mover().location[0] < 180.0 - 40.0,
        "closed door must block player, x={}",
        sim.mover().location[0]
    );
    let idle = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    assert_eq!(idle.interact_prompt.as_deref(), Some("[E] Open Door"));

    // 2. Press E to open the door: audio cue fires, transform updates emit, collision disables, player walks through!
    let open_snap = sim
        .step(
            &[HostCommand::PlayActions(PlayActions::new(true, false, false))],
            FRAME_60,
        )
        .unwrap();
    assert_eq!(open_snap.door_audio_cues, vec![DoorAudioCue::Open]);
    assert!(
        open_snap.door_updates.iter().any(|u| u.key == door_key),
        "opening door must emit GPU transform update"
    );

    let mut disabled_seen = false;
    for _ in 0..60 {
        let s = sim.step(&[HostCommand::Play(forward)], FRAME_60).unwrap();
        if s.door_updates
            .iter()
            .any(|u| u.key == door_key && u.collision_source == Some(77) && !u.collision_enabled)
        {
            disabled_seen = true;
        }
    }
    assert!(disabled_seen, "door collision source must disable once opened past threshold");
    assert!(
        sim.mover().location[0] > 260.0,
        "player must walk straight through opened door, x={}",
        sim.mover().location[0]
    );
}

#[test]
fn play_world_loot_pickup_weapon_equip_and_vendor_menu_e_priority() {
    use crate::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
    use crate::loot::{ContainerKind, LootWorldState};
    use crate::sim::WorldAudioCue;
    use crate::vendors::{VendorMachine, VendorTab, VendorsState, roll_stock_for_kind, vendor_display_name};
    use crate::weapon::WeaponStats;
    use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
    use ow_assets::scene::{
        ActorPose, ComponentPose, ExportKey, HiddenFlags, MeshStatus, Placement as ScenePlacement, Pose, Scene,
        SceneAssets, SceneMesh,
    };
    use ow_mission::vendors::ShopKind;

    let floor = cuboid([-600.0, -600.0, -40.0], [600.0, 600.0, 0.0], 1);
    let world = CollisionWorld::new(vec![floor]);

    // 1. Build a synthetic Weapon Chest at x=190 (directly in front of player) and Marcus Munitions at [190, 220, 0].
    let mut scene = Scene::empty("SynthLoot_P", SceneAssets::new("."));
    let mut lod = MeshLod::default();
    for i in 0..8 {
        let mut v = MeshVertex::default();
        v.position = [
            if i & 1 == 0 { -24.0 } else { 24.0 },
            if i & 2 == 0 { -48.0 } else { 48.0 },
            if i & 4 == 0 { 0.0 } else { 44.0 },
        ];
        v.normal = [-1.0, 0.0, 0.0];
        v.uvs = vec![[0.0, 0.0]];
        lod.vertices.push(v);
    }
    lod.indices = vec![0, 1, 2];
    let mut sec = MeshSection::default();
    sec.face_count = 1;
    sec.max_vertex = 2;
    lod.sections.push(sec);
    let mut asset = MeshAsset::default();
    asset.lods.push(lod);
    scene.meshes.insert(
        "Prop_Chests.Meshes.WeaponChest".into(),
        SceneMesh {
            holder: None,
            status: MeshStatus::Decoded(asset),
            section_materials: vec![None],
        },
    );
    let chest_key = ExportKey { level: 0, export: 5001 };
    scene.placements.insert(
        chest_key,
        ScenePlacement {
            path: "TheWorld.PersistentLevel.WillowInteractiveObject_9.StaticMeshComponent_0".into(),
            owner_class: "WillowGame.WillowInteractiveObject".into(),
            mesh: "Prop_Chests.Meshes.WeaponChest".into(),
            pose: Pose::Attached {
                actor: ActorPose {
                    location: [190.0, 0.0, 0.0],
                    rotation: rot_zero(),
                    draw_scale: 1.0,
                    draw_scale3d: [1.0; 3],
                },
                component: ComponentPose {
                    translation: [0.0; 3],
                    rotation: rot_zero(),
                    scale: 1.0,
                    scale3d: [1.0; 3],
                },
            },
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        },
    );

    let make_slot = |title: &str, mfr: &str, fam: WeaponFamily, rarity: &str, mv: i32| {
        let mut stats = WeaponStats::new(35.0, 0.20, Some(1.0), Some(5000.0));
        stats.clip_size = Some(12);
        stats.initial_clip = Some(12);
        let mut s = LoadoutSlot::new(title, mfr, fam, rarity, 8, stats, GestaltParts::default());
        s.monetary_value = mv;
        s
    };
    let starter = make_slot("Starter Pistol", "Vladof", WeaponFamily::Pistol, "Common", 25);
    let rare_smg = make_slot("Plasma Caster", "Hyperion", WeaponFamily::Smg, "Epic", 45);
    let pool = vec![rare_smg];
    let loot = LootWorldState::from_scene(&scene).with_weapon_pool(pool.clone());
    assert_eq!(loot.container_count(), 1);
    assert_eq!(loot.containers()[0].kind, ContainerKind::WeaponChest);

    let vendor_loc = [190.0f32, 220.0, 0.0];
    let vendor_machine = VendorMachine {
        id: "Marcus_Test".to_string(),
        point: "TheWorld.PersistentLevel.Marcus_Test".to_string(),
        kind: ShopKind::Weapons,
        display_name: vendor_display_name(ShopKind::Weapons).to_string(),
        location: vendor_loc,
        rotation: rot_zero(),
        world_min: [vendor_loc[0] - 44.0, vendor_loc[1] - 34.0, vendor_loc[2]],
        world_max: [vendor_loc[0] + 44.0, vendor_loc[1] + 34.0, vendor_loc[2] + 128.0],
        stock: roll_stock_for_kind(ShopKind::Weapons, 8, 0, &pool),
        restock_count: 0,
    };
    let vendors = VendorsState::from_machines(vec![vendor_machine], 20.0, 8, pool);

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        world,
        maya_mover([0.0, 0.0, 90.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_loadout(PlayLoadout::new(vec![starter]))
    .with_loot(loot)
    .with_vendors(vendors);

    // Helper: compute rotator yaw/pitch delta in UE3 rotator units (65536 per turn) to aim at a target.
    let aim_input_for = |snap: &Snapshot, target: [f32; 3]| -> PlayInput {
        let view = snap.view.expect("view pose");
        let eye = view.eye;
        let dx = f64::from(target[0] - eye[0]);
        let dy = f64::from(target[1] - eye[1]);
        let dz = f64::from(target[2] - eye[2]);
        let target_yaw_ru = (ow_core::num::atan2_f64(dy, dx).to_degrees() * (65536.0 / 360.0)).round() as i32;
        let horiz = ow_core::num::sqrt_f64(dx * dx + dy * dy);
        let target_pitch_ru = (ow_core::num::atan2_f64(dz, horiz).to_degrees() * (65536.0 / 360.0)).round() as i32;
        let mut inp = PlayInput::default();
        inp.yaw = target_yaw_ru.wrapping_sub(view.rotation.yaw);
        inp.pitch = target_pitch_ru.wrapping_sub(view.rotation.pitch);
        inp
    };

    // Settle on floor, then look down slightly toward the Weapon Chest at [190, 0, 22].
    let mut settled = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    for _ in 0..30 {
        settled = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    }
    let look_at_chest = aim_input_for(&settled, [190.0, 0.0, 22.0]);
    let before_open = sim.step(&[HostCommand::Play(look_at_chest)], FRAME_60).unwrap();
    assert_eq!(before_open.interact_prompt.as_deref(), Some("[E] Open Weapon Chest"));
    assert_eq!(before_open.loadout_revision, 0);
    assert!(before_open.loot_beams.is_empty());

    // Press E to open the Weapon Chest -> ChestOpen audio cue + GPU transform update + live loot beams!
    let open_snap = sim
        .step(
            &[HostCommand::PlayActions(PlayActions::new(true, false, false))],
            FRAME_60,
        )
        .unwrap();
    assert!(open_snap.world_audio_cues.contains(&WorldAudioCue::ChestOpen));
    assert!(
        open_snap.loot_transform_updates.iter().any(|u| u.key == chest_key),
        "opening placed chest must emit GPU transform update"
    );
    assert!(
        !open_snap.loot_beams.is_empty(),
        "opening chest must spawn 3D loot pickups with Borderlands rarity beams"
    );

    // Aim at each spawned pickup and press E to collect Cash/Ammo/Health/Weapon.
    let mut picked_weapon = false;
    let mut rev_bumped = false;
    let mut saw_slots_sync = false;
    let mut saw_pickup_cue = false;
    let mut last_snap = open_snap;
    for _ in 0..10 {
        last_snap = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
        if last_snap.loot_beams.is_empty() {
            break;
        }
        let b = &last_snap.loot_beams[0];
        let look = aim_input_for(&last_snap, [b.position[0], b.position[1], b.position[2] + 18.0]);
        let aimed = sim.step(&[HostCommand::Play(look)], FRAME_60).unwrap();
        assert!(
            aimed
                .interact_prompt
                .as_deref()
                .is_some_and(|p| p.starts_with("[E] Pick up ")),
            "expected pickup prompt, got {:?}",
            aimed.interact_prompt
        );
        let grab = sim
            .step(
                &[HostCommand::PlayActions(PlayActions::new(true, false, false))],
                FRAME_60,
            )
            .unwrap();
        if grab.world_audio_cues.iter().any(|c| {
            matches!(
                c,
                WorldAudioCue::PickupCash
                    | WorldAudioCue::PickupAmmo
                    | WorldAudioCue::PickupHealth
                    | WorldAudioCue::PickupWeapon
            )
        }) {
            saw_pickup_cue = true;
        }
        if grab.world_audio_cues.contains(&WorldAudioCue::PickupWeapon) {
            picked_weapon = true;
        }
        if grab.loadout_revision > 0 {
            rev_bumped = true;
        }
        if grab.loadout_slots_sync.is_some() {
            saw_slots_sync = true;
        }
        last_snap = grab;
    }
    assert!(saw_pickup_cue, "expected pickup audio cue");
    assert!(picked_weapon, "weapon chest must yield a weapon pickup");
    assert!(rev_bumped, "picking up a weapon must bump Snapshot::loadout_revision");
    assert!(
        saw_slots_sync,
        "picking up a weapon must emit Snapshot::loadout_slots_sync for PlayDrawer"
    );

    // 2. Turn toward Marcus Munitions at [190, 220, 0] and open the vending machine overlay.
    let turn_to_vendor = aim_input_for(&last_snap, [vendor_loc[0], vendor_loc[1], vendor_loc[2] + 64.0]);
    let aimed_vendor = sim.step(&[HostCommand::Play(turn_to_vendor)], FRAME_60).unwrap();
    assert_eq!(aimed_vendor.interact_prompt.as_deref(), Some("[E] SHOP"));

    // Press E to open vendor -> VendorOpen cue + active vendor_ui overlay!
    let open_vendor = sim
        .step(
            &[HostCommand::PlayActions(PlayActions::new(true, false, false))],
            FRAME_60,
        )
        .unwrap();
    assert!(open_vendor.world_audio_cues.contains(&WorldAudioCue::VendorOpen));
    assert!(open_vendor.vendor_ui.is_some());
    assert!(
        open_vendor.interact_prompt.is_none(),
        "world interact prompt must hide while vendor UI is open"
    );

    // While vendor UI is open, movement and mouselook MUST be paused!
    let pos_before = sim.mover().location;
    let view_before = open_vendor.view.expect("view pose").rotation;
    let mut blocked_move = PlayInput::default();
    blocked_move.forward = true;
    blocked_move.yaw = 5000;
    blocked_move.pitch = 1500;
    let still_open = sim.step(&[HostCommand::Play(blocked_move)], FRAME_60).unwrap();
    assert_eq!(sim.mover().location, pos_before, "vendor menu must freeze movement");
    assert_eq!(
        still_open.view.expect("view pose").rotation,
        view_before,
        "vendor menu must freeze mouselook"
    );

    // Toggle to SELL tab via ui_tab_toggle, confirm with E (priority 1: confirms sell, never falls through).
    let mut tab_action = PlayActions::default();
    tab_action.ui_tab_toggle = true;
    let sell_tab = sim
        .step(&[HostCommand::PlayActions(tab_action)], FRAME_60)
        .unwrap();
    assert_eq!(sell_tab.vendor_ui.as_ref().unwrap().tab, VendorTab::Sell);

    let money_before_sell = sell_tab.vendor_ui.as_ref().unwrap().player_money;
    let sell_snap = sim
        .step(
            &[HostCommand::PlayActions(PlayActions::new(true, false, false))],
            FRAME_60,
        )
        .unwrap();
    assert!(sell_snap.world_audio_cues.contains(&WorldAudioCue::VendorSell));
    assert!(
        sell_snap.vendor_ui.as_ref().unwrap().player_money > money_before_sell,
        "selling a weapon must increase wallet"
    );
    assert!(sell_snap.loadout_slots_sync.is_some());

    // Close vendor menu with Esc (ui_cancel).
    let mut close_action = PlayActions::default();
    close_action.ui_cancel = true;
    let closed = sim
        .step(&[HostCommand::PlayActions(close_action)], FRAME_60)
        .unwrap();
    assert!(closed.vendor_ui.is_none(), "Esc must close vendor overlay");
    assert!(closed.world_audio_cues.contains(&WorldAudioCue::VendorClose));
}

#[test]
fn play_world_inventory_open_swap_drop_and_reloot_end_to_end() {
    use crate::inventory::{InventoryPanelFocus, InventorySortMode, InventoryState, ItemMark};
    use crate::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
    use crate::weapon::WeaponStats;

    let synth_gun = |name: &str, maker: &str, fam: WeaponFamily, rarity: &str, val: i32| {
        let mut ws = WeaponStats::new(32.0, 0.2, Some(1.0), Some(5000.0));
        ws.clip_size = Some(16);
        ws.initial_clip = Some(16);
        let mut s = LoadoutSlot::new(name, maker, fam, rarity, 8, ws, GestaltParts::default());
        s.monetary_value = val;
        s
    };

    let floor = CollisionWorld::new(vec![
        Brush::from_hull(
            &[
                [-1000.0, -1000.0, -20.0],
                [1000.0, -1000.0, -20.0],
                [1000.0, 1000.0, -20.0],
                [-1000.0, 1000.0, -20.0],
                [-1000.0, -1000.0, 0.0],
                [1000.0, -1000.0, 0.0],
                [1000.0, 1000.0, 0.0],
                [-1000.0, 1000.0, 0.0],
            ],
            &[],
            0,
        )
        .unwrap(),
    ]);
    let loadout = PlayLoadout::new(vec![
        synth_gun("Alpha", "Vladof", WeaponFamily::Pistol, "Common", 40),
        synth_gun("Bravo", "Dahl", WeaponFamily::Smg, "Common", 50),
        synth_gun("Charlie", "Jakobs", WeaponFamily::AssaultRifle, "Uncommon", 70),
        synth_gun("Delta", "Tediore", WeaponFamily::Shotgun, "Uncommon", 80),
    ]);
    let inv = InventoryState::with_starter_items(
        8,
        vec![synth_gun("Echo Sniper", "Maliwan", WeaponFamily::SniperRifle, "Rare", 180)],
    );

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::default());
    let mut sim = PlayWorld::new(floor, mover, None, Rc::clone(&stats))
        .with_loadout(loadout)
        .with_inventory(inv);

    // Settle on floor; inventory_ui must be None during normal play.
    let mut snap = sim.step(&[], FRAME_60).unwrap();
    for _ in 0..25 {
        snap = sim.step(&[], FRAME_60).unwrap();
    }
    assert!(snap.inventory_ui.is_none());

    // Open inventory via ui_inventory_toggle -> InventoryOpen cue + InventoryOverlayView published!
    let mut open_act = PlayActions::default();
    open_act.ui_inventory_toggle = true;
    let opened = sim.step(&[HostCommand::PlayActions(open_act)], FRAME_60).unwrap();
    assert!(opened.world_audio_cues.contains(&WorldAudioCue::InventoryOpen));
    let view = opened.inventory_ui.as_ref().expect("inventory_ui open");
    assert_eq!(view.focus, InventoryPanelFocus::Equipped);
    assert_eq!(view.backpack_used, 3);
    assert_eq!(view.backpack_capacity, 12);
    assert_eq!(view.eridium, 8);
    assert!(opened.interact_prompt.is_none());

    // Movement and mouselook MUST freeze while Inventory is open!
    let pos_before = sim.mover().location;
    let rot_before = opened.view.expect("view").rotation;
    let mut move_in = PlayInput::default();
    move_in.forward = true;
    move_in.yaw = 4000;
    move_in.pitch = 1000;
    let frozen = sim.step(&[HostCommand::Play(move_in)], FRAME_60).unwrap();
    assert_eq!(sim.mover().location, pos_before, "inventory must freeze movement");
    assert_eq!(frozen.view.expect("view").rotation, rot_before, "inventory must freeze mouselook");

    // Switch to Backpack, cycle sort (ALL -> TYPES -> weapons only), toggle compare, mark Favorite!
    let mut nav_act = PlayActions::default();
    nav_act.ui_panel_switch = true;
    nav_act.ui_sort = 1;
    nav_act.ui_compare = true;
    nav_act.ui_mark_fav = true;
    let bp_snap = sim.step(&[HostCommand::PlayActions(nav_act)], FRAME_60).unwrap();
    let bp_view = bp_snap.inventory_ui.as_ref().expect("inventory open");
    assert_eq!(bp_view.focus, InventoryPanelFocus::Backpack);
    assert_eq!(bp_view.sort_mode, InventorySortMode::Types);
    assert!(bp_view.compare_active);
    assert!(bp_view.compare_card.is_some());
    assert_eq!(bp_view.backpack_rows.len(), 1);
    assert_eq!(bp_view.backpack_rows[0].title, "Maliwan Echo Sniper");
    assert_eq!(bp_view.backpack_rows[0].mark, ItemMark::Favorite);

    // Confirm on backpack weapon with 4/4 equipped slots -> stages two-step swap onto Equipped!
    let mut confirm = PlayActions::default();
    confirm.ui_confirm = true;
    let staged = sim.step(&[HostCommand::PlayActions(confirm)], FRAME_60).unwrap();
    let staged_view = staged.inventory_ui.as_ref().unwrap();
    assert_eq!(staged_view.focus, InventoryPanelFocus::Equipped);
    assert!(staged_view.pending_swap_label.is_some());

    // Move to weapon slot 2 (index 1) and confirm swap -> loadout_revision & loadout_slots_sync update!
    let mut swap_confirm = PlayActions::default();
    swap_confirm.ui_nav = 1;
    swap_confirm.ui_confirm = true;
    let swapped = sim.step(&[HostCommand::PlayActions(swap_confirm)], FRAME_60).unwrap();
    assert!(swapped.world_audio_cues.contains(&WorldAudioCue::InventoryEquip));
    assert!(swapped.loadout_revision > 0);
    let synced_slots = swapped.loadout_slots_sync.as_ref().expect("loadout_slots_sync emitted");
    assert_eq!(synced_slots[1].formatted_title(), "Maliwan Echo Sniper");
    assert_eq!(swapped.active_weapon_slot, Some(1));

    // Switch back to Backpack (which now holds displaced Dahl Bravo) and drop it with ui_drop!
    let mut drop_act = PlayActions::default();
    drop_act.ui_panel_switch = true;
    drop_act.ui_drop = true;
    let dropped_snap = sim.step(&[HostCommand::PlayActions(drop_act)], FRAME_60).unwrap();
    assert!(dropped_snap.world_audio_cues.contains(&WorldAudioCue::InventoryDrop));
    assert_eq!(dropped_snap.loot_beams.len(), 1, "dropped weapon must spawn a 3D ground pickup beam");
    assert_eq!(dropped_snap.inventory_ui.as_ref().unwrap().backpack_used, 2);

    // Close inventory via ui_cancel -> InventoryClose cue and inventory_ui == None.
    let mut close_act = PlayActions::default();
    close_act.ui_cancel = true;
    let closed_inv = sim.step(&[HostCommand::PlayActions(close_act)], FRAME_60).unwrap();
    assert!(closed_inv.inventory_ui.is_none());
    assert!(closed_inv.world_audio_cues.contains(&WorldAudioCue::InventoryClose));

    // Aim down at the dropped weapon beam right in front of Maya and pick it back up into Backpack!
    let beam_pos = closed_inv.loot_beams[0].position;
    let view_now = closed_inv.view.unwrap();
    let dx = f64::from(beam_pos[0] - view_now.eye[0]);
    let dy = f64::from(beam_pos[1] - view_now.eye[1]);
    let dz = f64::from(beam_pos[2] + 16.0 - view_now.eye[2]);
    let horiz = ow_core::num::sqrt_f64(dx * dx + dy * dy);
    let target_yaw = (ow_core::num::atan2_f64(dy, dx).to_degrees() * (65536.0 / 360.0)).round() as i32;
    let target_pitch = (ow_core::num::atan2_f64(dz, horiz).to_degrees() * (65536.0 / 360.0)).round() as i32;
    let mut look_drop = PlayInput::default();
    look_drop.yaw = target_yaw.wrapping_sub(view_now.rotation.yaw);
    look_drop.pitch = target_pitch.wrapping_sub(view_now.rotation.pitch);
    let aimed_drop = sim.step(&[HostCommand::Play(look_drop)], FRAME_60).unwrap();
    assert!(
        aimed_drop
            .interact_prompt
            .as_deref()
            .is_some_and(|p| p.contains("Dahl Bravo")),
        "expected dropped Dahl Bravo prompt, got {:?}",
        aimed_drop.interact_prompt
    );

    let rev_before_pickup = aimed_drop.loadout_revision;
    let picked_back = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .unwrap();
    assert!(picked_back.world_audio_cues.contains(&WorldAudioCue::PickupWeapon));
    assert!(picked_back.loot_beams.is_empty(), "picked-up gun beam removed");
    assert_eq!(
        picked_back.loadout_revision, rev_before_pickup,
        "when 4 slots are full, picked-up gun goes to backpack without overwriting active weapon"
    );
    assert_eq!(sim.inventory().used(), 3);
}

/// Installs a synthetic `ow_combat::hit::Pack` + `WillowDamagePipeline` (backed by a synthetic in-temp `WillowGame.upk`
/// CDO, zero game bytes) + `WillowPawn.{GetHealth,GetMaxHealth,TakeDamage}` onto a synthetic `World` so
/// `dispatch_pawn_hit` / `ow_combat::hit::hit_with` mutates real VM `HealthPool`s, sets `bIsDead = true`, increments
/// `kill_counter`, and triggers Second Wind on an injured `player_pawn`.
struct SyntheticCombatPkgDir(std::path::PathBuf);

impl Drop for SyntheticCombatPkgDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn install_synthetic_vm_combat_pipeline(
    world: &mut World,
    kill_counter: Rc<RefCell<u32>>,
    second_wind_player: Option<ObjRef>,
) -> SyntheticCombatPkgDir {
    use ow_package::testkit::ints;
    use ow_package::testkit::reflect::{ClassBodySpec, class_body, toy_struct};
    use ow_package::testkit::script::ScriptToy;

    if world.vm.service::<ow_combat::hit::CombatState>().is_none() {
        world.vm.add_service(ow_combat::hit::CombatState::default()).unwrap();
    }

    let add_pkg_class = |t: &mut ScriptToy, name: &str, super_ref: i32, within: i32| -> i32 {
        let class_ref = t.p.next_export();
        let default_ref = class_ref + 1;
        let mut spec = ClassBodySpec::new(super_ref, within, default_ref);
        spec.flags = 2;
        let body = class_body(&mut t.p, &spec);
        let mut exp = ow_package::testkit::Export::new(0, name, body);
        exp.super_ = super_ref;
        let actual = t.p.add_export_with(exp);
        assert_eq!(actual, class_ref);
        let mut def_body = ints(&[0]);
        def_body.extend_from_slice(&t.none);
        let def_actual = t.p.add_export(class_ref, &format!("Default__{name}"), def_body);
        assert_eq!(def_actual, default_ref);
        class_ref
    };

    let willow_bytes = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ScriptStruct",
            "BoolProperty",
            "FloatProperty",
            "ObjectProperty",
            "StructProperty",
        ]);
        let pipeline = add_pkg_class(&mut t, "WillowDamagePipeline", 0, 1);
        let summary = toy_struct(&mut t, pipeline, "DamageEventSummary", None);
        t.prop("Float", summary, "FinalDamage", 0, 0);
        t.prop("Float", summary, "DamageDealtToShields", 0, 0);
        t.prop("Object", pipeline, "DamageTypeDef", 0, pipeline);
        t.prop("Object", pipeline, "ImpactDefinition", 0, pipeline);
        t.prop("Bool", pipeline, "bCanHitFriendly", 0, 0);
        t.prop("Object", pipeline, "DirectHitObject", 0, pipeline);
        t.prop("Struct", pipeline, "DamageSummary", 0, summary);
        t.p.build()
    };

    static NEXT_COMBAT_TMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = NEXT_COMBAT_TMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ow_host_sync_combat_{}_{}",
        std::process::id(),
        seq
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("WillowGame.upk"), willow_bytes).unwrap();
    world.vm.defs = DefStore::open(
        dir.clone(),
        ow_defs::identity::IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let _ = world.vm.find_class("WillowGame.WillowDamagePipeline").unwrap();

    let obj_cls = world.vm.space.classes.by_path("Core.Object").unwrap();
    let any_obj = PropKind::Object { class: obj_cls };
    let willow_pawn_cls = world.vm.space.classes.by_path("WillowGame.WillowPawn").unwrap();

    let read_hp_pool_obj = |vm: &Vm, pawn: ObjRef| -> Option<ObjRef> {
        let cls = vm.space.heap.get(pawn).ok()?.class;
        let p = vm.space.prop(cls, "HealthPool")?;
        let val = vm.space.read(pawn, PropAddr::scalar(p)).ok()?;
        let r = ow_world::pools::read_ref(&vm.space, val).ok()?;
        ow_world::pools::resolve(&vm.space, r).ok()?.1
    };

    // GetHealth() -> float
    {
        let key = "WillowGame.WillowPawn.GetHealth".to_string();
        let mut decl = FunctionDecl::script(ObjectPath::parse(&key).unwrap());
        decl.owner = Some(willow_pawn_cls);
        decl.native_key = Some(key.clone());
        let fid = world.vm.declare_function(decl).unwrap();
        world.vm.declare_method(willow_pawn_cls, "GetHealth", None, fid).unwrap();
        world
            .vm
            .register_native(
                &key,
                Rc::new(move |c: &mut NativeCall<'_>| {
                    let me = c.this.unwrap();
                    let cur = read_hp_pool_obj(c.vm, me)
                        .and_then(|pool| {
                            let cls = c.vm.space.heap.get(pool).ok()?.class;
                            let p = c.vm.space.prop(cls, "CurrentValue")?;
                            match c.vm.space.read(pool, PropAddr::scalar(p)).ok()? {
                                Value::Float(f) => Some(*f),
                                _ => None,
                            }
                        })
                        .unwrap_or(0.0);
                    Ok(Value::Float(cur))
                }),
            )
            .unwrap();
    }

    // GetMaxHealth() -> float
    {
        let key = "WillowGame.WillowPawn.GetMaxHealth".to_string();
        let mut decl = FunctionDecl::script(ObjectPath::parse(&key).unwrap());
        decl.owner = Some(willow_pawn_cls);
        decl.native_key = Some(key.clone());
        let fid = world.vm.declare_function(decl).unwrap();
        world.vm.declare_method(willow_pawn_cls, "GetMaxHealth", None, fid).unwrap();
        world
            .vm
            .register_native(
                &key,
                Rc::new(move |c: &mut NativeCall<'_>| {
                    let me = c.this.unwrap();
                    let max = read_hp_pool_obj(c.vm, me)
                        .and_then(|pool| {
                            let cls = c.vm.space.heap.get(pool).ok()?.class;
                            let p = c.vm.space.prop(cls, "MaxValue")?;
                            match c.vm.space.read(pool, PropAddr::scalar(p)).ok()? {
                                Value::Float(f) => Some(*f),
                                _ => None,
                            }
                        })
                        .unwrap_or(0.0);
                    Ok(Value::Float(max))
                }),
            )
            .unwrap();
    }

    // TakeDamage(Damage, InstigatedBy, Pipeline)
    {
        let key = "WillowGame.WillowPawn.TakeDamage".to_string();
        let mut decl = FunctionDecl::script(ObjectPath::parse(&key).unwrap());
        decl.owner = Some(willow_pawn_cls);
        decl.native_key = Some(key.clone());
        let p_dmg = world.vm.space.names.intern("Damage");
        let p_inst = world.vm.space.names.intern("InstigatedBy");
        let p_pipe = world.vm.space.names.intern("Pipeline");
        decl.params.push(PropertyDecl::new(p_dmg, PropKind::Float));
        decl.params.push(PropertyDecl::new(p_inst, any_obj.clone()));
        decl.params.push(PropertyDecl::new(p_pipe, any_obj));
        let fid = world.vm.declare_function(decl).unwrap();
        world.vm.declare_method(willow_pawn_cls, "TakeDamage", None, fid).unwrap();
        world
            .vm
            .register_native(
                &key,
                Rc::new(move |c: &mut NativeCall<'_>| {
                    let me = c.this.unwrap();
                    let incoming = match c.arg(0)? {
                        Value::Float(f) => *f,
                        _ => 0.0,
                    };
                    let pipeline = match c.arg(2)? {
                        Value::Object(o) => *o,
                        _ => None,
                    };
                    let Some(pool) = read_hp_pool_obj(c.vm, me) else {
                        return Ok(Value::None);
                    };
                    let pool_cls = c.vm.space.heap.get(pool)?.class;
                    let p_cur = c.vm.space.prop(pool_cls, "CurrentValue").unwrap();
                    let before = match c.vm.space.read(pool, PropAddr::scalar(p_cur))? {
                        Value::Float(f) => *f,
                        _ => 0.0,
                    };
                    let applied = if before > 0.0 { incoming.max(0.0) } else { 0.0 };
                    let after = (before - applied).max(0.0);
                    c.vm.space.write(pool, PropAddr::scalar(p_cur), Value::Float(after))?;

                    if let Some(pipe) = pipeline {
                        let pipe_cls = c.vm.space.heap.get(pipe)?.class;
                        if let Some(sp) = c.vm.space.prop(pipe_cls, "DamageSummary") {
                            let mut sum = c.vm.space.read(pipe, PropAddr::scalar(sp))?.clone();
                            if let Some(s) = sum.struct_mut()
                                && let Some(layout) = c.vm.space.classes.struct_layout(s.ty)
                                && let Some(id) = c.vm.space.names.find("FinalDamage")
                                && let Some((idx, _)) = layout.field(id)
                            {
                                s.fields[idx as usize] = Value::Float(applied);
                            }
                            c.vm.space.write(pipe, PropAddr::scalar(sp), sum)?;
                        }
                    }

                    if before > 0.0 && after <= 0.0 {
                        let me_cls = c.vm.space.heap.get(me)?.class;
                        if let Some(p_dead) = c.vm.space.prop(me_cls, "bIsDead") {
                            c.vm.space.write(me, PropAddr::scalar(p_dead), Value::Bool(true))?;
                        }
                        *kill_counter.borrow_mut() += 1;
                        // Simulate Second Wind recovery when player is in FFYL (`bIsInjured == true`).
                        if let Some(player) = second_wind_player {
                            let pl_cls = c.vm.space.heap.get(player)?.class;
                            if let Some(p_inj) = c.vm.space.prop(pl_cls, "bIsInjured")
                                && matches!(c.vm.space.read(player, PropAddr::scalar(p_inj))?, Value::Bool(true))
                            {
                                c.vm.space.write(player, PropAddr::scalar(p_inj), Value::Bool(false))?;
                                if let Some(pl_pool) = read_hp_pool_obj(c.vm, player) {
                                    let pl_pool_cls = c.vm.space.heap.get(pl_pool)?.class;
                                    if let Some(pl_cur) = c.vm.space.prop(pl_pool_cls, "CurrentValue") {
                                        c.vm.space.write(pl_pool, PropAddr::scalar(pl_cur), Value::Float(60.0))?;
                                    }
                                }
                            }
                        }
                    }
                    Ok(Value::None)
                }),
            )
            .unwrap();
    }
    SyntheticCombatPkgDir(dir)
}

#[test]
fn a3_host_projectile_hits_kill_vm_enemy_trigger_second_wind_and_never_revive() {
    use crate::weapon_firing_data::{DamageElement, SplashSpec, StatusEffectSpec, WeaponFireKind, WeaponFiringProfile};

    let (mut world, ids) = build_synthetic_world(ParityMode::Off);
    let _wi = alloc_world_info(&mut world, &ids);
    let ctrl = alloc_actor(&mut world, ids.controller_cls, "WillowPC_0", [0.0; 3], rot_zero(), &ids);
    let maya = alloc_actor(&mut world, ids.player_pawn_cls, "MayaPawn_0", [0.0, 0.0, 82.0], rot_zero(), &ids);
    let enemy = alloc_actor(&mut world, ids.enemy_pawn_cls, "Bandit_0", [220.0, 0.0, 82.0], rot_zero(), &ids);
    let mgr = alloc_actor(&mut world, ids.pool_mgr_cls, "PoolMgr_0", [0.0; 3], rot_zero(), &ids);

    write_prop(&mut world, ctrl, "ResourcePoolManager", Value::Object(Some(mgr)));
    write_prop(&mut world, ctrl, "Pawn", Value::Object(Some(maya)));
    write_prop(&mut world, maya, "Controller", Value::Object(Some(ctrl)));
    // Start Maya in FFYL (`bIsInjured = true`) so killing Bandit_0 via projectile bridge triggers Second Wind!
    write_prop(&mut world, maya, "bIsInjured", Value::Bool(true));
    let _maya_hp = attach_pool(&mut world, mgr, 0, 1, maya, "HealthPool", ids.health_pool_cls, 15.0, 120.0, &ids);
    // Give Bandit_0 180 HP (distinct from HostTargetRegistry's 100 HP stand-in) to prove real VM HP is authoritative.
    let enemy_hp_pool = attach_pool(&mut world, mgr, 1, 2, enemy, "HealthPool", ids.health_pool_cls, 180.0, 180.0, &ids);

    let vm_kills = Rc::new(RefCell::new(0u32));
    let _pkg_dir = install_synthetic_vm_combat_pipeline(&mut world, Rc::clone(&vm_kills), Some(maya));

    // Fire LightBullet + splash + guaranteed Burn DOT gun (100% status chance).
    let mut ws = WeaponStats::new(30.0, 0.2, Some(1.0), Some(3000.0));
    ws.clip_size = Some(10);
    ws.initial_clip = Some(10);
    ws.initial_total_ammo = Some(60);
    let mut prof = WeaponFiringProfile::default_hitscan();
    prof.fire_kind = WeaponFireKind::LightBullet;
    prof.speed_uu_s = 2400.0;
    prof.element = DamageElement::Fire;
    prof.impact_splash = Some(SplashSpec {
        radius: 150.0,
        damage_scale: 0.5,
        element: DamageElement::Fire,
        full_damage: true,
        ..SplashSpec::default()
    });
    prof.status = Some(StatusEffectSpec {
        element: DamageElement::Fire,
        base_chance: 1.0,
        dps: 45.0,
        duration_s: 3.0,
    });
    ws.firing_profile = prof;

    let gw = GameplayWorld::new(
        world,
        flat_arena(),
        empty_nav(),
        Gun::new(Ok(ws.clone())),
        true,
    )
    .unwrap()
    .with_player_handles(Some(ctrl), Some(maya));

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 82.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_gun(Gun::new(Ok(ws)), Vec::new(), false)
    .with_gameplay_world(Box::new(gw));

    // Tick 1: syncs Bandit_0 (180 HP) and spawns Fire LightBullet.
    let fire = PlayInput { fire: true, ..PlayInput::default() };
    let _ = sim.step(&[HostCommand::Play(fire)], FRAME_60).unwrap();

    // Step until direct hit + splash hit + Fire DOT tick have all landed and been delivered to GameplayWorld,
    // then fire a second shot to finish off Bandit_0 (180 HP -> 0 HP).
    for _ in 0..35 {
        let _ = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
    }
    assert!(
        sim.projectile_damage_log()
            .iter()
            .any(|e| e.kind == ProjectileDamageKind::Direct),
        "expected Direct hit event in projectile_damage_log"
    );
    assert!(
        sim.projectile_damage_log()
            .iter()
            .any(|e| e.kind == ProjectileDamageKind::Splash),
        "expected Splash hit event in projectile_damage_log"
    );
    assert!(
        sim.projectile_damage_log()
            .iter()
            .any(|e| e.kind == ProjectileDamageKind::StatusDot),
        "expected StatusDot hit event in projectile_damage_log"
    );
    // After 1 shot (30*1.75 direct + 15*1.75 splash = 78.75) + 1 Burn tick (~26.25) = ~105 dmg:
    // Bandit_0 has 180 HP in the VM, so it MUST still be Alive (proving 100-HP stand-in did not fake-kill it!).
    assert_eq!(
        *vm_kills.borrow(),
        0,
        "180-HP VM enemy must survive ~105 damage (no fake 100-HP stand-in kill)"
    );

    // Fire 2 more shots to kill Bandit_0 in the real VM.
    for _ in 0..45 {
        let _ = sim.step(&[HostCommand::Play(fire)], FRAME_60).unwrap();
    }
    assert!(
        !stats
            .borrow()
            .gameplay_stops
            .iter()
            .any(|s| s.subsystem == "combat_projectile_hit"),
        "unexpected combat_projectile_hit stops: {:?}",
        stats.borrow().gameplay_stops
    );
    assert_eq!(*vm_kills.borrow(), 1, "Bandit_0 must die exactly once in GameplayWorld VM");
    assert_eq!(stats.borrow().combat_kills, 1, "PlayStats combat_kills must match VM kill count (no double count)");

    // Step 12 more ticks with no input: Bandit_0 must remain Dead in snapshots and Maya must be Alive (Second Wind).
    let mut last_snap = None;
    for _ in 0..12 {
        last_snap = Some(sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap());
    }
    let final_snap = last_snap.unwrap();
    let bandit_snap = final_snap
        .pawn_snapshots
        .as_ref()
        .and_then(|s| s.iter().find(|p| p.actor.path == "Bandit_0"))
        .expect("Bandit_0 snapshot present");
    assert_eq!(
        bandit_snap.pose_state,
        PawnPoseState::Dead,
        "killed VM enemy must stay Dead and never snap back to Alive on subsequent ticks"
    );
    assert_eq!(
        final_snap.hud.as_ref().map(|h| h.down_phase),
        Some(DownPhase::Alive),
        "killing VM enemy via projectile bridge must trigger Second Wind recovery from FFYL"
    );
    assert_eq!(
        final_snap.hud.as_ref().and_then(|h| h.health),
        Some(60.0),
        "Second Wind health restore must propagate back into HUD"
    );
    assert_eq!(*vm_kills.borrow(), 1, "dead VM enemy must never be killed again on later ticks");
    let _ = enemy_hp_pool;
}

#[test]
fn a3_direct_gameplay_step_handles_case_insensitive_missing_and_already_dead_targets() {
    use crate::weapon_firing_data::DamageElement;

    let (mut world, ids) = build_synthetic_world(ParityMode::Off);
    let _wi = alloc_world_info(&mut world, &ids);
    let ctrl = alloc_actor(&mut world, ids.controller_cls, "WillowPC_0", [0.0; 3], rot_zero(), &ids);
    let maya = alloc_actor(&mut world, ids.player_pawn_cls, "MayaPawn_0", [0.0, 0.0, 82.0], rot_zero(), &ids);
    let bandit = alloc_actor(&mut world, ids.enemy_pawn_cls, "Bandit_0", [200.0, 0.0, 82.0], rot_zero(), &ids);
    let mgr = alloc_actor(&mut world, ids.pool_mgr_cls, "PoolMgr_0", [0.0; 3], rot_zero(), &ids);

    write_prop(&mut world, ctrl, "ResourcePoolManager", Value::Object(Some(mgr)));
    write_prop(&mut world, ctrl, "Pawn", Value::Object(Some(maya)));
    write_prop(&mut world, maya, "Controller", Value::Object(Some(ctrl)));
    let _maya_hp = attach_pool(&mut world, mgr, 0, 1, maya, "HealthPool", ids.health_pool_cls, 100.0, 100.0, &ids);
    let _enemy_hp = attach_pool(&mut world, mgr, 1, 2, bandit, "HealthPool", ids.health_pool_cls, 50.0, 50.0, &ids);

    let vm_kills = Rc::new(RefCell::new(0u32));
    let _tmp_dir = install_synthetic_vm_combat_pipeline(&mut world, Rc::clone(&vm_kills), Some(maya));

    let ws = WeaponStats::new(10.0, 0.2, Some(1.0), Some(3000.0));
    let mut gw = GameplayWorld::new(
        world,
        flat_arena(),
        empty_nav(),
        Gun::new(Ok(ws)),
        true,
    )
    .unwrap()
    .with_player_handles(Some(ctrl), Some(maya));

    let make_req = |step: u64, hits: Vec<HostProjectileDamage>| GameplayStepRequest {
        step,
        dt: DEFAULT_STEP_SECONDS,
        mover_location: [0.0, 0.0, 82.0],
        mover_rotation: rot_zero(),
        mover_velocity: ZERO,
        eye: [0.0, 0.0, 152.0],
        fire_held: false,
        reload_pressed: false,
        interact_pressed: false,
        phaselock_pressed: false,
        fly_active: false,
        swap_gun: None,
        collision_toggles: Vec::new(),
        host_projectile_hits: hits,
    };

    // 1. Missing target path is cleanly ignored with 0 kills and 0 projectile/preflight stops.
    let rep1 = gw.step_gameplay(&make_req(
        1,
        vec![HostProjectileDamage {
            target_path: "MissingPawn_99".to_string(),
            damage: 40.0,
            is_crit: false,
            element: DamageElement::Normal,
        }],
    ));
    assert!(
        !rep1
            .diagnostics
            .iter()
            .any(|s| s.subsystem == "combat_projectile_hit" || s.subsystem == "preflight"),
        "unexpected projectile/preflight diagnostics on missing target: {:?}",
        rep1.diagnostics
    );
    assert_eq!(*vm_kills.borrow(), 0);

    // 2. Case-insensitive target path (`"bandit_0"`) matches `"Bandit_0"` and kills it (50 HP -> 0 HP).
    let rep2 = gw.step_gameplay(&make_req(
        2,
        vec![HostProjectileDamage {
            target_path: "bandit_0".to_string(),
            damage: 80.0,
            is_crit: false,
            element: DamageElement::Fire,
        }],
    ));
    assert!(
        !rep2
            .diagnostics
            .iter()
            .any(|s| s.subsystem == "combat_projectile_hit" || s.subsystem == "preflight"),
        "unexpected projectile/preflight diagnostics on live target: {:?}",
        rep2.diagnostics
    );
    assert_eq!(*vm_kills.borrow(), 1);
    assert_eq!(rep2.combat_kills, 1);

    // 3. Direct hit against the already-dead VM pawn is ignored cleanly with 0 extra kills.
    let rep3 = gw.step_gameplay(&make_req(
        3,
        vec![HostProjectileDamage {
            target_path: "Bandit_0".to_string(),
            damage: 80.0,
            is_crit: true,
            element: DamageElement::Explosive,
        }],
    ));
    assert!(
        !rep3
            .diagnostics
            .iter()
            .any(|s| s.subsystem == "combat_projectile_hit" || s.subsystem == "preflight"),
        "unexpected projectile/preflight diagnostics on already-dead target: {:?}",
        rep3.diagnostics
    );
    assert_eq!(*vm_kills.borrow(), 1);
    assert_eq!(rep3.combat_kills, 0);
}

#[test]
fn play_world_interactive_vertical_slice_gate_passes_14_of_14_links() {
    use ow_assets::mission_log::{ExtractedMissionDef, ExtractedObjectiveDef};
    use ow_save::model::PlayerSaveGame;

    use crate::down::{HostPlayDownConfig, HostPlayDownRuntime};
    use crate::fast_travel_station::{
        FastTravelStationsState, PlacedTravelStation, StationExitPoint, TravelStationKind,
    };
    use crate::interact::{LootContainerKind, LootContainerPlacement, LootContainerRegistry};
    use crate::inventory::InventoryState;
    use crate::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
    use crate::loot::LootWorldState;
    use crate::sanctuary_slice::{
        PlaySliceGateObserver, PlaySliceLink, SanctuaryFireMissionStage, SanctuaryFireMissionState,
        SanctuaryRangeCombatState,
    };
    use crate::vendors::{
        VendorCurrency, VendorItemKind, VendorMachine, VendorStockItem, VendorsState,
    };

    let synth_gun = |name: &str, maker: &str, fam: WeaponFamily, rarity: &str, val: i32| {
        let mut ws = WeaponStats::new(36.0, 0.16, Some(1.0), Some(5000.0));
        ws.clip_size = Some(18);
        ws.initial_clip = Some(18);
        ws.initial_total_ammo = Some(180);
        let mut slot = LoadoutSlot::new(name, maker, fam, rarity, 8, ws, GestaltParts::default());
        slot.monetary_value = val;
        slot
    };

    // Synthetic 4-slot loadout + backpack replacement weapon (invented values only; AGENTS.md rule 9).
    let loadout = PlayLoadout::new(vec![
        synth_gun("Synth Pistol", "Vladof", WeaponFamily::Pistol, "Common", 50),
        synth_gun("Synth SMG", "Dahl", WeaponFamily::Smg, "Uncommon", 75),
        synth_gun("Synth Rifle", "Jakobs", WeaponFamily::AssaultRifle, "Uncommon", 90),
        synth_gun("Synth Shotgun", "Tediore", WeaponFamily::Shotgun, "Rare", 110),
    ]);
    let inventory = InventoryState::with_starter_items(
        8,
        vec![synth_gun(
            "Synth Reserve SMG",
            "Maliwan",
            WeaponFamily::Smg,
            "Rare",
            145,
        )],
    );

    // Synthetic Sanctuary Fire Mission definition (zero game prose; AGENTS.md rule 1).
    let mission_def = ExtractedMissionDef {
        id: "SynthSlice.M_SanctuaryRangeDrill".to_string(),
        name: "Synthetic Range Drill".to_string(),
        summary: "Test live combat, Phaselock, loot, and turn-in at the synthetic range.".to_string(),
        description: "Enter the firing lane, clear the target dummy, and report back.".to_string(),
        teaser: Some("Synthetic firing-range drill.".to_string()),
        turn_in_description: Some("Return to the range officer to collect the payout.".to_string()),
        level: 8,
        xp: 450,
        credits: 225,
        objectives: vec![
            ExtractedObjectiveDef {
                name: "GoToRange".to_string(),
                progress_message: "Enter Synthetic Range".to_string(),
                count: 1,
                optional: false,
            },
            ExtractedObjectiveDef {
                name: "KillDummy".to_string(),
                progress_message: "Defeat Target Dummy".to_string(),
                count: 1,
                optional: false,
            },
        ],
    };
    let mission = SanctuaryFireMissionState::new(
        Some(mission_def),
        [100.0, 120.0, 82.0],
        [520.0, 0.0, 82.0],
        260.0,
    );

    // Synthetic interactive loot container & world loot state.
    let containers = LootContainerRegistry::from_placements([LootContainerPlacement {
        object_path: "SynthSanctuary.RedWeaponChest_0".to_string(),
        kind: LootContainerKind::RedWeaponChest,
        pos: [240.0, 50.0, 24.0],
        yaw_rad: std::f32::consts::PI,
    }]);
    let loot_world = LootWorldState::empty();

    // Synthetic vending machine stocked with affordable Pistol Ammo + synthetic weapon.
    let vendor_machine = VendorMachine {
        id: "SynthSanctuary.WeaponsVendor_0".to_string(),
        point: "SynthSanctuary.WeaponsVendor_0".to_string(),
        display_name: "Synth Munitions".to_string(),
        kind: ow_mission::vendors::ShopKind::Weapons,
        location: [180.0, -140.0, 0.0],
        rotation: rot_zero(),
        world_min: [140.0, -180.0, 0.0],
        world_max: [220.0, -100.0, 120.0],
        stock: vec![
            VendorStockItem {
                title: "Pistol Ammo Pack".to_string(),
                subtitle: "54 rounds".to_string(),
                rarity_name: "Common".to_string(),
                rarity_color: [1.0, 1.0, 1.0],
                item_level: 8,
                monetary_value: 20,
                price: 50,
                currency: VendorCurrency::Credits,
                featured: false,
                infinite_stock: true,
                sold_out: false,
                kind: VendorItemKind::Ammo {
                    family: WeaponFamily::Pistol,
                    amount: 54,
                },
            },
            VendorStockItem {
                title: "Synth Vendor Pistol".to_string(),
                subtitle: "Pistol".to_string(),
                rarity_name: "Rare".to_string(),
                rarity_color: [0.15, 0.45, 1.0],
                item_level: 8,
                monetary_value: 120,
                price: 380,
                currency: VendorCurrency::Credits,
                featured: true,
                infinite_stock: false,
                sold_out: false,
                kind: VendorItemKind::Weapon {
                    slot: Box::new(synth_gun(
                        "Synth Vendor Pistol",
                        "Hyperion",
                        WeaponFamily::Pistol,
                        "Rare",
                        120,
                    )),
                },
            },
        ],
        restock_count: 0,
    };
    let vendors = VendorsState::from_machines(vec![vendor_machine], 20.0, 8, Vec::new());

    // Synthetic Fast Travel & New-U Respawn station.
    let station = PlacedTravelStation::synthetic(
        "SynthSanctuary.FastTravelStation_0",
        TravelStationKind::FastTravel,
        [280.0, -240.0, 40.0],
        Rotator::new(0, 32768, 0),
        vec![
            StationExitPoint {
                path: "SynthSanctuary.ExitPoint_0".to_string(),
                location: [40.0, -40.0, 82.0],
                rotation: rot_zero(),
                yaw_deg: 0.0,
            },
            StationExitPoint {
                path: "SynthSanctuary.ExitPoint_1".to_string(),
                location: [80.0, -40.0, 82.0],
                rotation: rot_zero(),
                yaw_deg: 0.0,
            },
        ],
    )
    .expect("synthetic FastTravelStation");
    let fast_travel = FastTravelStationsState::from_stations(vec![station]);

    // Deterministic HostPlayDownRuntime paced to complete inside the preset's New-U wait window.
    let down_runtime = HostPlayDownRuntime::new(HostPlayDownConfig {
        base_ffyl_duration_sec: 12.0,
        bleed_out_anim_sec: 0.25,
        respawn_hold_sec: 0.35,
        rerez_duration_sec: 0.45,
        respawn_station_location: [40.0, -40.0, 82.0],
        respawn_station_rotation: rot_zero(),
        ..HostPlayDownConfig::default()
    });

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 82.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_map_name("Sanctuary")
    .with_loadout(loadout)
    .with_inventory(inventory)
    .with_sanctuary_mission(mission)
    .with_sanctuary_range(SanctuaryRangeCombatState::empty())
    .with_loot_containers(containers)
    .with_loot(loot_world)
    .with_vendors(vendors)
    .with_money(1000)
    .with_fast_travel_stations(fast_travel)
    .with_host_down_runtime(down_runtime)
    .with_play_script(PlayScript::sanctuary_vertical_slice_14_links());

    let mut observer = PlaySliceGateObserver::new();
    let mut finished = false;
    for _ in 0..450 {
        let snap = sim.step(&[], FRAME_60).unwrap();
        observer.observe_step(&sim, &snap);
        if snap.finished {
            finished = true;
            break;
        }
    }

    assert!(finished, "14-link vertical-slice preset script must run to completion");

    let report = observer.finish();
    assert_eq!(report.total_count(), 14);
    assert_eq!(
        report.passed_count(),
        14,
        "expected 14/14 interactive vertical-slice links to pass:\n{}",
        report.format_summary()
    );
    assert!(
        report.all_passed(),
        "expected all_passed() == true:\n{}",
        report.format_summary()
    );
    assert!(report.failed_links().is_empty());

    // Sanity-check key live PlayWorld outcomes beyond the report summary.
    assert!(stats.borrow().combat_kills >= 1, "expected at least one enemy kill");
    assert!(stats.borrow().phaselock_casts >= 1, "expected at least one Phaselock cast");
    assert!(stats.borrow().respawns >= 1, "expected at least one New-U respawn");
    assert_eq!(
        sim.sanctuary_mission().map(SanctuaryFireMissionState::stage),
        Some(SanctuaryFireMissionStage::Complete),
        "Sanctuary Fire Mission must finish Complete"
    );
    assert!(sim.fast_travel_menu().open, "Fast Travel menu must be open at end of preset");
    assert!(
        report.outcome(PlaySliceLink::L14SaveAndFastTravelReady).unwrap().passed,
        "L14 save & fast-travel readiness must pass"
    );

    // Explicit OWSV v1 host save round-trip verification after the full 14-link run.
    let exported = sim.export_host_save(0, "Sanctuary");
    let encoded = exported.encode_host_session().expect("OWSV v1 encode");
    let decoded = PlayerSaveGame::decode_host_session(&encoded).expect("OWSV v1 decode");
    assert_eq!(decoded, exported);
}

#[test]
fn play_world_idle_and_negative_guards_do_not_falsely_pass_slice_links() {
    use crate::fast_travel_station::{
        FastTravelStationsState, PlacedTravelStation, StationExitPoint, TravelStationKind,
    };
    use crate::interact::{LootContainerKind, LootContainerPlacement, LootContainerRegistry};
    use crate::pause_movie::FrontEndMenuState;
    use crate::sanctuary_slice::{
        PlaySliceGateObserver, PlaySliceLink, SanctuaryFireMissionState,
        SanctuaryRangeCombatState,
    };
    use crate::sim::Snapshot;

    // 1. Idle PlayWorld with FastTravelStation, mission, and container must pass ONLY L1 (not L2..=L14).
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let containers = LootContainerRegistry::from_placements([LootContainerPlacement {
        object_path: "Synth.Container_Idle".to_string(),
        kind: LootContainerKind::CardboardBox,
        pos: [120.0, 0.0, 0.0],
        yaw_rad: 0.0,
    }]);
    let station = PlacedTravelStation::synthetic(
        "Synth.FastTravel_Idle",
        TravelStationKind::FastTravel,
        [240.0, 0.0, 0.0],
        rot_zero(),
        vec![StationExitPoint {
            path: "Synth.Exit_0".to_string(),
            location: [200.0, 0.0, 82.0],
            rotation: rot_zero(),
            yaw_deg: 0.0,
        }],
    )
    .expect("synthetic FastTravelStation");
    let fast_travel = FastTravelStationsState::from_stations(vec![station]);
    let idle_script = crate::play::script::parse_play_script("0.25 0 0 0 0 idle_wait\n")
        .expect("parse idle script");
    let mut sim = PlayWorld::new(
        flat_arena(),
        maya_mover([0.0, 0.0, 82.0], rot_zero()),
        None,
        Rc::clone(&stats),
    )
    .with_map_name("Sanctuary")
    .with_sanctuary_mission(SanctuaryFireMissionState::from_definition(None))
    .with_sanctuary_range(SanctuaryRangeCombatState::empty())
    .with_loot_containers(containers)
    .with_fast_travel_stations(fast_travel)
    .with_play_script(idle_script);

    let mut observer = PlaySliceGateObserver::new();
    for _ in 0..20 {
        let snap = sim.step(&[], FRAME_60).unwrap();
        observer.observe_step(&sim, &snap);
        if snap.finished {
            break;
        }
    }
    let idle_report = observer.finish();
    assert!(idle_report.outcome(PlaySliceLink::L1SpawnMaya).unwrap().passed);
    assert_eq!(
        idle_report.passed_count(),
        1,
        "idle wait world must pass ONLY L1, got:\n{}",
        idle_report.format_summary()
    );

    // 2. Front-end menu effective FOV must NOT pass L3, and Alive Fast-Travel tunnel must NOT pass L13.
    let mut neg_obs = PlaySliceGateObserver::new();
    let mut snap = Snapshot::default();
    snap.view = Some(crate::sim::ViewPose {
        eye: [0.0, 0.0, 152.0],
        rotation: rot_zero(),
        fly: false,
    });
    snap.front_end_menu = Some(FrontEndMenuState::new(false));
    snap.effective_fov_deg = Some(90.0);
    snap.down_phase = crate::down::DownPhase::Alive;
    snap.down_post_process.new_u_tunnel_alpha = 0.85;
    neg_obs.observe_snapshot(&snap);
    assert!(!neg_obs.is_passed(PlaySliceLink::L3AimAndAds));
    assert!(!neg_obs.is_passed(PlaySliceLink::L13NewURespawn));

    // 3. Passing L2 then falling below the fall floor must revoke L2.
    let mut walk_snap = Snapshot::default();
    walk_snap.view = Some(crate::sim::ViewPose {
        eye: [50.0, 0.0, 152.0],
        rotation: rot_zero(),
        fly: false,
    });
    neg_obs.observe_snapshot(&walk_snap);
    assert!(neg_obs.is_passed(PlaySliceLink::L2WalkAndCollide));
    walk_snap.view = Some(crate::sim::ViewPose {
        eye: [50.0, 0.0, -60_000.0],
        rotation: rot_zero(),
        fly: false,
    });
    neg_obs.observe_snapshot(&walk_snap);
    assert!(!neg_obs.is_passed(PlaySliceLink::L2WalkAndCollide));
}
