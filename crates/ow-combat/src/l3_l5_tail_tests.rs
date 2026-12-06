//! Synthetic unit tests for `l3_l5_tail` (`docs/verification/NATIVE_L3_L5_TAIL.md` §§2 and 4; UNVERIFIED in the
//! running game). Every test uses invented values (`AGENTS.md` rule 9).

use std::cell::RefCell;
use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_behavior::kernel::natives as kernel_natives;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_vm::api::{FunctionDecl, NativePack, Vm, audit_new_vms};
use ow_vm::error::VmError;

use super::*;

struct Fixture {
    vm: Vm,
    object: ClassId,
    vector_st: StructId,
    targeted_state_st: StructId,
    srv_icon_st: StructId,
    rem_icon_st: StructId,
    obstacle_st: StructId,
    handle_st: StructId,
    map_mirror_st: StructId,
    world_cls: ClassId,
    cm_params_cls: ClassId,
    cm_mgr_cls: ClassId,
    ai_comp_cls: ClassId,
    mind_cls: ClassId,
    radar_cls: ClassId,
    hit_helper_cls: ClassId,
    hit_region_cls: ClassId,
    idyn_obs_cls: ClassId,
    obs_util_cls: ClassId,
    dmg_def_cls: ClassId,
    willow_pawn_cls: ClassId,
    ai_pawn_cls: ClassId,
    player_pawn_cls: ClassId,
    vehicle_cls: ClassId,
    prim_comp_cls: ClassId,
    skel_comp_cls: ClassId,
    ai_def_cls: ClassId,
    willow_ai_def_cls: ClassId,
    itargetable_cls: ClassId,
    targetable_list_cls: ClassId,
    eng_globals_cls: ClassId,
    gbx_globals_cls: ClassId,
    willow_globals_cls: ClassId,
    seq_latent_cls: ClassId,
    actor_cls: ClassId,
    wpc_cls: ClassId,
}

impl Fixture {
    fn new(mode: ParityMode) -> Self {
        let mut space = ObjectSpace::new();
        let object = space.classes.define("Core.Object", None, vec![]).unwrap();
        let obj = PropKind::Object { class: object };
        let decl = |names: &mut ow_object::names::NameTable, name: &str, kind: PropKind| {
            PropertyDecl::new(names.intern(name), kind)
        };
        let def_st = |space: &mut ObjectSpace, path: &str, fields: Vec<(&str, PropKind)>| -> StructId {
            let props = fields.into_iter().map(|(n, k)| decl(&mut space.names, n, k)).collect();
            space.classes.define_struct(path, None, props).unwrap()
        };

        let vector_st = def_st(
            &mut space,
            "Core.Object.Vector",
            vec![("X", PropKind::Float), ("Y", PropKind::Float), ("Z", PropKind::Float)],
        );
        let targeted_state_st = def_st(
            &mut space,
            "WillowGame.CombatMusicManager.TargetedPlayerState",
            vec![
                ("Enemy", obj.clone()),
                ("Player", obj.clone()),
                ("InitialThreat", PropKind::Float),
                ("StoppedTargetingPlayerTime", PropKind::Float),
            ],
        );
        let srv_icon_st = def_st(
            &mut space,
            "WillowGame.WillowRadarManager.ServerDynamicRadarIconData",
            vec![("SourceObject", obj.clone())],
        );
        let rem_icon_st = def_st(
            &mut space,
            "WillowGame.WillowRadarManager.RemoteDynamicRadarIconData",
            vec![("bActive", PropKind::Bool)],
        );
        let idyn_obs_cls = space.classes.define("WillowGame.IDynamicObstacle", Some(object), vec![]).unwrap();
        let itargetable_cls = space.classes.define("Engine.ITargetable", Some(object), vec![]).unwrap();
        let obstacle_st = def_st(
            &mut space,
            "WillowGame.IDynamicObstacle.ObstacleData",
            vec![
                ("IDO", PropKind::Interface { class: idyn_obs_cls }),
                ("Actor", obj.clone()),
            ],
        );
        let handle_st = def_st(
            &mut space,
            "GearboxFramework.BehaviorKernel.BehaviorConsumerHandle",
            vec![("PID", PropKind::Int)],
        );
        let map_mirror_st = def_st(&mut space, "Core.Object.Map_Mirror", vec![("Data", PropKind::Int)]);

        let role_enum = space
            .classes
            .define_enum(
                "Engine.Actor.ENetRole",
                ["ROLE_None", "ROLE_SimulatedProxy", "ROLE_AutonomousProxy", "ROLE_Authority"]
                    .iter()
                    .map(|n| space.names.intern(n))
                    .collect(),
            )
            .unwrap();

        let mut def_cls = |path: &str, sup: ClassId, props: Vec<PropertyDecl>| -> ClassId {
            space.classes.define(path, Some(sup), props).unwrap()
        };

        let actor_cls = def_cls(
            "Engine.Actor",
            object,
            vec![
                decl(&mut space.names, "Role", PropKind::Byte { enum_: Some(role_enum) }),
                decl(&mut space.names, "bNetDirty", PropKind::Bool),
                decl(&mut space.names, "NetUpdateTime", PropKind::Float),
                decl(&mut space.names, "WorldInfo", obj.clone()),
            ],
        );
        let world_cls = def_cls(
            "Engine.WorldInfo",
            actor_cls,
            vec![decl(&mut space.names, "TimeSeconds", PropKind::Float)],
        );
        let cm_params_cls = def_cls(
            "WillowGame.CombatMusicParameters",
            object,
            vec![
                decl(&mut space.names, "HighestThreatAllowed", PropKind::Float),
                decl(&mut space.names, "RequiredThreatValueIfTargeted", PropKind::Float),
            ],
        );
        let cm_mgr_cls = def_cls(
            "WillowGame.CombatMusicManager",
            actor_cls,
            vec![
                decl(&mut space.names, "CombatMusicParams", obj.clone()),
                decl(
                    &mut space.names,
                    "TargetedPlayerStates",
                    PropKind::Array(Box::new(PropKind::Struct(targeted_state_st))),
                ),
                decl(&mut space.names, "CurrentThreatValue", PropKind::Float),
                decl(&mut space.names, "TimeOfNewCombatAction", PropKind::Float),
                decl(&mut space.names, "UpdateThreatDelta", PropKind::Float),
                decl(&mut space.names, "bCombatMusicManagerEnabled", PropKind::Bool),
                decl(&mut space.names, "LastTimeMusicTimedOut", PropKind::Float),
                decl(&mut space.names, "MaxDurationOfThisMoratorium", PropKind::Float),
            ],
        );
        let ai_comp_cls = def_cls(
            "GearboxFramework.AIComponent",
            object,
            vec![decl(&mut space.names, "CurrentTarget", obj.clone())],
        );
        let mind_cls = def_cls(
            "WillowGame.WillowMind",
            actor_cls,
            vec![decl(&mut space.names, "AIComponent", PropKind::Object { class: ai_comp_cls })],
        );
        let radar_cls = def_cls(
            "WillowGame.WillowRadarManager",
            actor_cls,
            vec![
                decl(&mut space.names, "ServerDynamicIcons", PropKind::Struct(srv_icon_st)).with_array_dim(4),
                decl(&mut space.names, "RemoteDynamicIcons", PropKind::Struct(rem_icon_st)).with_array_dim(4),
            ],
        );
        let hit_helper_cls = def_cls("WillowGame.HitRegionHelper", object, vec![]);
        let hit_region_cls = def_cls(
            "WillowGame.BodyHitRegionDefinition",
            object,
            vec![decl(&mut space.names, "RegionBoneNames", PropKind::Array(Box::new(PropKind::Name)))],
        );
        let obs_util_cls = def_cls(
            "WillowGame.WillowObstacleUtility",
            object,
            vec![decl(
                &mut space.names,
                "Obstacles",
                PropKind::Array(Box::new(PropKind::Struct(obstacle_st))),
            )],
        );
        let dmg_def_cls = def_cls(
            "WillowGame.WillowDamageTypeDefinition",
            object,
            vec![
                decl(&mut space.names, "bApplyUpwardMomentum", PropKind::Bool),
                decl(&mut space.names, "UpwardMomentumScale", PropKind::Float),
                decl(&mut space.names, "RigidBodyMomentumScale", PropKind::Float),
            ],
        );
        let pawn_cls = def_cls("Engine.Pawn", actor_cls, vec![]);
        let willow_pawn_cls = def_cls(
            "WillowGame.WillowPawn",
            pawn_cls,
            vec![decl(&mut space.names, "CharmedParent", obj.clone())],
        );
        let ai_pawn_cls = def_cls(
            "WillowGame.WillowAIPawn",
            willow_pawn_cls,
            vec![decl(&mut space.names, "PhysicsVehicleCollisionBody", obj.clone())],
        );
        let player_pawn_cls = def_cls("WillowGame.WillowPlayerPawn", willow_pawn_cls, vec![]);
        let vehicle_cls = def_cls("WillowGame.WillowVehicle", pawn_cls, vec![]);
        let prim_comp_cls = def_cls("Engine.PrimitiveComponent", object, vec![]);
        let skel_comp_cls = def_cls("Engine.SkeletalMeshComponent", prim_comp_cls, vec![]);
        let ai_def_cls = def_cls(
            "GearboxFramework.AIDefinition",
            object,
            vec![
                decl(&mut space.names, "BehaviorProviderDefinition", obj.clone()),
                decl(&mut space.names, "AIBehaviorProviderDefinition", obj.clone()),
            ],
        );
        let willow_ai_def_cls = def_cls("WillowGame.WillowAIDefinition", ai_def_cls, vec![]);
        let targetable_list_cls = def_cls(
            "Engine.TargetableList",
            object,
            vec![
                decl(
                    &mut space.names,
                    "FullTargetableList",
                    PropKind::Array(Box::new(PropKind::Interface { class: itargetable_cls })),
                ),
                decl(&mut space.names, "TargetableAllegianceMap", PropKind::Struct(map_mirror_st)),
            ],
        );
        let eng_globals_cls = def_cls(
            "Engine.GearboxEngineGlobals",
            object,
            vec![decl(&mut space.names, "TheTargetableList", obj.clone())],
        );
        let gbx_globals_cls = def_cls(
            "GearboxFramework.GearboxGlobals",
            eng_globals_cls,
            vec![decl(&mut space.names, "ThePopulationMaster", obj.clone())],
        );
        let willow_globals_cls = def_cls("WillowGame.WillowGlobals", gbx_globals_cls, vec![]);
        let seq_latent_cls = def_cls(
            "Engine.SeqAct_Latent",
            object,
            vec![
                decl(&mut space.names, "bAborted", PropKind::Bool),
                decl(&mut space.names, "LatentActors", PropKind::Array(Box::new(obj.clone()))),
            ],
        );
        let wpc_cls = def_cls(
            "WillowGame.WillowPlayerController",
            actor_cls,
            vec![decl(&mut space.names, "Pawn", obj)],
        );

        let vm = Vm::new(
            space,
            DefStore::new_empty(),
            Rc::new(AttributeSystem::standard().unwrap()),
            mode,
        );
        Self {
            vm,
            object,
            vector_st,
            targeted_state_st,
            srv_icon_st,
            rem_icon_st,
            obstacle_st,
            handle_st,
            map_mirror_st,
            world_cls,
            cm_params_cls,
            cm_mgr_cls,
            ai_comp_cls,
            mind_cls,
            radar_cls,
            hit_helper_cls,
            hit_region_cls,
            idyn_obs_cls,
            obs_util_cls,
            dmg_def_cls,
            willow_pawn_cls,
            ai_pawn_cls,
            player_pawn_cls,
            vehicle_cls,
            prim_comp_cls,
            skel_comp_cls,
            ai_def_cls,
            willow_ai_def_cls,
            itargetable_cls,
            targetable_list_cls,
            eng_globals_cls,
            gbx_globals_cls,
            willow_globals_cls,
            seq_latent_cls,
            actor_cls,
            wpc_cls,
        }
    }

    fn declare(&mut self, owner: ClassId, path: &str, params: Vec<(&str, PropKind, u64)>, ret: Option<PropKind>) -> FuncId {
        let leaf = path.rsplit('.').next().unwrap();
        let owner_leaf = self
            .vm
            .space
            .classes
            .get_layout(owner)
            .unwrap()
            .path()
            .as_str()
            .rsplit('.')
            .next()
            .unwrap()
            .to_string();
        let p_decls: Vec<PropertyDecl> = params
            .into_iter()
            .map(|(n, k, f)| PropertyDecl::new(self.vm.space.names.intern(n), k).with_flags(PropertyDecl::PARAM | f))
            .collect();
        let key = format!("{owner_leaf}.{leaf}(test)");
        let mut d = FunctionDecl::native(ObjectPath::parse(path).unwrap(), key)
            .with_owner(owner)
            .with_params(p_decls);
        if let Some(r) = ret {
            d = d.with_result(PropertyDecl::new(self.vm.space.names.intern("ReturnValue"), r));
        }
        self.vm.declare_function(d).unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn get(&self, o: ObjRef, name: &str) -> Value {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }

    fn vec_val(&self, x: f32, y: f32, z: f32) -> Value {
        Value::Struct(Rc::new(StructValue {
            ty: self.vector_st,
            fields: vec![Value::Float(x), Value::Float(y), Value::Float(z)],
        }))
    }

    fn targeted_entry(&self, enemy: Option<ObjRef>, player: Option<ObjRef>, threat: f32, stopped: f32) -> Value {
        Value::Struct(Rc::new(StructValue {
            ty: self.targeted_state_st,
            fields: vec![
                Value::Object(enemy),
                Value::Object(player),
                Value::Float(threat),
                Value::Float(stopped),
            ],
        }))
    }

    fn handle_val(&self, pid: i32) -> Value {
        Value::Struct(Rc::new(StructValue {
            ty: self.handle_st,
            fields: vec![Value::Int(pid)],
        }))
    }
}

#[test]
fn combat_music_enemy_target_changed_full_lifecycle() {
    let mut f = Fixture::new(ParityMode::Off);
    let obj = PropKind::Object { class: f.object };
    let fn_etc = f.declare(
        f.cm_mgr_cls,
        ENEMY_TARGET_CHANGED,
        vec![("Enemy", obj, 0), ("bForceRemove", PropKind::Bool, PropertyDecl::OPTIONAL)],
        None,
    );
    register(&mut f.vm).unwrap();

    let world = f.vm.instantiate(f.world_cls, "WorldInfo_0").unwrap();
    f.set(world, "TimeSeconds", Value::Float(25.0));
    let params = f.vm.instantiate(f.cm_params_cls, "Params_0").unwrap();
    f.set(params, "HighestThreatAllowed", Value::Float(100.0));
    f.set(params, "RequiredThreatValueIfTargeted", Value::Float(5.0));
    let mgr = f.vm.instantiate(f.cm_mgr_cls, "CMMgr_0").unwrap();
    f.set(mgr, "WorldInfo", Value::Object(Some(world)));

    let enemy_a = f.vm.instantiate(f.mind_cls, "MindA").unwrap();
    let ai_a = f.vm.instantiate(f.ai_comp_cls, "AICompA").unwrap();
    f.set(enemy_a, "AIComponent", Value::Object(Some(ai_a)));
    let enemy_b = f.vm.instantiate(f.mind_cls, "MindB").unwrap();
    let player = f.vm.instantiate(f.player_pawn_cls, "Maya").unwrap();

    // 1. CombatMusicParams == None -> clean no-op, 0 writes.
    let w0 = f.vm.space.heap.committed_writes();
    f.vm.call(fn_etc, Some(mgr), vec![Value::Object(Some(enemy_a))]).unwrap();
    assert_eq!(f.vm.space.heap.committed_writes(), w0);

    // 2. Empty TargetedPlayerStates -> clean no-op, 0 writes (the L3 PawnDied common case).
    f.set(mgr, "CombatMusicParams", Value::Object(Some(params)));
    let w1 = f.vm.space.heap.committed_writes();
    f.vm.call(fn_etc, Some(mgr), vec![Value::Object(Some(enemy_a))]).unwrap();
    assert_eq!(f.vm.space.heap.committed_writes(), w1);

    // 3. Stale None entry pruned + matching entry retained when CurrentTarget != None and !Dead and !bForceRemove.
    f.set(ai_a, "CurrentTarget", Value::Object(Some(player)));
    f.set(mgr, "CurrentThreatValue", Value::Float(30.0));
    f.set(mgr, "bCombatMusicManagerEnabled", Value::Bool(true));
    f.set(mgr, "LastTimeMusicTimedOut", Value::Float(0.0));
    f.set(mgr, "MaxDurationOfThisMoratorium", Value::Float(5.0));
    f.set(
        mgr,
        "TargetedPlayerStates",
        Value::Array(Rc::new(vec![
            f.targeted_entry(None, Some(player), 10.0, 0.0),
            f.targeted_entry(Some(enemy_a), Some(player), 20.0, 0.0),
            f.targeted_entry(Some(enemy_b), Some(player), 15.0, 0.0),
        ])),
    );
    f.vm.call(fn_etc, Some(mgr), vec![Value::Object(Some(enemy_a)), Value::Bool(false)])
        .unwrap();
    // Stale entry pruned; enemy_a retained with Player=None and StoppedTargetingPlayerTime=25.0; threat unchanged.
    assert_eq!(f.get(mgr, "CurrentThreatValue"), Value::Float(30.0));
    let Value::Array(after_retain) = f.get(mgr, "TargetedPlayerStates") else { panic!() };
    assert_eq!(after_retain.len(), 2);
    assert_eq!(after_retain[0], f.targeted_entry(Some(enemy_a), None, 20.0, 25.0));
    assert_eq!(after_retain[1], f.targeted_entry(Some(enemy_b), Some(player), 15.0, 0.0));

    // 4. CurrentTarget == None (L3 PawnDied right after SetTarget(None)) -> subtracts InitialThreat (20) -> 10 >= 5, removes entry.
    f.set(ai_a, "CurrentTarget", Value::Object(None));
    f.vm.call(fn_etc, Some(mgr), vec![Value::Object(Some(enemy_a))]).unwrap();
    assert_eq!(f.get(mgr, "CurrentThreatValue"), Value::Float(10.0));
    let Value::Array(after_remove) = f.get(mgr, "TargetedPlayerStates") else { panic!() };
    assert_eq!(after_remove.len(), 1);
    assert_eq!(after_remove[0], f.targeted_entry(Some(enemy_b), Some(player), 15.0, 0.0));

    // 5. RequiredThreatValueIfTargeted floor (5.0) applies because entry is removed AFTER ModifyThreat (10 - 15 = -5 -> clamped to 5).
    f.vm.call(fn_etc, Some(mgr), vec![Value::Object(Some(enemy_b)), Value::Bool(true)])
        .unwrap();
    assert_eq!(f.get(mgr, "CurrentThreatValue"), Value::Float(5.0));
    let Value::Array(after_b) = f.get(mgr, "TargetedPlayerStates") else { panic!() };
    assert!(after_b.is_empty());

    // 6. Clamping <= 0.0 clears TimeOfNewCombatAction when RequiredThreatValueIfTargeted == 0.0.
    f.set(params, "RequiredThreatValueIfTargeted", Value::Float(0.0));
    f.set(mgr, "CurrentThreatValue", Value::Float(8.0));
    f.set(mgr, "TimeOfNewCombatAction", Value::Float(12.0));
    let dead_name = f.vm.space.names.intern("Dead");
    f.vm.space.heap.get_mut(enemy_b).unwrap().state = Some(dead_name);
    f.set(
        mgr,
        "TargetedPlayerStates",
        Value::Array(Rc::new(vec![f.targeted_entry(Some(enemy_b), Some(player), 15.0, 0.0)])),
    );
    f.vm.call(fn_etc, Some(mgr), vec![Value::Object(Some(enemy_b)), Value::Bool(false)])
        .unwrap();
    assert_eq!(f.get(mgr, "CurrentThreatValue"), Value::Float(0.0));
    assert_eq!(f.get(mgr, "TimeOfNewCombatAction"), Value::Float(0.0));

    // 7. Unloaded CombatMusicParams -> NotRead with 0 writes when gate is open and match is removed.
    f.vm.space.heap.get_mut(params).unwrap().slots.clear();
    f.set(
        mgr,
        "TargetedPlayerStates",
        Value::Array(Rc::new(vec![f.targeted_entry(Some(enemy_b), Some(player), 5.0, 0.0)])),
    );
    let w_pre = f.vm.space.heap.committed_writes();
    let err = f
        .vm
        .call(fn_etc, Some(mgr), vec![Value::Object(Some(enemy_b)), Value::Bool(true)])
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert_eq!(f.vm.space.heap.committed_writes(), w_pre);
}

/// NATIVE_L3_L5_TAIL.md §§2 & 7.1: conditional residency (never refuses unloaded objects on paths that do not
/// dereference them), `Enemy.AIComponent == None` retention, `None`-`Enemy` entries after a match untouched, and
/// moratorium-gate-closed zero-floor cleanup with an unloaded `CombatMusicParams`.
#[test]
fn combat_music_enemy_target_changed_conditional_residency_and_moratorium() {
    let mut f = Fixture::new(ParityMode::Off);
    let obj = PropKind::Object { class: f.object };
    let fn_etc = f.declare(
        f.cm_mgr_cls,
        ENEMY_TARGET_CHANGED,
        vec![("Enemy", obj, 0), ("bForceRemove", PropKind::Bool, PropertyDecl::OPTIONAL)],
        None,
    );
    register(&mut f.vm).unwrap();

    let world = f.vm.instantiate(f.world_cls, "WorldInfo_Cond").unwrap();
    f.set(world, "TimeSeconds", Value::Float(10.0));
    let unloaded_params = f.vm.instantiate(f.cm_params_cls, "UnloadedParams").unwrap();
    f.vm.space.heap.get_mut(unloaded_params).unwrap().slots.clear();
    let unloaded_enemy = f.vm.instantiate(f.mind_cls, "UnloadedEnemy").unwrap();
    f.vm.space.heap.get_mut(unloaded_enemy).unwrap().slots.clear();
    let mgr = f.vm.instantiate(f.cm_mgr_cls, "CMMgr_Cond").unwrap();
    f.set(mgr, "WorldInfo", Value::Object(Some(world)));
    f.set(mgr, "CombatMusicParams", Value::Object(Some(unloaded_params)));
    let player = f.vm.instantiate(f.player_pawn_cls, "Maya_Cond").unwrap();

    // 1. Empty TargetedPlayerStates with unloaded CombatMusicParams & unloaded Enemy -> clean no-op, 0 writes.
    let w0 = f.vm.space.heap.committed_writes();
    f.vm.call(fn_etc, Some(mgr), vec![Value::Object(Some(unloaded_enemy))]).unwrap();
    assert_eq!(f.vm.space.heap.committed_writes(), w0);

    // 2. Enemy.AIComponent == None -> retained cleanly (no refusal even with unloaded CombatMusicParams),
    //    entries AFTER the first match (including a stale None-Enemy entry) remain untouched, threat fields unchanged.
    let mind_no_ai = f.vm.instantiate(f.mind_cls, "MindNoAI").unwrap();
    f.set(mgr, "CurrentThreatValue", Value::Float(22.0));
    f.set(mgr, "TimeOfNewCombatAction", Value::Float(7.0));
    f.set(mgr, "UpdateThreatDelta", Value::Float(3.0));
    f.set(
        mgr,
        "TargetedPlayerStates",
        Value::Array(Rc::new(vec![
            f.targeted_entry(None, Some(player), 4.0, 0.0),
            f.targeted_entry(Some(mind_no_ai), Some(player), 10.0, 0.0),
            f.targeted_entry(None, Some(player), 6.0, 0.0),
        ])),
    );
    f.vm.call(fn_etc, Some(mgr), vec![Value::Object(Some(mind_no_ai)), Value::Bool(false)])
        .unwrap();
    let Value::Array(after_no_ai) = f.get(mgr, "TargetedPlayerStates") else { panic!() };
    assert_eq!(after_no_ai.len(), 2, "only stale entry before match pruned; trailing None entry kept");
    assert_eq!(after_no_ai[0], f.targeted_entry(Some(mind_no_ai), None, 10.0, 10.0));
    assert_eq!(after_no_ai[1], f.targeted_entry(None, Some(player), 6.0, 0.0));
    assert_eq!(f.get(mgr, "CurrentThreatValue"), Value::Float(22.0));
    assert_eq!(f.get(mgr, "TimeOfNewCombatAction"), Value::Float(7.0));
    assert_eq!(f.get(mgr, "UpdateThreatDelta"), Value::Float(3.0));

    // 3. Moratorium gate closed (`TimeSeconds - LastTimeMusicTimedOut == 5.0 <= MaxDurationOfThisMoratorium == 5.0`)
    //    with `CurrentThreatValue <= 0.0` (-2.5) and unloaded CombatMusicParams: skips candidate calculation without
    //    refusing on CombatMusicParams, still runs zero-floor cleanup (`CurrentThreatValue := 0.0`,
    //    `TimeOfNewCombatAction := 0.0`), and removes the matched entry.
    f.set(mgr, "CurrentThreatValue", Value::Float(-2.5));
    f.set(mgr, "TimeOfNewCombatAction", Value::Float(9.0));
    f.set(mgr, "UpdateThreatDelta", Value::Float(1.0));
    f.set(mgr, "bCombatMusicManagerEnabled", Value::Bool(true));
    f.set(mgr, "LastTimeMusicTimedOut", Value::Float(5.0));
    f.set(mgr, "MaxDurationOfThisMoratorium", Value::Float(5.0));
    f.set(
        mgr,
        "TargetedPlayerStates",
        Value::Array(Rc::new(vec![f.targeted_entry(Some(mind_no_ai), Some(player), 10.0, 0.0)])),
    );
    f.vm.call(fn_etc, Some(mgr), vec![Value::Object(Some(mind_no_ai)), Value::Bool(true)])
        .unwrap();
    assert_eq!(f.get(mgr, "CurrentThreatValue"), Value::Float(0.0));
    assert_eq!(f.get(mgr, "TimeOfNewCombatAction"), Value::Float(0.0));
    assert_eq!(f.get(mgr, "UpdateThreatDelta"), Value::Float(3.5));
    let Value::Array(after_closed) = f.get(mgr, "TargetedPlayerStates") else { panic!() };
    assert!(after_closed.is_empty());

    // 4. Conditional NotRead checks (0 writes): unloaded Enemy on match with !bForceRemove, and unloaded non-None
    //    Enemy.AIComponent on match with !bForceRemove & !Dead.
    f.set(
        mgr,
        "TargetedPlayerStates",
        Value::Array(Rc::new(vec![f.targeted_entry(Some(unloaded_enemy), Some(player), 5.0, 0.0)])),
    );
    let w_pre1 = f.vm.space.heap.committed_writes();
    let err1 = f
        .vm
        .call(fn_etc, Some(mgr), vec![Value::Object(Some(unloaded_enemy)), Value::Bool(false)])
        .unwrap_err();
    assert!(matches!(err1, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err1:?}");
    assert_eq!(f.vm.space.heap.committed_writes(), w_pre1);

    let unloaded_ai = f.vm.instantiate(f.ai_comp_cls, "UnloadedAI").unwrap();
    f.vm.space.heap.get_mut(unloaded_ai).unwrap().slots.clear();
    f.set(mind_no_ai, "AIComponent", Value::Object(Some(unloaded_ai)));
    f.set(
        mgr,
        "TargetedPlayerStates",
        Value::Array(Rc::new(vec![f.targeted_entry(Some(mind_no_ai), Some(player), 5.0, 0.0)])),
    );
    let w_pre2 = f.vm.space.heap.committed_writes();
    let err2 = f
        .vm
        .call(fn_etc, Some(mgr), vec![Value::Object(Some(mind_no_ai)), Value::Bool(false)])
        .unwrap_err();
    assert!(matches!(err2, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err2:?}");
    assert_eq!(f.vm.space.heap.committed_writes(), w_pre2);
}

#[test]
fn radar_remove_dynamic_icon_authority_and_non_authority() {
    let mut f = Fixture::new(ParityMode::Off);
    let obj = PropKind::Object { class: f.object };
    let fn_rm = f.declare(f.radar_cls, REMOVE_DYNAMIC_ICON, vec![("Source", obj, 0)], None);
    register(&mut f.vm).unwrap();

    let radar = f.vm.instantiate(f.radar_cls, "Radar_0").unwrap();
    let pawn_a = f.vm.instantiate(f.ai_pawn_cls, "EnemyA").unwrap();
    let pawn_b = f.vm.instantiate(f.ai_pawn_cls, "EnemyB").unwrap();

    let p_srv = f.vm.space.prop(f.radar_cls, "ServerDynamicIcons").unwrap();
    let p_rem = f.vm.space.prop(f.radar_cls, "RemoteDynamicIcons").unwrap();
    let srv_st = f.srv_icon_st;
    let rem_st = f.rem_icon_st;
    let srv_s = move |o: Option<ObjRef>| Value::Struct(Rc::new(StructValue { ty: srv_st, fields: vec![Value::Object(o)] }));
    let rem_s = move |b: bool| Value::Struct(Rc::new(StructValue { ty: rem_st, fields: vec![Value::Bool(b)] }));

    f.vm.space.write(radar, PropAddr::element(p_srv, 0), srv_s(Some(pawn_a))).unwrap();
    f.vm.space.write(radar, PropAddr::element(p_rem, 0), rem_s(true)).unwrap();
    f.vm.space.write(radar, PropAddr::element(p_srv, 2), srv_s(Some(pawn_b))).unwrap();
    f.vm.space.write(radar, PropAddr::element(p_rem, 2), rem_s(true)).unwrap();
    f.vm.space.write(radar, PropAddr::element(p_srv, 3), srv_s(Some(pawn_a))).unwrap();
    f.vm.space.write(radar, PropAddr::element(p_rem, 3), rem_s(true)).unwrap();

    // Non-authority (ROLE_SimulatedProxy = 1) -> no-op, 0 writes.
    f.set(radar, "Role", Value::Byte(1));
    f.set(radar, "bNetDirty", Value::Bool(false));
    let w0 = f.vm.space.heap.committed_writes();
    f.vm.call(fn_rm, Some(radar), vec![Value::Object(Some(pawn_a))]).unwrap();
    assert_eq!(f.vm.space.heap.committed_writes(), w0);

    // Authority (ROLE_Authority = 3) with Source == None -> no-op, 0 writes.
    f.set(radar, "Role", Value::Byte(3));
    let w1 = f.vm.space.heap.committed_writes();
    f.vm.call(fn_rm, Some(radar), vec![Value::Object(None)]).unwrap();
    assert_eq!(f.vm.space.heap.committed_writes(), w1);

    // Authority with Source == pawn_a -> clears slots 0 and 3, keeps slot 2, sets bNetDirty = true.
    f.vm.call(fn_rm, Some(radar), vec![Value::Object(Some(pawn_a))]).unwrap();
    assert_eq!(f.vm.space.read(radar, PropAddr::element(p_srv, 0)).unwrap(), &srv_s(None));
    assert_eq!(f.vm.space.read(radar, PropAddr::element(p_rem, 0)).unwrap(), &rem_s(false));
    assert_eq!(f.vm.space.read(radar, PropAddr::element(p_srv, 2)).unwrap(), &srv_s(Some(pawn_b)));
    assert_eq!(f.vm.space.read(radar, PropAddr::element(p_rem, 2)).unwrap(), &rem_s(true));
    assert_eq!(f.vm.space.read(radar, PropAddr::element(p_srv, 3)).unwrap(), &srv_s(None));
    assert_eq!(f.vm.space.read(radar, PropAddr::element(p_rem, 3)).unwrap(), &rem_s(false));
    assert_eq!(f.get(radar, "bNetDirty"), Value::Bool(true));
}

#[test]
fn hit_region_from_bone_name_matches_falls_back_and_checks_residency() {
    let mut f = Fixture::new(ParityMode::Off);
    let obj = PropKind::Object { class: f.object };
    let fn_hr = f.declare(
        f.hit_helper_cls,
        GET_HIT_REGION_FROM_BONE_NAME,
        vec![
            ("BoneName", PropKind::Name, 0),
            ("DefaultRegion", obj.clone(), 0),
            ("HitRegionList", PropKind::Array(Box::new(obj.clone())), PropertyDecl::OUT),
        ],
        Some(obj),
    );
    register(&mut f.vm).unwrap();

    let helper = f.vm.instantiate(f.hit_helper_cls, "Helper_0").unwrap();
    let default_r = f.vm.instantiate(f.hit_region_cls, "DefaultReg").unwrap();
    let head_r = f.vm.instantiate(f.hit_region_cls, "HeadReg").unwrap();
    let body_r = f.vm.instantiate(f.hit_region_cls, "BodyReg").unwrap();

    let bone_head = f.vm.space.names.intern("Head");
    let bone_head_lower = f.vm.space.names.intern("head");
    let bone_spine = f.vm.space.names.intern("Spine");
    let bone_toe = f.vm.space.names.intern("Toe");
    f.set(head_r, "RegionBoneNames", Value::Array(Rc::new(vec![Value::Name(bone_head)])));
    f.set(body_r, "RegionBoneNames", Value::Array(Rc::new(vec![Value::Name(bone_spine)])));

    let list = Value::Array(Rc::new(vec![
        Value::Object(None),
        Value::Object(Some(body_r)),
        Value::Object(Some(head_r)),
    ]));
    assert_eq!(
        f.vm.call(fn_hr, Some(helper), vec![Value::Name(bone_head_lower), Value::Object(Some(default_r)), list.clone()])
            .unwrap()
            .ret,
        Value::Object(Some(head_r))
    );
    assert_eq!(
        f.vm.call(fn_hr, Some(helper), vec![Value::Name(bone_toe), Value::Object(Some(default_r)), list])
            .unwrap()
            .ret,
        Value::Object(Some(default_r))
    );

    // Unloaded element -> NotRead.
    f.vm.space.heap.get_mut(body_r).unwrap().slots.clear();
    let err = f
        .vm
        .call(
            fn_hr,
            Some(helper),
            vec![
                Value::Name(bone_toe),
                Value::Object(Some(default_r)),
                Value::Array(Rc::new(vec![Value::Object(Some(body_r))])),
            ],
        )
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
}

#[test]
fn obstacle_unregister_filters_dynamic_obstacles_and_ignores_non_obstacles() {
    let mut f = Fixture::new(ParityMode::Off);
    let obj = PropKind::Object { class: f.object };
    let fn_unreg = f.declare(f.obs_util_cls, UNREGISTER_OBSTACLE, vec![("Obstacle", obj, 0)], None);
    register(&mut f.vm).unwrap();

    // Define a class inheriting IDynamicObstacle (so is_child_of => implements_read_only == Some(true)).
    let obs_pawn_cls = f.vm.space.classes.define("WillowGame.ToyDynamicObstaclePawn", Some(f.idyn_obs_cls), vec![]).unwrap();
    let util = f.vm.instantiate(f.obs_util_cls, "ObsUtil_0").unwrap();
    let obs_a = f.vm.instantiate(obs_pawn_cls, "ObsA").unwrap();
    let obs_b = f.vm.instantiate(obs_pawn_cls, "ObsB").unwrap();
    let plain = f.vm.instantiate(f.actor_cls, "PlainActor").unwrap();

    let obs_st = f.obstacle_st;
    let entry = move |ido: Option<ObjRef>, act: Option<ObjRef>| {
        Value::Struct(Rc::new(StructValue {
            ty: obs_st,
            fields: vec![Value::Interface(ido), Value::Object(act)],
        }))
    };
    f.set(
        util,
        "Obstacles",
        Value::Array(Rc::new(vec![
            entry(Some(obs_a), Some(obs_a)),
            entry(Some(obs_b), Some(obs_b)),
            entry(None, Some(obs_a)),
        ])),
    );

    // Non-obstacle or None -> no-op, 0 writes.
    let w0 = f.vm.space.heap.committed_writes();
    f.vm.call(fn_unreg, Some(util), vec![Value::Object(None)]).unwrap();
    f.vm.call(fn_unreg, Some(util), vec![Value::Object(Some(plain))]).unwrap();
    assert_eq!(f.vm.space.heap.committed_writes(), w0);

    // Dynamic obstacle obs_a -> removes both matching entries, preserves obs_b.
    f.vm.call(fn_unreg, Some(util), vec![Value::Object(Some(obs_a))]).unwrap();
    let Value::Array(after) = f.get(util, "Obstacles") else { panic!() };
    assert_eq!(after.len(), 1);
    assert_eq!(after[0], entry(Some(obs_b), Some(obs_b)));
}

#[test]
fn damage_type_momentum_getters_vehicle_rb_add_impulse_uncharm_abort_net_time_and_player_pawn() {
    let mut f = Fixture::new(ParityMode::Off);
    let obj = PropKind::Object { class: f.object };
    let fn_apply = f.declare(f.dmg_def_cls, APPLY_UPWARD_MOMENTUM, vec![], Some(PropKind::Bool));
    let fn_up = f.declare(f.dmg_def_cls, GET_UPWARD_MOMENTUM_SCALE, vec![], Some(PropKind::Float));
    let fn_rb = f.declare(f.dmg_def_cls, GET_RIGID_BODY_MOMENTUM_SCALE, vec![], Some(PropKind::Float));
    let fn_veh = f.declare(f.ai_pawn_cls, SET_VEHICLE_RB_ACTOR_ENABLED, vec![("NewValue", PropKind::Bool, 0)], None);
    let fn_imp = f.declare(
        f.prim_comp_cls,
        PRIMITIVE_ADD_IMPULSE,
        vec![
            ("Impulse", PropKind::Struct(f.vector_st), 0),
            ("Position", PropKind::Struct(f.vector_st), PropertyDecl::OPTIONAL),
            ("BoneName", PropKind::Name, PropertyDecl::OPTIONAL),
            ("bVelChange", PropKind::Bool, PropertyDecl::OPTIONAL),
        ],
        None,
    );
    let fn_sk_imp = f.declare(
        f.skel_comp_cls,
        SKELETAL_ADD_IMPULSE,
        vec![("Impulse", PropKind::Struct(f.vector_st), 0)],
        None,
    );
    let fn_uncharm = f.declare(f.willow_pawn_cls, UNCHARM, vec![], None);
    let fn_abort = f.declare(f.seq_latent_cls, SEQ_ACT_LATENT_ABORT_FOR, vec![("latentActor", obj.clone(), 0)], None);
    let fn_net = f.declare(f.actor_cls, ACTOR_SET_NET_UPDATE_TIME, vec![("NewUpdateTime", PropKind::Float, 0)], None);
    let fn_wpp = f.declare(f.wpc_cls, GET_WILLOW_PLAYER_PAWN, vec![], Some(obj));
    register(&mut f.vm).unwrap();

    // 1. DamageTypeDefinition momentum getters.
    let dt = f.vm.instantiate(f.dmg_def_cls, "DT_0").unwrap();
    f.set(dt, "bApplyUpwardMomentum", Value::Bool(true));
    f.set(dt, "UpwardMomentumScale", Value::Float(1.75));
    f.set(dt, "RigidBodyMomentumScale", Value::Float(2.5));
    assert_eq!(f.vm.call(fn_apply, Some(dt), vec![]).unwrap().ret, Value::Bool(true));
    assert_eq!(f.vm.call(fn_up, Some(dt), vec![]).unwrap().ret, Value::Float(1.75));
    assert_eq!(f.vm.call(fn_rb, Some(dt), vec![]).unwrap().ret, Value::Float(2.5));

    // 2. SetVehicleRBActorEnabled: false+None -> no-op; true+None -> LayerAbsent; true+Some -> no-op; false+Some -> LayerAbsent.
    let ai_pawn = f.vm.instantiate(f.ai_pawn_cls, "Bullymong_0").unwrap();
    let dummy_body = f.vm.instantiate(f.object, "RBBody_0").unwrap();
    f.vm.call(fn_veh, Some(ai_pawn), vec![Value::Bool(false)]).unwrap();
    let e_on = f.vm.call(fn_veh, Some(ai_pawn), vec![Value::Bool(true)]).unwrap_err();
    assert!(matches!(e_on, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))), "{e_on:?}");
    f.set(ai_pawn, "PhysicsVehicleCollisionBody", Value::Object(Some(dummy_body)));
    f.vm.call(fn_veh, Some(ai_pawn), vec![Value::Bool(true)]).unwrap();
    let e_off = f.vm.call(fn_veh, Some(ai_pawn), vec![Value::Bool(false)]).unwrap_err();
    assert!(matches!(e_off, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))), "{e_off:?}");

    // 3. PrimitiveComponent & SkeletalMeshComponent AddImpulse: valid vector -> no-op; NaN -> VmError::Script.
    let prim = f.vm.instantiate(f.prim_comp_cls, "Prim_0").unwrap();
    let skel = f.vm.instantiate(f.skel_comp_cls, "Skel_0").unwrap();
    let bone = f.vm.space.names.intern("Spine");
    f.vm.call(fn_imp, Some(prim), vec![f.vec_val(1.0, 2.0, 3.0), f.vec_val(0.0, 0.0, 0.0), Value::Name(bone), Value::Bool(true)])
        .unwrap();
    f.vm.call(fn_sk_imp, Some(skel), vec![f.vec_val(10.0, 0.0, 5.0)]).unwrap();
    assert!(matches!(
        f.vm.call(fn_imp, Some(prim), vec![f.vec_val(f32::NAN, 0.0, 0.0)]),
        Err(VmError::Script { .. })
    ));

    // 4. WillowPawn.Uncharm: CharmedParent == None -> no-op; non-None -> NotRead with 0 writes.
    f.vm.call(fn_uncharm, Some(ai_pawn), vec![]).unwrap();
    f.set(ai_pawn, "CharmedParent", Value::Object(Some(dummy_body)));
    let w_uncharm = f.vm.space.heap.committed_writes();
    let e_uncharm = f.vm.call(fn_uncharm, Some(ai_pawn), vec![]).unwrap_err();
    assert!(matches!(e_uncharm, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{e_uncharm:?}");
    assert_eq!(f.vm.space.heap.committed_writes(), w_uncharm);

    // 5. SeqAct_Latent.AbortFor: sets bAborted only when latentActor is in LatentActors.
    let seq = f.vm.instantiate(f.seq_latent_cls, "Seq_0").unwrap();
    let other_actor = f.vm.instantiate(f.actor_cls, "Other_0").unwrap();
    f.set(seq, "LatentActors", Value::Array(Rc::new(vec![Value::Object(Some(ai_pawn))])));
    f.vm.call(fn_abort, Some(seq), vec![Value::Object(Some(other_actor))]).unwrap();
    assert_eq!(f.get(seq, "bAborted"), Value::Bool(false));
    f.vm.call(fn_abort, Some(seq), vec![Value::Object(Some(ai_pawn))]).unwrap();
    assert_eq!(f.get(seq, "bAborted"), Value::Bool(true));

    // 6. Actor.SetNetUpdateTime: finite writes, non-finite refuses with 0 writes.
    f.vm.call(fn_net, Some(other_actor), vec![Value::Float(42.5)]).unwrap();
    assert_eq!(f.get(other_actor, "NetUpdateTime"), Value::Float(42.5));
    assert!(matches!(
        f.vm.call(fn_net, Some(other_actor), vec![Value::Float(f32::INFINITY)]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(f.get(other_actor, "NetUpdateTime"), Value::Float(42.5));

    // 7. WillowPlayerController.GetWillowPlayerPawn: None -> None, WillowPlayerPawn -> Some, Vehicle -> NotRead.
    let wpc = f.vm.instantiate(f.wpc_cls, "WPC_0").unwrap();
    let maya = f.vm.instantiate(f.player_pawn_cls, "Maya_0").unwrap();
    let runner = f.vm.instantiate(f.vehicle_cls, "Runner_0").unwrap();
    assert_eq!(f.vm.call(fn_wpp, Some(wpc), vec![]).unwrap().ret, Value::Object(None));
    f.set(wpc, "Pawn", Value::Object(Some(maya)));
    assert_eq!(f.vm.call(fn_wpp, Some(wpc), vec![]).unwrap().ret, Value::Object(Some(maya)));
    f.set(wpc, "Pawn", Value::Object(Some(runner)));
    let e_veh = f.vm.call(fn_wpp, Some(wpc), vec![]).unwrap_err();
    assert!(matches!(e_veh, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{e_veh:?}");
}

#[test]
fn notify_actor_died_unregisters_targetable_and_refuses_population_master_or_allegiance_map() {
    let mut f = Fixture::new(ParityMode::Off);
    let obj = PropKind::Object { class: f.object };
    let fn_eng = f.declare(
        f.eng_globals_cls,
        ENGINE_GLOBALS_NOTIFY_ACTOR_DIED,
        vec![("TheActor", obj.clone(), 0), ("bKeepBody", PropKind::Bool, 0)],
        None,
    );
    let fn_gbx = f.declare(
        f.gbx_globals_cls,
        GEARBOX_GLOBALS_NOTIFY_ACTOR_DIED,
        vec![("TheActor", obj.clone(), 0), ("bKeepBody", PropKind::Bool, 0)],
        None,
    );
    let _fn_wil = f.declare(
        f.willow_globals_cls,
        WILLOW_GLOBALS_NOTIFY_ACTOR_DIED,
        vec![("TheActor", obj, 0), ("bKeepBody", PropKind::Bool, 0)],
        None,
    );
    register(&mut f.vm).unwrap();

    let targ_pawn_cls = f.vm.space.classes.define("WillowGame.ToyTargetablePawn", Some(f.itargetable_cls), vec![]).unwrap();
    let target_a = f.vm.instantiate(targ_pawn_cls, "TargetA").unwrap();
    let target_b = f.vm.instantiate(targ_pawn_cls, "TargetB").unwrap();
    let tlist = f.vm.instantiate(f.targetable_list_cls, "TList_0").unwrap();
    f.set(
        tlist,
        "FullTargetableList",
        Value::Array(Rc::new(vec![Value::Interface(Some(target_a)), Value::Interface(Some(target_b))])),
    );

    let gbx = f.vm.instantiate(f.willow_globals_cls, "WillowGlobals_0").unwrap();
    f.set(gbx, "TheTargetableList", Value::Object(Some(tlist)));

    // Non-matching ITargetable with empty allegiance map -> exact no-op (0 writes).
    let target_c = f.vm.instantiate(targ_pawn_cls, "TargetC").unwrap();
    let w_noop = f.vm.space.heap.committed_writes();
    f.vm.call(fn_gbx, Some(gbx), vec![Value::Object(Some(target_c)), Value::Bool(false)])
        .unwrap();
    assert_eq!(f.vm.space.heap.committed_writes(), w_noop);

    // Matching ITargetable in FullTargetableList -> refuses write-free with NotRead for unresolved ITargetable guard.
    let e_guard = f
        .vm
        .call(fn_gbx, Some(gbx), vec![Value::Object(Some(target_a)), Value::Bool(false)])
        .unwrap_err();
    assert!(
        matches!(e_guard, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("ITargetable unregister guard")),
        "expected ITargetable unregister guard refusal, got {e_guard:?}"
    );
    assert_eq!(f.vm.space.heap.committed_writes(), w_noop);
    let Value::Array(rem) = f.get(tlist, "FullTargetableList") else { panic!() };
    assert_eq!(*rem, vec![Value::Interface(Some(target_a)), Value::Interface(Some(target_b))]);

    // Non-empty TargetableAllegianceMap -> NotRead with 0 writes.
    f.set(
        tlist,
        "TargetableAllegianceMap",
        Value::Struct(Rc::new(StructValue { ty: f.map_mirror_st, fields: vec![Value::Int(1)] })),
    );
    let w_pre = f.vm.space.heap.committed_writes();
    let e_map = f
        .vm
        .call(fn_eng, Some(gbx), vec![Value::Object(Some(target_b)), Value::Bool(false)])
        .unwrap_err();
    assert!(matches!(e_map, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{e_map:?}");
    assert_eq!(f.vm.space.heap.committed_writes(), w_pre);

    // Non-None ThePopulationMaster -> NotRead with 0 writes.
    let pop_master = f.vm.instantiate(f.object, "PopMaster_0").unwrap();
    f.set(gbx, "ThePopulationMaster", Value::Object(Some(pop_master)));
    let e_pop = f
        .vm
        .call(fn_gbx, Some(gbx), vec![Value::Object(Some(target_b)), Value::Bool(true)])
        .unwrap_err();
    assert!(matches!(e_pop, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{e_pop:?}");

    // Residency-only-on-dereference: unloaded TheTargetableList must NOT refuse when TheActor is None or non-ITargetable.
    f.set(gbx, "ThePopulationMaster", Value::Object(None));
    let cold_tlist = f.vm.instantiate(f.targetable_list_cls, "ColdTList").unwrap();
    f.vm.space.heap.get_mut(cold_tlist).unwrap().slots.clear();
    f.set(gbx, "TheTargetableList", Value::Object(Some(cold_tlist)));
    let non_targetable = f.vm.instantiate(f.actor_cls, "PlainActor").unwrap();
    let w_cold = f.vm.space.heap.committed_writes();
    f.vm.call(fn_eng, Some(gbx), vec![Value::Object(None), Value::Bool(false)]).unwrap();
    f.vm.call(fn_eng, Some(gbx), vec![Value::Object(Some(non_targetable)), Value::Bool(false)]).unwrap();
    assert_eq!(f.vm.space.heap.committed_writes(), w_cold);
    // Resident ITargetable with unloaded TheTargetableList DOES dereference TheTargetableList -> NotRead.
    let e_cold = f
        .vm
        .call(fn_eng, Some(gbx), vec![Value::Object(Some(target_b)), Value::Bool(false)])
        .unwrap_err();
    assert!(matches!(e_cold, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{e_cold:?}");
}

#[test]
fn ai_definition_events_dispatch_and_mark_partial_writes() {
    let mut f = Fixture::new(ParityMode::Off);
    let obj = PropKind::Object { class: f.object };
    let handle_k = PropKind::Struct(f.handle_st);
    let fn_rev = f.declare(
        f.willow_ai_def_cls,
        ON_REVIVED_PLAYER_MASTER,
        vec![("ConsumerHandle", handle_k.clone(), PropertyDecl::OUT)],
        None,
    );
    let fn_kill = f.declare(
        f.ai_def_cls,
        ON_KILLED_PAWN,
        vec![("ConsumerHandle", handle_k, PropertyDecl::OUT), ("Killed", obj, 0)],
        None,
    );
    // Register combat state and kernel so ow-combat consumer handles route through `on_behavior_event`.
    crate::hit::Pack.register(&mut f.vm).unwrap();

    let ai_def = f.vm.instantiate(f.willow_ai_def_cls, "AIDef_0").unwrap();
    let owner_pawn = f.vm.instantiate(f.ai_pawn_cls, "Minion_0").unwrap();
    let victim = f.vm.instantiate(f.ai_pawn_cls, "Victim_0").unwrap();
    let pid = kernel_natives::allocate(&mut f.vm, crate::death::CONSUMER_OWNER, 100).unwrap();

    let seen: Rc<RefCell<Vec<BehaviorEvent>>> = Rc::new(RefCell::new(Vec::new()));
    let seen_c = Rc::clone(&seen);
    crate::hit::with_state(&mut f.vm, |s| {
        s.consumers.insert(pid, owner_pawn);
        s.on_behavior_event = Some(Rc::new(move |_vm, ev| {
            seen_c.borrow_mut().push(ev.clone());
            Ok(())
        }));
    })
    .unwrap();

    // Invalid PID (-1) -> clean no-op.
    f.vm.call(fn_rev, Some(ai_def), vec![f.handle_val(-1)]).unwrap();
    assert!(seen.borrow().is_empty());

    // Valid combat PID -> fires OnRevivedPlayerMaster (0 args) and OnKilledPawn (with victim).
    f.vm.call(fn_rev, Some(ai_def), vec![f.handle_val(pid)]).unwrap();
    f.vm.call(fn_kill, Some(ai_def), vec![f.handle_val(pid), Value::Object(Some(victim))])
        .unwrap();
    let events = seen.borrow().clone();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].name, "OnRevivedPlayerMaster");
    assert_eq!(events[0].pawn, owner_pawn);
    assert_eq!(events[0].killer, None);
    assert_eq!(events[1].name, "OnKilledPawn");
    assert_eq!(events[1].pawn, owner_pawn);
    assert_eq!(events[1].killer, Some(victim));

    // Escaping NotYet after a write inside the behavior hook carries "stopped after partial writes: ".
    let actor_cls = f.actor_cls;
    let dummy_actor = f.vm.instantiate(actor_cls, "WriteTarget").unwrap();
    let p_dirty = f.vm.space.prop(actor_cls, "bNetDirty").unwrap();
    crate::hit::with_state(&mut f.vm, |s| {
        s.on_behavior_event = Some(Rc::new(move |vm, _ev| {
            vm.space.write(dummy_actor, PropAddr::scalar(p_dirty), Value::Bool(true))?;
            Err(NotYet::not_ported("synthetic behavior after write", RECORD).into())
        }));
    })
    .unwrap();
    let err = f
        .vm
        .call(fn_kill, Some(ai_def), vec![f.handle_val(pid), Value::Object(Some(victim))])
        .unwrap_err();
    assert!(
        err.to_string().contains("stopped after partial writes:"),
        "expected partial-writes prefix, got: {err}"
    );
}

#[test]
fn reference_mode_unchanged_and_zero_native_shadows_in_off() {
    // 1. ParityMode::Reference binds nothing from l3_l5_tail, and SetVehicleRBActorEnabled stays death.rs no-op.
    let mut f_ref = Fixture::new(ParityMode::Reference);
    let obj = PropKind::Object { class: f_ref.object };
    let fn_etc_r = f_ref.declare(f_ref.cm_mgr_cls, ENEMY_TARGET_CHANGED, vec![("Enemy", obj, 0)], None);
    let fn_veh_r = f_ref.declare(f_ref.ai_pawn_cls, SET_VEHICLE_RB_ACTOR_ENABLED, vec![("NewValue", PropKind::Bool, 0)], None);
    crate::hit::Pack.register(&mut f_ref.vm).unwrap();
    assert!(!f_ref.vm.is_bound(fn_etc_r), "Reference must not bind EnemyTargetChanged");
    // In Reference, death::PRESENTATION_NO_OPS keeps SetVehicleRBActorEnabled as a plain no-op even for true+None.
    let ai_pawn_r = f_ref.vm.instantiate(f_ref.ai_pawn_cls, "PawnR").unwrap();
    assert_eq!(f_ref.vm.call(fn_veh_r, Some(ai_pawn_r), vec![Value::Bool(true)]).unwrap().ret, Value::None);

    // 2. ParityMode::Off: registering hit::Pack (which includes death::register and go_down::register -> l3_l5_tail::register)
    // incurs zero native shadows across all 19 paths (including SetVehicleRBActorEnabled!).
    audit_new_vms(true);
    let mut f_off = Fixture::new(ParityMode::Off);
    audit_new_vms(false);
    let obj_o = PropKind::Object { class: f_off.object };
    let handle_k = PropKind::Struct(f_off.handle_st);
    f_off.declare(f_off.cm_mgr_cls, ENEMY_TARGET_CHANGED, vec![("Enemy", obj_o.clone(), 0)], None);
    f_off.declare(f_off.radar_cls, REMOVE_DYNAMIC_ICON, vec![("Source", obj_o.clone(), 0)], None);
    f_off.declare(
        f_off.hit_helper_cls,
        GET_HIT_REGION_FROM_BONE_NAME,
        vec![
            ("BoneName", PropKind::Name, 0),
            ("DefaultRegion", obj_o.clone(), 0),
            ("HitRegionList", PropKind::Array(Box::new(obj_o.clone())), PropertyDecl::OUT),
        ],
        Some(obj_o.clone()),
    );
    f_off.declare(f_off.obs_util_cls, UNREGISTER_OBSTACLE, vec![("Obstacle", obj_o.clone(), 0)], None);
    f_off.declare(f_off.dmg_def_cls, APPLY_UPWARD_MOMENTUM, vec![], Some(PropKind::Bool));
    f_off.declare(f_off.dmg_def_cls, GET_UPWARD_MOMENTUM_SCALE, vec![], Some(PropKind::Float));
    f_off.declare(f_off.dmg_def_cls, GET_RIGID_BODY_MOMENTUM_SCALE, vec![], Some(PropKind::Float));
    f_off.declare(f_off.ai_pawn_cls, SET_VEHICLE_RB_ACTOR_ENABLED, vec![("NewValue", PropKind::Bool, 0)], None);
    f_off.declare(f_off.prim_comp_cls, PRIMITIVE_ADD_IMPULSE, vec![("Impulse", PropKind::Struct(f_off.vector_st), 0)], None);
    f_off.declare(f_off.skel_comp_cls, SKELETAL_ADD_IMPULSE, vec![("Impulse", PropKind::Struct(f_off.vector_st), 0)], None);
    f_off.declare(f_off.willow_pawn_cls, UNCHARM, vec![], None);
    f_off.declare(
        f_off.willow_ai_def_cls,
        ON_REVIVED_PLAYER_MASTER,
        vec![("ConsumerHandle", handle_k.clone(), PropertyDecl::OUT)],
        None,
    );
    f_off.declare(
        f_off.ai_def_cls,
        ON_KILLED_PAWN,
        vec![("ConsumerHandle", handle_k, PropertyDecl::OUT), ("Killed", obj_o.clone(), 0)],
        None,
    );
    f_off.declare(
        f_off.eng_globals_cls,
        ENGINE_GLOBALS_NOTIFY_ACTOR_DIED,
        vec![("TheActor", obj_o.clone(), 0), ("bKeepBody", PropKind::Bool, 0)],
        None,
    );
    f_off.declare(
        f_off.gbx_globals_cls,
        GEARBOX_GLOBALS_NOTIFY_ACTOR_DIED,
        vec![("TheActor", obj_o.clone(), 0), ("bKeepBody", PropKind::Bool, 0)],
        None,
    );
    f_off.declare(
        f_off.willow_globals_cls,
        WILLOW_GLOBALS_NOTIFY_ACTOR_DIED,
        vec![("TheActor", obj_o.clone(), 0), ("bKeepBody", PropKind::Bool, 0)],
        None,
    );
    f_off.declare(f_off.seq_latent_cls, SEQ_ACT_LATENT_ABORT_FOR, vec![("latentActor", obj_o.clone(), 0)], None);
    f_off.declare(f_off.actor_cls, ACTOR_SET_NET_UPDATE_TIME, vec![("NewUpdateTime", PropKind::Float, 0)], None);
    f_off.declare(f_off.wpc_cls, GET_WILLOW_PLAYER_PAWN, vec![], Some(obj_o));

    crate::hit::Pack.register(&mut f_off.vm).unwrap();
    assert!(
        f_off.vm.native_shadows().is_empty(),
        "expected zero shadows in Off, found: {:?}",
        f_off.vm.native_shadows()
    );
}

#[test]
fn notify_actor_died_rejects_opaque_float_and_malformed_allegiance_map_fields() {
    let mut f = Fixture::new(ParityMode::Off);
    let obj = PropKind::Object { class: f.object };
    let fn_eng = f.declare(
        f.eng_globals_cls,
        ENGINE_GLOBALS_NOTIFY_ACTOR_DIED,
        vec![("TheActor", obj.clone(), 0), ("bKeepBody", PropKind::Bool, 0)],
        None,
    );
    register(&mut f.vm).unwrap();

    let targ_pawn_cls = f
        .vm
        .space
        .classes
        .define("WillowGame.ToyTargetablePawnHard", Some(f.itargetable_cls), vec![])
        .unwrap();
    let target = f.vm.instantiate(targ_pawn_cls, "Target_Hard").unwrap();
    let gbx = f.vm.instantiate(f.willow_globals_cls, "WillowGlobals_Hard").unwrap();

    // Case 1: Opaque struct holding a non-zero Float must NOT be treated as empty -> NotRead, 0 writes.
    let float_map_sid = f
        .vm
        .space
        .classes
        .define_struct(
            "Test.OpaqueFloatMap",
            None,
            vec![PropertyDecl::new(f.vm.space.names.intern("Tag"), PropKind::Float)],
        )
        .unwrap();
    let tl_float_cls = f
        .vm
        .space
        .classes
        .define(
            "Test.FloatTargetableList",
            Some(f.object),
            vec![
                PropertyDecl::new(
                    f.vm.space.names.intern("FullTargetableList"),
                    PropKind::Array(Box::new(PropKind::Interface { class: f.itargetable_cls })),
                ),
                PropertyDecl::new(
                    f.vm.space.names.intern("TargetableAllegianceMap"),
                    PropKind::Struct(float_map_sid),
                ),
            ],
        )
        .unwrap();
    let tl_float = f.vm.instantiate(tl_float_cls, "TLFloat").unwrap();
    f.set(
        tl_float,
        "TargetableAllegianceMap",
        Value::Struct(Rc::new(StructValue { ty: float_map_sid, fields: vec![Value::Float(1.5)] })),
    );
    f.set(gbx, "TheTargetableList", Value::Object(Some(tl_float)));
    let w0 = f.vm.space.heap.committed_writes();
    let err = f
        .vm
        .call(fn_eng, Some(gbx), vec![Value::Object(Some(target)), Value::Bool(false)])
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert_eq!(f.vm.space.heap.committed_writes(), w0);

    // Case 2: Pairs declared as Int (value 0) must fail with VmError::Script, not empty.
    let bad_pairs_sid = f
        .vm
        .space
        .classes
        .define_struct(
            "Test.BadPairsMap",
            None,
            vec![PropertyDecl::new(f.vm.space.names.intern("Pairs"), PropKind::Int)],
        )
        .unwrap();
    let tl_bad_cls = f
        .vm
        .space
        .classes
        .define(
            "Test.BadPairsTargetableList",
            Some(f.object),
            vec![
                PropertyDecl::new(
                    f.vm.space.names.intern("FullTargetableList"),
                    PropKind::Array(Box::new(PropKind::Interface { class: f.itargetable_cls })),
                ),
                PropertyDecl::new(
                    f.vm.space.names.intern("TargetableAllegianceMap"),
                    PropKind::Struct(bad_pairs_sid),
                ),
            ],
        )
        .unwrap();
    let tl_bad = f.vm.instantiate(tl_bad_cls, "TLBad").unwrap();
    f.set(gbx, "TheTargetableList", Value::Object(Some(tl_bad)));
    let w1 = f.vm.space.heap.committed_writes();
    let err = f
        .vm
        .call(fn_eng, Some(gbx), vec![Value::Object(Some(target)), Value::Bool(false)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "expected Script error for mistyped Pairs, got {err:?}");
    assert_eq!(f.vm.space.heap.committed_writes(), w1);
}

#[test]
fn enemy_target_changed_rejects_non_finite_threat_sum_before_clamping() {
    let mut f = Fixture::new(ParityMode::Off);
    let obj = PropKind::Object { class: f.object };
    let fn_id = f.declare(
        f.cm_mgr_cls,
        ENEMY_TARGET_CHANGED,
        vec![("Enemy", obj, 0), ("bForceRemove", PropKind::Bool, PropertyDecl::OPTIONAL)],
        None,
    );
    register(&mut f.vm).unwrap();

    let world = f.vm.instantiate(f.world_cls, "World_Ov").unwrap();
    f.set(world, "TimeSeconds", Value::Float(100.0));
    let params = f.vm.instantiate(f.cm_params_cls, "Params_Ov").unwrap();
    f.set(params, "HighestThreatAllowed", Value::Float(100.0));
    f.set(params, "RequiredThreatValueIfTargeted", Value::Float(10.0));
    let enemy = f.vm.instantiate(f.mind_cls, "Mind_Ov").unwrap();
    let mgr = f.vm.instantiate(f.cm_mgr_cls, "Mgr_Ov").unwrap();
    f.set(mgr, "WorldInfo", Value::Object(Some(world)));
    f.set(mgr, "CombatMusicParams", Value::Object(Some(params)));
    f.set(mgr, "bCombatMusicManagerEnabled", Value::Bool(true));
    f.set(mgr, "CurrentThreatValue", Value::Float(f32::MAX));
    f.set(mgr, "LastTimeMusicTimedOut", Value::Float(0.0));
    f.set(mgr, "MaxDurationOfThisMoratorium", Value::Float(1.0));
    f.set(
        mgr,
        "TargetedPlayerStates",
        Value::Array(Rc::new(vec![Value::Struct(Rc::new(StructValue {
            ty: f.targeted_state_st,
            fields: vec![
                Value::Object(Some(enemy)),
                Value::Object(None),
                Value::Float(-f32::MAX),
                Value::Float(0.0),
            ],
        }))])),
    );

    let w0 = f.vm.space.heap.committed_writes();
    let err = f
        .vm
        .call(fn_id, Some(mgr), vec![Value::Object(Some(enemy)), Value::Bool(true)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "expected Script error on threat overflow, got {err:?}");
    assert_eq!(f.vm.space.heap.committed_writes(), w0);
}

/// PR #889 Sol r1 findings 3 & 4:
/// - Finding 4: direct Engine.GearboxEngineGlobals.NotifyActorDied on a WillowGlobals receiver skips the subclass
///   ThePopulationMaster check and goes straight to TheTargetableList; GearboxGlobals / WillowGlobals run it.
/// - Finding 3: matching FullTargetableList entry refuses write-free for the unresolved ITargetable unregister guard.
#[test]
fn sol_r1_notify_actor_died_engine_base_skips_population_check_and_matching_entry_refuses_guard() {
    let mut f = Fixture::new(ParityMode::Off);
    let obj = PropKind::Object { class: f.object };
    let fn_eng = f.declare(
        f.eng_globals_cls,
        ENGINE_GLOBALS_NOTIFY_ACTOR_DIED,
        vec![("TheActor", obj.clone(), 0), ("bKeepBody", PropKind::Bool, 0)],
        None,
    );
    let fn_gbx = f.declare(
        f.gbx_globals_cls,
        GEARBOX_GLOBALS_NOTIFY_ACTOR_DIED,
        vec![("TheActor", obj.clone(), 0), ("bKeepBody", PropKind::Bool, 0)],
        None,
    );
    let fn_wil = f.declare(
        f.willow_globals_cls,
        WILLOW_GLOBALS_NOTIFY_ACTOR_DIED,
        vec![("TheActor", obj, 0), ("bKeepBody", PropKind::Bool, 0)],
        None,
    );
    register(&mut f.vm).unwrap();

    let targ_cls = f
        .vm
        .space
        .classes
        .define("WillowGame.SolR1TargetPawn", Some(f.itargetable_cls), vec![])
        .unwrap();
    let listed = f.vm.instantiate(targ_cls, "ListedPawn").unwrap();
    let unlisted = f.vm.instantiate(targ_cls, "UnlistedPawn").unwrap();
    let tlist = f.vm.instantiate(f.targetable_list_cls, "TList_SolR1").unwrap();
    f.set(
        tlist,
        "FullTargetableList",
        Value::Array(Rc::new(vec![Value::Interface(Some(listed))])),
    );

    let gbx = f.vm.instantiate(f.willow_globals_cls, "WillowGlobals_SolR1").unwrap();
    let pop = f.vm.instantiate(f.object, "PopMaster_SolR1").unwrap();
    f.set(gbx, "ThePopulationMaster", Value::Object(Some(pop)));
    f.set(gbx, "TheTargetableList", Value::Object(Some(tlist)));

    // 1. Subclass entry points (GearboxGlobals / WillowGlobals) hit ThePopulationMaster -> NotRead, 0 writes.
    let w0 = f.vm.space.heap.committed_writes();
    for f_sub in [fn_gbx, fn_wil] {
        let e = f
            .vm
            .call(f_sub, Some(gbx), vec![Value::Object(Some(unlisted)), Value::Bool(false)])
            .unwrap_err();
        assert!(
            matches!(e, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("ThePopulationMaster")),
            "subclass NotifyActorDied must check ThePopulationMaster: {e:?}"
        );
    }
    assert_eq!(f.vm.space.heap.committed_writes(), w0);

    // 2. Engine-base entry point skips ThePopulationMaster on a WillowGlobals receiver:
    //    - unlisted target -> clean Ok(None) with 0 writes;
    //    - listed target -> reaches TheTargetableList and refuses write-free on ITargetable guard (NOT ThePopulationMaster).
    f.vm.call(fn_eng, Some(gbx), vec![Value::Object(Some(unlisted)), Value::Bool(false)])
        .unwrap();
    assert_eq!(f.vm.space.heap.committed_writes(), w0);
    let e_base = f
        .vm
        .call(fn_eng, Some(gbx), vec![Value::Object(Some(listed)), Value::Bool(false)])
        .unwrap_err();
    assert!(
        matches!(e_base, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("ITargetable unregister guard")),
        "engine-base NotifyActorDied must bypass ThePopulationMaster and hit the ITargetable guard: {e_base:?}"
    );
    assert_eq!(f.vm.space.heap.committed_writes(), w0);
    let Value::Array(items) = f.get(tlist, "FullTargetableList") else { panic!() };
    assert_eq!(*items, vec![Value::Interface(Some(listed))]);
}

/// PR #889 Sol r1 finding 6: `EnemyTargetChanged` must treat states derived from `Dead` as dead (via load-free state
/// chain query) and refuse write-free with `NotRead` when the enemy's state chain is not yet loaded.
#[test]
fn sol_r1_enemy_target_changed_handles_child_state_of_dead_and_refuses_unloaded_chain() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::{property_payload, toy_array_of, toy_struct};
    use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};
    use ow_package::testkit::{Export, ints};
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_ST: AtomicU32 = AtomicU32::new(0);

    fn add_state(t: &mut ScriptToy, owner: i32, name: &str, parent: i32) -> i32 {
        let none = t.none;
        let mut payload = ints(&[0]);
        payload.extend_from_slice(&none);
        payload.extend_from_slice(&ints(&[0, parent, 0, 0, 0, 0, 0]));
        payload.extend_from_slice(&ints(&[0, 0])); // memory_size, script_size
        payload.extend_from_slice(&0u32.to_le_bytes()); // probe_mask
        payload.extend_from_slice(&0xFFFFu16.to_le_bytes()); // NO_LABEL_TABLE
        payload.extend_from_slice(&0u16.to_le_bytes()); // state flags
        payload.extend_from_slice(&ints(&[0])); // function map count
        let mut export = Export::new(t.import("State"), name, payload);
        export.outer = owner;
        export.super_ = parent;
        t.p.add_export_with(export)
    }

    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "State",
        "ScriptStruct",
        "ObjectProperty",
        "FloatProperty",
        "BoolProperty",
        "NameProperty",
        "ArrayProperty",
        "StructProperty",
    ]);
    let obj = t.class("Object", 0);
    // Core.Object.GotoState(optional name NewState, optional name Label, optional bool bForceEvents, optional bool bKeepStack).
    let goto_spec = FunctionSpec::new(0x0400, "GotoState");
    let opt = |kind: &str, name: &str| Param {
        flags: 0x10, // CPF_OptionalParm
        ..Param::new(kind, name)
    };
    t.function(
        obj,
        "GotoState",
        &[
            opt("Name", "NewState"),
            opt("Name", "Label"),
            opt("Bool", "bForceEvents"),
            opt("Bool", "bKeepStack"),
        ],
        None,
        &[],
        &goto_spec,
        |_| None,
    );

    let actor = t.class("Actor", obj);
    let wi = t.class("WorldInfo", actor);
    t.prop("Float", wi, "TimeSeconds", 0, 0);
    t.prop("Object", actor, "WorldInfo", 0, wi);

    let ai_comp = t.class("AIComponent", obj);
    t.prop("Object", ai_comp, "CurrentTarget", 0, actor);

    let mind = t.class("ToyEnemyMind", actor);
    t.prop("Object", mind, "AIComponent", 0, ai_comp);
    let dead_state = add_state(&mut t, mind, "Dead", 0);
    let _dead_child = add_state(&mut t, mind, "DeadRagdoll", dead_state);
    let _alive_state = add_state(&mut t, mind, "AlivePatrol", 0);

    let cm_params = t.class("CombatMusicParams", obj);
    t.prop("Float", cm_params, "HighestThreatAllowed", 0, 0);
    t.prop("Float", cm_params, "RequiredThreatValueIfTargeted", 0, 0);
    let cm_mgr = t.class("CombatMusicManager", actor);
    let tps = toy_struct(&mut t, cm_mgr, "TargetedPlayerState", None);
    t.prop("Object", tps, "Enemy", 0, actor);
    t.prop("Object", tps, "Player", 0, actor);
    t.prop("Float", tps, "InitialThreat", 0, 0);
    t.prop("Float", tps, "StoppedTargetingPlayerTime", 0, 0);
    toy_array_of(&mut t, cm_mgr, "TargetedPlayerStates", "Struct", tps);
    t.prop("Float", cm_mgr, "CurrentThreatValue", 0, 0);
    t.prop("Float", cm_mgr, "TimeOfNewCombatAction", 0, 0);
    t.prop("Float", cm_mgr, "UpdateThreatDelta", 0, 0);
    t.prop("Bool", cm_mgr, "bCombatMusicManagerEnabled", 0, 0);
    t.prop("Float", cm_mgr, "LastTimeMusicTimedOut", 0, 0);
    t.prop("Float", cm_mgr, "MaxDurationOfThisMoratorium", 0, 0);
    t.prop("Object", cm_mgr, "CombatMusicParams", 0, cm_params);
    let etc_spec = FunctionSpec::new(0x0400, "EnemyTargetChanged");
    let enemy_p = Param { type_ref: actor, ..Param::new("Object", "Enemy") };
    let force_p = Param { flags: 0x10, ..Param::new("Bool", "bForceRemove") };
    t.function(cm_mgr, "EnemyTargetChanged", &[enemy_p, force_p], None, &[], &etc_spec, |_| None);
    let _ = property_payload;

    let bytes = t.p.build();
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-solr1-f6-{}-{}",
        std::process::id(),
        NEXT_ST.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(
        &dir,
        &[("WillowGame.upk", &bytes)],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    ow_vm::natives_core::register(&mut vm).unwrap();
    register(&mut vm).unwrap();

    let wi_cls = vm.find_class("WillowGame.WorldInfo").unwrap();
    let mind_cls = vm.find_class("WillowGame.ToyEnemyMind").unwrap();
    let aic_cls = vm.find_class("WillowGame.AIComponent").unwrap();
    let params_cls = vm.find_class("WillowGame.CombatMusicParams").unwrap();
    let mgr_cls = vm.find_class("WillowGame.CombatMusicManager").unwrap();
    let tps_sid = vm.space.classes.struct_by_path("WillowGame.CombatMusicManager.TargetedPlayerState").unwrap();
    let fn_etc = vm.find_method(mgr_cls, "EnemyTargetChanged", None).unwrap().unwrap();
    let fn_goto = vm.find_method(mind_cls, "GotoState", None).unwrap().unwrap();

    let world = vm.instantiate(wi_cls, "World_0").unwrap();
    let p_ts = vm.space.prop(wi_cls, "TimeSeconds").unwrap();
    vm.space.write(world, PropAddr::scalar(p_ts), Value::Float(10.0)).unwrap();

    let params = vm.instantiate(params_cls, "Params_0").unwrap();
    let enemy = vm.instantiate(mind_cls, "Enemy_0").unwrap();
    let aic = vm.instantiate(aic_cls, "AIC_0").unwrap();
    let player = vm.instantiate(wi_cls, "Player_0").unwrap();
    let p_ct = vm.space.prop(aic_cls, "CurrentTarget").unwrap();
    vm.space.write(aic, PropAddr::scalar(p_ct), Value::Object(Some(player))).unwrap();
    let p_aic = vm.space.prop(mind_cls, "AIComponent").unwrap();
    vm.space.write(enemy, PropAddr::scalar(p_aic), Value::Object(Some(aic))).unwrap();

    let mgr = vm.instantiate(mgr_cls, "Mgr_0").unwrap();
    let p_wi = vm.space.prop(mgr_cls, "WorldInfo").unwrap();
    vm.space.write(mgr, PropAddr::scalar(p_wi), Value::Object(Some(world))).unwrap();
    let p_params = vm.space.prop(mgr_cls, "CombatMusicParams").unwrap();
    vm.space.write(mgr, PropAddr::scalar(p_params), Value::Object(Some(params))).unwrap();
    let p_cur = vm.space.prop(mgr_cls, "CurrentThreatValue").unwrap();
    vm.space.write(mgr, PropAddr::scalar(p_cur), Value::Float(20.0)).unwrap();
    let p_tps = vm.space.prop(mgr_cls, "TargetedPlayerStates").unwrap();
    let tps_layout = vm.space.classes.struct_layout(tps_sid).unwrap();
    let mut fields = vec![Value::None; tps_layout.fields().count()];
    for (fname, fval) in [
        ("Enemy", Value::Object(Some(enemy))),
        ("Player", Value::Object(Some(player))),
        ("InitialThreat", Value::Float(10.0)),
        ("StoppedTargetingPlayerTime", Value::Float(0.0)),
    ] {
        let nid = vm.space.names.find(fname).unwrap();
        let (idx, _) = tps_layout.field(nid).unwrap();
        fields[idx as usize] = fval;
    }
    let entry_val = Value::Struct(Rc::new(StructValue { ty: tps_sid, fields }));
    vm.space.write(mgr, PropAddr::scalar(p_tps), Value::array(vec![entry_val])).unwrap();

    // Case A: heap.state = DeadRagdoll BEFORE any GotoState loaded its parent chain -> refuses write-free NotRead.
    let dead_ragdoll_name = vm.space.names.intern("DeadRagdoll");
    vm.space.heap.get_mut(enemy).unwrap().state = Some(dead_ragdoll_name);
    let w0 = vm.space.heap.committed_writes();
    let l0 = vm.defs.load_transitions();
    let err = vm
        .call(fn_etc, Some(mgr), vec![Value::Object(Some(enemy)), Value::Bool(false)])
        .unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
        "unloaded state chain must refuse write-free NotRead: {err:?}"
    );
    assert_eq!(vm.space.heap.committed_writes(), w0);
    assert_eq!(vm.defs.load_transitions(), l0);

    // Case B: Once enemy enters DeadRagdoll via GotoState (loading DeadRagdoll -> Dead), EnemyTargetChanged
    // recognizes IsInState('Dead') == true and REMOVES the entry (instead of retaining it despite CurrentTarget != None).
    vm.space.heap.get_mut(enemy).unwrap().state = None;
    vm.call(fn_goto, Some(enemy), vec![Value::Name(dead_ragdoll_name)]).unwrap();
    vm.call(fn_etc, Some(mgr), vec![Value::Object(Some(enemy)), Value::Bool(false)])
        .unwrap();
    let Value::Array(after) = vm.space.read(mgr, PropAddr::scalar(p_tps)).unwrap() else { panic!() };
    assert!(
        after.is_empty(),
        "enemy in child state DeadRagdoll extending Dead must be removed (not retained), got {after:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// PR #889 Sol r1 finding 7: `GetHitRegionFromBoneName` must reject a foreign `NameId` (interned in another VM) with
/// a clean `VmError::Script` instead of panicking in `NameTable::text`.
#[test]
fn sol_r1_get_hit_region_from_bone_name_rejects_foreign_name_id_without_panicking() {
    let mut f = Fixture::new(ParityMode::Off);
    let obj = PropKind::Object { class: f.object };
    let arr_obj = PropKind::Array(Box::new(obj.clone()));
    let fn_id = f.declare(
        f.hit_helper_cls,
        GET_HIT_REGION_FROM_BONE_NAME,
        vec![
            ("BoneName", PropKind::Name, 0),
            ("DefaultRegion", obj, 0),
            ("HitRegionList", arr_obj, PropertyDecl::OUT),
        ],
        Some(PropKind::Object { class: f.object }),
    );
    register(&mut f.vm).unwrap();

    let helper = f.vm.instantiate(f.hit_helper_cls, "Helper_Foreign").unwrap();
    let region = f.vm.instantiate(f.hit_region_cls, "Region_Foreign").unwrap();
    let valid_bone = f.vm.space.names.intern("Head");
    f.set(region, "RegionBoneNames", Value::array(vec![Value::Name(valid_bone)]));

    // Intern enough names in an unrelated ObjectSpace so its NameId index is outside `f.vm.space.names`.
    let mut other_space = ObjectSpace::new();
    let mut foreign = NameId::NONE;
    let target_n = f.vm.space.names.len() + 32;
    for i in 0..target_n {
        foreign = other_space.names.intern(&format!("ForeignBoneA{i}Z"));
    }
    assert!(f.vm.space.names.get(foreign).is_none());

    // 1. Foreign BoneName argument -> clean VmError::Script, no panic.
    let err_arg = f
        .vm
        .call(
            fn_id,
            Some(helper),
            vec![
                Value::Name(foreign),
                Value::Object(None),
                Value::array(vec![Value::Object(Some(region))]),
            ],
        )
        .unwrap_err();
    assert!(matches!(err_arg, VmError::Script { .. }), "expected Script error for foreign BoneName, got {err_arg:?}");

    // 2. Foreign NameId inside RegionBoneNames -> clean VmError::Script, no panic.
    f.set(region, "RegionBoneNames", Value::array(vec![Value::Name(foreign)]));
    let err_elem = f
        .vm
        .call(
            fn_id,
            Some(helper),
            vec![
                Value::Name(valid_bone),
                Value::Object(None),
                Value::array(vec![Value::Object(Some(region))]),
            ],
        )
        .unwrap_err();
    assert!(
        matches!(err_elem, VmError::Script { .. }),
        "expected Script error for foreign RegionBoneNames entry, got {err_elem:?}"
    );
}
