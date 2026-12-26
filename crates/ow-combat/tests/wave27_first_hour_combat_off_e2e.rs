//! Wave 27B — First-Hour `ow-combat` opt-in `ParityMode::Off` fallbacks & zero-panic hardening E2E tests.
//!
//! Synthetic fixtures only (`AGENTS.md` rule 9). Verifies:
//! 1. `ParityMode::Reference` remains 100% strict (refuses every new `Off`-only opt-in service/hook).
//! 2. `ParityMode::Off` without opt-in preserves every existing `NotYet::not_ported` refusal write-free.
//! 3. `ParityMode::Off` with opt-in completes cleanly & deterministically (`UNVERIFIED` in game):
//!    - `shield_depleted`: `ShieldPenetrationRollHookOff`, `HeadlessLostShieldAnim`, `OffShieldSkillEventHook`.
//!    - `phaselock_target`: `HeadlessSocketTargetFallback` across `auto_aim_center`, `auto_aim_radius`, `los_aim_point`.
//!    - `l13_injured_tail`: `HeadlessOverlayDurationFallback` with `f64`-safe midpoint and non-finite rejection.
//!    - `hit::pools`: `has_idle_delay_passed` finite validation & `f64` overflow safety.
//!    - `xp`: `HeadlessXpPlayerCountClamp` opt-in service gating.
//!    - Zero-panic hardening across `recent_damage::plan_pawn_recent_damage`.
//!
//! AI-assisted (Antigravity / swarm worker w27-ow-combat-off).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use ow_attr::AttributeSystem;
use ow_combat::combat_music::enable_threat_model_no_op;
use ow_combat::hit::pools::has_idle_delay_passed;
use ow_combat::l13_injured_tail::{
    OVERLAY_DURATION_FALLBACK_SETUP_LINE, SETUP_POST_PROCESS_OVERLAY,
    enable_headless_overlay_duration_fallback, register as register_l13,
};
use ow_combat::phaselock_target::{
    HARNESS_SOCKET_FALLBACK_SETUP, INTERACTIVE_MULTI_MESH_RADIUS, LOS_SOCKET_LOOKUP,
    SOCKET_LOOKUP_UNPORTED, auto_aim_center, auto_aim_radius,
    enable_headless_socket_target_fallback, los_aim_point,
};
use ow_combat::recent_damage::plan_pawn_recent_damage;
use ow_combat::shield_depleted::{
    ACTIVE_SKILL_EVENT, LOST_SHIELD_ANIM, LOST_SHIELD_ANIM_HEADLESS_LINE, PENETRATION_ROLL,
    commit_on_shield_depleted, enable_headless_lost_shield_anim,
    install_off_shield_skill_event_hook, install_shield_penetration_roll_hook_off,
    plan_on_shield_depleted, should_penetrate_shields,
};
use ow_combat::xp::enable_headless_xp_player_count_clamp;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static ROLL_CALLS: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    static SKILL_EVENTS: RefCell<Vec<(ObjRef, ObjRef, u8, bool)>> = const { RefCell::new(Vec::new()) };
}

fn roll_always_true(
    _source: Option<ClassId>,
    _instigator: Option<ObjRef>,
    chance: f32,
) -> Result<bool, VmError> {
    ROLL_CALLS.with(|c| c.borrow_mut().push(chance));
    Ok(true)
}

fn roll_always_false(
    _source: Option<ClassId>,
    _instigator: Option<ObjRef>,
    chance: f32,
) -> Result<bool, VmError> {
    ROLL_CALLS.with(|c| c.borrow_mut().push(chance));
    Ok(false)
}

fn record_skill_event(
    entry: ObjRef,
    def: ObjRef,
    damage_type: u8,
    notified_after_full: bool,
) -> Result<(), VmError> {
    SKILL_EVENTS.with(|c| c.borrow_mut().push((entry, def, damage_type, notified_after_full)));
    Ok(())
}

struct TempVm {
    vm: Vm,
    dir: PathBuf,
}

impl TempVm {
    fn new(parity: ParityMode) -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ow_combat_wave27_{}_{}",
            std::process::id(),
            id
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let space = ObjectSpace::new();
        let defs = DefStore::open(dir.clone(), IdentityPolicy::default(), parity).unwrap();
        let vm = Vm::new(space, defs, Rc::new(AttributeSystem::new_empty()), parity);
        Self { vm, dir }
    }
}

impl Drop for TempVm {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn def_class(vm: &mut Vm, path: &str, base: Option<ClassId>, props: &[(&str, PropKind)]) -> ClassId {
    let decls: Vec<PropertyDecl> = props
        .iter()
        .map(|(n, k)| PropertyDecl::new(vm.space.names.intern(n), k.clone()))
        .collect();
    vm.space.classes.define(path, base, decls).unwrap()
}

fn def_struct(vm: &mut Vm, path: &str, props: &[(&str, PropKind)]) -> StructId {
    let decls: Vec<PropertyDecl> = props
        .iter()
        .map(|(n, k)| PropertyDecl::new(vm.space.names.intern(n), k.clone()))
        .collect();
    vm.space.classes.define_struct(path, None, decls).unwrap()
}

fn make(vm: &mut Vm, class: ClassId, name: &str) -> ObjRef {
    vm.space.alloc(class, name, None, Origin::Runtime).unwrap()
}

fn set(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let class = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn get(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let class = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

fn not_ported_what<T: std::fmt::Debug>(r: Result<T, VmError>) -> String {
    match r {
        Err(VmError::NotYet(ny)) if ny.missing == Missing::NotPorted => ny.what.to_string(),
        other => panic!("expected NotYet::NotPorted, got {other:?}"),
    }
}

fn make_vec(vec_sid: StructId, x: f32, y: f32, z: f32) -> Value {
    Value::Struct(Rc::new(StructValue {
        ty: vec_sid,
        fields: vec![Value::Float(x), Value::Float(y), Value::Float(z)],
    }))
}

fn make_rot(rot_sid: StructId, pitch: i32, yaw: i32, roll: i32) -> Value {
    Value::Struct(Rc::new(StructValue {
        ty: rot_sid,
        fields: vec![Value::Int(pitch), Value::Int(yaw), Value::Int(roll)],
    }))
}

fn make_bounds(bounds_sid: StructId, vec_sid: StructId, origin: [f32; 3], radius: f32) -> Value {
    Value::Struct(Rc::new(StructValue {
        ty: bounds_sid,
        fields: vec![make_vec(vec_sid, origin[0], origin[1], origin[2]), Value::Float(radius)],
    }))
}

// ---------------------------------------------------------------------------------------------------------------
// 1. ParityMode::Reference refuses every new Wave 27B opt-in service/hook
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn reference_mode_refuses_all_wave27_opt_in_services() {
    let mut t = TempVm::new(ParityMode::Reference);
    let checks: Vec<Result<(), VmError>> = vec![
        enable_headless_lost_shield_anim(&mut t.vm),
        install_shield_penetration_roll_hook_off(&mut t.vm, roll_always_true),
        install_off_shield_skill_event_hook(&mut t.vm, record_skill_event),
        enable_headless_socket_target_fallback(&mut t.vm),
        enable_headless_overlay_duration_fallback(&mut t.vm),
        enable_headless_xp_player_count_clamp(&mut t.vm),
    ];
    for res in checks {
        assert!(
            matches!(res, Err(VmError::Registration { .. })),
            "expected VmError::Registration in Reference mode, got {res:?}"
        );
    }
    assert!(t.vm.log.is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// 2. shield_depleted: penetration roll hook, active skill event hook & LostShieldAnim opt-in
// ---------------------------------------------------------------------------------------------------------------

struct ShieldFixture {
    t: TempVm,
    bullet_cls: ClassId,
    wpc: ObjRef,
    ai_pawn: ObjRef,
    body_cls_obj: ObjRef,
    pool: ObjRef,
    sm: ObjRef,
    cmm: ObjRef,
    skill_entry: ObjRef,
    skill_def: ObjRef,
}

impl ShieldFixture {
    fn new(include_active_skill: bool) -> Self {
        let mut t = TempVm::new(ParityMode::Off);
        let vm = &mut t.vm;

        let obj = def_class(vm, "Core.Object", None, &[]);
        let o = PropKind::Object { class: obj };
        let actor = def_class(vm, "Engine.Actor", Some(obj), &[]);
        let wi_cls = def_class(
            vm,
            "Engine.WorldInfo",
            Some(actor),
            &[("Game", o.clone()), ("TimeSeconds", PropKind::Float)],
        );
        let deferred_sid = def_struct(
            vm,
            "WillowGame.SkillEffectManager.DeferredSkillActivationData",
            &[("Skill", o.clone())],
        );
        let sm_cls = def_class(
            vm,
            "WillowGame.SkillEffectManager",
            Some(obj),
            &[
                ("ActiveSkills", PropKind::Array(Box::new(o.clone()))),
                (
                    "DeferredSkillActivationList",
                    PropKind::Array(Box::new(PropKind::Struct(deferred_sid))),
                ),
                ("bAllowSkillActivation", PropKind::Bool),
            ],
        );
        let skill_cls = def_class(
            vm,
            "WillowGame.Skill",
            Some(obj),
            &[("SkillInstigator", o.clone()), ("Definition", o.clone())],
        );
        let cmm_params_cls = def_class(
            vm,
            "WillowGame.CombatMusicParameters",
            Some(obj),
            &[
                ("TimeBetweenShieldDownThreats", PropKind::Float),
                ("ThreatFromShieldDown", PropKind::Float),
            ],
        );
        let cmm_cls = def_class(
            vm,
            "WillowGame.CombatMusicManager",
            Some(obj),
            &[
                ("CombatMusicParams", PropKind::Object { class: cmm_params_cls }),
                ("LastTimeAddedShieldDownThreat", PropKind::Float),
            ],
        );
        let game_cls = def_class(
            vm,
            "WillowGame.WillowGameInfo",
            Some(actor),
            &[
                ("GlobalSkillManager", PropKind::Object { class: sm_cls }),
                ("GlobalCombatMusicManager", PropKind::Object { class: cmm_cls }),
            ],
        );
        let wpc_cls = def_class(
            vm,
            "WillowGame.WillowPlayerController",
            Some(actor),
            &[
                ("bIsPlayer", PropKind::Bool),
                ("PercentChanceInstigatedBulletDmgIgnoresShields", PropKind::Float),
            ],
        );
        let dmg_src = def_class(vm, "WillowGame.WillowDamageSource", Some(obj), &[]);
        let bullet_cls = def_class(vm, "WillowGame.WillowDmgSource_Bullet", Some(dmg_src), &[]);
        let pool_cls = def_class(
            vm,
            "WillowGame.ShieldResourcePool",
            Some(obj),
            &[("bHasPoolBeenFullSinceLastBeingDepleted", PropKind::Bool)],
        );
        let body_cls = def_class(
            vm,
            "WillowGame.AIBodyClassDefinition",
            Some(obj),
            &[
                ("bVehicleBlockingActor", PropKind::Bool),
                ("AnimationParentBody", o.clone()),
                ("LostShieldAnim", o.clone()),
                ("LostShieldDamageTriggers", PropKind::Array(Box::new(PropKind::Byte { enum_: None }))),
            ],
        );
        let pawn_cls = def_class(
            vm,
            "WillowGame.WillowPawn",
            Some(actor),
            &[
                ("Controller", o.clone()),
                ("DrivenVehicle", o.clone()),
                ("BodyClass", PropKind::Object { class: body_cls }),
                ("bCloaked", PropKind::Byte { enum_: None }),
                ("SMComponent", o),
            ],
        );
        let ai_cls = def_class(vm, "WillowGame.WillowAIPawn", Some(pawn_cls), &[]);

        let wi = make(vm, wi_cls, "WorldInfo");
        let game = make(vm, game_cls, "Game");
        let sm = make(vm, sm_cls, "SkillMgr");
        let cmm_params = make(vm, cmm_params_cls, "CmmParams");
        let cmm = make(vm, cmm_cls, "Cmm");
        let wpc = make(vm, wpc_cls, "Wpc");
        let pool = make(vm, pool_cls, "ShieldPool");
        let body_cls_obj = make(vm, body_cls, "SkagBody");
        let anim_obj = make(vm, obj, "LostShieldAnimAsset");
        let sm_comp = make(vm, obj, "SmComp");
        let ai_pawn = make(vm, ai_cls, "Skag");
        let skill_entry = make(vm, skill_cls, "ActiveSkill");
        let skill_def = make(vm, obj, "WardSkillDef");

        set(vm, wpc, "bIsPlayer", Value::Bool(true));
        set(vm, wpc, "PercentChanceInstigatedBulletDmgIgnoresShields", Value::Float(25.0));
        set(vm, skill_entry, "SkillInstigator", Value::Object(Some(wpc)));
        set(vm, skill_entry, "Definition", Value::Object(Some(skill_def)));
        if include_active_skill {
            set(vm, sm, "ActiveSkills", Value::array(vec![Value::Object(Some(skill_entry))]));
        }
        set(vm, sm, "bAllowSkillActivation", Value::Bool(false));
        set(vm, cmm_params, "TimeBetweenShieldDownThreats", Value::Float(5.0));
        set(vm, cmm_params, "ThreatFromShieldDown", Value::Float(1.0));
        set(vm, cmm, "CombatMusicParams", Value::Object(Some(cmm_params)));
        set(vm, cmm, "LastTimeAddedShieldDownThreat", Value::Float(0.0));
        set(vm, game, "GlobalSkillManager", Value::Object(Some(sm)));
        set(vm, game, "GlobalCombatMusicManager", Value::Object(Some(cmm)));
        set(vm, wi, "Game", Value::Object(Some(game)));
        set(vm, wi, "TimeSeconds", Value::Float(10.0));
        set(vm, pool, "bHasPoolBeenFullSinceLastBeingDepleted", Value::Bool(true));
        set(vm, body_cls_obj, "LostShieldAnim", Value::Object(Some(anim_obj)));
        set(vm, body_cls_obj, "LostShieldDamageTriggers", Value::array(vec![Value::Byte(3)]));
        set(vm, ai_pawn, "Controller", Value::Object(Some(wpc)));
        set(vm, ai_pawn, "BodyClass", Value::Object(Some(body_cls_obj)));
        set(vm, ai_pawn, "SMComponent", Value::Object(Some(sm_comp)));

        let actors = vm.add_service(Actors::new(actor)).unwrap();
        actors.borrow_mut().place_world_info(wi).unwrap();
        enable_threat_model_no_op(vm).unwrap();

        Self {
            t,
            bullet_cls,
            wpc,
            ai_pawn,
            body_cls_obj,
            pool,
            sm,
            cmm,
            skill_entry,
            skill_def,
        }
    }
}

#[test]
fn shield_penetration_roll_hook_opt_in_and_finite_guard() {
    ROLL_CALLS.with(|c| c.borrow_mut().clear());
    let mut f = ShieldFixture::new(false);

    // Without hook, mid-range chance preserves NotPorted(PENETRATION_ROLL).
    assert_eq!(
        not_ported_what(should_penetrate_shields(&f.t.vm, Some(f.bullet_cls), Some(f.wpc))),
        PENETRATION_ROLL
    );

    // Non-finite chance rejected cleanly.
    set(
        &mut f.t.vm,
        f.wpc,
        "PercentChanceInstigatedBulletDmgIgnoresShields",
        Value::Float(f32::NAN),
    );
    assert!(matches!(
        should_penetrate_shields(&f.t.vm, Some(f.bullet_cls), Some(f.wpc)),
        Err(VmError::Script { .. })
    ));

    // Install deterministic roll hook -> true.
    install_shield_penetration_roll_hook_off(&mut f.t.vm, roll_always_true).unwrap();

    // Boundary values <= 0.001 and >= 100.0 bypass the hook.
    set(
        &mut f.t.vm,
        f.wpc,
        "PercentChanceInstigatedBulletDmgIgnoresShields",
        Value::Float(0.0),
    );
    assert!(!should_penetrate_shields(&f.t.vm, Some(f.bullet_cls), Some(f.wpc)).unwrap());
    set(
        &mut f.t.vm,
        f.wpc,
        "PercentChanceInstigatedBulletDmgIgnoresShields",
        Value::Float(100.0),
    );
    assert!(should_penetrate_shields(&f.t.vm, Some(f.bullet_cls), Some(f.wpc)).unwrap());
    assert!(ROLL_CALLS.with(|c| c.borrow().is_empty()));

    // Mid-range invokes the hook with exact chance.
    set(
        &mut f.t.vm,
        f.wpc,
        "PercentChanceInstigatedBulletDmgIgnoresShields",
        Value::Float(37.5),
    );
    assert!(should_penetrate_shields(&f.t.vm, Some(f.bullet_cls), Some(f.wpc)).unwrap());
    assert_eq!(ROLL_CALLS.with(|c| c.borrow().clone()), vec![37.5]);

    // Separate VM with roll_always_false returns false.
    let mut f2 = ShieldFixture::new(false);
    install_shield_penetration_roll_hook_off(&mut f2.t.vm, roll_always_false).unwrap();
    assert!(!should_penetrate_shields(&f2.t.vm, Some(f2.bullet_cls), Some(f2.wpc)).unwrap());
}

#[test]
fn shield_depleted_active_skill_and_lost_shield_anim_opt_in() {
    SKILL_EVENTS.with(|c| c.borrow_mut().clear());
    let mut f = ShieldFixture::new(true);

    // Without opt-in, active skill refuses with ACTIVE_SKILL_EVENT write-free.
    assert_eq!(
        not_ported_what(plan_on_shield_depleted(
            &f.t.vm,
            f.ai_pawn,
            Some(f.wpc),
            3,
            Some(f.pool)
        )),
        ACTIVE_SKILL_EVENT
    );
    assert_eq!(get(&f.t.vm, f.sm, "bAllowSkillActivation"), Value::Bool(false));

    // With only skill hook installed, LostShieldAnim still refuses write-free.
    install_off_shield_skill_event_hook(&mut f.t.vm, record_skill_event).unwrap();
    assert_eq!(
        not_ported_what(plan_on_shield_depleted(
            &f.t.vm,
            f.ai_pawn,
            Some(f.wpc),
            3,
            Some(f.pool)
        )),
        LOST_SHIELD_ANIM
    );
    assert_eq!(get(&f.t.vm, f.sm, "bAllowSkillActivation"), Value::Bool(false));
    assert!(SKILL_EVENTS.with(|c| c.borrow().is_empty()));

    // With both opt-ins enabled, preflight is pure and commit executes everything deterministically.
    enable_headless_lost_shield_anim(&mut f.t.vm).unwrap();
    let logs_before = f.t.vm.log.len();
    let plan = plan_on_shield_depleted(&f.t.vm, f.ai_pawn, Some(f.wpc), 3, Some(f.pool)).unwrap();
    assert_eq!(plan.lost_shield_anim, Some((f.body_cls_obj, 3)));
    assert_eq!(plan.active_skill_events, vec![(f.skill_entry, f.skill_def, 3)]);
    assert_eq!(f.t.vm.log.len(), logs_before);
    assert!(SKILL_EVENTS.with(|c| c.borrow().is_empty()));
    assert_eq!(get(&f.t.vm, f.sm, "bAllowSkillActivation"), Value::Bool(false));

    commit_on_shield_depleted(&mut f.t.vm, &plan).unwrap();
    assert_eq!(get(&f.t.vm, f.sm, "bAllowSkillActivation"), Value::Bool(true));
    assert_eq!(get(&f.t.vm, f.cmm, "LastTimeAddedShieldDownThreat"), Value::Float(10.0));
    assert_eq!(
        SKILL_EVENTS.with(|c| c.borrow().clone()),
        vec![(f.skill_entry, f.skill_def, 3, true)]
    );
    assert!(f.t.vm.log.iter().any(|l| l == LOST_SHIELD_ANIM_HEADLESS_LINE));
}

// ---------------------------------------------------------------------------------------------------------------
// 3. phaselock_target: HeadlessSocketTargetFallback
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn phaselock_socket_target_fallback_preserves_default_refusals_and_resolves_in_opt_in_off() {
    let mut t = TempVm::new(ParityMode::Off);
    let vm = &mut t.vm;

    let obj = def_class(vm, "Core.Object", None, &[]);
    let o = PropKind::Object { class: obj };
    let actor = def_class(vm, "Engine.Actor", Some(obj), &[]);
    let vec_sid = def_struct(
        vm,
        "Core.Object.Vector",
        &[("X", PropKind::Float), ("Y", PropKind::Float), ("Z", PropKind::Float)],
    );
    let rot_sid = def_struct(
        vm,
        "Core.Object.Rotator",
        &[("Pitch", PropKind::Int), ("Yaw", PropKind::Int), ("Roll", PropKind::Int)],
    );
    let bounds_sid = def_struct(
        vm,
        "Core.Object.BoxSphereBounds",
        &[("Origin", PropKind::Struct(vec_sid)), ("SphereRadius", PropKind::Float)],
    );
    let skel_cls = def_class(
        vm,
        "Engine.SkeletalMeshComponent",
        Some(obj),
        &[("SkeletalMesh", o.clone()), ("Bounds", PropKind::Struct(bounds_sid))],
    );
    let io_def_cls = def_class(
        vm,
        "WillowGame.InteractiveObjectDefinition",
        Some(obj),
        &[("TargetableSocket", PropKind::Name), ("TargetableOffset", PropKind::Struct(vec_sid))],
    );
    let io_cls = def_class(
        vm,
        "WillowGame.WillowInteractiveObject",
        Some(actor),
        &[
            ("Location", PropKind::Struct(vec_sid)),
            ("Rotation", PropKind::Struct(rot_sid)),
            ("InteractiveObjectDefinition", PropKind::Object { class: io_def_cls }),
            ("ObjectMesh", PropKind::Object { class: skel_cls }),
        ],
    );
    let pawn_base = def_class(
        vm,
        "Engine.Pawn",
        Some(actor),
        &[("Location", PropKind::Struct(vec_sid)), ("BaseEyeHeight", PropKind::Float)],
    );
    let willow_pawn_cls = def_class(
        vm,
        "WillowGame.WillowPawn",
        Some(pawn_base),
        &[("Mesh", PropKind::Object { class: skel_cls }), ("BodyClass", o)],
    );

    let skel_asset = make(vm, obj, "SkelAsset");
    let mesh = make(vm, skel_cls, "MeshComp");
    set(vm, mesh, "SkeletalMesh", Value::Object(Some(skel_asset)));
    set(vm, mesh, "Bounds", make_bounds(bounds_sid, vec_sid, [0.0, 0.0, 0.0], 42.5));

    let io_def = make(vm, io_def_cls, "ChestDef");
    let sock_name = vm.space.names.intern("TargetSocket");
    set(vm, io_def, "TargetableSocket", Value::Name(sock_name));
    set(vm, io_def, "TargetableOffset", make_vec(vec_sid, 10.0, 20.0, 30.0));

    let chest = make(vm, io_cls, "Chest");
    set(vm, chest, "Location", make_vec(vec_sid, 100.0, 200.0, 300.0));
    set(vm, chest, "Rotation", make_rot(rot_sid, 0, 0, 0));
    set(vm, chest, "InteractiveObjectDefinition", Value::Object(Some(io_def)));
    set(vm, chest, "ObjectMesh", Value::Object(Some(mesh)));

    let pawn = make(vm, willow_pawn_cls, "Maya");
    set(vm, pawn, "Location", make_vec(vec_sid, 1.0, 2.0, 3.0));
    set(vm, pawn, "BaseEyeHeight", Value::Float(64.0));
    set(vm, pawn, "Mesh", Value::Object(Some(mesh)));
    let body = make(vm, obj, "Body");
    set(vm, pawn, "BodyClass", Value::Object(Some(body)));

    // Default Off keeps all three refusals intact.
    assert_eq!(not_ported_what(auto_aim_center(vm, chest)), SOCKET_LOOKUP_UNPORTED);
    assert_eq!(not_ported_what(auto_aim_radius(vm, chest)), INTERACTIVE_MULTI_MESH_RADIUS);
    assert_eq!(not_ported_what(los_aim_point(vm, pawn)), LOS_SOCKET_LOOKUP);

    // Enable socket fallback -> all paths succeed write-free.
    enable_headless_socket_target_fallback(vm).unwrap();
    assert!(vm.log.iter().any(|l| l == HARNESS_SOCKET_FALLBACK_SETUP));
    assert_eq!(auto_aim_center(vm, chest).unwrap(), [110.0, 220.0, 330.0]);
    assert_eq!(auto_aim_radius(vm, chest).unwrap(), 42.5);
    assert_eq!(los_aim_point(vm, pawn).unwrap(), [1.0, 2.0, 67.0]);

    // Interactive object without ObjectMesh returns 0.0 radius.
    set(vm, chest, "ObjectMesh", Value::Object(None));
    assert_eq!(auto_aim_radius(vm, chest).unwrap(), 0.0);
}

// ---------------------------------------------------------------------------------------------------------------
// 4. l13_injured_tail: HeadlessOverlayDurationFallback midpoint + overflow/NaN guards
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn overlay_duration_fallback_midpoint_overflow_and_nan_guards() {
    let mut t = TempVm::new(ParityMode::Off);
    let vm = &mut t.vm;

    let obj = def_class(vm, "Core.Object", None, &[]);
    let actor = def_class(vm, "Engine.Actor", Some(obj), &[]);
    let overlay_sid = def_struct(
        vm,
        "WillowGame.PostProcessOverlayDefinition",
        &[
            ("MinTransitionInDuration", PropKind::Float),
            ("MaxTransitionInDuration", PropKind::Float),
            ("MinTransitionHoldDuration", PropKind::Float),
            ("MaxTransitionHoldDuration", PropKind::Float),
            ("MinTransitionOutDuration", PropKind::Float),
            ("MaxTransitionOutDuration", PropKind::Float),
            ("ClearOverlayQueueAfterTransition", PropKind::Bool),
        ],
    );
    let entry_sid = def_struct(
        vm,
        "WillowGame.WillowPlayerController.PostProcessOverlayInfo",
        &[
            ("PostProcessOverlayPhase", PropKind::Byte { enum_: None }),
            ("SceneInterpolationDuration", PropKind::Float),
            ("SceneInterpolationPhaseTime", PropKind::Float),
            ("PostProcessOverlay", PropKind::Struct(overlay_sid)),
        ],
    );
    let wpc_cls = def_class(
        vm,
        "WillowGame.WillowPlayerController",
        Some(actor),
        &[(
            "PostProcessOverlayList",
            PropKind::Array(Box::new(PropKind::Struct(entry_sid))),
        )],
    );
    let p_idx = PropertyDecl::new(vm.space.names.intern("Index"), PropKind::Int);
    let p_reset = PropertyDecl::new(vm.space.names.intern("bReset"), PropKind::Bool);
    let f_setup: FuncId = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(SETUP_POST_PROCESS_OVERLAY).unwrap(),
                SETUP_POST_PROCESS_OVERLAY,
            )
            .with_owner(wpc_cls)
            .with_params(vec![p_idx, p_reset]),
        )
        .unwrap();
    register_l13(vm).unwrap();

    let wpc = make(vm, wpc_cls, "Wpc");
    let make_entry = |min_in: f32, max_in: f32| {
        let ov = Value::Struct(Rc::new(StructValue {
            ty: overlay_sid,
            fields: vec![
                Value::Float(min_in),
                Value::Float(max_in),
                Value::Float(0.0),
                Value::Float(0.0),
                Value::Float(0.0),
                Value::Float(0.0),
                Value::Bool(false),
            ],
        }));
        Value::Struct(Rc::new(StructValue {
            ty: entry_sid,
            fields: vec![Value::Byte(0), Value::Float(0.0), Value::Float(0.0), ov],
        }))
    };

    // Default Off refuses min != max.
    set(vm, wpc, "PostProcessOverlayList", Value::array(vec![make_entry(0.2, 0.8)]));
    assert!(matches!(
        vm.call(f_setup, Some(wpc), vec![Value::Int(0), Value::Bool(true)]),
        Err(VmError::NotYet(ny)) if ny.missing == Missing::NotPorted
    ));

    // Enable midpoint fallback.
    enable_headless_overlay_duration_fallback(vm).unwrap();
    assert!(vm.log.iter().any(|l| l == OVERLAY_DURATION_FALLBACK_SETUP_LINE));

    // Normal range [0.2, 0.8] -> 0.5.
    vm.call(f_setup, Some(wpc), vec![Value::Int(0), Value::Bool(true)]).unwrap();
    let q = get(vm, wpc, "PostProcessOverlayList");
    let dur = q.elements().unwrap()[0].as_struct().unwrap().fields[1].clone();
    assert_eq!(dur, Value::Float(0.5));

    // Overflow-safe large finite bounds [f32::MAX * 0.5, f32::MAX] -> finite midpoint.
    set(
        vm,
        wpc,
        "PostProcessOverlayList",
        Value::array(vec![make_entry(f32::MAX * 0.5, f32::MAX)]),
    );
    vm.call(f_setup, Some(wpc), vec![Value::Int(0), Value::Bool(true)]).unwrap();
    let q = get(vm, wpc, "PostProcessOverlayList");
    let Value::Float(mid_large) = q.elements().unwrap()[0].as_struct().unwrap().fields[1] else {
        panic!("expected float duration");
    };
    assert!(mid_large.is_finite() && mid_large > f32::MAX * 0.5 && mid_large < f32::MAX);

    // Reversed bounds [2.0, 1.0] -> 1.5.
    set(vm, wpc, "PostProcessOverlayList", Value::array(vec![make_entry(2.0, 1.0)]));
    vm.call(f_setup, Some(wpc), vec![Value::Int(0), Value::Bool(true)]).unwrap();
    let q = get(vm, wpc, "PostProcessOverlayList");
    assert_eq!(q.elements().unwrap()[0].as_struct().unwrap().fields[1], Value::Float(1.5));

    // Non-finite bound rejected cleanly.
    set(
        vm,
        wpc,
        "PostProcessOverlayList",
        Value::array(vec![make_entry(f32::NAN, 1.0)]),
    );
    assert!(matches!(
        vm.call(f_setup, Some(wpc), vec![Value::Int(0), Value::Bool(true)]),
        Err(VmError::NotYet(ny)) if ny.missing == Missing::NotRead
    ) || matches!(
        vm.call(f_setup, Some(wpc), vec![Value::Int(0), Value::Bool(true)]),
        Err(VmError::Script { .. })
    ));
}

// ---------------------------------------------------------------------------------------------------------------
// 5. hit::pools::has_idle_delay_passed finite & f64 overflow guard + recent_damage zero-panic guard
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn idle_delay_finite_and_overflow_guards_and_recent_damage_bad_struct() {
    let mut t = TempVm::new(ParityMode::Off);
    let vm = &mut t.vm;
    let obj = def_class(vm, "Core.Object", None, &[]);
    let pool_cls = def_class(
        vm,
        "Engine.ResourcePool",
        Some(obj),
        &[
            ("PoolIdleDelayStartTime", PropKind::Float),
            ("OnIdleRegenerationDelay", PropKind::Float),
        ],
    );
    let pool = make(vm, pool_cls, "ShieldPool");
    set(vm, pool, "PoolIdleDelayStartTime", Value::Float(2.0e38));
    set(vm, pool, "OnIdleRegenerationDelay", Value::Float(2.0e38));

    // Strict stored-float NaN contract: NaN start/current passes & clears stamp without panicking.
    set(vm, pool, "PoolIdleDelayStartTime", Value::Float(f32::NAN));
    set(vm, pool, "OnIdleRegenerationDelay", Value::Float(2.0));
    assert!(has_idle_delay_passed(vm, pool, 1.0).unwrap());
    assert_eq!(get(vm, pool, "PoolIdleDelayStartTime"), Value::Float(0.0));

    set(vm, pool, "PoolIdleDelayStartTime", Value::Float(5.0));
    assert!(has_idle_delay_passed(vm, pool, f32::NAN).unwrap());
    assert_eq!(get(vm, pool, "PoolIdleDelayStartTime"), Value::Float(0.0));

    // Normal passed delay clears stamp.
    set(vm, pool, "PoolIdleDelayStartTime", Value::Float(5.0));
    set(vm, pool, "OnIdleRegenerationDelay", Value::Float(2.0));
    assert!(!has_idle_delay_passed(vm, pool, 6.5).unwrap());
    assert!(has_idle_delay_passed(vm, pool, 7.0).unwrap());
    assert_eq!(get(vm, pool, "PoolIdleDelayStartTime"), Value::Float(0.0));

    // Wrong struct on RecentDamage returns Script error, never panics.
    let bad_sid = def_struct(vm, "Fake.OtherStruct", &[("X", PropKind::Float)]);
    let pawn_cls = def_class(
        vm,
        "WillowGame.WillowPawn",
        Some(obj),
        &[("RecentDamage", PropKind::Struct(bad_sid))],
    );
    let pawn = make(vm, pawn_cls, "Pawn");
    assert!(matches!(
        plan_pawn_recent_damage(vm, pawn, 5.0, "test"),
        Err(VmError::Script { .. })
    ));

    // XP player count clamp enables cleanly in Off and rejects duplicate registration.
    enable_headless_xp_player_count_clamp(vm).unwrap();
    assert!(matches!(
        enable_headless_xp_player_count_clamp(vm),
        Err(VmError::Registration { .. })
    ));
}
