//! Synthetic unit tests for `player_login.rs`, `set_base::AllowCoincidentTurnedHardAttach`, and
//! `physics::opt_float` with `PropKind::FloatAttribute` (`ParityMode::Off` and `ParityMode::Reference`).
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_balance::types::{AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough};
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_package::store::PackageStore;
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;

use crate::pools::Counters;
use crate::world::player_login::*;
use crate::world::{BalanceState, World};

fn def_class(vm: &mut Vm, path: &str, parent: Option<ClassId>, props: Vec<(&str, PropKind)>) -> ClassId {
    let decls: Vec<PropertyDecl> =
        props.into_iter().map(|(n, k)| PropertyDecl::new(vm.space.names.intern(n), k)).collect();
    vm.space.classes.define(path, parent, decls).unwrap()
}

fn def_struct(vm: &mut Vm, path: &str, props: Vec<(&str, PropKind)>) -> StructId {
    let decls: Vec<PropertyDecl> =
        props.into_iter().map(|(n, k)| PropertyDecl::new(vm.space.names.intern(n), k)).collect();
    vm.space.classes.define_struct(path, None, decls).unwrap()
}

fn new_world(mode: ParityMode) -> (World, ClassId, ClassId) {
    let defs = DefStore::new(PackageStore::new_empty(), IdentityPolicy::FirstInScanOrder, mode);
    let attrs = AttributeSystem::standard().unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), mode);
    let obj_cls = def_class(&mut vm, "Core.Object", None, vec![]);
    let obj_prop = PropKind::Object { class: obj_cls };
    let actor_cls = def_class(
        &mut vm,
        "Engine.Actor",
        Some(obj_cls),
        vec![
            ("bDeleteMe", PropKind::Bool),
            ("bTickIsDisabled", PropKind::Bool),
            ("Touching", PropKind::Array(Box::new(obj_prop))),
        ],
    );
    let snap = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::new(0).unwrap(),
        PlayerCount::SINGLE,
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )
    .unwrap();
    let mut w = World::new(vm, BalanceState::new(snap), &[]).unwrap();
    register(&mut w.vm).unwrap();
    (w, obj_cls, actor_cls)
}

fn add_native(vm: &mut Vm, owner: ClassId, path: &str, key: &str, params: Vec<(&str, PropKind)>) -> FuncId {
    let pdecls: Vec<PropertyDecl> =
        params.into_iter().map(|(n, k)| PropertyDecl::new(vm.space.names.intern(n), k)).collect();
    let f = FunctionDecl::native(ObjectPath::parse(path).unwrap(), key)
        .with_owner(owner)
        .with_params(pdecls);
    vm.declare_function(f).unwrap()
}

fn set_prop(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let c = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(c, name).unwrap();
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn get_prop(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let c = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(c, name).unwrap();
    vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

fn ret(vm: &mut Vm, f: FuncId, this: Option<ObjRef>, args: Vec<Value>) -> Value {
    vm.call(f, this, args).unwrap().ret
}

#[test]
fn reference_mode_leaves_every_player_login_binding_unbound() {
    let (mut w, _, _) = new_world(ParityMode::Reference);
    let vm = &mut w.vm;
    for key in [
        GET_NEXT_PLAYER_ID_KEY,
        IS_IN_SEAMLESS_TRAVEL_KEY,
        IS_CONSOLE_BUILD_KEY,
        IS_MENU_LEVEL_KEY,
        NOTIFY_MATCH_STARTED_KEY,
        GET_GAME_SEQUENCE_KEY,
        FIND_SEQ_OBJECTS_BY_CLASS_KEY,
        ADD_PLAYER_TO_DIRECTOR_TRACKS_KEY,
        SEQUENCE_EVENT_CHECK_ACTIVATE_KEY,
        HAS_CLIENT_LOADED_KEY,
        GET_PLAYER_NET_ADDR_KEY,
        IS_PRIMARY_PLAYER_KEY,
        IS_SPLITSCREEN_PLAYER_KEY,
        SET_NET_SPEED_KEY,
        RESET_TIME_MARGIN_KEY,
        CLIENT_UPDATE_STREAMING_KEY,
        CLIENT_FLUSH_STREAMING_KEY,
        SET_ANCHOR_KEY,
        CLEAR_PATH_STEP_KEY,
        SET_DESIRED_ROTATION_KEY,
        SET_TICK_IS_DISABLED_KEY,
        IS_USING_VEHICLE_EX_KEY,
        UNIQUE_NET_ID_TO_STRING_KEY,
        ACTOR_SET_CAN_TARGET_CHEAT_KEY,
        VEHICLE_SET_CAN_TARGET_CHEAT_KEY,
        GET_TARGETABLE_LIST_KEY,
        WORLD_SOUND_STATIC_SET_STATE_KEY,
    ] {
        assert!(!vm.is_bound_in(ENGINE_PACKAGE, key), "Reference must not bind Engine.{key}");
    }
    for key in [
        TRY_SPAWN_LEVIATHAN_KEY,
        GET_NO_TARGET_PLAYERS_KEY,
        GET_GFX_MANAGER_KEY,
        GET_RENDER_TEXTURE_MANAGER_KEY,
        GET_PLATFORM_KEY,
        GET_MY_CONTROLLER_ID_KEY,
        GFX_SUBSCRIBE_KEY,
    ] {
        assert!(!vm.is_bound_in(GEARBOX_PACKAGE, key), "Reference must not bind GearboxFramework.{key}");
    }
    assert!(!vm.is_bound_in(GAME_FRAMEWORK_PACKAGE, KEEP_PLAYING_LOADING_MOVIE_KEY));
    for key in [
        IS_BINK_MOVIE_PLAYING_KEY,
        USE_SCALEFORM_LOADING_MOVIE_KEY,
        WILLOW_SHOW_LOADING_MOVIE_KEY,
        GET_THE_LCD_HELPER_KEY,
        WILLOW_HUD_LOAD_BUILD_INFO_KEY,
        GET_DEFAULT_DEFAULT_FOV_KEY,
        TO_VFOV_KEY,
        DIRTY_VIEW_POINT_KEY,
        GET_WILLOW_SAVE_GAME_MANAGER_KEY,
        COMPUTE_PACKED_SYSTEM_TIME_KEY,
        COMPUTE_LOCKOUT_TIME_ADJUST_KEY,
        WILLOW_CLIENT_UPDATE_STREAMING_KEY,
        SET_RESTART_AFTER_LOGIN_KEY,
        SHOULD_RESTART_AFTER_LOGIN_KEY,
        TRY_SPAWN_STATS_REPL_KEY,
        CREATE_SAVE_REPL_KEY,
        PAUSE_TICKER_SET_TIMER_KEY,
        PAUSE_TICKER_IS_TIMER_ACTIVE_KEY,
        PAUSE_TICKER_CLEAR_TIMER_KEY,
        LEVIATHAN_PARTNER_JOINED_KEY,
        PAWN_DATA_REF_APPLIED_KEY,
        WILLOW_VEHICLE_SET_CAN_TARGET_CHEAT_KEY,
    ] {
        assert!(!vm.is_bound_in(WILLOW_PACKAGE, key), "Reference must not bind WillowGame.{key}");
    }
    vm.register_iterator(TOUCHING_ACTORS_KEY, Rc::new(|_| Ok(ow_vm::api::IteratorResult::new(1, vec![]))))
        .expect("Actor.TouchingActors must be unbound under Reference");
    let err = crate::world::set_base::enable_coincident_turned_hard_attach(vm).unwrap_err();
    assert!(matches!(err, VmError::NotYet(n) if n.missing == Missing::NotPorted));
}

#[test]
fn off_login_and_pawn_natives_behave_cleanly_and_reject_bad_receivers() {
    let (mut w, obj_cls, actor_cls) = new_world(ParityMode::Off);
    let vm = &mut w.vm;
    let obj_prop = PropKind::Object { class: obj_cls };
    let rot_struct = def_struct(
        vm,
        "Core.Object.Rotator",
        vec![("Pitch", PropKind::Int), ("Yaw", PropKind::Int), ("Roll", PropKind::Int)],
    );
    let gi_cls = def_class(vm, "Engine.GameInfo", Some(actor_cls), vec![("CurrentID", PropKind::Int)]);
    let wi_cls = def_class(vm, "Engine.WorldInfo", Some(actor_cls), vec![("bIsMenuLevel", PropKind::Bool)]);
    let net_conn_cls = def_class(vm, "Engine.NetConnection", Some(obj_cls), vec![]);
    let local_player_cls =
        def_class(vm, "Engine.LocalPlayer", Some(obj_cls), vec![("CurrentNetSpeed", PropKind::Int)]);
    let pc_cls = def_class(
        vm,
        "Engine.PlayerController",
        Some(actor_cls),
        vec![
            ("Player", obj_prop.clone()),
            ("NetPlayerIndex", PropKind::Byte { enum_: None }),
            ("TimeMargin", PropKind::Float),
        ],
    );
    let gpc_cls = def_class(vm, "GearboxFramework.GearboxPlayerController", Some(pc_cls), vec![]);
    let wpc_cls =
        def_class(vm, "WillowGame.WillowPlayerController", Some(gpc_cls), vec![("bViewPointDirty", PropKind::Bool)]);
    let wgi_cls = def_class(vm, "WillowGame.WillowGameInfo", Some(gi_cls), vec![]);
    let ticker_cls = def_class(vm, "WillowGame.WillowPauseTicker", Some(obj_cls), vec![]);
    let gbx_globals_cls = def_class(vm, "GearboxFramework.GearboxGlobals", Some(obj_cls), vec![]);
    let eng_globals_cls =
        def_class(vm, "Engine.GearboxEngineGlobals", Some(obj_cls), vec![("TheTargetableList", obj_prop.clone())]);
    let pawn_cls = def_class(
        vm,
        "Engine.Pawn",
        Some(actor_cls),
        vec![
            ("Anchor", obj_prop),
            ("DesiredRotation", PropKind::Struct(rot_struct)),
            ("bDesiredRotationSet", PropKind::Bool),
            ("bLockDesiredRotation", PropKind::Bool),
            ("bUnlockWhenReached", PropKind::Bool),
        ],
    );

    let f_next_id = add_native(vm, gi_cls, "Engine.GameInfo.GetNextPlayerID", GET_NEXT_PLAYER_ID_KEY, vec![]);
    let f_seamless = add_native(vm, wi_cls, "Engine.WorldInfo.IsInSeamlessTravel", IS_IN_SEAMLESS_TRAVEL_KEY, vec![]);
    let f_console = add_native(
        vm,
        wi_cls,
        "Engine.WorldInfo.IsConsoleBuild",
        IS_CONSOLE_BUILD_KEY,
        vec![("ConsoleType", PropKind::Byte { enum_: None })],
    );
    let f_menu = add_native(
        vm,
        wi_cls,
        "Engine.WorldInfo.IsMenuLevel",
        IS_MENU_LEVEL_KEY,
        vec![("MapName", PropKind::Str)],
    );
    let f_seq = add_native(vm, wi_cls, "Engine.WorldInfo.GetGameSequence", GET_GAME_SEQUENCE_KEY, vec![]);
    let f_loaded =
        add_native(vm, pc_cls, "Engine.PlayerController.HasClientLoadedCurrentWorld", HAS_CLIENT_LOADED_KEY, vec![]);
    let f_addr =
        add_native(vm, pc_cls, "Engine.PlayerController.GetPlayerNetworkAddress", GET_PLAYER_NET_ADDR_KEY, vec![]);
    let f_primary = add_native(vm, pc_cls, "Engine.PlayerController.IsPrimaryPlayer", IS_PRIMARY_PLAYER_KEY, vec![]);
    let out_idx = vm.space.names.intern("OutIdx");
    let f_split = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("Engine.PlayerController.IsSplitscreenPlayer").unwrap(),
                IS_SPLITSCREEN_PLAYER_KEY,
            )
            .with_owner(pc_cls)
            .with_params(vec![
                PropertyDecl::new(out_idx, PropKind::Int).with_flags(PropertyDecl::PARAM | PropertyDecl::OUT),
            ]),
        )
        .unwrap();
    let f_netspeed = add_native(
        vm,
        pc_cls,
        "Engine.PlayerController.SetNetSpeed",
        SET_NET_SPEED_KEY,
        vec![("NewSpeed", PropKind::Int)],
    );
    let f_margin = add_native(vm, pc_cls, "Engine.PlayerController.ResetTimeMargin", RESET_TIME_MARGIN_KEY, vec![]);
    let f_tick_dis = add_native(
        vm,
        actor_cls,
        "Engine.Actor.SetTickIsDisabled",
        SET_TICK_IS_DISABLED_KEY,
        vec![("bInDisabled", PropKind::Bool)],
    );
    let f_des_rot = add_native(
        vm,
        pawn_cls,
        "Engine.Pawn.SetDesiredRotation",
        SET_DESIRED_ROTATION_KEY,
        vec![
            ("Target", PropKind::Struct(rot_struct)),
            ("InLock", PropKind::Bool),
            ("InUnlock", PropKind::Bool),
            ("Interp", PropKind::Float),
            ("Reset", PropKind::Bool),
        ],
    );
    let f_clear_path = add_native(vm, pawn_cls, "Engine.Pawn.ClearPathStep", CLEAR_PATH_STEP_KEY, vec![]);
    let f_tlist =
        add_native(vm, eng_globals_cls, "Engine.GearboxEngineGlobals.GetTargetableList", GET_TARGETABLE_LIST_KEY, vec![]);
    let f_leviathan = add_native(
        vm,
        gpc_cls,
        "GearboxFramework.GearboxPlayerController.TryAndSpawnLeviathanChannel",
        TRY_SPAWN_LEVIATHAN_KEY,
        vec![("Conn", PropKind::Object { class: obj_cls })],
    );
    let f_platform = add_native(vm, gbx_globals_cls, "GearboxFramework.GearboxGlobals.GetPlatform", GET_PLATFORM_KEY, vec![]);
    let f_fov = add_native(
        vm,
        wpc_cls,
        "WillowGame.WillowPlayerController.GetDefaultDefaultFOV",
        GET_DEFAULT_DEFAULT_FOV_KEY,
        vec![],
    );
    let f_vfov = add_native(
        vm,
        wpc_cls,
        "WillowGame.WillowPlayerController.ToVFOV",
        TO_VFOV_KEY,
        vec![("HFOV", PropKind::Float)],
    );
    let f_dirty =
        add_native(vm, wpc_cls, "WillowGame.WillowPlayerController.DirtyViewPoint", DIRTY_VIEW_POINT_KEY, vec![]);
    let f_set_restart = add_native(
        vm,
        wgi_cls,
        "WillowGame.WillowGameInfo.SetRestartPlayerAfterLogin",
        SET_RESTART_AFTER_LOGIN_KEY,
        vec![("Idx", PropKind::Int), ("Flag", PropKind::Bool)],
    );
    let f_should_restart = add_native(
        vm,
        wgi_cls,
        "WillowGame.WillowGameInfo.ShouldRestartPlayerAfterLogin",
        SHOULD_RESTART_AFTER_LOGIN_KEY,
        vec![("Idx", PropKind::Int)],
    );
    let f_t_set = add_native(
        vm,
        ticker_cls,
        "WillowGame.WillowPauseTicker.SetTimer",
        PAUSE_TICKER_SET_TIMER_KEY,
        vec![
            ("Rate", PropKind::Float),
            ("Loop", PropKind::Bool),
            ("Func", PropKind::Name),
            ("Obj", PropKind::Object { class: obj_cls }),
        ],
    );
    let f_t_act = add_native(
        vm,
        ticker_cls,
        "WillowGame.WillowPauseTicker.IsTimerActive",
        PAUSE_TICKER_IS_TIMER_ACTIVE_KEY,
        vec![("Func", PropKind::Name), ("Obj", PropKind::Object { class: obj_cls })],
    );
    let f_t_clr = add_native(
        vm,
        ticker_cls,
        "WillowGame.WillowPauseTicker.ClearTimer",
        PAUSE_TICKER_CLEAR_TIMER_KEY,
        vec![("Func", PropKind::Name), ("Obj", PropKind::Object { class: obj_cls })],
    );

    let gi = vm.instantiate(wgi_cls, "GI_0").unwrap();
    assert_eq!(ret(vm, f_next_id, Some(gi), vec![]), Value::Int(0));
    assert_eq!(ret(vm, f_next_id, Some(gi), vec![]), Value::Int(1));
    assert_eq!(get_prop(vm, gi, "CurrentID"), Value::Int(2));

    let wi = vm.instantiate(wi_cls, "WI_0").unwrap();
    assert_eq!(ret(vm, f_seamless, Some(wi), vec![]), Value::Bool(false));
    assert_eq!(ret(vm, f_console, Some(wi), vec![Value::Byte(0)]), Value::Bool(false));
    assert_eq!(ret(vm, f_menu, Some(wi), vec![Value::Str("menumap".into())]), Value::Bool(true));
    assert_eq!(ret(vm, f_menu, Some(wi), vec![Value::Str("Sanctuary_P".into())]), Value::Bool(false));
    assert_eq!(ret(vm, f_seq, Some(wi), vec![]), Value::Object(None));

    let lp = vm.instantiate(local_player_cls, "LP_0").unwrap();
    let pc = vm.instantiate(wpc_cls, "WPC_0").unwrap();
    set_prop(vm, pc, "Player", Value::Object(Some(lp)));
    set_prop(vm, pc, "TimeMargin", Value::Float(3.5));
    assert_eq!(ret(vm, f_loaded, Some(pc), vec![]), Value::Bool(true));
    assert_eq!(ret(vm, f_addr, Some(pc), vec![]), Value::Str("".into()));
    assert_eq!(ret(vm, f_primary, Some(pc), vec![]), Value::Bool(true));
    assert_eq!(ret(vm, f_split, Some(pc), vec![Value::Int(9)]), Value::Bool(false));
    vm.call(f_netspeed, Some(pc), vec![Value::Int(10000)]).unwrap();
    assert_eq!(get_prop(vm, lp, "CurrentNetSpeed"), Value::Int(10000));
    vm.call(f_margin, Some(pc), vec![]).unwrap();
    assert_eq!(get_prop(vm, pc, "TimeMargin"), Value::Float(0.0));

    let conn = vm.instantiate(net_conn_cls, "Conn_0").unwrap();
    set_prop(vm, pc, "Player", Value::Object(Some(conn)));
    assert!(matches!(
        vm.call(f_loaded, Some(pc), vec![]).unwrap_err(),
        VmError::NotYet(n) if matches!(n.missing, Missing::LayerAbsent(_))
    ));
    assert!(matches!(
        vm.call(f_leviathan, Some(pc), vec![Value::Object(Some(conn))]).unwrap_err(),
        VmError::NotYet(n) if matches!(n.missing, Missing::LayerAbsent(_))
    ));
    vm.call(f_leviathan, Some(pc), vec![Value::Object(None)]).unwrap();

    assert_eq!(ret(vm, f_platform, None, vec![]), Value::Byte(GBX_PLATFORM_PC));
    assert_eq!(ret(vm, f_fov, Some(pc), vec![]), Value::Float(90.0));
    let Value::Float(vfov) = ret(vm, f_vfov, Some(pc), vec![Value::Float(90.0)]) else {
        panic!("expected float");
    };
    assert!((vfov - 58.7155).abs() < 0.05, "vfov={vfov}");
    vm.call(f_dirty, Some(pc), vec![]).unwrap();
    assert_eq!(get_prop(vm, pc, "bViewPointDirty"), Value::Bool(true));

    assert_eq!(ret(vm, f_should_restart, Some(gi), vec![Value::Int(0)]), Value::Bool(false));
    vm.call(f_set_restart, Some(gi), vec![Value::Int(0), Value::Bool(true)]).unwrap();
    assert_eq!(ret(vm, f_should_restart, Some(gi), vec![Value::Int(0)]), Value::Bool(true));

    let ticker = vm.instantiate(ticker_cls, "Ticker_0").unwrap();
    let fn_name = vm.space.names.intern("PollState");
    assert_eq!(
        ret(vm, f_t_act, Some(ticker), vec![Value::Name(fn_name), Value::Object(Some(pc))]),
        Value::Bool(false)
    );
    vm.call(f_t_set, Some(ticker), vec![Value::Float(0.25), Value::Bool(true), Value::Name(fn_name), Value::Object(Some(pc))])
        .unwrap();
    assert_eq!(
        ret(vm, f_t_act, Some(ticker), vec![Value::Name(fn_name), Value::Object(Some(pc))]),
        Value::Bool(true)
    );
    vm.call(f_t_clr, Some(ticker), vec![Value::Name(fn_name), Value::Object(Some(pc))]).unwrap();
    assert_eq!(
        ret(vm, f_t_act, Some(ticker), vec![Value::Name(fn_name), Value::Object(Some(pc))]),
        Value::Bool(false)
    );

    let pawn = vm.instantiate(pawn_cls, "Pawn_0").unwrap();
    let r1 = Value::Struct(Rc::new(StructValue {
        ty: rot_struct,
        fields: vec![Value::Int(0), Value::Int(8192), Value::Int(0)],
    }));
    let r2 = Value::Struct(Rc::new(StructValue {
        ty: rot_struct,
        fields: vec![Value::Int(0), Value::Int(16384), Value::Int(0)],
    }));
    vm.call(f_des_rot, Some(pawn), vec![r1.clone(), Value::Bool(true), Value::Bool(true)]).unwrap();
    assert_eq!(get_prop(vm, pawn, "DesiredRotation"), r1);
    assert_eq!(get_prop(vm, pawn, "bDesiredRotationSet"), Value::Bool(true));
    assert_eq!(get_prop(vm, pawn, "bLockDesiredRotation"), Value::Bool(true));
    assert_eq!(get_prop(vm, pawn, "bUnlockWhenReached"), Value::Bool(true));
    vm.call(f_des_rot, Some(pawn), vec![r2, Value::Bool(false), Value::Bool(false)]).unwrap();
    assert_eq!(get_prop(vm, pawn, "DesiredRotation"), r1);
    vm.call(f_clear_path, Some(pawn), vec![]).unwrap();
    vm.call(f_tick_dis, Some(pawn), vec![Value::Bool(true)]).unwrap();
    assert_eq!(get_prop(vm, pawn, "bTickIsDisabled"), Value::Bool(true));

    let eg = vm.instantiate(eng_globals_cls, "EG_0").unwrap();
    let tl = vm.instantiate(obj_cls, "TL_0").unwrap();
    assert_eq!(ret(vm, f_tlist, Some(eg), vec![]), Value::Object(None));
    set_prop(vm, eg, "TheTargetableList", Value::Object(Some(tl)));
    assert_eq!(ret(vm, f_tlist, Some(eg), vec![]), Value::Object(Some(tl)));

    let before = Counters::read(vm);
    assert!(matches!(vm.call(f_next_id, Some(pawn), vec![]).unwrap_err(), VmError::Script { .. }));
    assert!(matches!(vm.call(f_clear_path, Some(gi), vec![]).unwrap_err(), VmError::Script { .. }));
    vm.space.heap.get_mut(pawn).unwrap().destroyed = true;
    assert!(matches!(vm.call(f_clear_path, Some(pawn), vec![]).unwrap_err(), VmError::Script { .. }));
    assert_eq!(Counters::read(vm), before);
}

#[test]
fn set_anchor_refuses_short_navigation_point_write_free() {
    let (mut w, obj_cls, actor_cls) = new_world(ParityMode::Off);
    let vm = &mut w.vm;
    let obj_prop = PropKind::Object { class: obj_cls };
    let nav_cls = def_class(
        vm,
        "Engine.NavigationPoint",
        Some(actor_cls),
        vec![("AnchoredPawn", obj_prop.clone()), ("LastAnchoredPawnTime", PropKind::Float)],
    );
    let pawn_cls = def_class(vm, "Engine.Pawn", Some(actor_cls), vec![("Anchor", obj_prop.clone())]);
    let f_set_anchor = add_native(
        vm,
        pawn_cls,
        "Engine.Pawn.SetAnchor",
        SET_ANCHOR_KEY,
        vec![("NewAnchor", obj_prop)],
    );

    let pawn = vm.instantiate(pawn_cls, "Pawn_Anchor").unwrap();
    let short_nav = vm.instantiate(nav_cls, "Nav_Short").unwrap();
    vm.space.heap.get_mut(short_nav).unwrap().slots.clear();

    let before = Counters::read(vm);
    let err = vm.call(f_set_anchor, Some(pawn), vec![Value::Object(Some(short_nav))]).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref ny) if ny.missing == Missing::NotPorted), "{err:?}");
    assert_eq!(Counters::read(vm), before, "short NavigationPoint must refuse write-free");
    assert_eq!(get_prop(vm, pawn, "Anchor"), Value::Object(None));

    // bDeleteMe NavigationPoint is treated as destroyed and clears Anchor cleanly.
    let live_nav = vm.instantiate(nav_cls, "Nav_Live").unwrap();
    vm.call(f_set_anchor, Some(pawn), vec![Value::Object(Some(live_nav))]).unwrap();
    assert_eq!(get_prop(vm, pawn, "Anchor"), Value::Object(Some(live_nav)));
    assert_eq!(get_prop(vm, live_nav, "AnchoredPawn"), Value::Object(Some(pawn)));

    let dead_nav = vm.instantiate(nav_cls, "Nav_Deleted").unwrap();
    set_prop(vm, dead_nav, "bDeleteMe", Value::Bool(true));
    vm.call(f_set_anchor, Some(pawn), vec![Value::Object(Some(dead_nav))]).unwrap();
    assert_eq!(get_prop(vm, pawn, "Anchor"), Value::Object(None));
    assert_eq!(get_prop(vm, dead_nav, "AnchoredPawn"), Value::Object(None));
}

#[test]
fn game_sequence_find_objects_and_match_started_hook_work_in_off() {
    use std::cell::RefCell;

    let (mut w, obj_cls, actor_cls) = new_world(ParityMode::Off);
    let obj_prop = PropKind::Object { class: obj_cls };
    let wi_cls = def_class(&mut w.vm, "Engine.WorldInfo", Some(actor_cls), vec![]);
    let seq_obj_cls = def_class(&mut w.vm, "Engine.SequenceObject", Some(obj_cls), vec![]);
    let seq_op_cls = def_class(&mut w.vm, "Engine.SequenceOp", Some(seq_obj_cls), vec![]);
    let seq_cls = def_class(
        &mut w.vm,
        "Engine.Sequence",
        Some(seq_op_cls),
        vec![("SequenceObjects", PropKind::Array(Box::new(obj_prop.clone())))],
    );
    let interp_cls = def_class(&mut w.vm, "Engine.SeqAct_Interp", Some(seq_op_cls), vec![]);
    let evt_cls = def_class(&mut w.vm, "Engine.SequenceEvent", Some(seq_op_cls), vec![]);

    let f_get_seq = add_native(&mut w.vm, wi_cls, "Engine.WorldInfo.GetGameSequence", GET_GAME_SEQUENCE_KEY, vec![]);
    let f_notify = add_native(
        &mut w.vm,
        wi_cls,
        "Engine.WorldInfo.NotifyMatchStarted",
        NOTIFY_MATCH_STARTED_KEY,
        vec![("a", PropKind::Bool), ("b", PropKind::Bool), ("c", PropKind::Bool)],
    );
    let p_desired = w.vm.space.names.intern("DesiredClass");
    let p_recursive = w.vm.space.names.intern("bRecursive");
    let out_arr = w.vm.space.names.intern("OutputObjects");
    let f_find = w
        .vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("Engine.Sequence.FindSeqObjectsByClass").unwrap(),
                FIND_SEQ_OBJECTS_BY_CLASS_KEY,
            )
            .with_owner(seq_cls)
            .with_params(vec![
                PropertyDecl::new(p_desired, PropKind::Class { meta: seq_obj_cls }),
                PropertyDecl::new(p_recursive, PropKind::Bool),
                PropertyDecl::new(out_arr, PropKind::Array(Box::new(obj_prop)))
                    .with_flags(PropertyDecl::PARAM | PropertyDecl::OUT),
            ]),
        )
        .unwrap();
    let f_add_dir = add_native(
        &mut w.vm,
        interp_cls,
        "Engine.SeqAct_Interp.AddPlayerToDirectorTracks",
        ADD_PLAYER_TO_DIRECTOR_TRACKS_KEY,
        vec![("PC", PropKind::Object { class: actor_cls })],
    );
    let f_chk_act = add_native(
        &mut w.vm,
        evt_cls,
        "Engine.SequenceEvent.CheckActivate",
        SEQUENCE_EVENT_CHECK_ACTIVATE_KEY,
        vec![
            ("Orig", PropKind::Object { class: actor_cls }),
            ("Inst", PropKind::Object { class: actor_cls }),
            ("bTest", PropKind::Bool),
            ("Idx", PropKind::Array(Box::new(PropKind::Int))),
            ("bPushTop", PropKind::Bool),
        ],
    );

    let wi = w.vm.instantiate(wi_cls, "WI_0").unwrap();
    let main_seq = w.vm.instantiate(seq_cls, "Main_Sequence").unwrap();
    let sub_seq = w.vm.instantiate(seq_cls, "Sub_Sequence").unwrap();
    let op1 = w.vm.instantiate(interp_cls, "Interp_0").unwrap();
    let op2 = w.vm.instantiate(interp_cls, "Interp_1").unwrap();
    let evt = w.vm.instantiate(evt_cls, "Evt_0").unwrap();
    set_prop(
        &mut w.vm,
        sub_seq,
        "SequenceObjects",
        Value::array(vec![Value::Object(Some(op2))]),
    );
    set_prop(
        &mut w.vm,
        main_seq,
        "SequenceObjects",
        Value::array(vec![Value::Object(Some(op1)), Value::Object(Some(sub_seq)), Value::Object(Some(evt))]),
    );

    // Before recording sequences, GetGameSequence returns None.
    assert_eq!(ret(&mut w.vm, f_get_seq, Some(wi), vec![]), Value::Object(None));
    w.record_game_sequences([main_seq]).unwrap();
    assert_eq!(w.game_sequences(), &[main_seq]);
    assert_eq!(w.primary_game_sequence(), Some(main_seq));
    assert_eq!(ret(&mut w.vm, f_get_seq, Some(wi), vec![]), Value::Object(Some(main_seq)));

    // FindSeqObjectsByClass non-recursive vs recursive.
    let res_flat = w
        .vm
        .call(
            f_find,
            Some(main_seq),
            vec![Value::Class(Some(interp_cls)), Value::Bool(false), Value::array(vec![])],
        )
        .unwrap();
    assert_eq!(res_flat.outs.len(), 3);
    assert_eq!(res_flat.outs[2], Value::array(vec![Value::Object(Some(op1))]));

    let res_rec = w
        .vm
        .call(
            f_find,
            Some(main_seq),
            vec![Value::Class(Some(interp_cls)), Value::Bool(true), Value::array(vec![])],
        )
        .unwrap();
    assert_eq!(
        res_rec.outs[2],
        Value::array(vec![Value::Object(Some(op1)), Value::Object(Some(op2))])
    );

    // AddPlayerToDirectorTracks & CheckActivate succeed cleanly on live receivers.
    assert_eq!(ret(&mut w.vm, f_add_dir, Some(op1), vec![Value::Object(None)]), Value::None);
    assert_eq!(
        ret(
            &mut w.vm,
            f_chk_act,
            Some(evt),
            vec![
                Value::Object(None),
                Value::Object(None),
                Value::Bool(false),
                Value::array(vec![]),
                Value::Bool(false),
            ]
        ),
        Value::Bool(false)
    );

    // NotifyMatchStarted invokes LevelSequenceBringupHook with loaded sequences.
    let seen: Rc<RefCell<Vec<(Vec<ObjRef>, crate::world::SequenceBringupEvent)>>> = Rc::new(RefCell::new(Vec::new()));
    let seen_cb = Rc::clone(&seen);
    crate::world::set_level_sequence_bringup(
        &mut w.vm,
        Rc::new(move |_vm, seqs, ev| {
            seen_cb.borrow_mut().push((seqs.to_vec(), ev));
            Ok(())
        }),
    )
    .unwrap();
    w.vm
        .call(f_notify, Some(wi), vec![Value::Bool(true), Value::Bool(true), Value::Bool(false)])
        .unwrap();
    let log = seen.borrow();
    assert_eq!(log.len(), 1);
    assert_eq!(
        log[0],
        (
            vec![main_seq],
            crate::world::SequenceBringupEvent::MatchStarted {
                activate_level_startup: true,
                activate_level_beginning: true,
                activate_level_loaded: false,
            }
        )
    );
}
