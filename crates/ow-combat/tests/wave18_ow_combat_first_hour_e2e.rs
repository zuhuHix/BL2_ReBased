//! Wave 18 #1 — `ow-combat` First-Hour Core Combat Parity E2E tests (synthetic fixtures only, AGENTS.md rule 9).
//!
//! Verifies both the new `ParityMode::Off` First-Hour combat paths (gunfire hit/crit/impact-response/clip/amplify/
//! AI-weapon-scale/averted-death, shield absorption/overflow/break, elemental resistance & flesh/shield/armor surface
//! resolution, status DoT ticks, splash/radius damage falloff & multi-region split, plus NaN/Inf/negative-damage/
//! div-by-zero guards) and strict untouched `ParityMode::Reference` invariants.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_combat::damage::{
    AVERT_DEATH_SKILL_EVENT_TAG, CALC_RADIUS_DAMAGE_SCALE_KEYS, MAX_RADIUS_HIT_REGIONS,
    calc_radius_damage_scale, resolve_splash_damage,
};
use ow_combat::hit::{self, CombatState};
use ow_combat::shield_stage::plan_shield;
use ow_combat::status_effects::{
    DOT_TICK_INTERVAL, ONGOING_EFFECT_SLOTS, enable_headless_status_effect_presentation,
    tick_status_effects,
};
use ow_core::ParityMode;
use ow_core::rand::{CrtStream, frand_f32};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::names::NameTable;
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;

// ---------------------------------------------------------------------------------------------------------------
// Synthetic First-Hour combat world harness (100% invented values)
// ---------------------------------------------------------------------------------------------------------------

fn decl(names: &mut NameTable, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(names.intern(name), kind)
}

fn decl_array(names: &mut NameTable, name: &str, kind: PropKind, dim: i32) -> PropertyDecl {
    PropertyDecl::new(names.intern(name), kind).with_array_dim(dim)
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

fn sfield(vm: &Vm, v: &Value, name: &str) -> Value {
    let s = v.as_struct().unwrap();
    let id = vm.space.names.find(name).unwrap();
    let (idx, _) = vm.space.classes.struct_layout(s.ty).unwrap().field(id).unwrap();
    s.fields[idx as usize].clone()
}

fn sfield_f32(vm: &Vm, v: &Value, name: &str) -> f32 {
    match sfield(vm, v, name) {
        Value::Float(f) => f,
        other => panic!("{name} expected Float, got {other:?}"),
    }
}

fn sfield_bool(vm: &Vm, v: &Value, name: &str) -> bool {
    match sfield(vm, v, name) {
        Value::Bool(b) => b,
        other => panic!("{name} expected Bool, got {other:?}"),
    }
}

fn sfield_tag_list(vm: &Vm, v: &Value, name: &str) -> [u8; 8] {
    let s = v.as_struct().unwrap();
    let id = vm.space.names.find(name).unwrap();
    let (first, _) = vm.space.classes.struct_layout(s.ty).unwrap().field(id).unwrap();
    let mut out = [255u8; 8];
    for (k, slot) in out.iter_mut().enumerate() {
        *slot = match s.fields[first as usize + k] {
            Value::Byte(b) => b,
            ref other => panic!("{name}[{k}] expected Byte, got {other:?}"),
        };
    }
    out
}

fn init_const(init_ty: StructId, base: f32) -> Value {
    Value::structure(
        init_ty,
        vec![
            Value::Float(base),
            Value::Float(1.0),
            Value::Object(None),
            Value::Object(None),
        ],
    )
}

fn pool_ref_val(pool_ref_ty: StructId, manager: Option<ObjRef>, index: u8, guid: u8, data: Option<ObjRef>) -> Value {
    Value::structure(
        pool_ref_ty,
        vec![
            Value::Object(manager),
            Value::Byte(index),
            Value::Byte(guid),
            Value::Object(data),
        ],
    )
}

struct CombatHarness {
    vm: Vm,
    init_ty: StructId,
    pool_ref_ty: StructId,
    hit_info_ty: StructId,
    vec_ty: StructId,
    adjust_fn: FuncId,
    calc_radius_fn: FuncId,
    bullet_cls: ClassId,
    rocket_cls: ClassId,
    status_cls: ClassId,
    skill_mgr: ObjRef,
    pipeline: ObjRef,
    player_ctrl: ObjRef,
    ai_mind: ObjRef,
    victim: ObjRef,
    victim_ctrl: ObjRef,
    shield_mgr: ObjRef,
    shield_pool: ObjRef,
    body_class: ObjRef,
    head_region: ObjRef,
    chest_region: ObjRef,
    bare_region: ObjRef,
    impact_a: ObjRef,
    impact_b: ObjRef,
}

impl CombatHarness {
    fn new(mode: ParityMode) -> Self {
        let mut vm = Vm::new(
            ObjectSpace::new(),
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            mode,
        );
        let obj = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
        let o = PropKind::Object { class: obj };
        let byte = PropKind::Byte { enum_: None };

        // Core structs
        let vec_props = vec![
            decl(&mut vm.space.names, "X", PropKind::Float),
            decl(&mut vm.space.names, "Y", PropKind::Float),
            decl(&mut vm.space.names, "Z", PropKind::Float),
        ];
        let vec_ty = vm.space.classes.define_struct("Core.Object.Vector", None, vec_props).unwrap();

        let init_props = vec![
            decl(&mut vm.space.names, "BaseValueConstant", PropKind::Float),
            decl(&mut vm.space.names, "BaseValueScaleConstant", PropKind::Float),
            decl(&mut vm.space.names, "BaseValueAttribute", o.clone()),
            decl(&mut vm.space.names, "InitializationDefinition", o.clone()),
        ];
        let init_ty = vm
            .space
            .classes
            .define_struct("Engine.AttributeInitializationDefinition.AttributeInitializationData", None, init_props)
            .unwrap();

        let pool_ref_props = vec![
            decl(&mut vm.space.names, "PoolManager", o.clone()),
            decl(&mut vm.space.names, "PoolIndexInManager", byte.clone()),
            decl(&mut vm.space.names, "PoolGUID", byte.clone()),
            decl(&mut vm.space.names, "Data", o.clone()),
        ];
        let pool_ref_ty = vm
            .space
            .classes
            .define_struct("Engine.ResourcePoolManager.ResourcePoolReference", None, pool_ref_props)
            .unwrap();

        let recent_props = vec![
            decl(&mut vm.space.names, "TotalDamage", PropKind::Float),
            decl(&mut vm.space.names, "HealthDamage", PropKind::Float),
            decl(&mut vm.space.names, "ShieldDamage", PropKind::Float),
        ];
        let recent_ty = vm
            .space
            .classes
            .define_struct("Engine.DamageTypeDefinition.RecentDamageTracker", None, recent_props)
            .unwrap();

        let hit_info_props = vec![
            decl(&mut vm.space.names, "BoneName", PropKind::Name),
            decl(&mut vm.space.names, "PhysMaterial", o.clone()),
        ];
        let hit_info_ty = vm
            .space
            .classes
            .define_struct("Engine.Actor.TraceHitInfo", None, hit_info_props)
            .unwrap();

        let impact_resp_props = vec![
            decl(&mut vm.space.names, "ImpactDefinition", o.clone()),
            decl(&mut vm.space.names, "DamageModifierPercent", PropKind::Float),
        ];
        let impact_resp_ty = vm
            .space
            .classes
            .define_struct("WillowGame.HitRegionImpactResponse", None, impact_resp_props)
            .unwrap();

        let level_row_props = vec![
            decl(&mut vm.space.names, "HigherLevelAttackerDmgScale", PropKind::Float),
            decl(&mut vm.space.names, "LowerLevelAttackerDmgScale", PropKind::Float),
        ];
        let level_row_ty = vm
            .space
            .classes
            .define_struct("WillowGame.GlobalsDefinition.LevelDiffDamageScale", None, level_row_props)
            .unwrap();

        let deferred_ty = vm
            .space
            .classes
            .define_struct("WillowGame.SkillEffectManager.DeferredSkillActivationData", None, vec![])
            .unwrap();

        let sum_props = vec![
            decl(&mut vm.space.names, "InitialDamage", PropKind::Float),
            decl(&mut vm.space.names, "PreviousHealth", PropKind::Float),
            decl(&mut vm.space.names, "bWasMaxHealth", PropKind::Bool),
            decl(&mut vm.space.names, "bWasInjured", PropKind::Bool),
            decl(&mut vm.space.names, "bWasCrit", PropKind::Bool),
            decl(&mut vm.space.names, "AIDamageScaleReduction", PropKind::Float),
            decl(&mut vm.space.names, "ExpLevelDifferenceReduction", PropKind::Float),
            decl(&mut vm.space.names, "DamageSourceReduction", PropKind::Float),
            decl(&mut vm.space.names, "InstigatorDamageTypeReduction", PropKind::Float),
            decl(&mut vm.space.names, "HitRegionReduction", PropKind::Float),
            decl(&mut vm.space.names, "ShieldReduction", PropKind::Float),
            decl(&mut vm.space.names, "DamageDealtToShields", PropKind::Float),
            decl(&mut vm.space.names, "IntrinsicArmorReduction", PropKind::Float),
            decl(&mut vm.space.names, "DamageSurfaceReduction", PropKind::Float),
            decl(&mut vm.space.names, "HitRegionCapReduction", PropKind::Float),
            decl(&mut vm.space.names, "ProtectionTimerReduction", PropKind::Float),
            decl(&mut vm.space.names, "ExtraDamageDealtDueToAmplify", PropKind::Float),
            decl(&mut vm.space.names, "DamageSeverityPercent", PropKind::Float),
            decl(&mut vm.space.names, "FinalDamage", PropKind::Float),
            decl(&mut vm.space.names, "HitRegion", o.clone()),
            decl_array(&mut vm.space.names, "DamageTakenSkillEventsTriggered", byte.clone(), 8),
            decl_array(&mut vm.space.names, "DamageDealtSkillEventsTriggered", byte.clone(), 8),
        ];
        let sum_ty = vm
            .space
            .classes
            .define_struct("Engine.DamagePipeline.DamageEventSummary", None, sum_props)
            .unwrap();

        // Classes
        let actor = vm
            .space
            .classes
            .define(
                "Engine.Actor",
                Some(obj),
                vec![
                    decl(&mut vm.space.names, "Role", byte.clone()),
                    decl(&mut vm.space.names, "bStatic", PropKind::Bool),
                    decl(&mut vm.space.names, "MostRecentDamageTaken", PropKind::Float),
                ],
            )
            .unwrap();

        let world_info_cls = vm
            .space
            .classes
            .define(
                "Engine.WorldInfo",
                Some(actor),
                vec![
                    decl(&mut vm.space.names, "TimeSeconds", PropKind::Float),
                    decl(&mut vm.space.names, "Game", o.clone()),
                ],
            )
            .unwrap();

        let skill_mgr_cls = vm
            .space
            .classes
            .define(
                "WillowGame.SkillEffectManager",
                Some(obj),
                vec![
                    decl(&mut vm.space.names, "ActiveSkills", PropKind::Array(Box::new(o.clone()))),
                    decl(
                        &mut vm.space.names,
                        "DeferredSkillActivationList",
                        PropKind::Array(Box::new(PropKind::Struct(deferred_ty))),
                    ),
                    decl(&mut vm.space.names, "bAllowSkillActivation", PropKind::Bool),
                ],
            )
            .unwrap();

        let game_info_cls = vm
            .space
            .classes
            .define(
                "WillowGame.WillowGameInfo",
                Some(actor),
                vec![
                    decl(&mut vm.space.names, "GlobalSkillManager", o.clone()),
                    decl(&mut vm.space.names, "GlobalCombatMusicManager", o.clone()),
                ],
            )
            .unwrap();

        let globals_def_cls = vm
            .space
            .classes
            .define(
                "WillowGame.GlobalsDefinition",
                Some(obj),
                vec![
                    decl(&mut vm.space.names, "GlobalAIDamageScale", PropKind::Struct(init_ty)),
                    decl(&mut vm.space.names, "GlobalAIWeaponDamageScale", PropKind::Struct(init_ty)),
                    decl(
                        &mut vm.space.names,
                        "PlayerDamageScaleByLevelDifference",
                        PropKind::Array(Box::new(PropKind::Struct(level_row_ty))),
                    ),
                    decl(
                        &mut vm.space.names,
                        "AIDamageScaleByLevelDifference",
                        PropKind::Array(Box::new(PropKind::Struct(level_row_ty))),
                    ),
                    decl(&mut vm.space.names, "ProtectionTimerThreshold", PropKind::Float),
                    decl(&mut vm.space.names, "ProtectionTimerMaintainedMaxHealthPct", PropKind::Float),
                    decl(&mut vm.space.names, "ProtectionTimerDurationInSeconds", PropKind::Float),
                ],
            )
            .unwrap();

        let willow_globals_cls = vm
            .space
            .classes
            .define(
                "WillowGame.WillowGlobals",
                Some(obj),
                vec![decl(&mut vm.space.names, "TheGlobalsDefinition", o.clone())],
            )
            .unwrap();

        // ResourcePool & Manager
        let mut mgr_props = vec![decl(&mut vm.space.names, "NextPoolGUID", byte.clone())];
        mgr_props.push(decl_array(&mut vm.space.names, "ResourcePools", o.clone(), 16));
        let pool_mgr_cls = vm
            .space
            .classes
            .define("Engine.ResourcePoolManager", Some(actor), mgr_props)
            .unwrap();

        let pool_cls = vm
            .space
            .classes
            .define(
                "Engine.ResourcePool",
                Some(obj),
                vec![
                    decl(&mut vm.space.names, "PoolGUID", byte.clone()),
                    decl(&mut vm.space.names, "CurrentValue", PropKind::Float),
                    decl(&mut vm.space.names, "MaxValue", PropKind::Float),
                    decl(&mut vm.space.names, "MinValue", PropKind::Float),
                    decl(&mut vm.space.names, "PoolIdleDelayStartTime", PropKind::Float),
                    decl(&mut vm.space.names, "bIsAuthoritative", PropKind::Bool),
                    decl(&mut vm.space.names, "Definition", o.clone()),
                    decl(&mut vm.space.names, "bHasPoolBeenFullSinceLastBeingDepleted", PropKind::Bool),
                ],
            )
            .unwrap();

        // Physical material & hit regions
        let wpmp_cls = vm
            .space
            .classes
            .define(
                "WillowGame.WillowPhysicalMaterialProperty",
                Some(obj),
                vec![decl(&mut vm.space.names, "DamageSurfaceType", byte.clone())],
            )
            .unwrap();
        let _ = wpmp_cls;
        let phys_mat_cls = vm
            .space
            .classes
            .define(
                "Engine.PhysicalMaterial",
                Some(obj),
                vec![decl(&mut vm.space.names, "PhysicalMaterialProperty", o.clone())],
            )
            .unwrap();
        let _ = phys_mat_cls;

        let impact_def_cls = vm.space.classes.define("WillowGame.ImpactDefinition", Some(obj), vec![]).unwrap();

        let region_cls = vm
            .space
            .classes
            .define(
                "WillowGame.BodyHitRegionDefinition",
                Some(obj),
                vec![
                    decl(&mut vm.space.names, "RegionBoneNames", PropKind::Array(Box::new(PropKind::Name))),
                    decl(&mut vm.space.names, "bCriticalHit", PropKind::Bool),
                    decl(&mut vm.space.names, "bTrackDamage", PropKind::Bool),
                    decl(&mut vm.space.names, "DefaultDamageSurfaceType", byte.clone()),
                    decl(&mut vm.space.names, "PhysicalMaterial", o.clone()),
                    decl(&mut vm.space.names, "DefaultImpactResponse", PropKind::Struct(impact_resp_ty)),
                    decl(
                        &mut vm.space.names,
                        "ImpactResponses",
                        PropKind::Array(Box::new(PropKind::Struct(impact_resp_ty))),
                    ),
                ],
            )
            .unwrap();

        let body_cls = vm
            .space
            .classes
            .define(
                "WillowGame.BodyClassDefinition",
                Some(obj),
                vec![
                    decl(&mut vm.space.names, "HitRegionList", PropKind::Array(Box::new(o.clone()))),
                    decl(&mut vm.space.names, "DefaultHitRegion", o.clone()),
                    decl(&mut vm.space.names, "bVehicleBlockingActor", PropKind::Bool),
                    decl(&mut vm.space.names, "AnimationParentBody", o.clone()),
                    decl(&mut vm.space.names, "LostShieldAnim", o.clone()),
                    decl(&mut vm.space.names, "LostShieldDamageTriggers", PropKind::Array(Box::new(byte.clone()))),
                ],
            )
            .unwrap();

        // Damage types & sources
        let dmg_type_base = vm
            .space
            .classes
            .define(
                "Engine.DamageTypeDefinition",
                Some(obj),
                vec![
                    decl(&mut vm.space.names, "FleshDamageModifier", PropKind::Struct(init_ty)),
                    decl(&mut vm.space.names, "ArmorDamageModifier", PropKind::Struct(init_ty)),
                    decl(&mut vm.space.names, "ShieldDamageModifier", PropKind::Struct(init_ty)),
                    decl(&mut vm.space.names, "CharacterDamageTypeModifierAttribute", o.clone()),
                    decl(&mut vm.space.names, "MaxDamageRadius", PropKind::Float),
                    decl(&mut vm.space.names, "MinDamageRadius", PropKind::Float),
                    decl(&mut vm.space.names, "MinDamagePercent", PropKind::Float),
                ],
            )
            .unwrap();

        let willow_dt_cls = vm
            .space
            .classes
            .define(
                "WillowGame.WillowDamageTypeDefinition",
                Some(dmg_type_base),
                vec![
                    decl(&mut vm.space.names, "DamageType", byte.clone()),
                    decl(&mut vm.space.names, "bUseStatusEffectInstigatorModifiersForDamage", PropKind::Bool),
                ],
            )
            .unwrap();

        let dmg_src_base = vm.space.classes.define("Engine.DamageType", Some(obj), vec![]).unwrap();
        let willow_dmg_src = vm
            .space
            .classes
            .define("WillowGame.WillowDamageSource", Some(dmg_src_base), vec![])
            .unwrap();
        let bullet_cls = vm
            .space
            .classes
            .define("WillowGame.WillowDmgSource_Bullet", Some(willow_dmg_src), vec![])
            .unwrap();
        let _melee_cls = vm
            .space
            .classes
            .define("WillowGame.WillowDmgSource_Melee", Some(willow_dmg_src), vec![])
            .unwrap();
        let _grenade_cls = vm
            .space
            .classes
            .define("WillowGame.WillowDmgSource_Grenade", Some(willow_dmg_src), vec![])
            .unwrap();
        let rocket_cls = vm
            .space
            .classes
            .define("WillowGame.WillowDmgSource_Rocket", Some(willow_dmg_src), vec![])
            .unwrap();
        let status_cls = vm
            .space
            .classes
            .define("WillowGame.WillowDmgSource_StatusEffect", Some(willow_dmg_src), vec![])
            .unwrap();
        let _skill_cls = vm
            .space
            .classes
            .define("WillowGame.WillowDmgSource_Skill", Some(willow_dmg_src), vec![])
            .unwrap();

        // Controllers & Pawns
        let pri_cls = vm
            .space
            .classes
            .define(
                "WillowGame.WillowPlayerReplicationInfo",
                Some(actor),
                vec![decl(&mut vm.space.names, "ExpLevel", PropKind::Int)],
            )
            .unwrap();

        let ctrl_props = vec![
            decl(&mut vm.space.names, "bIsPlayer", PropKind::Bool),
            decl(&mut vm.space.names, "Pawn", o.clone()),
            decl(&mut vm.space.names, "PlayerReplicationInfo", o.clone()),
            decl(&mut vm.space.names, "ExpLevel", PropKind::Int),
            decl(&mut vm.space.names, "InstigatedBulletDamageModifier", PropKind::Float),
            decl(&mut vm.space.names, "InstigatedRocketDamageModifier", PropKind::Float),
            decl(&mut vm.space.names, "InstigatedStatusEffectDamageModifier", PropKind::Float),
            decl(&mut vm.space.names, "InstigatedIncindiaryDamageModifier", PropKind::Float),
            decl(&mut vm.space.names, "InstigatedShockDamageModifier", PropKind::Float),
            decl(&mut vm.space.names, "InstigatedCorrosiveDamageModifier", PropKind::Float),
            decl(&mut vm.space.names, "InstigatedExplosiveDamageModifier", PropKind::Float),
            decl(&mut vm.space.names, "InstigatedImpactDamageModifier", PropKind::Float),
            decl(&mut vm.space.names, "ReceivedBulletDamageModifier", PropKind::Float),
            decl(&mut vm.space.names, "ReceivedRocketDamageModifier", PropKind::Float),
            decl(&mut vm.space.names, "ReceivedStatusEffectDamageModifier", PropKind::Float),
            decl(&mut vm.space.names, "ReceivedAmplifyDamageModifier", PropKind::Float),
            decl(&mut vm.space.names, "CurrentInstantHitCriticalHitBonus", PropKind::Float),
            decl(&mut vm.space.names, "CurrentInstantHitCriticalHitBonusBaseValue", PropKind::Float),
            decl(&mut vm.space.names, "TargetMinHealthDamageBoostPercent", PropKind::Float),
            decl(&mut vm.space.names, "TargetOverMinHealthGunDamageMultiplier", PropKind::Float),
            decl(&mut vm.space.names, "PercentChanceInstigatedBulletDmgIgnoresShields", PropKind::Float),
            decl(&mut vm.space.names, "FirstShotInClipBonusModifier", PropKind::Float),
            decl(&mut vm.space.names, "LastShotInClipBonusModifier", PropKind::Float),
            decl(&mut vm.space.names, "MyWillowMind", o.clone()),
        ];
        let ctrl_cls = vm.space.classes.define("Engine.Controller", Some(actor), ctrl_props).unwrap();
        let wpc_cls = vm
            .space
            .classes
            .define("WillowGame.WillowPlayerController", Some(ctrl_cls), vec![])
            .unwrap();
        let mind_cls = vm
            .space
            .classes
            .define("WillowGame.WillowMind", Some(ctrl_cls), vec![])
            .unwrap();

        let _vehicle_cls = vm.space.classes.define("Engine.Vehicle", Some(actor), vec![]).unwrap();

        let pawn_props = vec![
            decl(&mut vm.space.names, "Controller", o.clone()),
            decl(&mut vm.space.names, "HealthPool", PropKind::Struct(pool_ref_ty)),
            decl(&mut vm.space.names, "HealthVar", PropKind::Float),
            decl(&mut vm.space.names, "HealthMaxVar", PropKind::Float),
            decl(&mut vm.space.names, "ShieldArmor", PropKind::Struct(pool_ref_ty)),
            decl(&mut vm.space.names, "ShieldVar", PropKind::Int),
            decl(&mut vm.space.names, "ShieldMaxVar", PropKind::Int),
            decl(&mut vm.space.names, "IntrinsicArmor", PropKind::Float),
            decl(&mut vm.space.names, "PlayerAvertDeathChance", PropKind::Float),
            decl(&mut vm.space.names, "BodyClass", o.clone()),
            decl(&mut vm.space.names, "MyHitRegionHelper", o.clone()),
            decl(&mut vm.space.names, "DefaultDamageSurfaceType", byte.clone()),
            decl(&mut vm.space.names, "ExpLevel", PropKind::Int),
            decl(&mut vm.space.names, "RecentDamage", PropKind::Struct(recent_ty)),
            decl(&mut vm.space.names, "bCloaked", byte.clone()),
            decl(&mut vm.space.names, "DrivenVehicle", o.clone()),
            decl(&mut vm.space.names, "FireResist", PropKind::Float),
            decl(&mut vm.space.names, "FireResistBaseValue", PropKind::Float),
            decl(&mut vm.space.names, "ShockResist", PropKind::Float),
            decl(&mut vm.space.names, "ShockResistBaseValue", PropKind::Float),
            decl(&mut vm.space.names, "CorrosiveResist", PropKind::Float),
            decl(&mut vm.space.names, "CorrosiveResistBaseValue", PropKind::Float),
        ];
        let pawn_cls = vm.space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();
        let wpawn_cls = vm
            .space
            .classes
            .define("WillowGame.WillowPawn", Some(pawn_cls), vec![])
            .unwrap();
        let _ai_pawn_cls = vm
            .space
            .classes
            .define("WillowGame.WillowAIPawn", Some(wpawn_cls), vec![decl(&mut vm.space.names, "SMComponent", o.clone())])
            .unwrap();
        let iprot_cls = vm
            .space
            .classes
            .define("WillowGame.IProtectionTimer", Some(wpawn_cls), vec![])
            .unwrap();
        let _wpp_cls = vm
            .space
            .classes
            .define(
                "WillowGame.WillowPlayerPawn",
                Some(iprot_cls),
                vec![
                    decl(&mut vm.space.names, "bIsProtectionTimerActive", PropKind::Bool),
                    decl(&mut vm.space.names, "MinimumHealthMaintainedByProtectionTimer", PropKind::Float),
                ],
            )
            .unwrap();

        // Pipeline class
        let pipe_props = vec![
            decl(&mut vm.space.names, "DamageTypeDef", o.clone()),
            decl(&mut vm.space.names, "ImpactDefinition", o.clone()),
            decl(&mut vm.space.names, "bCanHitFriendly", PropKind::Bool),
            decl(&mut vm.space.names, "DirectHitObject", o.clone()),
            decl(&mut vm.space.names, "DamageInstigatorWPC", o.clone()),
            decl(&mut vm.space.names, "ResistDamageReductionThreshold", PropKind::Float),
            decl(&mut vm.space.names, "BulletFromClipType", byte.clone()),
            decl(
                &mut vm.space.names,
                "TakingRadiusDamageOnHitRegions",
                PropKind::Array(Box::new(o.clone())),
            ),
            decl(&mut vm.space.names, "DamageSummary", PropKind::Struct(sum_ty)),
        ];
        let pipe_cls = vm
            .space
            .classes
            .define("WillowGame.WillowDamagePipeline", Some(obj), pipe_props)
            .unwrap();

        // Declare native functions on VM classes so hit::Pack binds them cleanly
        let mut adjust_decl = FunctionDecl::native(
            ow_core::ObjectPath::parse("WillowGame.WillowDamagePipeline.AdjustDamage").unwrap(),
            "WillowDamagePipeline.AdjustDamage",
        )
        .with_owner(pipe_cls);
        adjust_decl.params = vec![
            decl(&mut vm.space.names, "IncomingDamage", PropKind::Float),
            decl(&mut vm.space.names, "DamageSeverityPercent", PropKind::Float),
            decl(&mut vm.space.names, "DamagedActor", o.clone()),
            decl(&mut vm.space.names, "DamageInstigator", o.clone()),
            decl(&mut vm.space.names, "HitLocation", PropKind::Struct(vec_ty)),
            decl(&mut vm.space.names, "DamageSource", PropKind::Class { meta: dmg_src_base }),
            decl(&mut vm.space.names, "HitMomentum", PropKind::Struct(vec_ty)),
            decl(&mut vm.space.names, "HitInfo", PropKind::Struct(hit_info_ty)),
        ];
        adjust_decl.result = Some(decl(&mut vm.space.names, "ReturnValue", PropKind::Struct(sum_ty)));
        let adjust_fn = vm.declare_function(adjust_decl).unwrap();

        let mut calc_radius_decl = FunctionDecl::native(
            ow_core::ObjectPath::parse("WillowGame.WillowDamageTypeDefinition.CalcRadiusDamageScale").unwrap(),
            "WillowDamageTypeDefinition.CalcRadiusDamageScale",
        )
        .with_owner(willow_dt_cls);
        calc_radius_decl.params = vec![
            decl(&mut vm.space.names, "Dist", PropKind::Float),
            decl(&mut vm.space.names, "DamageRadius", PropKind::Float),
            decl(&mut vm.space.names, "bFullDamage", PropKind::Bool),
        ];
        calc_radius_decl.result = Some(decl(&mut vm.space.names, "ReturnValue", PropKind::Float));
        let calc_radius_fn = vm.declare_function(calc_radius_decl).unwrap();

        // Register combat pack + world services
        ow_vm::api::NativePack::register(&hit::Pack, &mut vm).unwrap();
        if mode == ParityMode::Off {
            ow_combat::recent_damage::enable_headless_recent_damage_hud_no_op(&mut vm).unwrap();
        }
        let q = ow_world::query::install(&mut vm).unwrap();
        let _ = vm.add_service(ow_world::timers::Timers::new()).unwrap();
        let actors = vm.add_service(Actors::new(actor)).unwrap();

        // Populate Globals, WorldInfo, GameInfo, SkillManager
        let globals_def = vm.space.alloc(globals_def_cls, "Globals", None, Origin::Runtime).unwrap();
        set(&mut vm, globals_def, "GlobalAIDamageScale", init_const(init_ty, 0.5));
        set(&mut vm, globals_def, "GlobalAIWeaponDamageScale", init_const(init_ty, 0.8));
        set(
            &mut vm,
            globals_def,
            "PlayerDamageScaleByLevelDifference",
            Value::array(vec![Value::structure(level_row_ty, vec![Value::Float(1.0), Value::Float(0.8)])]),
        );
        set(
            &mut vm,
            globals_def,
            "AIDamageScaleByLevelDifference",
            Value::array(vec![Value::structure(level_row_ty, vec![Value::Float(1.2), Value::Float(0.7)])]),
        );
        set(&mut vm, globals_def, "ProtectionTimerThreshold", Value::Float(0.5));
        set(&mut vm, globals_def, "ProtectionTimerMaintainedMaxHealthPct", Value::Float(0.1));
        set(&mut vm, globals_def, "ProtectionTimerDurationInSeconds", Value::Float(2.0));

        let wg = vm.space.alloc(willow_globals_cls, "WillowGlobals", None, Origin::Runtime).unwrap();
        set(&mut vm, wg, "TheGlobalsDefinition", Value::Object(Some(globals_def)));
        q.borrow_mut().set_globals(wg);
        hit::with_state(&vm, |s| s.set_globals(globals_def)).unwrap();

        let skill_mgr = vm.space.alloc(skill_mgr_cls, "SkillMgr", None, Origin::Runtime).unwrap();
        let game_info = vm.space.alloc(game_info_cls, "WillowGameInfo", None, Origin::Runtime).unwrap();
        set(&mut vm, game_info, "GlobalSkillManager", Value::Object(Some(skill_mgr)));

        let world_info = vm.space.alloc(world_info_cls, "WorldInfo", None, Origin::Runtime).unwrap();
        set(&mut vm, world_info, "TimeSeconds", Value::Float(10.0));
        set(&mut vm, world_info, "Game", Value::Object(Some(game_info)));
        actors.borrow_mut().place_world_info(world_info).unwrap();
        hit::with_state(&vm, |s| s.world = Some(world_info)).unwrap();

        // Populate ImpactDefinitions and BodyHitRegionDefinitions
        let impact_a = vm.space.alloc(impact_def_cls, "Impact_Piercing", None, Origin::Runtime).unwrap();
        let impact_b = vm.space.alloc(impact_def_cls, "Impact_Standard", None, Origin::Runtime).unwrap();

        let head_bone = vm.space.names.intern("Head");
        let chest_bone = vm.space.names.intern("Chest");
        let head_region = vm.space.alloc(region_cls, "HitRegion_Head", None, Origin::Runtime).unwrap();
        set(&mut vm, head_region, "RegionBoneNames", Value::array(vec![Value::Name(head_bone)]));
        set(&mut vm, head_region, "bCriticalHit", Value::Bool(true));
        set(&mut vm, head_region, "DefaultDamageSurfaceType", Value::Byte(1)); // Flesh
        set(
            &mut vm,
            head_region,
            "DefaultImpactResponse",
            Value::structure(impact_resp_ty, vec![Value::Object(None), Value::Float(1.0)]),
        );
        set(
            &mut vm,
            head_region,
            "ImpactResponses",
            Value::array(vec![Value::structure(
                impact_resp_ty,
                vec![Value::Object(Some(impact_a)), Value::Float(1.5)],
            )]),
        );

        let chest_region = vm.space.alloc(region_cls, "HitRegion_Chest", None, Origin::Runtime).unwrap();
        set(&mut vm, chest_region, "RegionBoneNames", Value::array(vec![Value::Name(chest_bone)]));
        set(&mut vm, chest_region, "bCriticalHit", Value::Bool(false));
        set(&mut vm, chest_region, "DefaultDamageSurfaceType", Value::Byte(2)); // Armor
        set(
            &mut vm,
            chest_region,
            "DefaultImpactResponse",
            Value::structure(impact_resp_ty, vec![Value::Object(None), Value::Float(0.8)]),
        );

        let bare_region = vm.space.alloc(region_cls, "HitRegion_Bare", None, Origin::Runtime).unwrap();
        set(&mut vm, bare_region, "DefaultDamageSurfaceType", Value::Byte(0)); // Unspecified
        set(
            &mut vm,
            bare_region,
            "DefaultImpactResponse",
            Value::structure(impact_resp_ty, vec![Value::Object(None), Value::Float(1.0)]),
        );

        let body_class = vm.space.alloc(body_cls, "BodyClass_Bandit", None, Origin::Runtime).unwrap();
        set(
            &mut vm,
            body_class,
            "HitRegionList",
            Value::array(vec![
                Value::Object(Some(head_region)),
                Value::Object(Some(chest_region)),
            ]),
        );
        set(&mut vm, body_class, "DefaultHitRegion", Value::Object(Some(chest_region)));

        // Controllers
        let player_pri = vm.space.alloc(pri_cls, "PlayerPRI", None, Origin::Runtime).unwrap();
        set(&mut vm, player_pri, "ExpLevel", Value::Int(5));

        let player_ctrl = vm.space.alloc(wpc_cls, "MayaWPC", None, Origin::Runtime).unwrap();
        set(&mut vm, player_ctrl, "bIsPlayer", Value::Bool(true));
        set(&mut vm, player_ctrl, "PlayerReplicationInfo", Value::Object(Some(player_pri)));
        set(&mut vm, player_ctrl, "ExpLevel", Value::Int(5));
        for f in [
            "InstigatedBulletDamageModifier",
            "InstigatedRocketDamageModifier",
            "InstigatedStatusEffectDamageModifier",
            "InstigatedIncindiaryDamageModifier",
            "InstigatedShockDamageModifier",
            "InstigatedCorrosiveDamageModifier",
            "InstigatedExplosiveDamageModifier",
            "InstigatedImpactDamageModifier",
            "TargetOverMinHealthGunDamageMultiplier",
            "FirstShotInClipBonusModifier",
            "LastShotInClipBonusModifier",
        ] {
            set(&mut vm, player_ctrl, f, Value::Float(1.0));
        }
        set(&mut vm, player_ctrl, "TargetMinHealthDamageBoostPercent", Value::Float(2.0));
        set(&mut vm, player_ctrl, "CurrentInstantHitCriticalHitBonus", Value::Float(2.0));
        set(&mut vm, player_ctrl, "CurrentInstantHitCriticalHitBonusBaseValue", Value::Float(2.0));

        let ai_mind = vm.space.alloc(mind_cls, "BanditMind", None, Origin::Runtime).unwrap();
        set(&mut vm, ai_mind, "bIsPlayer", Value::Bool(false));
        set(&mut vm, ai_mind, "ExpLevel", Value::Int(5));
        for f in [
            "InstigatedBulletDamageModifier",
            "InstigatedRocketDamageModifier",
            "InstigatedStatusEffectDamageModifier",
            "InstigatedIncindiaryDamageModifier",
            "InstigatedShockDamageModifier",
            "InstigatedCorrosiveDamageModifier",
            "InstigatedExplosiveDamageModifier",
            "InstigatedImpactDamageModifier",
            "ReceivedBulletDamageModifier",
            "ReceivedRocketDamageModifier",
            "ReceivedStatusEffectDamageModifier",
            "ReceivedAmplifyDamageModifier",
        ] {
            set(&mut vm, ai_mind, f, Value::Float(1.0));
        }

        let victim_ctrl = vm.space.alloc(mind_cls, "VictimMind", None, Origin::Runtime).unwrap();
        set(&mut vm, victim_ctrl, "bIsPlayer", Value::Bool(false));
        set(&mut vm, victim_ctrl, "ExpLevel", Value::Int(5));
        for f in [
            "ReceivedBulletDamageModifier",
            "ReceivedRocketDamageModifier",
            "ReceivedStatusEffectDamageModifier",
            "ReceivedAmplifyDamageModifier",
        ] {
            set(&mut vm, victim_ctrl, f, Value::Float(1.0));
        }

        // Victim pawn + Shield pool
        let shield_mgr = vm.space.alloc(pool_mgr_cls, "ShieldMgr", None, Origin::Runtime).unwrap();
        let shield_pool = vm.space.alloc(pool_cls, "ShieldPool", None, Origin::Runtime).unwrap();
        set(&mut vm, shield_pool, "PoolGUID", Value::Byte(7));
        set(&mut vm, shield_pool, "CurrentValue", Value::Float(0.0));
        set(&mut vm, shield_pool, "MaxValue", Value::Float(100.0));
        set(&mut vm, shield_pool, "MinValue", Value::Float(0.0));
        set(&mut vm, shield_pool, "bIsAuthoritative", Value::Bool(true));
        let p_slots = vm.space.prop(pool_mgr_cls, "ResourcePools").unwrap();
        vm.space
            .write(shield_mgr, PropAddr::element(p_slots, 0), Value::Object(Some(shield_pool)))
            .unwrap();

        let victim = vm.space.alloc(wpawn_cls, "VictimPawn", None, Origin::Runtime).unwrap();
        set(&mut vm, victim, "Controller", Value::Object(Some(victim_ctrl)));
        set(&mut vm, victim, "HealthVar", Value::Float(200.0));
        set(&mut vm, victim, "HealthMaxVar", Value::Float(200.0));
        set(&mut vm, victim, "ExpLevel", Value::Int(5));
        set(&mut vm, victim, "BodyClass", Value::Object(Some(body_class)));
        set(&mut vm, victim, "ShieldArmor", pool_ref_val(pool_ref_ty, None, 255, 255, None));
        set(&mut vm, victim, "FireResist", Value::Float(1.0));
        set(&mut vm, victim, "FireResistBaseValue", Value::Float(1.0));
        set(&mut vm, victim, "ShockResist", Value::Float(1.0));
        set(&mut vm, victim, "ShockResistBaseValue", Value::Float(1.0));
        set(&mut vm, victim, "CorrosiveResist", Value::Float(1.0));
        set(&mut vm, victim, "CorrosiveResistBaseValue", Value::Float(1.0));

        // Pipeline
        let pipeline = vm.space.alloc(pipe_cls, "Pipeline", None, Origin::Runtime).unwrap();
        set(&mut vm, pipeline, "ResistDamageReductionThreshold", Value::Float(0.8));

        Self {
            vm,
            init_ty,
            pool_ref_ty,
            hit_info_ty,
            vec_ty,
            adjust_fn,
            calc_radius_fn,
            bullet_cls,
            rocket_cls,
            status_cls,
            skill_mgr,
            pipeline,
            player_ctrl,
            ai_mind,
            victim,
            victim_ctrl,
            shield_mgr,
            shield_pool,
            body_class,
            head_region,
            chest_region,
            bare_region,
            impact_a,
            impact_b,
        }
    }

    fn make_damage_type(
        &mut self,
        name: &str,
        elem_byte: u8,
        flesh: f32,
        armor: f32,
        shield: f32,
        resist_attr_name: Option<&str>,
    ) -> ObjRef {
        let dt_cls = self.vm.space.classes.by_path("WillowGame.WillowDamageTypeDefinition").unwrap();
        let dt = self.vm.space.alloc(dt_cls, name, None, Origin::Runtime).unwrap();
        set(&mut self.vm, dt, "DamageType", Value::Byte(elem_byte));
        set(&mut self.vm, dt, "bUseStatusEffectInstigatorModifiersForDamage", Value::Bool(true));
        set(&mut self.vm, dt, "FleshDamageModifier", init_const(self.init_ty, flesh));
        set(&mut self.vm, dt, "ArmorDamageModifier", init_const(self.init_ty, armor));
        set(&mut self.vm, dt, "ShieldDamageModifier", init_const(self.init_ty, shield));
        set(&mut self.vm, dt, "MaxDamageRadius", Value::Float(0.2));
        set(&mut self.vm, dt, "MinDamageRadius", Value::Float(0.8));
        set(&mut self.vm, dt, "MinDamagePercent", Value::Float(0.2));
        if let Some(attr_name) = resist_attr_name {
            let obj_cls = self.vm.space.classes.by_path("Core.Object").unwrap();
            let attr = self
                .vm
                .space
                .alloc(obj_cls, attr_name, None, Origin::Runtime)
                .unwrap();
            set(&mut self.vm, dt, "CharacterDamageTypeModifierAttribute", Value::Object(Some(attr)));
        }
        dt
    }

    fn equip_shield(&mut self, current: f32, max: f32) {
        set(&mut self.vm, self.shield_pool, "CurrentValue", Value::Float(current));
        set(&mut self.vm, self.shield_pool, "MaxValue", Value::Float(max));
        set(
            &mut self.vm,
            self.victim,
            "ShieldArmor",
            pool_ref_val(self.pool_ref_ty, Some(self.shield_mgr), 0, 7, Some(self.shield_pool)),
        );
    }

    fn make_hit_info(&mut self, bone: Option<&str>, phys_mat: Option<ObjRef>) -> Value {
        let bn = match bone {
            Some(b) => self.vm.space.names.intern(b),
            None => self.vm.space.names.intern("None"),
        };
        Value::structure(self.hit_info_ty, vec![Value::Name(bn), Value::Object(phys_mat)])
    }

    fn zero_vec(&self) -> Value {
        Value::structure(self.vec_ty, vec![Value::Float(0.0), Value::Float(0.0), Value::Float(0.0)])
    }

    fn call_adjust(
        &mut self,
        incoming: f32,
        victim: ObjRef,
        instigator: Option<ObjRef>,
        source: ClassId,
        hit_info: Value,
    ) -> Result<Value, VmError> {
        let is_wpc = instigator == Some(self.player_ctrl);
        set(
            &mut self.vm,
            self.pipeline,
            "DamageInstigatorWPC",
            Value::Object(if is_wpc { instigator } else { None }),
        );
        let z = self.zero_vec();
        let res = self.vm.call(
            self.adjust_fn,
            Some(self.pipeline),
            vec![
                Value::Float(incoming),
                Value::Float(0.0),
                Value::Object(Some(victim)),
                Value::Object(instigator),
                z.clone(),
                Value::Class(Some(source)),
                z,
                hit_info,
            ],
        )?;
        Ok(res.ret)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 1. Gunfire hit/crit, per-impact-definition response, clip bonus & Slag/Amplify (ParityMode::Off)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn off_gunfire_hit_crit_impact_response_clip_bonus_and_amplify() {
    let mut h = CombatHarness::new(ParityMode::Off);
    let fire_dt = h.make_damage_type("DmgType_Fire", 1, 1.5, 0.75, 0.75, Some("FireResist"));
    set(&mut h.vm, h.pipeline, "DamageTypeDef", Value::Object(Some(fire_dt)));

    // 1. Matching ImpactDefinition (`impact_a` -> 1.5x) + Head Crit (2.0x) + FirstShotInClip (1.25x) + Slag (2.0x) + Fire vs Flesh (1.5x):
    //    100 * 2.0 (amplify) * 2.0 (crit) * 1.5 (impact_a response) * 1.25 (first shot) * 1.5 (flesh) = 1125.0
    set(&mut h.vm, h.pipeline, "ImpactDefinition", Value::Object(Some(h.impact_a)));
    set(&mut h.vm, h.pipeline, "BulletFromClipType", Value::Byte(1));
    set(&mut h.vm, h.player_ctrl, "FirstShotInClipBonusModifier", Value::Float(1.25));
    set(&mut h.vm, h.victim_ctrl, "ReceivedAmplifyDamageModifier", Value::Float(2.0));

    let hi = h.make_hit_info(Some("Head"), None);
    let summary = h
        .call_adjust(100.0, h.victim, Some(h.player_ctrl), h.bullet_cls, hi.clone())
        .unwrap();
    assert!(sfield_bool(&h.vm, &summary, "bWasCrit"));
    assert!((sfield_f32(&h.vm, &summary, "ExtraDamageDealtDueToAmplify") - 100.0).abs() < 1e-4);
    assert!((sfield_f32(&h.vm, &summary, "FinalDamage") - 1125.0).abs() < 1e-3);

    // 2. Non-matching ImpactDefinition (`impact_b`) falls back cleanly to DefaultImpactResponse (1.0x on head),
    //    plus LastShotInClip (`BulletFromClipType = 2`, 1.5x), without Slag:
    //    100 * 2.0 (crit) * 1.0 (default response) * 1.5 (last shot) * 1.5 (flesh) = 450.0
    set(&mut h.vm, h.pipeline, "ImpactDefinition", Value::Object(Some(h.impact_b)));
    set(&mut h.vm, h.pipeline, "BulletFromClipType", Value::Byte(2));
    set(&mut h.vm, h.player_ctrl, "LastShotInClipBonusModifier", Value::Float(1.5));
    set(&mut h.vm, h.victim_ctrl, "ReceivedAmplifyDamageModifier", Value::Float(1.0));

    let summary2 = h
        .call_adjust(100.0, h.victim, Some(h.player_ctrl), h.bullet_cls, hi.clone())
        .unwrap();
    assert!(sfield_bool(&h.vm, &summary2, "bWasCrit"));
    assert_eq!(sfield_f32(&h.vm, &summary2, "ExtraDamageDealtDueToAmplify"), 0.0);
    assert!((sfield_f32(&h.vm, &summary2, "FinalDamage") - 450.0).abs() < 1e-3);

    // 3. StatusEffect source hitting head region NEVER crits (`bWasCrit = false`):
    //    100 * 1.0 (no crit) * 1.0 (default response) * 1.5 (last shot skipped? No, BulletFromClipType=0) * 1.5 (flesh) = 150.0
    set(&mut h.vm, h.pipeline, "BulletFromClipType", Value::Byte(0));
    let summary3 = h
        .call_adjust(100.0, h.victim, Some(h.player_ctrl), h.status_cls, hi)
        .unwrap();
    assert!(!sfield_bool(&h.vm, &summary3, "bWasCrit"));
    assert!((sfield_f32(&h.vm, &summary3, "FinalDamage") - 150.0).abs() < 1e-3);
}

// ---------------------------------------------------------------------------------------------------------------
// 2. AI weapon scales (Stage 1: GlobalAIDamageScale * GlobalAIWeaponDamageScale) in ParityMode::Off
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn off_ai_weapon_scale_applies_to_ai_bullet_and_rocket_hits() {
    let mut h = CombatHarness::new(ParityMode::Off);
    let hi = h.make_hit_info(Some("Chest"), None);
    // Chest DefaultImpactResponse = 0.8. No DamageTypeDef.
    // AI bullet: 100 * 0.5 (GlobalAIDamageScale) * 0.8 (GlobalAIWeaponDamageScale) * 0.8 (chest) = 32.0
    let bullet_sum = h
        .call_adjust(100.0, h.victim, Some(h.ai_mind), h.bullet_cls, hi.clone())
        .unwrap();
    assert!((sfield_f32(&h.vm, &bullet_sum, "AIDamageScaleReduction") - 60.0).abs() < 1e-4);
    assert!((sfield_f32(&h.vm, &bullet_sum, "FinalDamage") - 32.0).abs() < 1e-4);

    // AI rocket: same 0.5 * 0.8 = 0.4 scale -> 32.0
    let rocket_sum = h
        .call_adjust(100.0, h.victim, Some(h.ai_mind), h.rocket_cls, hi)
        .unwrap();
    assert!((sfield_f32(&h.vm, &rocket_sum, "AIDamageScaleReduction") - 60.0).abs() < 1e-4);
    assert!((sfield_f32(&h.vm, &rocket_sum, "FinalDamage") - 32.0).abs() < 1e-4);
}

// ---------------------------------------------------------------------------------------------------------------
// 3. Shield absorption, overflow carry, shield break & elemental flesh/shield/armor + material surface resolution
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn off_shield_absorption_overflow_break_and_elemental_surface_multipliers() {
    let mut h = CombatHarness::new(ParityMode::Off);
    let shock_dt = h.make_damage_type("DmgType_Shock", 2, 1.0, 1.0, 2.0, Some("ShockResist"));
    let corrosive_dt = h.make_damage_type("DmgType_Corrosive", 4, 0.9, 1.5, 0.75, Some("CorrosiveResist"));

    // A. Partial shield absorption with Shock (2.0x vs shield):
    //    Shield = 100, incoming = 30 -> Chest region (0.8) -> 24 pre-shield -> effective shield = 48 -> shield 52, carry 0!
    h.equip_shield(100.0, 100.0);
    set(&mut h.vm, h.pipeline, "DamageTypeDef", Value::Object(Some(shock_dt)));
    let hi_chest = h.make_hit_info(Some("Chest"), None);
    let s1 = h
        .call_adjust(30.0, h.victim, Some(h.player_ctrl), h.bullet_cls, hi_chest.clone())
        .unwrap();
    assert!((sfield_f32(&h.vm, &s1, "DamageDealtToShields") - 48.0).abs() < 1e-4);
    assert!((sfield_f32(&h.vm, &s1, "FinalDamage") - 0.0).abs() < 1e-4);
    assert_eq!(get(&h.vm, h.shield_pool, "CurrentValue"), Value::Float(52.0));
    assert_eq!(get(&h.vm, h.skill_mgr, "bAllowSkillActivation"), Value::Bool(false));

    // B. Shield break & overflow carry with Shock (2.0x vs shield) + IntrinsicArmor (100 -> /2.0) + ShockResist (0.5):
    //    Remaining shield = 52. Incoming = 100 -> Chest (0.8) -> 80 pre-shield.
    //    effective = 80 * 2.0 (shield) * 0.5 (ShockResist) = 80 -> absorbed = 52, overflow = 28, carry = 28 / 2.0 = 14.0.
    //    IntrinsicArmor (100) -> 14 / 2 = 7.0. Surface (Armor, Shock=1.0) * ShockResist (0.5) -> FinalDamage = 3.5!
    //    Shield breaks to 0.0 -> OnShieldDepleted sets GlobalSkillManager.bAllowSkillActivation = true!
    set(&mut h.vm, h.victim, "IntrinsicArmor", Value::Float(100.0));
    set(&mut h.vm, h.victim, "ShockResist", Value::Float(0.5));
    let s2 = h
        .call_adjust(100.0, h.victim, Some(h.player_ctrl), h.bullet_cls, hi_chest)
        .unwrap();
    assert!((sfield_f32(&h.vm, &s2, "DamageDealtToShields") - 52.0).abs() < 1e-4);
    assert!((sfield_f32(&h.vm, &s2, "FinalDamage") - 3.5).abs() < 1e-4);
    assert_eq!(get(&h.vm, h.shield_pool, "CurrentValue"), Value::Float(0.0));
    assert_eq!(get(&h.vm, h.skill_mgr, "bAllowSkillActivation"), Value::Bool(true));

    // C. Physical-material surface override & Pawn default surface fallback with Corrosive (1.5x armor, 0.9x flesh):
    set(&mut h.vm, h.victim, "IntrinsicArmor", Value::Float(0.0));
    set(&mut h.vm, h.victim, "CorrosiveResist", Value::Float(1.0));
    set(&mut h.vm, h.pipeline, "DamageTypeDef", Value::Object(Some(corrosive_dt)));
    set(&mut h.vm, h.body_class, "DefaultHitRegion", Value::Object(Some(h.bare_region)));

    // HitInfo.PhysMaterial -> WillowPhysicalMaterialProperty(DamageSurfaceType = 2 Armor) resolves bare region!
    let pm_cls = h.vm.space.classes.by_path("Engine.PhysicalMaterial").unwrap();
    let wpmp_cls = h.vm.space.classes.by_path("WillowGame.WillowPhysicalMaterialProperty").unwrap();
    let armor_prop = h.vm.space.alloc(wpmp_cls, "ArmorProp", None, Origin::Runtime).unwrap();
    set(&mut h.vm, armor_prop, "DamageSurfaceType", Value::Byte(2));
    let armor_mat = h.vm.space.alloc(pm_cls, "ArmorMat", None, Origin::Runtime).unwrap();
    set(&mut h.vm, armor_mat, "PhysicalMaterialProperty", Value::Object(Some(armor_prop)));

    let hi_mat = h.make_hit_info(None, Some(armor_mat));
    let s3 = h
        .call_adjust(100.0, h.victim, Some(h.player_ctrl), h.bullet_cls, hi_mat)
        .unwrap();
    assert!((sfield_f32(&h.vm, &s3, "FinalDamage") - 150.0).abs() < 1e-4);

    // Without PhysMaterial, Victim.DefaultDamageSurfaceType = 1 (Flesh) resolves bare region (0.9x Corrosive)!
    set(&mut h.vm, h.victim, "DefaultDamageSurfaceType", Value::Byte(1));
    let hi_none = h.make_hit_info(None, None);
    let s4 = h
        .call_adjust(100.0, h.victim, Some(h.player_ctrl), h.bullet_cls, hi_none)
        .unwrap();
    assert!((sfield_f32(&h.vm, &s4, "FinalDamage") - 90.0).abs() < 1e-4);
}

// ---------------------------------------------------------------------------------------------------------------
// 4. Stage 14 Averted Death (fatal vs non-fatal + deterministic CRT RNG + tag 22 + skips stage 15)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn off_averted_death_triggers_on_fatal_hit_appends_tag22_and_skips_nonfatal() {
    let mut h = CombatHarness::new(ParityMode::Off);
    let wpp_cls = h.vm.space.classes.by_path("WillowGame.WillowPlayerPawn").unwrap();
    let player_pawn = h.vm.space.alloc(wpp_cls, "MayaPawn", None, Origin::Runtime).unwrap();
    set(&mut h.vm, player_pawn, "HealthVar", Value::Float(100.0));
    set(&mut h.vm, player_pawn, "HealthMaxVar", Value::Float(100.0));
    set(&mut h.vm, player_pawn, "ExpLevel", Value::Int(5));
    set(&mut h.vm, player_pawn, "ShieldArmor", pool_ref_val(h.pool_ref_ty, None, 255, 255, None));
    set(&mut h.vm, player_pawn, "PlayerAvertDeathChance", Value::Float(1.0));

    let hi = h.make_hit_info(None, None);

    // Non-fatal hit (AI bullet 100 * 0.5 * 0.8 = 40 < 100): averted death does NOT trigger!
    let non_fatal = h
        .call_adjust(100.0, player_pawn, Some(h.ai_mind), h.bullet_cls, hi.clone())
        .unwrap();
    assert!((sfield_f32(&h.vm, &non_fatal, "FinalDamage") - 40.0).abs() < 1e-4);
    assert_eq!(sfield_tag_list(&h.vm, &non_fatal, "DamageTakenSkillEventsTriggered")[0], 255);

    // Fatal hit (AI bullet 300 * 0.5 * 0.8 = 120 >= 100) with chance 1.0:
    // Damage becomes 0.0, tag 22 pushed to DamageTakenSkillEventsTriggered[0], protection timer stays inactive!
    let fatal = h
        .call_adjust(300.0, player_pawn, Some(h.ai_mind), h.bullet_cls, hi.clone())
        .unwrap();
    assert_eq!(sfield_f32(&h.vm, &fatal, "FinalDamage"), 0.0);
    let tags = sfield_tag_list(&h.vm, &fatal, "DamageTakenSkillEventsTriggered");
    assert_eq!(tags[0], AVERT_DEATH_SKILL_EVENT_TAG);
    assert_eq!(tags[1], 255);
    assert_eq!(get(&h.vm, player_pawn, "bIsProtectionTimerActive"), Value::Bool(false));

    // Probabilistic chance (0.5): matches seeded CrtStream::StatusEffect frand_f32!
    set(&mut h.vm, player_pawn, "PlayerAvertDeathChance", Value::Float(0.5));
    // Pre-disable protection timer trigger by setting health=10, max=10 (cutoff 5.0 > 1.0 still arms if missed,
    // so test against a regular non-protection WillowPawn for pure probabilistic averted-death verification).
    set(&mut h.vm, h.victim, "HealthVar", Value::Float(100.0));
    set(&mut h.vm, h.victim, "HealthMaxVar", Value::Float(100.0));
    set(&mut h.vm, h.victim, "PlayerAvertDeathChance", Value::Float(0.5));
    let mut peek = h.vm.rng.crt(CrtStream::StatusEffect).clone();
    let expected_trigger = frand_f32(&mut peek) <= 0.5;
    let draws_before = h.vm.rng.draws();
    let prob = h
        .call_adjust(400.0, h.victim, Some(h.ai_mind), h.bullet_cls, hi)
        .unwrap();
    assert_eq!(h.vm.rng.draws(), draws_before + 1);
    if expected_trigger {
        assert_eq!(sfield_f32(&h.vm, &prob, "FinalDamage"), 0.0);
        assert_eq!(
            sfield_tag_list(&h.vm, &prob, "DamageTakenSkillEventsTriggered")[0],
            AVERT_DEATH_SKILL_EVENT_TAG
        );
    } else {
        assert!(sfield_f32(&h.vm, &prob, "FinalDamage") > 0.0);
        assert_eq!(sfield_tag_list(&h.vm, &prob, "DamageTakenSkillEventsTriggered")[0], 255);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 5. Splash / radius damage falloff native + resolve_splash_damage + TakingRadiusDamageOnHitRegions multi-region split
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn off_splash_radius_falloff_native_and_multi_region_split() {
    let mut h = CombatHarness::new(ParityMode::Off);
    let expl_dt = h.make_damage_type("DmgType_Explosive", 3, 1.0, 1.0, 0.8, None);
    let fire_dt = h.make_damage_type("DmgType_Fire", 1, 1.5, 0.75, 0.75, Some("FireResist"));

    // 1. VM native WillowDamageTypeDefinition.CalcRadiusDamageScale in Off:
    let scale_at = |vm: &mut Vm, dist: f32, rad: f32, full: bool| -> f32 {
        match vm
            .call(
                h.calc_radius_fn,
                Some(expl_dt),
                vec![Value::Float(dist), Value::Float(rad), Value::Bool(full)],
            )
            .unwrap()
            .ret
        {
            Value::Float(f) => f,
            other => panic!("expected Float, got {other:?}"),
        }
    };
    assert!((scale_at(&mut h.vm, 0.0, 200.0, false) - 1.0).abs() < 1e-5);
    assert!((scale_at(&mut h.vm, 39.0, 200.0, false) - 1.0).abs() < 1e-5); // < 0.2 * 200
    assert!((scale_at(&mut h.vm, 100.0, 200.0, false) - 0.6).abs() < 1e-5); // midpoint 0.5 -> 0.2 + 0.8 * 0.5 = 0.6
    assert!((scale_at(&mut h.vm, 180.0, 200.0, false) - 0.2).abs() < 1e-5); // > 0.8 * 200
    assert_eq!(scale_at(&mut h.vm, 201.0, 200.0, false), 0.0); // outside blast
    assert!((scale_at(&mut h.vm, 199.0, 200.0, true) - 1.0).abs() < 1e-5); // full_damage flag

    // 2. resolve_splash_damage combines damage falloff + status falloff cleanly:
    let splash = resolve_splash_damage(&h.vm, Some(expl_dt), 100.0, 100.0, 200.0, 20.0, false, false).unwrap();
    assert!((splash.damage_scale - 0.6).abs() < 1e-5);
    assert!((splash.scaled_damage - 60.0).abs() < 1e-4);
    assert!((splash.status_chance_scale - 0.6).abs() < 1e-5); // 1 - (100 - 20)/200 = 0.6

    let no_status_falloff =
        resolve_splash_damage(&h.vm, Some(expl_dt), 100.0, 100.0, 200.0, 20.0, false, true).unwrap();
    assert_eq!(no_status_falloff.status_chance_scale, 1.0);

    // 3. Multi-region radius damage split (`TakingRadiusDamageOnHitRegions = [chest (Armor, 0.8), head (Flesh, 1.0, crit)]`):
    //    Incoming = 200.0 -> 100.0 per region. Shield = 60.0, Fire (0.75 shield, 0.75 armor, 1.5 flesh).
    //    Pass 1 (chest): 100 * 0.8 = 80 -> shield effective = 80 * 0.75 = 60 -> shield absorbs ALL 60 (breaks to 0!), carry = 0.
    //    Pass 2 (head):  100 * 2.0 (crit) * 1.0 = 200 -> shield is now 0 -> surface Flesh (1.5) = 300!
    //    Merged summary: InitialDamage = 200, DamageDealtToShields = 60, FinalDamage = 300, bWasCrit = true!
    h.equip_shield(60.0, 100.0);
    set(&mut h.vm, h.pipeline, "DamageTypeDef", Value::Object(Some(fire_dt)));
    set(
        &mut h.vm,
        h.pipeline,
        "TakingRadiusDamageOnHitRegions",
        Value::array(vec![
            Value::Object(Some(h.chest_region)),
            Value::Object(Some(h.head_region)),
        ]),
    );
    let hi = h.make_hit_info(None, None);
    let merged = h
        .call_adjust(200.0, h.victim, Some(h.player_ctrl), h.bullet_cls, hi)
        .unwrap();
    assert!((sfield_f32(&h.vm, &merged, "InitialDamage") - 200.0).abs() < 1e-3);
    assert!((sfield_f32(&h.vm, &merged, "DamageDealtToShields") - 60.0).abs() < 1e-3);
    assert!((sfield_f32(&h.vm, &merged, "FinalDamage") - 300.0).abs() < 1e-3);
    assert!(sfield_bool(&h.vm, &merged, "bWasCrit"));
    assert_eq!(get(&h.vm, h.shield_pool, "CurrentValue"), Value::Float(0.0));

    // Cumulative multi-region fatal check with AvertedDeath = 1.0:
    // Health = 100, two non-crit chest regions (0.8 * 0.75 = 0.6 each): incoming = 200 -> 60 + 60 = 120 >= 100.
    // Pass 1 deals 60 (remaining_health = 40); Pass 2 would deal 60 >= 40 -> triggers averted death (tag 22, pass 2 = 0)!
    set(&mut h.vm, h.victim, "HealthVar", Value::Float(100.0));
    set(&mut h.vm, h.victim, "HealthMaxVar", Value::Float(100.0));
    set(&mut h.vm, h.victim, "PlayerAvertDeathChance", Value::Float(1.0));
    set(
        &mut h.vm,
        h.pipeline,
        "TakingRadiusDamageOnHitRegions",
        Value::array(vec![
            Value::Object(Some(h.chest_region)),
            Value::Object(Some(h.chest_region)),
        ]),
    );
    let hi2 = h.make_hit_info(None, None);
    let merged_avert = h
        .call_adjust(200.0, h.victim, Some(h.player_ctrl), h.bullet_cls, hi2)
        .unwrap();
    assert!((sfield_f32(&h.vm, &merged_avert, "FinalDamage") - 60.0).abs() < 1e-3);
    assert_eq!(
        sfield_tag_list(&h.vm, &merged_avert, "DamageTakenSkillEventsTriggered")[0],
        AVERT_DEATH_SKILL_EVENT_TAG
    );
}

// ---------------------------------------------------------------------------------------------------------------
// 6. Status DoT ticks (0.33s cadence + final partial tick + non-negative AccumulatedTime + negative DPS guard)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn off_status_dot_ticks_and_negative_dps_guard() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::Export;
    use ow_package::testkit::script::ScriptToy;

    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!(
        "ow_combat_wave18_dot_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _guard = TempDir(dir.clone());

    let core_pkg = {
        let mut t = ScriptToy::new(&[]);
        t.class("Object", 0);
        t.build()
    };
    let willow_pkg = {
        let mut t = ScriptToy::new(&["Bool", "Object", "Float", "Struct"]);
        let c = t.p.add_import("Core", "Package", 0, "Core");
        let obj_imp = t.p.add_import("Core", "Class", c, "Object");
        let pipe = t.class("WillowDamagePipeline", obj_imp);
        for field in ["DamageTypeDef", "ImpactDefinition", "DirectHitObject"] {
            t.prop("Object", pipe, field, 0, obj_imp);
        }
        t.prop("Bool", pipe, "bCanHitFriendly", 0, 0);
        let mut s_exp = Export::new(t.import("ScriptStruct"), "DamageEventSummary", vec![0u8; 16]);
        s_exp.outer = pipe;
        let summary_ref = t.p.add_export_with(s_exp);
        t.prop("Float", summary_ref, "DamageDealtToShields", 0, 0);
        t.prop("Float", summary_ref, "FinalDamage", 0, 0);
        t.prop("Struct", pipe, "DamageSummary", 0, summary_ref);
        t.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Core.upk", core_pkg.as_slice()), ("WillowGame.upk", willow_pkg.as_slice())],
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
    let obj = vm.find_class("Core.Object").unwrap();
    let _pipe_cls = vm.find_class("WillowGame.WillowDamagePipeline").unwrap();
    let o = PropKind::Object { class: obj };
    let byte = PropKind::Byte { enum_: None };

    let sum_ty = vm
        .space
        .classes
        .struct_by_path("WillowGame.WillowDamagePipeline:DamageEventSummary")
        .or_else(|| {
            vm.space
                .classes
                .struct_by_path("WillowGame.WillowDamagePipeline.DamageEventSummary")
        })
        .unwrap();

    let ongoing_ty = vm
        .space
        .classes
        .define_struct(
            "WillowGame.StatusEffectsComponent.OngoingEffectInfo",
            None,
            vec![
                decl(&mut vm.space.names, "TotalDamageDealtToHealth", PropKind::Float),
                decl(&mut vm.space.names, "TotalDamageDealtToShields", PropKind::Float),
                decl(&mut vm.space.names, "Duration", PropKind::Float),
            ],
        )
        .unwrap();

    let ase_ty = vm
        .space
        .classes
        .define_struct(
            "WillowGame.StatusEffectsComponent.ActiveStatusEffect",
            None,
            vec![
                decl(&mut vm.space.names, "OwnerComponent", o.clone()),
                decl(&mut vm.space.names, "StatusEffectDefinition", o.clone()),
                decl(&mut vm.space.names, "HitRegion", o.clone()),
                decl(&mut vm.space.names, "Duration", PropKind::Float),
                decl(&mut vm.space.names, "TotalElapsedTime", PropKind::Float),
                decl(&mut vm.space.names, "AccumulatedTime", PropKind::Float),
                decl(&mut vm.space.names, "DamagePerSecond", PropKind::Float),
                decl(&mut vm.space.names, "EventInstigator", o.clone()),
                decl(&mut vm.space.names, "DamageCauser", o.clone()),
                decl(&mut vm.space.names, "DamageSource", PropKind::Class { meta: obj }),
                decl(&mut vm.space.names, "bIsInfiniteDuration", PropKind::Bool),
                decl(&mut vm.space.names, "SpreadTimeInterval", PropKind::Float),
                decl(&mut vm.space.names, "AccumulatedSpreadTime", PropKind::Float),
            ],
        )
        .unwrap();

    let actor_cls = vm.space.classes.define("Engine.Actor", Some(obj), vec![]).unwrap();
    let pawn_cls = vm
        .space
        .classes
        .define("Engine.Pawn", Some(actor_cls), vec![decl(&mut vm.space.names, "Controller", o.clone())])
        .unwrap();
    let dt_cls = vm
        .space
        .classes
        .define("WillowGame.WillowDamageTypeDefinition", Some(obj), vec![])
        .unwrap();
    let _src_cls = vm
        .space
        .classes
        .define("WillowGame.WillowDmgSource_StatusEffect", Some(obj), vec![])
        .unwrap();

    let def_cls = vm
        .space
        .classes
        .define(
            "WillowGame.StatusEffectDefinition",
            Some(obj),
            vec![
                decl(&mut vm.space.names, "StatusEffectType", byte.clone()),
                decl(&mut vm.space.names, "bDoesDamageOverTime", PropKind::Bool),
                decl(&mut vm.space.names, "bCanSpread", PropKind::Bool),
                decl(&mut vm.space.names, "DamageTypeDefinition", o.clone()),
                decl(&mut vm.space.names, "OnDurationEnd", PropKind::Array(Box::new(o.clone()))),
            ],
        )
        .unwrap();

    let comp_cls = vm
        .space
        .classes
        .define(
            "WillowGame.StatusEffectsComponent",
            Some(obj),
            vec![
                decl(&mut vm.space.names, "bEnabled", PropKind::Bool),
                decl(&mut vm.space.names, "bOwnerDied", PropKind::Bool),
                decl(&mut vm.space.names, "bStatusEffectsCleared", PropKind::Bool),
                decl(&mut vm.space.names, "bCanApplyStatusEffects", PropKind::Bool),
                decl(&mut vm.space.names, "bUpdateAudio", PropKind::Bool),
                decl(&mut vm.space.names, "Owner", o.clone()),
                decl(&mut vm.space.names, "LastPrimaryStatusEffect", o.clone()),
                decl(
                    &mut vm.space.names,
                    "ActiveStatusEffects",
                    PropKind::Array(Box::new(PropKind::Struct(ase_ty))),
                ),
                decl(
                    &mut vm.space.names,
                    "OngoingEffects",
                    PropKind::Array(Box::new(PropKind::Struct(ongoing_ty))),
                ),
            ],
        )
        .unwrap();

    // Native TakeDamage stub recording incoming DoT scaled by 1.5x (Incendiary vs Flesh) into pipeline.DamageSummary.
    let mut take_decl = FunctionDecl::native(
        ow_core::ObjectPath::parse("Engine.Pawn.TakeDamage").unwrap(),
        "Pawn.TakeDamage",
    )
    .with_owner(pawn_cls);
    take_decl.params = vec![
        decl(&mut vm.space.names, "Damage", PropKind::Float),
        decl(&mut vm.space.names, "InstigatedBy", o.clone()),
        decl(&mut vm.space.names, "Pipeline", o.clone()),
    ];
    let take_fn = vm.declare_function(take_decl).unwrap();

    let sum_ty_copy = sum_ty;
    vm.register_native_for(
        take_fn,
        Rc::new(move |c| {
            let dmg = match c.arg(0)? {
                Value::Float(f) => *f,
                _ => 0.0,
            };
            if let Value::Object(Some(pipe)) = c.arg(2)? {
                let final_dmg = dmg * 1.5; // Incendiary vs Flesh
                let mut sum_val = c
                    .vm
                    .space
                    .classes
                    .zero_value(&PropKind::Struct(sum_ty_copy));
                ow_combat::hit::access::set_field(c.vm, &mut sum_val, "DamageDealtToShields", Value::Float(0.0));
                ow_combat::hit::access::set_field(c.vm, &mut sum_val, "FinalDamage", Value::Float(final_dmg));
                set(c.vm, *pipe, "DamageSummary", sum_val);
            }
            Ok(Value::None)
        }),
    )
    .unwrap();
    vm.declare_method(pawn_cls, "TakeDamage", None, take_fn).unwrap();

    vm.add_service(CombatState::default()).unwrap();
    enable_headless_status_effect_presentation(&mut vm).unwrap();

    let owner = vm.space.alloc(pawn_cls, "BurningBandit", None, Origin::Runtime).unwrap();
    let fire_dot_dt = vm.space.alloc(dt_cls, "DmgType_Incendiary_Status", None, Origin::Runtime).unwrap();
    let fire_def = vm.space.alloc(def_cls, "Status_Incendiary", None, Origin::Runtime).unwrap();
    set(&mut vm, fire_def, "StatusEffectType", Value::Byte(1)); // Ignite
    set(&mut vm, fire_def, "bDoesDamageOverTime", Value::Bool(true));
    set(&mut vm, fire_def, "DamageTypeDefinition", Value::Object(Some(fire_dot_dt)));

    let comp = vm.space.alloc(comp_cls, "StatusComp", None, Origin::Runtime).unwrap();
    set(&mut vm, comp, "bEnabled", Value::Bool(true));
    set(&mut vm, comp, "bCanApplyStatusEffects", Value::Bool(true));
    set(&mut vm, comp, "Owner", Value::Object(Some(owner)));
    let zero_ongoing = vec![
        Value::structure(ongoing_ty, vec![Value::Float(0.0), Value::Float(0.0), Value::Float(0.0)]);
        ONGOING_EFFECT_SLOTS
    ];
    set(&mut vm, comp, "OngoingEffects", Value::array(zero_ongoing));

    let make_entry = |dps: f32, dur: f32| {
        Value::structure(
            ase_ty,
            vec![
                Value::Object(Some(comp)),
                Value::Object(Some(fire_def)),
                Value::Object(None),
                Value::Float(dur),
                Value::Float(0.0),
                Value::Float(0.0),
                Value::Float(dps),
                Value::Object(None),
                Value::Object(None),
                Value::Class(None),
                Value::Bool(false),
                Value::Float(0.0),
                Value::Float(0.0),
            ],
        )
    };

    // 1. Negative DPS is cleanly refused write-free with VmError::Script:
    set(&mut vm, comp, "ActiveStatusEffects", Value::array(vec![make_entry(-25.0, 1.0)]));
    let writes_before = vm.space.heap.committed_writes();
    assert!(matches!(tick_status_effects(&mut vm, comp, 0.2), Err(VmError::Script { .. })));
    assert_eq!(vm.space.heap.committed_writes(), writes_before);

    // 2. Valid Ignite DoT (100 DPS, duration 0.50 s):
    //    - Tick 1: dt = 0.20 (no tick yet; accum = 0.20)
    //    - Tick 2: dt = 0.20 (accum = 0.40 > 0.33 -> deals 0.40 * 100 * 1.5 = 60.0; accum = 0.07)
    //    - Tick 3: dt = 0.20 (clamped step_dt = 0.10, expired -> deals 0.17 * 100 * 1.5 = 25.5; removed!)
    set(&mut vm, comp, "ActiveStatusEffects", Value::array(vec![make_entry(100.0, 0.50)]));
    tick_status_effects(&mut vm, comp, 0.20).unwrap();
    tick_status_effects(&mut vm, comp, 0.20).unwrap();
    let act = match get(&vm, comp, "ActiveStatusEffects") {
        Value::Array(items) => items,
        other => panic!("expected array, got {other:?}"),
    };
    let acc_after_t2 = sfield_f32(&vm, &act[0], "AccumulatedTime");
    assert!((acc_after_t2 - (0.40 - DOT_TICK_INTERVAL)).abs() < 1e-4);
    assert!(acc_after_t2 >= 0.0);

    tick_status_effects(&mut vm, comp, 0.20).unwrap();
    let act_after_t3 = match get(&vm, comp, "ActiveStatusEffects") {
        Value::Array(items) => items,
        other => panic!("expected array, got {other:?}"),
    };
    assert!(act_after_t3.is_empty(), "expired Ignite entry removed cleanly");
    let ongoing = match get(&vm, comp, "OngoingEffects") {
        Value::Array(items) => items,
        other => panic!("expected array, got {other:?}"),
    };
    let total_health = sfield_f32(&vm, &ongoing[1], "TotalDamageDealtToHealth");
    assert!((total_health - 85.5).abs() < 1e-3, "60.0 + 25.5 = {total_health}");
}

// ---------------------------------------------------------------------------------------------------------------
// 7. Numeric guards: NaN, +/-Inf, negative damage, negative multipliers, div-by-zero, oversized radius list
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn off_numeric_guards_reject_nan_inf_div_by_zero_and_clamp_negative_damage() {
    let mut h = CombatHarness::new(ParityMode::Off);
    let expl_dt = h.make_damage_type("DmgType_Expl", 3, 1.0, 1.0, 0.8, None);
    let hi = h.make_hit_info(Some("Chest"), None);

    // NaN / +/-Inf incoming damage refused write-free:
    set(&mut h.vm, h.pipeline, "DamageInstigatorWPC", Value::Object(Some(h.player_ctrl)));
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let before = h.vm.space.heap.committed_writes();
        let z = h.zero_vec();
        let res = h.vm.call(
            h.adjust_fn,
            Some(h.pipeline),
            vec![
                Value::Float(bad),
                Value::Float(0.0),
                Value::Object(Some(h.victim)),
                Value::Object(Some(h.player_ctrl)),
                z.clone(),
                Value::Class(Some(h.bullet_cls)),
                z,
                hi.clone(),
            ],
        );
        assert!(matches!(res, Err(VmError::Script { .. })));
        assert_eq!(h.vm.space.heap.committed_writes(), before);
    }

    // Negative non-healing incoming damage clamped to 0.0 (never heals shield or health!):
    h.equip_shield(50.0, 100.0);
    let neg_sum = h
        .call_adjust(-80.0, h.victim, Some(h.player_ctrl), h.bullet_cls, hi.clone())
        .unwrap();
    assert_eq!(sfield_f32(&h.vm, &neg_sum, "FinalDamage"), 0.0);
    assert_eq!(sfield_f32(&h.vm, &neg_sum, "DamageDealtToShields"), 0.0);
    assert_eq!(get(&h.vm, h.shield_pool, "CurrentValue"), Value::Float(50.0));

    // Direct plan_shield with negative damage also clamps cleanly to 0.0:
    let sp = plan_shield(
        &mut h.vm,
        Some(h.pipeline),
        h.victim,
        Some(h.player_ctrl),
        true,
        Some(h.bullet_cls),
        Some(expl_dt),
        -40.0,
    )
    .unwrap()
    .unwrap();
    assert_eq!((sp.absorbed, sp.carry, sp.new_value), (0.0, 0.0, 50.0));

    // Negative ShieldDamageModifier rejected cleanly:
    let bad_dt = h.make_damage_type("DmgType_NegShield", 3, 1.0, 1.0, -1.0, None);
    assert!(matches!(
        plan_shield(
            &mut h.vm,
            Some(h.pipeline),
            h.victim,
            Some(h.player_ctrl),
            true,
            Some(h.bullet_cls),
            Some(bad_dt),
            20.0,
        ),
        Err(VmError::Script { .. })
    ));

    // IntrinsicArmor div-by-zero (-100.0), negative denominator (-200.0), and NaN/Inf rejected write-free:
    set(&mut h.vm, h.victim, "ShieldArmor", pool_ref_val(h.pool_ref_ty, None, 255, 255, None));
    set(&mut h.vm, h.pipeline, "DamageInstigatorWPC", Value::Object(Some(h.player_ctrl)));
    for bad_armor in [-100.0f32, -200.0, f32::NAN, f32::INFINITY] {
        set(&mut h.vm, h.victim, "IntrinsicArmor", Value::Float(bad_armor));
        let before = h.vm.space.heap.committed_writes();
        let z = h.zero_vec();
        let res = h.vm.call(
            h.adjust_fn,
            Some(h.pipeline),
            vec![
                Value::Float(50.0),
                Value::Float(0.0),
                Value::Object(Some(h.victim)),
                Value::Object(Some(h.player_ctrl)),
                z.clone(),
                Value::Class(Some(h.bullet_cls)),
                z,
                hi.clone(),
            ],
        );
        assert!(matches!(res, Err(VmError::Script { .. })));
        assert_eq!(h.vm.space.heap.committed_writes(), before);
    }
    set(&mut h.vm, h.victim, "IntrinsicArmor", Value::Float(0.0));

    // Splash / CalcRadiusDamageScale guards (NaN/Inf/zero-radius/negative-radius/negative-distance/negative-cyl):
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(matches!(calc_radius_damage_scale(&h.vm, expl_dt, bad, 200.0, false), Err(VmError::Script { .. })));
        assert!(matches!(calc_radius_damage_scale(&h.vm, expl_dt, 50.0, bad, false), Err(VmError::Script { .. })));
    }
    assert_eq!(calc_radius_damage_scale(&h.vm, expl_dt, 10.0, 0.0, false).unwrap(), 0.0);
    assert_eq!(calc_radius_damage_scale(&h.vm, expl_dt, 10.0, -50.0, false).unwrap(), 0.0);
    assert_eq!(calc_radius_damage_scale(&h.vm, expl_dt, -25.0, 200.0, false).unwrap(), 1.0);
    let neg_base_splash =
        resolve_splash_damage(&h.vm, Some(expl_dt), -100.0, 50.0, 200.0, 0.0, false, false).unwrap();
    assert_eq!(neg_base_splash.scaled_damage, 0.0);
    assert!(matches!(
        resolve_splash_damage(&h.vm, Some(expl_dt), 100.0, 50.0, 200.0, -5.0, false, false),
        Err(VmError::Script { .. })
    ));

    // TakingRadiusDamageOnHitRegions over MAX_RADIUS_HIT_REGIONS rejected cleanly:
    let too_many = vec![Value::Object(Some(h.chest_region)); MAX_RADIUS_HIT_REGIONS + 1];
    set(&mut h.vm, h.pipeline, "TakingRadiusDamageOnHitRegions", Value::array(too_many));
    assert!(matches!(
        h.call_adjust(100.0, h.victim, Some(h.player_ctrl), h.bullet_cls, hi),
        Err(VmError::Script { .. })
    ));
}

// ---------------------------------------------------------------------------------------------------------------
// 8. Strict ParityMode::Reference invariants stay 100% untouched!
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn reference_mode_invariants_remain_strictly_untouched() {
    let mut h = CombatHarness::new(ParityMode::Reference);

    // 1. CalcRadiusDamageScale is NOT bound in ParityMode::Reference:
    assert!(!h.vm.is_bound(h.calc_radius_fn));
    for key in CALC_RADIUS_DAMAGE_SCALE_KEYS {
        if let Ok(id) = h.vm.find_function(key) {
            assert!(!h.vm.is_bound(id), "{key} must stay unbound in Reference");
        }
    }

    // 2. Stage 1 AI weapon scale keeps Reference note (does NOT apply GlobalAIWeaponDamageScale),
    //    Stage 14 averted death keeps Reference note (does NOT zero damage or push tag 22),
    //    Stage 10 shield pool keeps Reference note (does NOT drain shield),
    //    BulletFromClipType & TakingRadiusDamageOnHitRegions are ignored in Reference:
    h.equip_shield(100.0, 100.0);
    set(&mut h.vm, h.victim, "HealthVar", Value::Float(10.0));
    set(&mut h.vm, h.victim, "HealthMaxVar", Value::Float(100.0));
    set(&mut h.vm, h.victim, "PlayerAvertDeathChance", Value::Float(1.0));
    set(&mut h.vm, h.pipeline, "BulletFromClipType", Value::Byte(1));
    set(&mut h.vm, h.player_ctrl, "FirstShotInClipBonusModifier", Value::Float(5.0));
    set(
        &mut h.vm,
        h.pipeline,
        "TakingRadiusDamageOnHitRegions",
        Value::array(vec![
            Value::Object(Some(h.head_region)),
            Value::Object(Some(h.head_region)),
        ]),
    );
    let hi = h.make_hit_info(Some("Chest"), None);
    let summary = h
        .call_adjust(100.0, h.victim, Some(h.ai_mind), h.bullet_cls, hi)
        .unwrap();
    // Reference: 100 * 0.5 (GlobalAIDamageScale only, NO 0.8 GlobalAIWeaponDamageScale) * 0.8 (chest) = 40.0!
    assert!((sfield_f32(&h.vm, &summary, "FinalDamage") - 40.0).abs() < 1e-4);
    assert_eq!(get(&h.vm, h.shield_pool, "CurrentValue"), Value::Float(100.0), "Reference never drains shield");
    assert_eq!(
        sfield_tag_list(&h.vm, &summary, "DamageTakenSkillEventsTriggered")[0],
        0,
        "Reference never pushes tag 22"
    );
    let events = hit::with_state(&h.vm, |s| s.events.clone()).unwrap();
    assert!(events.iter().any(|e| e.contains("AI weapon scales of bullet and rocket damage are not implemented")));
    assert!(events.iter().any(|e| e.contains("shield stage for a victim with a shield pool is not implemented")));
    assert!(events.iter().any(|e| e.contains("averted death is not implemented")));
}
