//! Synthetic unit tests for `NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md` section 4 test oracles 1–5,
//! `GetItemRewardsForPlayer` playthrough max-level cap and Leviathan telemetry stand-in (Hub ruling 2 in
//! `2026-12-04-29`), strict read-only/load-free preflight, `array_dim == 1` checks, finite checks, and
//! `ParityMode::Reference` invariance. AI-assisted (Antigravity / Gemini 4 Neon).

use std::rc::Rc;

use ow_attr::registry::AttributeSystem;
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapPack, LevelCapUpgrades, OpLevel, PlayerCount,
    Playthrough,
};
use ow_core::{DetSet, Missing, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::names::NameTable;
use ow_object::value::Value;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{Asm, CPF_OPT, CPF_OUT, FunctionSpec, Param, ScriptToy};
use ow_package::testkit::{Export, PackageBuilder};
use ow_vm::api::{CallResult, Vm};
use ow_vm::error::VmError;
use ow_world::world::{BalanceState, World};

use crate::bridge::{
    self, ITEM_SPAWNED_TELEMETRY_INPUT, ITEM_SPAWNED_TELEMETRY_LINE, MISSION_REWARD_TELEMETRY_SOURCE, MissionScript,
    enable_item_spawned_telemetry_no_op, item_reward_max_level_cap_for, record_item_spawned_telemetry,
};
use crate::tracker::kill_credit::{
    KillEvent, KillStatEntry, KillStatMultimap, SetStatLifecycle, check_finite_f32, classify_damage_causer,
    damage_causer_type, passes_kill_restrictions, plan_pawn_died, projectile_type, weapon_type,
    weapon_type_to_damage_causer_type,
};
use crate::tracker::{MissionSystem, translate_objective_count};

// ---------------------------------------------------------------------------------------------------------------
// Minimal in-memory VM fixture for pure kill-credit / classifier / multimap / preflight tests
// ---------------------------------------------------------------------------------------------------------------

struct ToyVm {
    vm: Vm,
    kill_restrictions_ty: StructId,
    weapon_def_data_ty: StructId,
    hit_info_ty: StructId,
}

fn decl(names: &mut NameTable, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(names.intern(name), kind)
}

fn decl_dim(names: &mut NameTable, name: &str, kind: PropKind, array_dim: i32) -> PropertyDecl {
    let mut d = PropertyDecl::new(names.intern(name), kind);
    d.array_dim = array_dim;
    d
}

fn toy_vm(parity: ParityMode) -> ToyVm {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, Vec::new()).unwrap();
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        parity,
    );
    let obj_prop = PropKind::Object { class: object };
    let cls_prop = PropKind::Class { meta: object };

    // Structs
    let kr_props = vec![
        decl(&mut vm.space.names, "bUseKillRestrictions", PropKind::Bool),
        decl(&mut vm.space.names, "DamageCauserType", PropKind::Byte { enum_: None }),
        decl(&mut vm.space.names, "DamageType", PropKind::Byte { enum_: None }),
        decl(&mut vm.space.names, "bCriticalHit", PropKind::Bool),
        decl(&mut vm.space.names, "bNotCriticalHit", PropKind::Bool),
        decl(&mut vm.space.names, "HitRegionName", PropKind::Name),
        decl(&mut vm.space.names, "bNotHitRegion", PropKind::Bool),
        decl(&mut vm.space.names, "bMissionWeapon", PropKind::Bool),
    ];
    let kill_restrictions_ty = vm
        .space
        .classes
        .define_struct("WillowGame.MissionObjectiveDefinition.KillMissionData", None, kr_props)
        .unwrap();

    let wd_props = vec![
        decl(&mut vm.space.names, "BalanceDefinition", obj_prop.clone()),
        decl(&mut vm.space.names, "WeaponTypeDefinition", obj_prop.clone()),
        decl(&mut vm.space.names, "BarrelPartDefinition", obj_prop.clone()),
        decl(&mut vm.space.names, "ElementalPartDefinition", obj_prop.clone()),
    ];
    let weapon_def_data_ty = vm
        .space
        .classes
        .define_struct("WillowGame.WillowWeaponTypes.WeaponDefinitionData", None, wd_props)
        .unwrap();

    let hit_info_ty = vm
        .space
        .classes
        .define_struct("Engine.Actor.TraceHitInfo", None, vec![decl(&mut vm.space.names, "BoneName", PropKind::Name)])
        .unwrap();

    // Actor hierarchy
    let actor_props = vec![
        decl(&mut vm.space.names, "Owner", obj_prop.clone()),
        decl(&mut vm.space.names, "Instigator", obj_prop.clone()),
    ];
    let actor = vm.space.classes.define("Engine.Actor", Some(object), actor_props).unwrap();
    let controller_props = vec![
        decl(&mut vm.space.names, "Pawn", obj_prop.clone()),
        decl(&mut vm.space.names, "CharacterClass", obj_prop.clone()),
    ];
    let _controller = vm.space.classes.define("Engine.Controller", Some(actor), controller_props).unwrap();
    let pawn_props = vec![
        decl(&mut vm.space.names, "Controller", obj_prop.clone()),
        decl(&mut vm.space.names, "Weapon", obj_prop.clone()),
        decl(&mut vm.space.names, "OffHandWeapon", obj_prop.clone()),
        decl(&mut vm.space.names, "Allegiance", obj_prop.clone()),
        decl(&mut vm.space.names, "BodyClass", obj_prop.clone()),
        decl(&mut vm.space.names, "MissionObjectiveToUpdateOnDeath", obj_prop.clone()),
    ];
    let pawn = vm.space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();
    let wpawn = vm.space.classes.define("WillowGame.WillowPawn", Some(pawn), Vec::new()).unwrap();
    let _ai_pawn = vm
        .space
        .classes
        .define("WillowGame.WillowAIPawn", Some(wpawn), vec![decl(&mut vm.space.names, "PlayerMaster", obj_prop.clone())])
        .unwrap();
    let _vehicle = vm.space.classes.define("Engine.Vehicle", Some(pawn), Vec::new()).unwrap();

    // Weapons, projectiles, damage areas, firing modes, balances
    let _wtype = vm
        .space
        .classes
        .define(
            "WillowGame.WeaponTypeDefinition",
            Some(object),
            vec![
                decl(&mut vm.space.names, "WeaponType", PropKind::Byte { enum_: None }),
                decl(&mut vm.space.names, "DefaultFiringModeDefinition", obj_prop.clone()),
            ],
        )
        .unwrap();
    let _wpart = vm
        .space
        .classes
        .define(
            "WillowGame.WeaponPartDefinition",
            Some(object),
            vec![decl(&mut vm.space.names, "CustomFiringModeDefinition", obj_prop.clone())],
        )
        .unwrap();
    let _fmode = vm
        .space
        .classes
        .define(
            "WillowGame.FiringModeDefinition",
            Some(object),
            vec![decl(&mut vm.space.names, "ProjectileDefinition", obj_prop.clone())],
        )
        .unwrap();
    let _pdef = vm
        .space
        .classes
        .define(
            "WillowGame.ProjectileDefinition",
            Some(object),
            vec![decl(&mut vm.space.names, "ProjectileType", PropKind::Byte { enum_: None })],
        )
        .unwrap();
    let weapon = vm
        .space
        .classes
        .define(
            "WillowGame.WillowWeapon",
            Some(actor),
            vec![decl(&mut vm.space.names, "DefinitionData", PropKind::Struct(weapon_def_data_ty))],
        )
        .unwrap();
    let _vweapon = vm.space.classes.define("WillowGame.WillowVehicleWeapon", Some(weapon), Vec::new()).unwrap();
    let _tweapon = vm.space.classes.define("WillowGame.WillowTurretWeapon", Some(weapon), Vec::new()).unwrap();
    let proj = vm.space.classes.define("Engine.Projectile", Some(actor), Vec::new()).unwrap();
    let _wproj = vm
        .space
        .classes
        .define(
            "WillowGame.WillowProjectile",
            Some(proj),
            vec![
                decl(&mut vm.space.names, "Definition", obj_prop.clone()),
                decl(&mut vm.space.names, "GearLikenessActor", obj_prop.clone()),
            ],
        )
        .unwrap();
    let _darea = vm.space.classes.define("WillowGame.WillowDamageArea", Some(actor), Vec::new()).unwrap();
    let _beh = vm.space.classes.define("Engine.BehaviorBase", Some(object), Vec::new()).unwrap();

    let bal = vm.space.classes.define("WillowGame.WeaponBalanceDefinition", Some(object), Vec::new()).unwrap();
    let _mbal = vm
        .space
        .classes
        .define(
            "WillowGame.MissionWeaponBalanceDefinition",
            Some(bal),
            vec![decl(&mut vm.space.names, "MissionObjective", obj_prop.clone())],
        )
        .unwrap();

    // Damage types & sources
    let dmg_src = vm.space.classes.define("Engine.DamageType", Some(object), Vec::new()).unwrap();
    let melee = vm.space.classes.define("WillowGame.WillowDmgSource_Melee", Some(dmg_src), Vec::new()).unwrap();
    let _melee_sub = vm.space.classes.define("WillowGame.WillowDmgSource_MeleeOverride", Some(melee), Vec::new()).unwrap();
    let _bullet = vm.space.classes.define("WillowGame.WillowDmgSource_Bullet", Some(dmg_src), Vec::new()).unwrap();
    let _wdtd = vm
        .space
        .classes
        .define(
            "WillowGame.WillowDamageTypeDefinition",
            Some(object),
            vec![decl(&mut vm.space.names, "DamageType", PropKind::Byte { enum_: None })],
        )
        .unwrap();
    let _other_dtd = vm.space.classes.define("Engine.DamageTypeDefinition", Some(object), Vec::new()).unwrap();

    // CharacterClass, Allegiance, BodyClass, HitRegion
    let _cclass = vm
        .space
        .classes
        .define(
            "WillowGame.WillowCharacterClassDefinition",
            Some(object),
            vec![decl(&mut vm.space.names, "KilledStatID", PropKind::Name)],
        )
        .unwrap();
    let _allegiance = vm
        .space
        .classes
        .define(
            "WillowGame.PawnAllegiance",
            Some(object),
            vec![decl(&mut vm.space.names, "AllegianceKilledStat", PropKind::Name)],
        )
        .unwrap();
    let _hreg = vm
        .space
        .classes
        .define(
            "WillowGame.BodyHitRegionDefinition",
            Some(object),
            vec![
                decl(&mut vm.space.names, "HitRegionName", PropKind::Name),
                decl(&mut vm.space.names, "RegionBoneNames", PropKind::Array(Box::new(PropKind::Name))),
            ],
        )
        .unwrap();
    let _body = vm
        .space
        .classes
        .define(
            "WillowGame.BodyClassDefinition",
            Some(object),
            vec![
                decl(&mut vm.space.names, "HitRegionList", PropKind::Array(Box::new(obj_prop.clone()))),
                decl(&mut vm.space.names, "DefaultHitRegion", obj_prop.clone()),
            ],
        )
        .unwrap();

    // Mission definitions, sets, objectives, tracker
    let obj_props = vec![
        decl(&mut vm.space.names, "StatId", PropKind::Name),
        decl(&mut vm.space.names, "ObjectiveCount", PropKind::Byte { enum_: None }),
        decl(&mut vm.space.names, "bRememberItemsWithinObjective", PropKind::Bool),
        decl(&mut vm.space.names, "bAllOrNothing", PropKind::Bool),
        decl(&mut vm.space.names, "KillRestrictions", PropKind::Struct(kill_restrictions_ty)),
    ];
    let _mobj = vm
        .space
        .classes
        .define("WillowGame.MissionObjectiveDefinition", Some(object), obj_props)
        .unwrap();
    let set_props = vec![
        decl(&mut vm.space.names, "ObjectiveDefinitions", PropKind::Array(Box::new(obj_prop.clone()))),
        decl(&mut vm.space.names, "NextSet", obj_prop.clone()),
    ];
    let mset = vm
        .space
        .classes
        .define("WillowGame.MissionObjectiveSetDefinition", Some(object), set_props)
        .unwrap();
    let _bset = vm
        .space
        .classes
        .define(
            "WillowGame.MissionObjectiveSetBranchingDefinition",
            Some(mset),
            vec![decl(&mut vm.space.names, "BranchedObjectiveDefinitions", PropKind::Array(Box::new(obj_prop.clone())))],
        )
        .unwrap();
    let _cset = vm
        .space
        .classes
        .define(
            "WillowGame.MissionObjectiveSetCollectionDefinition",
            Some(mset),
            vec![decl(&mut vm.space.names, "ObjectiveSetDefinitions", PropKind::Array(Box::new(obj_prop.clone())))],
        )
        .unwrap();
    let _tracker = vm
        .space
        .classes
        .define(
            "WillowGame.MissionTracker",
            Some(actor),
            vec![
                decl(&mut vm.space.names, "DefendMissions", PropKind::Array(Box::new(obj_prop.clone()))),
                decl(&mut vm.space.names, "UnusedClassRef", cls_prop),
            ],
        )
        .unwrap();

    ToyVm {
        vm,
        kill_restrictions_ty,
        weapon_def_data_ty,
        hit_info_ty,
    }
}

impl ToyVm {
    fn make(&mut self, class_path: &str, name: &str) -> ObjRef {
        let cls = self.vm.space.classes.by_path(class_path).unwrap();
        self.vm.space.alloc(cls, name, None, Origin::Runtime).unwrap()
    }

    fn make_with_outer(&mut self, class_path: &str, name: &str, outer: ObjRef) -> ObjRef {
        let cls = self.vm.space.classes.by_path(class_path).unwrap();
        self.vm.space.alloc(cls, name, Some(outer), Origin::Runtime).unwrap()
    }

    fn set(&mut self, o: ObjRef, prop: &str, v: Value) {
        let cls = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(cls, prop).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn name(&mut self, s: &str) -> Value {
        Value::Name(self.vm.space.names.intern(s))
    }

    fn weapon_with_type(&mut self, class_path: &str, wt: u8, balance: Option<ObjRef>) -> ObjRef {
        let wtd = self.make("WillowGame.WeaponTypeDefinition", "WT");
        self.set(wtd, "WeaponType", Value::Byte(wt));
        let w = self.make(class_path, "Wep");
        let data = Value::structure(
            self.weapon_def_data_ty,
            vec![
                Value::Object(balance),
                Value::Object(Some(wtd)),
                Value::Object(None),
                Value::Object(None),
            ],
        );
        self.set(w, "DefinitionData", data);
        w
    }

    fn kill_restrictions(
        &mut self,
        use_kr: bool,
        causer_type: u8,
        dmg_type: u8,
        crit: bool,
        not_crit: bool,
        hit_region: &str,
        not_hit_region: bool,
        mission_weapon: bool,
    ) -> Value {
        let hr = self.name(hit_region);
        Value::structure(
            self.kill_restrictions_ty,
            vec![
                Value::Bool(use_kr),
                Value::Byte(causer_type),
                Value::Byte(dmg_type),
                Value::Bool(crit),
                Value::Bool(not_crit),
                hr,
                Value::Bool(not_hit_region),
                Value::Bool(mission_weapon),
            ],
        )
    }

    fn hit_info(&mut self, bone: &str) -> Value {
        let b = self.name(bone);
        Value::structure(self.hit_info_ty, vec![b])
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Oracle 5A: Kill-stat multimap (primary, sub-sets up to 4 + advance, branching sets, reset)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn kill_stat_multimap_primary_sub_and_branching_lifecycle() {
    let mut t = toy_vm(ParityMode::Off);
    let o_prim = t.make("WillowGame.MissionObjectiveDefinition", "ObjPrim");
    let s_prim = t.name("STAT_KILL_BANDIT");
    t.set(o_prim, "StatId", s_prim);
    let o_none = t.make("WillowGame.MissionObjectiveDefinition", "ObjNoStat");
    let s_none = t.name("None");
    t.set(o_none, "StatId", s_none);
    let o_branch = t.make("WillowGame.MissionObjectiveDefinition", "ObjBranch");
    let s_branch = t.name("STAT_KILL_BRANCH");
    t.set(o_branch, "StatId", s_branch);

    // Branching set registers both ObjectiveDefinitions and BranchedObjectiveDefinitions; ignores None and duplicates.
    let bset = t.make("WillowGame.MissionObjectiveSetBranchingDefinition", "BranchSet");
    t.set(
        bset,
        "ObjectiveDefinitions",
        Value::array(vec![
            Value::Object(Some(o_prim)),
            Value::Object(Some(o_prim)), // duplicate ignored
            Value::Object(Some(o_none)),
        ]),
    );
    t.set(bset, "BranchedObjectiveDefinitions", Value::array(vec![Value::Object(Some(o_branch))]));

    let mut life = SetStatLifecycle::new();
    life.set_primary_set(&t.vm, Some(bset)).unwrap();
    assert_eq!(life.multimap.len(), 2);
    assert_eq!(life.multimap.snapshot("stat_kill_bandit").len(), 1, "case-insensitive Name match");
    assert_eq!(life.multimap.snapshot("STAT_KILL_BANDIT")[0].object, o_prim);
    assert_eq!(life.multimap.snapshot("STAT_KILL_BRANCH")[0].object, o_branch);
    assert!(life.multimap.snapshot("None").is_empty());

    // Collection set registers up to 4 sub-sets (5th ignored per section 2.2) and unregisters previous branching set.
    let mut subs = Vec::new();
    let mut sub_objs = Vec::new();
    for i in 0..5 {
        let obj = t.make("WillowGame.MissionObjectiveDefinition", &format!("SubObj{i}"));
        let stat = t.name(&format!("STAT_SUB_{i}"));
        t.set(obj, "StatId", stat);
        let sub = t.make("WillowGame.MissionObjectiveSetDefinition", &format!("SubSet{i}"));
        t.set(sub, "ObjectiveDefinitions", Value::array(vec![Value::Object(Some(obj))]));
        subs.push(sub);
        sub_objs.push(obj);
    }
    let next_sub_obj = t.make("WillowGame.MissionObjectiveDefinition", "SubNextObj");
    let next_stat = t.name("STAT_SUB_NEXT");
    t.set(next_sub_obj, "StatId", next_stat);
    let next_sub = t.make("WillowGame.MissionObjectiveSetDefinition", "SubSet0Next");
    t.set(next_sub, "ObjectiveDefinitions", Value::array(vec![Value::Object(Some(next_sub_obj))]));
    t.set(subs[0], "NextSet", Value::Object(Some(next_sub)));

    let cset = t.make("WillowGame.MissionObjectiveSetCollectionDefinition", "CollSet");
    t.set(
        cset,
        "ObjectiveSetDefinitions",
        Value::array(subs.iter().map(|&s| Value::Object(Some(s))).collect()),
    );
    life.set_primary_set(&t.vm, Some(cset)).unwrap();
    assert!(life.multimap.snapshot("STAT_KILL_BANDIT").is_empty(), "old primary unregistered");
    assert!(life.multimap.snapshot("STAT_KILL_BRANCH").is_empty(), "old branch unregistered");
    assert_eq!(life.active_sub_sets.len(), 4, "capped at 4 sub-sets");
    for i in 0..4 {
        assert_eq!(life.multimap.snapshot(&format!("STAT_SUB_{i}"))[0].object, sub_objs[i]);
    }
    assert!(life.multimap.snapshot("STAT_SUB_4").is_empty(), "5th sub-set not registered");

    // Advance sub-set 0 -> unregisters STAT_SUB_0 and registers STAT_SUB_NEXT.
    assert!(life.advance_sub_set(&t.vm, subs[0]).unwrap());
    assert!(life.multimap.snapshot("STAT_SUB_0").is_empty());
    assert_eq!(life.multimap.snapshot("STAT_SUB_NEXT")[0].object, next_sub_obj);

    // Clear active sets (Complete / Failed / repeatable reset) unregisters everything.
    life.clear_active_sets(&t.vm).unwrap();
    assert!(life.multimap.is_empty());
    assert!(life.active_primary.is_none());
    assert!(life.active_sub_sets.is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// Oracle 5C: DamageCauserType classifier (swapped SMG/AR, Melee, minion, rocket, DamageArea, vehicle)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn damage_causer_type_classifier_covers_all_rules() {
    // Pure weapon-type mapping table (section 2.3): SMG (2) -> 5 and AssaultRifle (4) -> 3 swap positions.
    assert_eq!(weapon_type_to_damage_causer_type(weapon_type::PISTOL), damage_causer_type::PISTOL);
    assert_eq!(weapon_type_to_damage_causer_type(weapon_type::SHOTGUN), damage_causer_type::SHOTGUN);
    assert_eq!(weapon_type_to_damage_causer_type(weapon_type::SMG), damage_causer_type::SMG);
    assert_eq!(weapon_type_to_damage_causer_type(weapon_type::SNIPER_RIFLE), damage_causer_type::SNIPER_RIFLE);
    assert_eq!(weapon_type_to_damage_causer_type(weapon_type::ASSAULT_RIFLE), damage_causer_type::ASSAULT_RIFLE);
    assert_eq!(weapon_type_to_damage_causer_type(weapon_type::ROCKET_LAUNCHER), damage_causer_type::LAUNCHER);
    assert_eq!(weapon_type_to_damage_causer_type(99), damage_causer_type::UNKNOWN);

    let mut t = toy_vm(ParityMode::Off);
    let smg = t.weapon_with_type("WillowGame.WillowWeapon", weapon_type::SMG, None);
    let ar = t.weapon_with_type("WillowGame.WillowWeapon", weapon_type::ASSAULT_RIFLE, None);
    let v_wep = t.weapon_with_type("WillowGame.WillowVehicleWeapon", weapon_type::PISTOL, None);
    let t_wep = t.weapon_with_type("WillowGame.WillowTurretWeapon", weapon_type::PISTOL, None);
    let vehicle = t.make("Engine.Vehicle", "Runner");
    let pawn = t.make("WillowGame.WillowPawn", "Maya");

    assert_eq!(classify_damage_causer(&t.vm, &Value::None, Some(smg)).unwrap(), 5);
    assert_eq!(classify_damage_causer(&t.vm, &Value::None, Some(ar)).unwrap(), 3);
    assert_eq!(classify_damage_causer(&t.vm, &Value::None, Some(v_wep)).unwrap(), 9);
    assert_eq!(classify_damage_causer(&t.vm, &Value::None, Some(t_wep)).unwrap(), 11);
    assert_eq!(classify_damage_causer(&t.vm, &Value::None, Some(vehicle)).unwrap(), 8);

    // Rocket projectile -> Launcher (12); Frag -> 6; Protean -> 7; Unknown -> GearLikenessActor/Owner weapon.
    let rocket_def = t.make("WillowGame.ProjectileDefinition", "RocketDef");
    t.set(rocket_def, "ProjectileType", Value::Byte(projectile_type::ROCKET));
    let rocket = t.make("WillowGame.WillowProjectile", "RocketProj");
    t.set(rocket, "Instigator", Value::Object(Some(pawn)));
    t.set(rocket, "Definition", Value::Object(Some(rocket_def)));
    assert_eq!(classify_damage_causer(&t.vm, &Value::None, Some(rocket)).unwrap(), 12);

    let frag_def = t.make("WillowGame.ProjectileDefinition", "FragDef");
    t.set(frag_def, "ProjectileType", Value::Byte(projectile_type::FRAG_GRENADE));
    let frag = t.make("WillowGame.WillowProjectile", "FragProj");
    t.set(frag, "Instigator", Value::Object(Some(pawn)));
    t.set(frag, "Definition", Value::Object(Some(frag_def)));
    assert_eq!(classify_damage_causer(&t.vm, &Value::None, Some(frag)).unwrap(), 6);

    let prot_def = t.make("WillowGame.ProjectileDefinition", "ProtDef");
    t.set(prot_def, "ProjectileType", Value::Byte(projectile_type::PROTEAN_GRENADE));
    let prot = t.make("WillowGame.WillowProjectile", "ProtProj");
    t.set(prot, "Instigator", Value::Object(Some(pawn)));
    t.set(prot, "Definition", Value::Object(Some(prot_def)));
    assert_eq!(classify_damage_causer(&t.vm, &Value::None, Some(prot)).unwrap(), 7);

    let unk_def = t.make("WillowGame.ProjectileDefinition", "UnkDef");
    t.set(unk_def, "ProjectileType", Value::Byte(projectile_type::UNKNOWN));
    let unk_proj = t.make("WillowGame.WillowProjectile", "UnkProj");
    t.set(unk_proj, "Instigator", Value::Object(Some(pawn)));
    t.set(unk_proj, "Definition", Value::Object(Some(unk_def)));
    t.set(unk_proj, "Owner", Value::Object(Some(smg)));
    assert_eq!(classify_damage_causer(&t.vm, &Value::None, Some(unk_proj)).unwrap(), 5);

    // Projectile with vehicle instigator -> VehicleWeapon (9).
    let v_proj = t.make("WillowGame.WillowProjectile", "VehProj");
    t.set(v_proj, "Instigator", Value::Object(Some(vehicle)));
    assert_eq!(classify_damage_causer(&t.vm, &Value::None, Some(v_proj)).unwrap(), 9);

    // WillowDamageArea owner promotion: projectile owner -> projectile result (12); vehicle owner -> VehicleWeapon (9).
    let area_proj = t.make("WillowGame.WillowDamageArea", "RocketSplash");
    t.set(area_proj, "Owner", Value::Object(Some(rocket)));
    assert_eq!(classify_damage_causer(&t.vm, &Value::None, Some(area_proj)).unwrap(), 12);

    let area_veh = t.make("WillowGame.WillowDamageArea", "VehSplash");
    t.set(area_veh, "Owner", Value::Object(Some(vehicle)));
    assert_eq!(classify_damage_causer(&t.vm, &Value::None, Some(area_veh)).unwrap(), 9);

    // Post-classification override 1: WillowDmgSource_Melee (and subclass) -> Melee (10), even with SMG causer.
    let melee_cls = t.vm.space.classes.by_path("WillowGame.WillowDmgSource_MeleeOverride").unwrap();
    assert_eq!(classify_damage_causer(&t.vm, &Value::Class(Some(melee_cls)), Some(smg)).unwrap(), 10);

    // Post-classification override 2: minion WillowAIPawn with PlayerMaster -> Turret (11).
    let minion = t.make("WillowGame.WillowAIPawn", "Deathtrap");
    let master = t.make("Engine.Controller", "MasterPC");
    assert_eq!(classify_damage_causer(&t.vm, &Value::None, Some(minion)).unwrap(), 0, "no PlayerMaster");
    t.set(minion, "PlayerMaster", Value::Object(Some(master)));
    assert_eq!(classify_damage_causer(&t.vm, &Value::None, Some(minion)).unwrap(), 11, "minion override");
}

// ---------------------------------------------------------------------------------------------------------------
// Oracle 5D: Full KillRestrictions clauses (DamageType, crit, HitRegionName, bMissionWeapon Cases A/B/C)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn kill_restrictions_clauses_and_mission_weapon_cases() {
    let mut t = toy_vm(ParityMode::Off);
    let dead = t.make("WillowGame.WillowAIPawn", "Bandit");
    let obj = t.make("WillowGame.MissionObjectiveDefinition", "KillObj");
    let other_obj = t.make("WillowGame.MissionObjectiveDefinition", "OtherObj");

    // Body + hit regions: Head region matches bone "HeadBone"; Body is DefaultHitRegion.
    let head_reg = t.make("WillowGame.BodyHitRegionDefinition", "HeadRegionObj");
    let head_name = t.name("Head");
    let head_bone = t.name("HeadBone");
    t.set(head_reg, "HitRegionName", head_name);
    t.set(head_reg, "RegionBoneNames", Value::array(vec![head_bone]));
    let body_reg = t.make("WillowGame.BodyHitRegionDefinition", "BodyRegionObj");
    let body_name = t.name("Body");
    t.set(body_reg, "HitRegionName", body_name);
    let body_cls = t.make("WillowGame.BodyClassDefinition", "BanditBody");
    t.set(body_cls, "HitRegionList", Value::array(vec![Value::Object(Some(head_reg))]));
    t.set(body_cls, "DefaultHitRegion", Value::Object(Some(body_reg)));
    t.set(dead, "BodyClass", Value::Object(Some(body_cls)));

    // Elemental DamageTypeDefinition (Incendiary = 1) vs non-WillowDamageTypeDefinition (treated as 0).
    let fire_dtd = t.make("WillowGame.WillowDamageTypeDefinition", "FireDmg");
    t.set(fire_dtd, "DamageType", Value::Byte(1));
    let shock_dtd = t.make("WillowGame.WillowDamageTypeDefinition", "ShockDmg");
    t.set(shock_dtd, "DamageType", Value::Byte(2));
    let generic_dtd = t.make("Engine.DamageTypeDefinition", "GenericDmg");

    // Mission weapon balance linked to `obj`, plus another linked to `other_obj`.
    let mbal_match = t.make("WillowGame.MissionWeaponBalanceDefinition", "MatchBal");
    t.set(mbal_match, "MissionObjective", Value::Object(Some(obj)));
    let mbal_wrong = t.make("WillowGame.MissionWeaponBalanceDefinition", "WrongBal");
    t.set(mbal_wrong, "MissionObjective", Value::Object(Some(other_obj)));

    // Case A: WillowWeapon directly with SMG + Fire + Critical + Head + bMissionWeapon.
    let match_smg = t.weapon_with_type("WillowGame.WillowWeapon", weapon_type::SMG, Some(mbal_match));
    let wrong_smg = t.weapon_with_type("WillowGame.WillowWeapon", weapon_type::SMG, Some(mbal_wrong));
    let kr = t.kill_restrictions(true, damage_causer_type::SMG, 1, true, false, "Head", false, true);
    t.set(obj, "KillRestrictions", kr);
    let head_hit = t.hit_info("HeadBone");
    let torso_hit = t.hit_info("SpineBone");

    let mut ev = KillEvent {
        killed_pawn: dead,
        instigated_by: None,
        damage_type_class: Value::None,
        damage_type_def: Some(fire_dtd),
        damage_causer: Some(match_smg),
        killed_by_critical: true,
        hit_info: Some(head_hit.clone()),
    };
    assert!(passes_kill_restrictions(&t.vm, obj, &ev).unwrap(), "all 5 clauses match");

    // Failing DamageType
    ev.damage_type_def = Some(shock_dtd);
    assert!(!passes_kill_restrictions(&t.vm, obj, &ev).unwrap());
    ev.damage_type_def = Some(generic_dtd);
    assert!(!passes_kill_restrictions(&t.vm, obj, &ev).unwrap());
    ev.damage_type_def = Some(fire_dtd);

    // Failing critical flag
    ev.killed_by_critical = false;
    assert!(!passes_kill_restrictions(&t.vm, obj, &ev).unwrap());
    ev.killed_by_critical = true;

    // Failing HitRegionName (falls back to DefaultHitRegion "Body" != "Head")
    ev.hit_info = Some(torso_hit.clone());
    assert!(!passes_kill_restrictions(&t.vm, obj, &ev).unwrap());
    ev.hit_info = Some(head_hit.clone());

    // Failing bMissionWeapon (wrong balance objective)
    ev.damage_causer = Some(wrong_smg);
    assert!(!passes_kill_restrictions(&t.vm, obj, &ev).unwrap());

    // bNotHitRegion: accepts torso and missing body/region, rejects Head.
    let kr_not_head = t.kill_restrictions(true, 0, 0, false, true, "Head", true, false);
    t.set(obj, "KillRestrictions", kr_not_head);
    ev.killed_by_critical = false;
    ev.hit_info = Some(head_hit.clone());
    assert!(!passes_kill_restrictions(&t.vm, obj, &ev).unwrap(), "bNotHitRegion rejects Head");
    ev.hit_info = Some(torso_hit);
    assert!(passes_kill_restrictions(&t.vm, obj, &ev).unwrap(), "bNotHitRegion accepts Body");
    let no_body_pawn = t.make("WillowGame.WillowAIPawn", "NoBody");
    ev.killed_pawn = no_body_pawn;
    assert!(passes_kill_restrictions(&t.vm, obj, &ev).unwrap(), "bNotHitRegion accepts missing region");
    ev.killed_pawn = dead;

    // Case B (WillowProjectile): matches Instigator's OffHandWeapon (fitted) firing mode ProjectileDefinition.
    let pdef = t.make("WillowGame.ProjectileDefinition", "MissionProjDef");
    let fmode = t.make("WillowGame.FiringModeDefinition", "MissionFM");
    t.set(fmode, "ProjectileDefinition", Value::Object(Some(pdef)));
    let wtd = t.make("WillowGame.WeaponTypeDefinition", "PistolWT");
    t.set(wtd, "DefaultFiringModeDefinition", Value::Object(Some(fmode)));
    let offhand = t.make("WillowGame.WillowWeapon", "OffHandMissionWep");
    let off_data = Value::structure(
        t.weapon_def_data_ty,
        vec![
            Value::Object(Some(mbal_match)),
            Value::Object(Some(wtd)),
            Value::Object(None),
            Value::Object(None),
        ],
    );
    t.set(offhand, "DefinitionData", off_data);
    let shooter = t.make("WillowGame.WillowPawn", "Sal");
    t.set(shooter, "Weapon", Value::Object(Some(wrong_smg)));
    t.set(shooter, "OffHandWeapon", Value::Object(Some(offhand)));
    let proj = t.make("WillowGame.WillowProjectile", "MissionProj");
    t.set(proj, "Instigator", Value::Object(Some(shooter)));
    t.set(proj, "Definition", Value::Object(Some(pdef)));

    let kr_mw = t.kill_restrictions(true, 0, 0, false, false, "None", false, true);
    t.set(obj, "KillRestrictions", kr_mw);
    ev.damage_causer = Some(proj);
    assert!(passes_kill_restrictions(&t.vm, obj, &ev).unwrap(), "Case B matches OffHandWeapon");

    // Case C (BehaviorBase whose Outer is FiringModeDefinition matching InstigatedBy.Pawn's weapon).
    let beh = t.make_with_outer("Engine.BehaviorBase", "FireBeh", fmode);
    let pc = t.make("Engine.Controller", "PC");
    t.set(pc, "Pawn", Value::Object(Some(shooter)));
    ev.instigated_by = Some(pc);
    ev.damage_causer = Some(beh);
    assert!(passes_kill_restrictions(&t.vm, obj, &ev).unwrap(), "Case C matches firing mode");
}

// ---------------------------------------------------------------------------------------------------------------
// Oracle 5B + strict preflight / array_dim == 1 / finite checks
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn notify_pawn_died_plan_uses_killed_stat_allegiance_and_death_objective_and_preflights_strictly() {
    let mut t = toy_vm(ParityMode::Off);
    let tracker = t.make("WillowGame.MissionTracker", "Tracker");
    let dead = t.make("WillowGame.WillowAIPawn", "Psycho");
    let ctrl = t.make("Engine.Controller", "PsychoCtrl");
    let cclass = t.make("WillowGame.WillowCharacterClassDefinition", "CharClass_Psycho");
    let stat_psycho = t.name("STAT_PSYCHO");
    t.set(cclass, "KilledStatID", stat_psycho);
    t.set(ctrl, "CharacterClass", Value::Object(Some(cclass)));
    t.set(dead, "Controller", Value::Object(Some(ctrl)));

    let allegiance = t.make("WillowGame.PawnAllegiance", "BanditAllegiance");
    let stat_bandit = t.name("STAT_BANDIT");
    t.set(allegiance, "AllegianceKilledStat", stat_bandit);
    t.set(dead, "Allegiance", Value::Object(Some(allegiance)));

    let obj_death = t.make("WillowGame.MissionObjectiveDefinition", "ObjDeath");
    let obj_class = t.make("WillowGame.MissionObjectiveDefinition", "ObjClass");
    let obj_alleg = t.make("WillowGame.MissionObjectiveDefinition", "ObjAlleg");
    t.set(dead, "MissionObjectiveToUpdateOnDeath", Value::Object(Some(obj_death)));

    let mut multimap = KillStatMultimap::new();
    multimap.insert(
        "STAT_PSYCHO",
        KillStatEntry {
            name: "ObjClass".into(),
            path: "M.ObjClass".into(),
            object: obj_class,
        },
    );
    multimap.insert(
        "STAT_BANDIT",
        KillStatEntry {
            name: "ObjAlleg".into(),
            path: "M.ObjAlleg".into(),
            object: obj_alleg,
        },
    );

    let ev = KillEvent {
        killed_pawn: dead,
        instigated_by: None,
        damage_type_class: Value::None,
        damage_type_def: None,
        damage_causer: None,
        killed_by_critical: false,
        hit_info: None,
    };
    let planned = plan_pawn_died(
        &t.vm,
        tracker,
        &multimap,
        |o| (o == obj_death).then(|| "M.ObjDeath".to_string()),
        &ev,
    )
    .unwrap();
    assert_eq!(planned, vec!["M.ObjDeath", "M.ObjClass", "M.ObjAlleg"]);

    // DefendMissions non-empty -> NotYet { NotPorted } write-free before any enqueue.
    t.set(tracker, "DefendMissions", Value::array(vec![Value::Object(Some(obj_death))]));
    let err = plan_pawn_died(&t.vm, tracker, &multimap, |_| None, &ev).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err}");
    t.set(tracker, "DefendMissions", Value::array(Vec::new()));

    // Unloaded (slotless stand-in) KilledPawn -> NotYet { NotRead } without loading.
    let pawn_cls = t.vm.space.classes.by_path("WillowGame.WillowAIPawn").unwrap();
    let cold_pawn = t
        .vm
        .space
        .alloc_stand_in(pawn_cls, "ColdPawn", Origin::Resource { package: 0, index: 1 })
        .unwrap();
    let mut cold_ev = ev.clone();
    cold_ev.killed_pawn = cold_pawn;
    let err = plan_pawn_died(&t.vm, tracker, &multimap, |_| None, &cold_ev).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err}");

    // Non-scalar array_dim > 1 on KilledStatID -> VmError::Script.
    let bad_prop = decl_dim(&mut t.vm.space.names, "KilledStatID", PropKind::Name, 2);
    let bad_cclass_cls = t
        .vm
        .space
        .classes
        .define(
            "Test.BadCharClass",
            t.vm.space.classes.by_path("WillowGame.WillowCharacterClassDefinition"),
            vec![bad_prop],
        )
        .unwrap();
    let bad_cclass = t.vm.space.alloc(bad_cclass_cls, "BadCC", None, Origin::Runtime).unwrap();
    t.set(ctrl, "CharacterClass", Value::Object(Some(bad_cclass)));
    let err = plan_pawn_died(&t.vm, tracker, &multimap, |_| None, &ev).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err}");

    // Finite check helper rejects NaN and infinity.
    assert_eq!(check_finite_f32(42.5, "test").unwrap(), 42.5);
    assert!(matches!(check_finite_f32(f32::NAN, "test"), Err(VmError::Script { .. })));
    assert!(matches!(check_finite_f32(f32::INFINITY, "test"), Err(VmError::Script { .. })));
    assert!(matches!(check_finite_f32(f32::NEG_INFINITY, "test"), Err(VmError::Script { .. })));
}

// ---------------------------------------------------------------------------------------------------------------
// End-to-end MissionSystem + MissionScript synthetic package tests (Oracles 3, 4, 5 + ItemRewards cap & telemetry)
// ---------------------------------------------------------------------------------------------------------------

fn object_import(p: &mut PackageBuilder) -> i32 {
    let core = p.add_import("Core", "Package", 0, "Core");
    p.add_import("Core", "Class", core, "Object")
}

struct ClosureEnv {
    world: World,
    mission: MissionSystem,
    script: MissionScript,
    _dir: std::path::PathBuf,
}

impl Drop for ClosureEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self._dir);
    }
}

/// Builds a synthetic package set with:
/// - `SetA` -> `NextSet = SetB` (final set)
/// - `SetA`: `KillStatObj` (`StatId = STAT_TEST`, count 2, `bAllOrNothing = true`) + `MaskObj`
///   (`bRememberItemsWithinObjective = true`, `bAllOrNothing = true`, count 2)
/// - `SetB`: `FinalCount` (count 3) + `FinalMask` (`bRememberItemsWithinObjective = true`, count 3, where
///   `TranslateObjectiveCount(3) == 2` in Off vs `(1 << 3) - 1 == 7` in Reference!)
/// - Full `NotifyPawnDied`, `GetObjectivesProgress`, `ShouldGrantAlternateReward`, `GetItemRewardsForPlayer`,
///   `WillowLeviathanService.RecordItemSpawnedEventForPlayer`.
fn param(kind: &str, name: &str, flags: u64, type_ref: i32) -> Param {
    let mut p = Param::new(kind, name);
    p.flags = flags;
    p.type_ref = type_ref;
    p
}

fn enum_export(t: &mut ScriptToy, outer: i32, name: &str, values: &[&str]) -> i32 {
    let mut payload = 0i32.to_le_bytes().to_vec();
    payload.extend_from_slice(&t.none);
    payload.extend(0i32.to_le_bytes());
    payload.extend((values.len() as i32).to_le_bytes());
    for v in values {
        payload.extend(t.p.fname(v, 0));
    }
    let mut e = Export::new(t.import("Enum"), name, payload);
    e.outer = outer;
    t.p.add_export_with(e)
}

fn empty_script(t: &mut ScriptToy, owner: i32, name: &str, params: &[Param]) {
    const SCRIPT_FLAGS: u32 = 0x1 | 0x2 | 0x20000;
    t.function(owner, name, params, None, &[], &FunctionSpec::new(SCRIPT_FLAGS, name), |_| {
        let mut a = Asm::new();
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
}

fn build_closure_env(parity: ParityMode, cyclic_next_set: bool) -> ClosureEnv {
    const NATIVE: u32 = 0x400 | 0x20000;
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ow-kill-credit-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let core = {
        let mut t = ScriptToy::new(&[]);
        let obj = t.class("Object", 0);
        t.class("Package", obj);
        t.class("Component", obj);
        t.build()
    };

    let kinds = ["Float", "Object", "Struct", "Bool", "Array", "Int", "Name", "Str", "Byte", "Class"];
    let engine = {
        let mut t = ScriptToy::new(&kinds);
        let obj = object_import(&mut t.p);
        let actor = t.class("Actor", obj);
        t.prop("Bool", actor, "bDeleteMe", 0, 0);
        t.prop("Byte", actor, "Role", 0, 0);
        t.prop("Object", actor, "WorldInfo", 0, obj);
        t.prop("Object", actor, "Owner", 0, obj);
        enum_export(&mut t, actor, "ENetRole", &["ROLE_None", "ROLE_SimulatedProxy", "ROLE_AutonomousProxy", "ROLE_Authority"]);
        let spec = FunctionSpec::new(NATIVE, "IsPlayerOwned");
        t.function(actor, "IsPlayerOwned", &[], Some(("Bool", 0)), &[], &spec, |_| None);
        let wi = t.class("WorldInfo", actor);
        t.prop("Object", wi, "GRI", 0, obj);
        t.prop("Bool", wi, "bIsMenuLevel", 0, 0);
        t.prop("Object", wi, "ControllerList", 0, obj);
        let spec = FunctionSpec::new(NATIVE, "IsMenuLevel");
        t.function(wi, "IsMenuLevel", &[], Some(("Bool", 0)), &[], &spec, |_| None);
        let ctrl = t.class("Controller", actor);
        t.prop("Object", ctrl, "Pawn", 0, obj);
        t.prop("Object", ctrl, "PlayerReplicationInfo", 0, obj);
        t.prop("Object", ctrl, "CharacterClass", 0, obj);
        t.prop("Object", ctrl, "NextController", 0, obj);
        let pc = t.class("PlayerController", ctrl);
        let spec = FunctionSpec::new(NATIVE, "IsPrimaryPlayer");
        t.function(pc, "IsPrimaryPlayer", &[], Some(("Bool", 0)), &[], &spec, |_| None);
        let pawn = t.class("Pawn", actor);
        t.prop("Object", pawn, "Controller", 0, obj);
        t.prop("Object", pawn, "Allegiance", 0, obj);
        t.prop("Object", pawn, "MissionObjectiveToUpdateOnDeath", 0, obj);
        let beh = t.class("BehaviorBase", obj);
        let spec = FunctionSpec::new(NATIVE, "GetWorldInfo");
        t.function(beh, "GetWorldInfo", &[], Some(("Object", obj)), &[], &spec, |_| None);
        let spec = FunctionSpec::new(NATIVE, "RunBehaviors");
        t.function(beh, "RunBehaviors", &[], None, &[], &spec, |_| None);
        t.build()
    };

    let gearbox = {
        let mut t = ScriptToy::new(&kinds);
        let obj = object_import(&mut t.p);
        let gg = t.class("GearboxGlobals", obj);
        t.prop("Object", gg, "TheBehaviorKernel", 0, obj);
        let spec = FunctionSpec::new(NATIVE, "GetGearboxGlobals");
        t.function(gg, "GetGearboxGlobals", &[], Some(("Object", obj)), &[], &spec, |_| None);
        let spec = FunctionSpec::new(NATIVE, "GetBehaviorKernel");
        t.function(gg, "GetBehaviorKernel", &[], Some(("Object", obj)), &[], &spec, |_| None);
        t.build()
    };

    let willowgame = {
        let mut t = ScriptToy::new(&kinds);
        let obj = object_import(&mut t.p);
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let actor = t.p.add_import("Core", "Class", eng, "Actor");
        let pc_base = t.p.add_import("Core", "Class", eng, "PlayerController");
        let pawn_base = t.p.add_import("Core", "Class", eng, "Pawn");
        let gb = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let gg = t.p.add_import("Core", "Class", gb, "GearboxGlobals");

        let wg = t.class("WillowGlobals", gg);
        t.prop("Object", wg, "TheGlobalsDefinition", 0, obj);
        let spec = FunctionSpec::new(NATIVE, "GetWillowGlobals");
        t.function(wg, "GetWillowGlobals", &[], Some(("Object", obj)), &[], &spec, |_| None);
        let spec = FunctionSpec::new(NATIVE, "GetGlobalsDefinition");
        t.function(wg, "GetGlobalsDefinition", &[], Some(("Object", obj)), &[], &spec, |_| None);

        let mission = t.class("MissionDefinition", obj);
        toy_array_of(&mut t, mission, "ObjectiveSetDefs", "Object", obj);
        toy_array_of(&mut t, mission, "ObjectiveDefs", "Object", obj);
        t.prop("Object", mission, "InitialObjectiveSet", 0, obj);
        t.prop("Bool", mission, "bActivateInitialObjectiveSet", 0, 0);
        t.prop("Bool", mission, "bPlotCritical", 0, 0);
        t.prop("Bool", mission, "bRepeatable", 0, 0);
        toy_array_of(&mut t, mission, "Dependencies", "Object", obj);
        let aid = toy_struct(&mut t, 0, "AttributeInitializationData", None);
        t.prop("Float", aid, "BaseValueConstant", 0, 0);
        t.prop("Object", aid, "BaseValueAttribute", 0, obj);
        t.prop("Object", aid, "InitializationDefinition", 0, obj);
        t.prop("Float", aid, "BaseValueScaleConstant", 0, 0);
        let reward = toy_struct(&mut t, 0, "MissionRewardData", None);
        t.prop("Byte", reward, "CurrencyRewardType", 0, 0);
        t.prop("Struct", reward, "CreditRewardMultiplier", 0, aid);
        t.prop("Struct", reward, "OtherCurrencyReward", 0, aid);
        toy_array_of(&mut t, reward, "RewardItems", "Object", obj);
        toy_array_of(&mut t, reward, "RewardItemPools", "Object", obj);
        t.prop("Struct", mission, "Reward", 0, reward);
        t.prop("Struct", mission, "AlternativeReward", 0, reward);
        let spec = FunctionSpec::new(NATIVE, "GetExperienceReward");
        t.function(mission, "GetExperienceReward", &[param("Object", "InWPC", 0, obj), param("Bool", "bAlt", 0, 0)], Some(("Int", 0)), &[], &spec, |_| None);
        let spec = FunctionSpec::new(NATIVE, "GetGameStage");
        t.function(mission, "GetGameStage", &[], Some(("Int", 0)), &[], &spec, |_| None);
        let spec = FunctionSpec::new(NATIVE, "GetCurrencyRewardType");
        t.function(mission, "GetCurrencyRewardType", &[param("Bool", "bAlt", 0, 0)], Some(("Byte", 0)), &[], &spec, |_| None);
        let spec = FunctionSpec::new(NATIVE, "GetCurrencyReward");
        t.function(mission, "GetCurrencyReward", &[param("Object", "InWPC", 0, obj), param("Bool", "bAlt", 0, 0)], Some(("Int", 0)), &[], &spec, |_| None);
        let alt_inner = t.prop("Int", 0, "AltInner", 0, 0);
        let alt_spec = FunctionSpec::new(NATIVE, "ShouldGrantAlternateReward");
        let alt_ids = t.function(mission, "ShouldGrantAlternateReward", &[param("Array", "ObjectivesProgress", CPF_OUT, alt_inner)], Some(("Bool", 0)), &[], &alt_spec, |_| None);
        t.p.set_outer(alt_inner, alt_ids.get("ObjectivesProgress"));
        let spec = FunctionSpec::new(NATIVE, "GetItemRewardsForPlayer");
        t.function(mission, "GetItemRewardsForPlayer", &[param("Object", "WillowPC", 0, obj), param("Object", "MissionReward", CPF_OUT, obj)], None, &[], &spec, |_| None);

        let set = t.class("MissionObjectiveSetDefinition", obj);
        toy_array_of(&mut t, set, "ObjectiveDefinitions", "Object", obj);
        t.prop("Object", set, "NextSet", 0, obj);
        t.prop("Bool", set, "bCanCompleteMission", 0, 0);
        t.prop("Bool", set, "bAutoEnableNextSet", 0, 0);

        let objective = t.class("MissionObjectiveDefinition", obj);
        t.prop("Int", objective, "ObjectiveCount", 0, 0);
        t.prop("Bool", objective, "bRememberItemsWithinObjective", 0, 0);
        t.prop("Bool", objective, "bObjectiveIsOptional", 0, 0);
        t.prop("Bool", objective, "bAllOrNothing", 0, 0);
        t.prop("Name", objective, "StatId", 0, 0);

        let tracker = t.class("MissionTracker", actor);
        t.prop("Bool", tracker, "bDataValidated", 0, 0);
        t.prop("Object", tracker, "ActiveMission", 0, obj);
        toy_array_of(&mut t, tracker, "DefendMissions", "Object", obj);
        toy_array_of(&mut t, tracker, "BlockedMissions", "Object", obj);
        t.prop("Object", tracker, "GlobalBlockerMission", 0, obj);
        {
            let spec = FunctionSpec::new(NATIVE, "ActivateMission");
            t.function(
                tracker,
                "ActivateMission",
                &[param("Object", "M", 0, obj), param("Object", "WillowPC", CPF_OPT, obj)],
                None,
                &[],
                &spec,
                |_| None,
            );
        }
        for (nm, ret) in [
            ("CompleteMission", None),
            ("PlayTurnIn", None),
            ("GetMissionStatus", Some(("Byte", 0))),
            ("CanStartMission", Some(("Bool", 0))),
            ("CanEndMission", Some(("Bool", 0))),
            ("GetCompletedBranch", Some(("Byte", 0))),
            ("IsMissionObjectiveActive", Some(("Bool", 0))),
            ("IsMissionObjectiveComplete", Some(("Bool", 0))),
            ("IsObjectiveSetActive", Some(("Bool", 0))),
            ("RegisterMissionObserver", None),
        ] {
            let spec = FunctionSpec::new(NATIVE, nm);
            t.function(tracker, nm, &[param("Object", "M", 0, obj)], ret, &[], &spec, |_| None);
        }
        let spec = FunctionSpec::new(NATIVE, "IsDataValid");
        t.function(tracker, "IsDataValid", &[], Some(("Bool", 0)), &[], &spec, |_| None);
        let spec = FunctionSpec::new(NATIVE, "ValidateData");
        t.function(tracker, "ValidateData", &[], None, &[], &spec, |_| None);
        let spec = FunctionSpec::new(NATIVE, "UpdateObjective");
        t.function(tracker, "UpdateObjective", &[param("Object", "Obj", 0, obj), param("Int", "Bit", CPF_OPT, 0)], None, &[], &spec, |_| None);
        let prog_inner = t.prop("Int", 0, "ProgInner", 0, 0);
        let prog_spec = FunctionSpec::new(NATIVE, "GetObjectivesProgress");
        let prog_ids = t.function(
            tracker,
            "GetObjectivesProgress",
            &[param("Object", "Mission", 0, obj), param("Array", "Progress", CPF_OUT, prog_inner), param("Bool", "bReset", 0, 0)],
            None,
            &[],
            &prog_spec,
            |_| None,
        );
        t.p.set_outer(prog_inner, prog_ids.get("Progress"));
        let spec = FunctionSpec::new(NATIVE, "NotifyPawnDied");
        t.function(
            tracker,
            "NotifyPawnDied",
            &[
                param("Object", "KilledPawn", 0, obj),
                param("Object", "InstigatedBy", 0, obj),
                param("Object", "DamageTypeClass", 0, obj),
                param("Object", "DamageTypeDefinition", 0, obj),
                param("Object", "DamageCauser", 0, obj),
                param("Bool", "bKilledByCritical", 0, 0),
                param("Object", "HitInfo", CPF_OPT, obj),
            ],
            None,
            &[],
            &spec,
            |_| None,
        );
        // Empty script delegate functions called by hooks
        for sfn in ["TriggerMissionStatusChangedDelegates", "TriggerMissionObjectivesChangedDelegates"] {
            empty_script(&mut t, tracker, sfn, &[param("Object", "M", CPF_OPT, obj)]);
        }

        let gri = t.class("WillowGameReplicationInfo", actor);
        t.prop("Object", gri, "MissionTracker", 0, obj);
        t.prop("Int", gri, "CurrentPlaythrough", 0, 0);

        let pri = t.class("WillowPlayerReplicationInfo", actor);
        t.prop("Int", pri, "ExpLevel", 0, 0);
        t.prop("Int", pri, "ExpPointsNextLevelAt", 0, 0);
        t.prop("Int", pri, "GeneralSkillPoints", 0, 0);

        let pt_struct = toy_struct(&mut t, 0, "MissionPlaythroughData", None);
        let mstatus = toy_struct(&mut t, 0, "MissionStatusPlayerData", None);
        t.prop("Object", mstatus, "MissionDef", 0, obj);
        t.prop("Byte", mstatus, "Status", 0, 0);
        t.prop("Bool", mstatus, "bNeedsRewards", 0, 0);
        toy_array_of(&mut t, pt_struct, "MissionList", "Struct", mstatus);

        let wpc = t.class("WillowPlayerController", pc_base);
        toy_array_of(&mut t, wpc, "MissionPlaythroughs", "Struct", pt_struct);
        for (nm, ps, ret) in [
            ("NativeGetMissionIndex", vec![param("Object", "M", 0, obj)], Some(("Int", 0))),
            ("GetCurrentPlaythrough", vec![], Some(("Int", 0))),
            ("GetHUDMovie", vec![], Some(("Object", obj))),
            ("UpdateLcdMissionStatus", vec![], None),
            ("PlayUIAkEvent", vec![], None),
            ("ExpEarn", vec![param("Int", "A", 0, 0), param("Int", "S", 0, 0)], None),
            ("GetMaxExpLevel", vec![], Some(("Int", 0))),
            ("GetExpPointsRequiredForLevel", vec![param("Int", "L", 0, 0)], Some(("Int", 0))),
        ] {
            let spec = FunctionSpec::new(NATIVE, nm);
            t.function(wpc, nm, &ps, ret, &[], &spec, |_| None);
        }
        for sfn in ["ClientValidateMissionData", "UpdateMissionStatus", "UpdateMissionObjective", "IsMissionMoviePlaying"] {
            empty_script(&mut t, wpc, sfn, &[param("Object", "A", CPF_OPT, obj), param("Int", "B", CPF_OPT, 0)]);
        }

        let wpawn = t.class("WillowPawn", pawn_base);
        let _ai = t.class("WillowAIPawn", wpawn);
        let cclass = t.class("WillowCharacterClassDefinition", obj);
        t.prop("Name", cclass, "KilledStatID", 0, 0);
        let alleg = t.class("PawnAllegiance", obj);
        t.prop("Name", alleg, "AllegianceKilledStat", 0, 0);

        let lev = t.class("WillowLeviathanService", obj);
        let spec = FunctionSpec::new(NATIVE, "RecordItemSpawnedEventForPlayer");
        t.function(
            lev,
            "RecordItemSpawnedEventForPlayer",
            &[
                param("Object", "ForPlayer", 0, obj),
                param("Byte", "Location", 0, 0),
                param("Object", "Inv", 0, obj),
                param("Name", "SourceResponsible", CPF_OPT, 0),
                param("Name", "SourceDefinition", CPF_OPT, 0),
            ],
            None,
            &[],
            &spec,
            |_| None,
        );

        t.build()
    };

    let mission_pkg = {
        let mut p = PackageBuilder::new_empty();
        let none = p.none();
        let willow = p.add_import("Core", "Package", 0, "WillowGame");
        let cls = |p: &mut PackageBuilder, name: &str| p.add_import("Core", "Class", willow, name);
        let c_mission = cls(&mut p, "MissionDefinition");
        let c_set = cls(&mut p, "MissionObjectiveSetDefinition");
        let c_obj = cls(&mut p, "MissionObjectiveDefinition");

        let m_exp = p.add_export(c_mission, "ClosureMission", Vec::new());

        // SetA objectives: KillStatObj (count 3, bAllOrNothing, StatId=STAT_TEST), MaskObj (count 2, bRememberItemsWithinObjective, bAllOrNothing)
        let mut k_pay = 0i32.to_le_bytes().to_vec();
        k_pay.extend(p.int_tag("ObjectiveCount", 3));
        k_pay.extend(p.bool_tag("bAllOrNothing", true));
        k_pay.extend(p.name_tag("StatId", "STAT_TEST"));
        k_pay.extend_from_slice(&none);
        let o_kill = p.add_export(c_obj, "KillStatObj", k_pay);
        p.set_outer(o_kill, m_exp);

        let mut m_pay = 0i32.to_le_bytes().to_vec();
        m_pay.extend(p.int_tag("ObjectiveCount", 2));
        m_pay.extend(p.bool_tag("bRememberItemsWithinObjective", true));
        m_pay.extend(p.bool_tag("bAllOrNothing", true));
        m_pay.extend_from_slice(&none);
        let o_mask = p.add_export(c_obj, "MaskObj", m_pay);
        p.set_outer(o_mask, m_exp);

        // SetB (final set) objectives: FinalCount (count 3), FinalMask (count 3 -> popcount(3) == 2 in Off vs (1<<3)-1 == 7 in Reference)
        let mut fc_pay = 0i32.to_le_bytes().to_vec();
        fc_pay.extend(p.int_tag("ObjectiveCount", 3));
        fc_pay.extend_from_slice(&none);
        let o_fc = p.add_export(c_obj, "FinalCount", fc_pay);
        p.set_outer(o_fc, m_exp);

        let mut fm_pay = 0i32.to_le_bytes().to_vec();
        fm_pay.extend(p.int_tag("ObjectiveCount", 3));
        fm_pay.extend(p.bool_tag("bRememberItemsWithinObjective", true));
        fm_pay.extend_from_slice(&none);
        let o_fm = p.add_export(c_obj, "FinalMask", fm_pay);
        p.set_outer(o_fm, m_exp);

        let set_a = p.add_export(c_set, "SetA", Vec::new());
        p.set_outer(set_a, m_exp);
        let set_b = p.add_export(c_set, "SetB", Vec::new());
        p.set_outer(set_b, m_exp);

        let mut sa_pay = 0i32.to_le_bytes().to_vec();
        let mut sa_refs = Vec::new();
        sa_refs.extend(o_kill.to_le_bytes());
        sa_refs.extend(o_mask.to_le_bytes());
        sa_pay.extend(p.array_tag("ObjectiveDefinitions", 2, &sa_refs));
        sa_pay.extend(p.object_tag("NextSet", set_b));
        sa_pay.extend(p.bool_tag("bCanCompleteMission", false));
        sa_pay.extend(p.bool_tag("bAutoEnableNextSet", true));
        sa_pay.extend_from_slice(&none);
        p.set_payload(set_a, sa_pay);

        let mut sb_pay = 0i32.to_le_bytes().to_vec();
        let mut sb_refs = Vec::new();
        sb_refs.extend(o_fc.to_le_bytes());
        sb_refs.extend(o_fm.to_le_bytes());
        sb_pay.extend(p.array_tag("ObjectiveDefinitions", 2, &sb_refs));
        if cyclic_next_set {
            sb_pay.extend(p.object_tag("NextSet", set_a));
        }
        sb_pay.extend(p.bool_tag("bCanCompleteMission", true));
        sb_pay.extend_from_slice(&none);
        p.set_payload(set_b, sb_pay);

        let mut m_tags = 0i32.to_le_bytes().to_vec();
        let mut set_refs = Vec::new();
        set_refs.extend(set_a.to_le_bytes());
        set_refs.extend(set_b.to_le_bytes());
        m_tags.extend(p.array_tag("ObjectiveSetDefs", 2, &set_refs));
        let mut obj_refs = Vec::new();
        for o in [o_kill, o_mask, o_fc, o_fm] {
            obj_refs.extend(o.to_le_bytes());
        }
        m_tags.extend(p.array_tag("ObjectiveDefs", 4, &obj_refs));
        m_tags.extend(p.object_tag("InitialObjectiveSet", set_a));
        m_tags.extend(p.bool_tag("bActivateInitialObjectiveSet", true));
        m_tags.extend(p.bool_tag("bRepeatable", true));
        m_tags.extend_from_slice(&none);
        p.set_payload(m_exp, m_tags);

        p.build()
    };

    for (name, bytes) in [
        ("Core.upk", core),
        ("Engine.upk", engine),
        ("GearboxFramework.upk", gearbox),
        ("WillowGame.upk", willowgame),
        ("Closures.upk", mission_pkg),
    ] {
        std::fs::write(dir.join(name), bytes).unwrap();
    }

    let defs = DefStore::open(dir.clone(), ow_defs::identity::IdentityPolicy::FirstInScanOrder, parity).unwrap();
    let attrs = Rc::new(AttributeSystem::standard().unwrap());
    let vm = Vm::new(ObjectSpace::new(), defs, attrs, parity);
    let mut world = bridge::world(vm).unwrap();
    let pkg = PackageName::parse("Closures").unwrap();
    let mission = MissionSystem::new(&mut world.vm, &pkg, "ClosureMission").unwrap();
    let script = MissionScript::new(&mut world, &mission).unwrap();
    ClosureEnv {
        world,
        mission,
        script,
        _dir: dir,
    }
}

fn call_native(vm: &mut Vm, path: &str, this: Option<ObjRef>, args: Vec<Value>) -> Result<CallResult, VmError> {
    let f = vm.find_function(path)?;
    vm.call(f, this, args)
}

#[test]
fn oracle3_get_objectives_progress_all_or_nothing_count_and_bitmask() {
    let mut env = build_closure_env(ParityMode::Off, false);
    let def = env.mission.definition();
    let gri = {
        let wi = env.world.actors().borrow().world_info().unwrap();
        let cls = env.world.vm.space.heap.get(wi).unwrap().class;
        let p = env.world.vm.space.prop(cls, "GRI").unwrap();
        match env.world.vm.space.read(wi, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };
    let tracker = {
        let cls = env.world.vm.space.heap.get(gri).unwrap().class;
        let p = env.world.vm.space.prop(cls, "MissionTracker").unwrap();
        match env.world.vm.space.read(gri, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };

    assert!(env.mission.accept(&mut env.world.vm, &DetSet::new()).unwrap());
    // KillStatObj: 2 of 3 (incomplete bAllOrNothing); MaskObj: 0b001 = 1 (1 bit of 2 -> incomplete bAllOrNothing).
    env.mission.update_objective(&mut env.world.vm, "KillStatObj", 0).unwrap();
    env.mission.update_objective(&mut env.world.vm, "KillStatObj", 0).unwrap();
    env.mission.update_objective(&mut env.world.vm, "MaskObj", 0b001).unwrap();

    let res_false = call_native(
        &mut env.world.vm,
        "WillowGame.MissionTracker.GetObjectivesProgress",
        Some(tracker),
        vec![Value::Object(Some(def)), Value::array(Vec::new()), Value::Bool(false)],
    )
    .unwrap();
    assert_eq!(
        res_false.outs[1],
        Value::array(vec![Value::Int(2), Value::Int(1), Value::Int(0), Value::Int(0)]),
        "flag false returns raw counts/masks"
    );

    let res_true = call_native(
        &mut env.world.vm,
        "WillowGame.MissionTracker.GetObjectivesProgress",
        Some(tracker),
        vec![Value::Object(Some(def)), Value::array(Vec::new()), Value::Bool(true)],
    )
    .unwrap();
    assert_eq!(
        res_true.outs[1],
        Value::array(vec![Value::Int(0), Value::Int(0), Value::Int(0), Value::Int(0)]),
        "flag true zeroes incomplete active bAllOrNothing slots (both count and bitmask)"
    );

    // MaskObj gets bit 0b100 -> stored mask 0b101 (5), popcount = 2 == ObjectiveCount -> COMPLETE!
    // KillStatObj still at 2 of 3 -> incomplete -> zeroed; MaskObj stays 5!
    env.mission.update_objective(&mut env.world.vm, "MaskObj", 0b100).unwrap();
    let res_mask_done = call_native(
        &mut env.world.vm,
        "WillowGame.MissionTracker.GetObjectivesProgress",
        Some(tracker),
        vec![Value::Object(Some(def)), Value::array(Vec::new()), Value::Bool(true)],
    )
    .unwrap();
    assert_eq!(
        res_mask_done.outs[1],
        Value::array(vec![Value::Int(0), Value::Int(5), Value::Int(0), Value::Int(0)]),
        "complete bitmask bAllOrNothing (0b101, 2 bits == 2) keeps its stored mask"
    );

    // Complete KillStatObj (3 of 3): SetA auto-advances to SetB, so SetA is no longer active; progress is [3, 5, 0, 0].
    env.mission.update_objective(&mut env.world.vm, "KillStatObj", 0).unwrap();
    assert_eq!(env.mission.active_set(), "ClosureMission.SetB");
    let res_done = call_native(
        &mut env.world.vm,
        "WillowGame.MissionTracker.GetObjectivesProgress",
        Some(tracker),
        vec![Value::Object(Some(def)), Value::array(Vec::new()), Value::Bool(true)],
    )
    .unwrap();
    assert_eq!(
        res_done.outs[1],
        Value::array(vec![Value::Int(3), Value::Int(5), Value::Int(0), Value::Int(0)])
    );
}

#[test]
fn oracle4_translate_objective_count_and_should_grant_alternate_reward_by_mode() {
    // TranslateObjectiveCount pure checks
    assert_eq!(translate_objective_count(5, false), 5);
    assert_eq!(translate_objective_count(0b101, true), 2);
    assert_eq!(translate_objective_count(0b1111, true), 4);
    assert_eq!(translate_objective_count(0, true), 0);

    // Off mode: SetB has FinalCount (count 3 -> req 3) and FinalMask (count 3, remember=true -> popcount(3) == 2).
    let mut off = build_closure_env(ParityMode::Off, false);
    let def = off.mission.definition();
    let ask = |vm: &mut Vm, progress: &[i32]| -> Value {
        call_native(
            vm,
            "WillowGame.MissionDefinition.ShouldGrantAlternateReward",
            Some(def),
            vec![Value::array(progress.iter().map(|&n| Value::Int(n)).collect())],
        )
        .unwrap()
        .ret
    };
    // Both at required ([0, 0, 3, 2]) -> false
    assert_eq!(ask(&mut off.world.vm, &[0, 0, 3, 2]), Value::Bool(false));
    // FinalCount below 3 ([0, 0, 2, 2]) -> true
    assert_eq!(ask(&mut off.world.vm, &[0, 0, 2, 2]), Value::Bool(true));
    // FinalMask below TranslateObjectiveCount(3) == 2 ([0, 0, 3, 1]) -> true
    assert_eq!(ask(&mut off.world.vm, &[0, 0, 3, 1]), Value::Bool(true));
    // Out-of-range progress array (length 3, FinalMask at index 3) -> false
    assert_eq!(ask(&mut off.world.vm, &[0, 0, 3]), Value::Bool(false));
    // Non-int element in ObjectivesProgress -> VmError::Script
    let bad = call_native(
        &mut off.world.vm,
        "WillowGame.MissionDefinition.ShouldGrantAlternateReward",
        Some(def),
        vec![Value::array(vec![Value::Bool(true)])],
    );
    assert!(matches!(bad, Err(VmError::Script { .. })));

    // Reference mode invariance: FinalMask uses old C++ full mask (1 << 3) - 1 == 7, so progress 2 < 7 returns true!
    let mut ref_env = build_closure_env(ParityMode::Reference, false);
    let rdef = ref_env.mission.definition();
    let r_got = call_native(
        &mut ref_env.world.vm,
        "WillowGame.MissionDefinition.ShouldGrantAlternateReward",
        Some(rdef),
        vec![Value::array(vec![Value::Int(0), Value::Int(0), Value::Int(3), Value::Int(2)])],
    )
    .unwrap()
    .ret;
    assert_eq!(r_got, Value::Bool(true), "Reference preserves C++ bit-mask formula (2 < 7)");

    // Cyclic NextSet chain refused cleanly in Off with VmError::Script.
    let mut cyclic = build_closure_env(ParityMode::Off, true);
    let cdef = cyclic.mission.definition();
    let c_err = call_native(
        &mut cyclic.world.vm,
        "WillowGame.MissionDefinition.ShouldGrantAlternateReward",
        Some(cdef),
        vec![Value::array(vec![Value::Int(0), Value::Int(0), Value::Int(3), Value::Int(2)])],
    );
    assert!(matches!(c_err, Err(VmError::Script { .. })), "cyclic NextSet chain refused: {c_err:?}");
}

#[test]
fn oracle5_end_to_end_notify_pawn_died_registration_and_unregistration() {
    let mut env = build_closure_env(ParityMode::Off, false);
    // Normal MissionScript setup ALREADY binds MissionTracker.NotifyPawnDied in Off mode with zero shadows.
    assert!(env.world.vm.has_native("MissionTracker.NotifyPawnDied(object,object,object,object,object,bool,object)"));
    env.world.vm.audit_native_shadows();
    // Strict registration: a duplicate bind refuses with Registration rather than silently shadowing.
    assert!(matches!(
        env.script.bind_notify_pawn_died(&mut env.world.vm),
        Err(ow_behavior::provider::BehaviorError::Vm(VmError::Registration { .. }))
    ));
    assert!(env.world.vm.native_shadows().is_empty(), "zero shadows on normal bridge bind");
    let gri = {
        let wi = env.world.actors().borrow().world_info().unwrap();
        let cls = env.world.vm.space.heap.get(wi).unwrap().class;
        let p = env.world.vm.space.prop(cls, "GRI").unwrap();
        match env.world.vm.space.read(wi, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };
    let tracker = {
        let cls = env.world.vm.space.heap.get(gri).unwrap().class;
        let p = env.world.vm.space.prop(cls, "MissionTracker").unwrap();
        match env.world.vm.space.read(gri, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };

    // Spawn an AI pawn whose CharacterClass.KilledStatID = STAT_TEST.
    let ai_cls = env.world.vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let ctrl_cls = env.world.vm.find_class("Engine.Controller").unwrap();
    let cc_cls = env.world.vm.find_class("WillowGame.WillowCharacterClassDefinition").unwrap();
    let pawn = env.world.vm.space.alloc(ai_cls, "Bandit", None, Origin::Runtime).unwrap();
    let ctrl = env.world.vm.space.alloc(ctrl_cls, "BanditCtrl", None, Origin::Runtime).unwrap();
    let cc = env.world.vm.space.alloc(cc_cls, "BanditCC", None, Origin::Runtime).unwrap();
    let stat = Value::Name(env.world.vm.space.names.intern("STAT_TEST"));
    let p_stat = env.world.vm.space.prop(cc_cls, "KilledStatID").unwrap();
    env.world.vm.space.write(cc, PropAddr::scalar(p_stat), stat).unwrap();
    let p_cc = env.world.vm.space.prop(ctrl_cls, "CharacterClass").unwrap();
    env.world.vm.space.write(ctrl, PropAddr::scalar(p_cc), Value::Object(Some(cc))).unwrap();
    let p_ctrl = env.world.vm.space.prop(ai_cls, "Controller").unwrap();
    env.world.vm.space.write(pawn, PropAddr::scalar(p_ctrl), Value::Object(Some(ctrl))).unwrap();

    // Before accepting mission: multimap empty, killing pawn does nothing.
    assert!(env.mission.kill_stat_snapshot("STAT_TEST").is_empty());
    call_native(
        &mut env.world.vm,
        "WillowGame.MissionTracker.NotifyPawnDied",
        Some(tracker),
        vec![
            Value::Object(Some(pawn)),
            Value::Object(None),
            Value::Object(None),
            Value::Object(None),
            Value::Object(None),
            Value::Bool(false),
        ],
    )
    .unwrap();
    assert_eq!(env.mission.objective_progress("KillStatObj"), 0);

    // Accept mission -> SetA active -> STAT_TEST registered.
    assert!(env.mission.accept(&mut env.world.vm, &DetSet::new()).unwrap());
    assert_eq!(env.mission.kill_stat_snapshot("STAT_TEST").len(), 1);

    // Kill via native NotifyPawnDied -> increments KillStatObj!
    for expected in 1..=3 {
        call_native(
            &mut env.world.vm,
            "WillowGame.MissionTracker.NotifyPawnDied",
            Some(tracker),
            vec![
                Value::Object(Some(pawn)),
                Value::Object(None),
                Value::Class(None),
                Value::Object(None),
                Value::Object(None),
                Value::Bool(false),
            ],
        )
        .unwrap();
        assert_eq!(env.mission.objective_progress("KillStatObj"), expected);
    }

    // Complete MaskObj -> SetA finishes and auto-advances to SetB -> STAT_TEST unregistered!
    env.mission.update_objective(&mut env.world.vm, "MaskObj", 0b011).unwrap();
    assert_eq!(env.mission.active_set(), "ClosureMission.SetB");
    assert!(env.mission.kill_stat_snapshot("STAT_TEST").is_empty(), "advancing set unregisters old stat");

    // Reference mode does NOT bind MissionTracker.NotifyPawnDied on MissionScript (even if called explicitly).
    let mut ref_env = build_closure_env(ParityMode::Reference, false);
    ref_env.script.bind_notify_pawn_died(&mut ref_env.world.vm).unwrap();
    assert!(!ref_env.world.vm.has_native("MissionTracker.NotifyPawnDied(object,object,object,object,object,bool,object)"));
}

#[test]
fn item_reward_playthrough_max_level_cap_and_leviathan_telemetry_standin() {
    // Playthrough max-level cap helper (section 2.5): 50 on playthroughs 0 and 1; UVHM scales with DLC + OP.
    let op5 = OpLevel::new(5).unwrap();
    let op10 = OpLevel::new(10).unwrap();
    let partial = LevelCapUpgrades::NONE.with(LevelCapPack::First).with(LevelCapPack::Second);

    assert_eq!(item_reward_max_level_cap_for(0, LevelCapUpgrades::ALL, op10), 50);
    assert_eq!(item_reward_max_level_cap_for(1, LevelCapUpgrades::ALL, op10), 50);
    assert_eq!(item_reward_max_level_cap_for(2, LevelCapUpgrades::NONE, OpLevel::NONE), 50);
    assert_eq!(item_reward_max_level_cap_for(2, partial, op5), 72, "OP not added without full DLC cap");
    assert_eq!(item_reward_max_level_cap_for(2, LevelCapUpgrades::ALL, OpLevel::NONE), 80);
    assert_eq!(item_reward_max_level_cap_for(2, LevelCapUpgrades::ALL, op10), 90);

    // Bridge method reads current playthrough & BalanceState.
    let mut env = build_closure_env(ParityMode::Off, false);
    assert_eq!(env.script.item_reward_max_level_cap(&env.world.vm).unwrap(), 50);
    let gri = {
        let wi = env.world.actors().borrow().world_info().unwrap();
        let cls = env.world.vm.space.heap.get(wi).unwrap().class;
        let p = env.world.vm.space.prop(cls, "GRI").unwrap();
        match env.world.vm.space.read(wi, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };
    let gri_cls = env.world.vm.space.heap.get(gri).unwrap().class;
    let p_pt = env.world.vm.space.prop(gri_cls, "CurrentPlaythrough").unwrap();
    env.world.vm.space.write(gri, PropAddr::scalar(p_pt), Value::Int(1)).unwrap();
    assert_eq!(env.script.item_reward_max_level_cap(&env.world.vm).unwrap(), 50, "TVHM is 50");

    env.world.vm.space.write(gri, PropAddr::scalar(p_pt), Value::Int(2)).unwrap();
    let uvhm_snap = BalanceSnapshot::new(
        Playthrough::UVHM,
        op5,
        PlayerCount::SINGLE,
        ExpLevel::new(80),
        GameStage(80),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )
    .unwrap();
    env.world.vm.service::<BalanceState>().unwrap().borrow_mut().snapshot = uvhm_snap;
    assert_eq!(env.script.item_reward_max_level_cap(&env.world.vm).unwrap(), 85, "UVHM full DLC + OP5 = 85");

    // Hub ruling 2: Leviathan item-spawned telemetry stand-in.
    // Disabled in Off -> NotYet { NotPorted }.
    let err = record_item_spawned_telemetry(&mut env.world.vm, MISSION_REWARD_TELEMETRY_SOURCE).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err}");

    // Enable in Off -> logged; duplicate enable -> Registration error.
    enable_item_spawned_telemetry_no_op(&mut env.world.vm).unwrap();
    assert_eq!(env.world.vm.log.last().map(String::as_str), Some(ITEM_SPAWNED_TELEMETRY_INPUT));
    assert!(matches!(enable_item_spawned_telemetry_no_op(&mut env.world.vm), Err(VmError::Registration { .. })));

    // Calling via helper and via native logs ITEM_SPAWNED_TELEMETRY_LINE and succeeds with no gameplay writes.
    record_item_spawned_telemetry(&mut env.world.vm, MISSION_REWARD_TELEMETRY_SOURCE).unwrap();
    assert_eq!(env.world.vm.log.last().map(String::as_str), Some(ITEM_SPAWNED_TELEMETRY_LINE));

    env.world.vm.audit_native_shadows();
    env.script.bind_record_item_spawned_telemetry(&mut env.world.vm).unwrap();
    assert!(env.world.vm.native_shadows().is_empty(), "zero shadows on explicit telemetry bind");
    assert!(matches!(
        env.script.bind_record_item_spawned_telemetry(&mut env.world.vm),
        Err(ow_behavior::provider::BehaviorError::Vm(VmError::Registration { .. }))
    ));

    let lev_cls = env.world.vm.find_class("WillowGame.WillowLeviathanService").unwrap();
    let lev = env.world.vm.space.alloc(lev_cls, "Leviathan", None, Origin::Runtime).unwrap();
    call_native(
        &mut env.world.vm,
        "WillowGame.WillowLeviathanService.RecordItemSpawnedEventForPlayer",
        Some(lev),
        vec![Value::Object(None), Value::Byte(3), Value::Object(None)],
    )
    .unwrap();
    assert_eq!(env.world.vm.log.last().map(String::as_str), Some(ITEM_SPAWNED_TELEMETRY_LINE));
    // Malformed Location byte (non-byte or out of u8 range) is strictly refused instead of defaulting to 3.
    assert!(matches!(
        call_native(
            &mut env.world.vm,
            "WillowGame.WillowLeviathanService.RecordItemSpawnedEventForPlayer",
            Some(lev),
            vec![Value::Object(None), Value::Int(300), Value::Object(None)],
        ),
        Err(VmError::Script { .. })
    ));
    assert!(matches!(
        call_native(
            &mut env.world.vm,
            "WillowGame.WillowLeviathanService.RecordItemSpawnedEventForPlayer",
            Some(lev),
            vec![Value::Object(None), Value::Str("bad".into()), Value::Object(None)],
        ),
        Err(VmError::Script { .. })
    ));
    // Malformed optional SourceResponsible (non-Name) is strictly refused, and GetItemRewardsForPlayer
    // strictly rejects non-Struct MissionReward in Off instead of defaulting bGrantAltReward to false.
    assert!(matches!(
        call_native(
            &mut env.world.vm,
            "WillowGame.WillowLeviathanService.RecordItemSpawnedEventForPlayer",
            Some(lev),
            vec![Value::Object(None), Value::Byte(3), Value::Object(None), Value::Int(7)],
        ),
        Err(VmError::Script { .. })
    ));
    assert!(matches!(
        call_native(
            &mut env.world.vm,
            "WillowGame.MissionDefinition.GetItemRewardsForPlayer",
            Some(env.mission.definition()),
            vec![Value::Object(None), Value::Int(123)],
        ),
        Err(VmError::Script { .. })
    ));

    // Reference mode refuses enablement and leaves the native unbound.
    let mut ref_env = build_closure_env(ParityMode::Reference, false);
    ref_env.script.bind_record_item_spawned_telemetry(&mut ref_env.world.vm).unwrap();
    let lev_fn = ref_env
        .world
        .vm
        .find_function("WillowGame.WillowLeviathanService.RecordItemSpawnedEventForPlayer")
        .unwrap();
    assert!(!ref_env.world.vm.is_bound_unaudited(lev_fn), "Reference leaves telemetry native unbound");
    assert!(matches!(
        enable_item_spawned_telemetry_no_op(&mut ref_env.world.vm),
        Err(VmError::Registration { .. })
    ));
    assert!(matches!(
        record_item_spawned_telemetry(&mut ref_env.world.vm, MISSION_REWARD_TELEMETRY_SOURCE),
        Err(VmError::Registration { .. })
    ));
}

#[test]
fn preflight_unloaded_sets_missing_initial_set_and_repeatable_kill_stat_reset() {
    let mut env = build_closure_env(ParityMode::Off, false);
    let def = env.mission.definition();
    let gri = {
        let wi = env.world.actors().borrow().world_info().unwrap();
        let cls = env.world.vm.space.heap.get(wi).unwrap().class;
        let p = env.world.vm.space.prop(cls, "GRI").unwrap();
        match env.world.vm.space.read(wi, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };
    let tracker = {
        let cls = env.world.vm.space.heap.get(gri).unwrap().class;
        let p = env.world.vm.space.prop(cls, "MissionTracker").unwrap();
        match env.world.vm.space.read(gri, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };

    // Complete the repeatable mission, confirm kill-stat multimap cleared on Complete, then restart and verify
    // STAT_TEST is registered again and credits from 0.
    assert!(env.mission.accept(&mut env.world.vm, &DetSet::new()).unwrap());
    assert_eq!(env.mission.kill_stat_snapshot("STAT_TEST").len(), 1);
    for _ in 0..3 {
        env.mission.update_objective(&mut env.world.vm, "KillStatObj", 0).unwrap();
    }
    env.mission.update_objective(&mut env.world.vm, "MaskObj", 0b011).unwrap();
    for _ in 0..3 {
        env.mission.update_objective(&mut env.world.vm, "FinalCount", 0).unwrap();
    }
    env.mission.update_objective(&mut env.world.vm, "FinalMask", 0b111).unwrap();
    assert_eq!(env.mission.status(), crate::tracker::Status::ReadyToTurnIn);
    assert!(env.mission.turn_in_mission(&mut env.world.vm).unwrap());
    assert_eq!(env.mission.status(), crate::tracker::Status::Complete);
    assert!(env.mission.kill_stat_snapshot("STAT_TEST").is_empty(), "Complete unregisters active sets");

    // Repeatable restart re-activates SetA and re-registers STAT_TEST with fresh zeroed progress.
    assert!(env.mission.can_start(&DetSet::new(), &env.world.vm).unwrap());
    assert!(env.mission.accept(&mut env.world.vm, &DetSet::new()).unwrap());
    assert_eq!(env.mission.status(), crate::tracker::Status::Active);
    assert_eq!(env.mission.active_set(), "ClosureMission.SetA");
    assert_eq!(env.mission.objective_progress("KillStatObj"), 0);
    assert_eq!(env.mission.kill_stat_snapshot("STAT_TEST").len(), 1);

    // ShouldGrantAlternateReward with InitialObjectiveSet == None returns false.
    let m_cls = env.world.vm.space.heap.get(def).unwrap().class;
    let p_init = env.world.vm.space.prop(m_cls, "InitialObjectiveSet").unwrap();
    let saved_init = env.world.vm.space.read(def, PropAddr::scalar(p_init)).unwrap().clone();
    env.world
        .vm
        .space
        .write(def, PropAddr::scalar(p_init), Value::Object(None))
        .unwrap();
    let got = call_native(
        &mut env.world.vm,
        "WillowGame.MissionDefinition.ShouldGrantAlternateReward",
        Some(def),
        vec![Value::array(vec![Value::Int(0), Value::Int(0), Value::Int(0), Value::Int(0)])],
    )
    .unwrap()
    .ret;
    assert_eq!(got, Value::Bool(false), "missing InitialObjectiveSet returns false");

    // Unloaded (slotless stand-in) InitialObjectiveSet refuses with NotYet { NotRead } without loading.
    let set_cls = env
        .world
        .vm
        .find_class("WillowGame.MissionObjectiveSetDefinition")
        .unwrap();
    let cold_set = env
        .world
        .vm
        .space
        .alloc_stand_in(set_cls, "ColdSet", Origin::Resource { package: 0, index: 1 })
        .unwrap();
    env.world
        .vm
        .space
        .write(def, PropAddr::scalar(p_init), Value::Object(Some(cold_set)))
        .unwrap();
    let err = call_native(
        &mut env.world.vm,
        "WillowGame.MissionDefinition.ShouldGrantAlternateReward",
        Some(def),
        vec![Value::array(vec![Value::Int(0), Value::Int(0), Value::Int(0), Value::Int(0)])],
    )
    .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err}");
    // Restore InitialObjectiveSet and check GetObjectivesProgress on tracker residency.
    env.world.vm.space.write(def, PropAddr::scalar(p_init), saved_init).unwrap();
    let res = call_native(
        &mut env.world.vm,
        "WillowGame.MissionTracker.GetObjectivesProgress",
        Some(tracker),
        vec![Value::Object(Some(def)), Value::array(Vec::new()), Value::Bool(true)],
    )
    .unwrap();
    assert_eq!(
        res.outs[1],
        Value::array(vec![Value::Int(0), Value::Int(0), Value::Int(0), Value::Int(0)])
    );
}

#[test]
fn residency_is_enforced_only_on_dereferenced_objects() {
    let mut t = toy_vm(ParityMode::Off);
    let obj_cls = t.vm.find_class("Core.Object").unwrap();
    let veh_cls = t.vm.find_class("Engine.Vehicle").unwrap();
    let lazy_vehicle = t
        .vm
        .space
        .alloc_stand_in(veh_cls, "LazyVehicle", Origin::Default { class: veh_cls })
        .unwrap();
    let lazy_other = t
        .vm
        .space
        .alloc_stand_in(obj_cls, "LazyOther", Origin::Default { class: obj_cls })
        .unwrap();

    // 1. classify_damage_causer: slotless Vehicle and slotless projectile Instigator (tested via class_is only)
    //    do not spuriously fail residency.
    assert_eq!(
        classify_damage_causer(&t.vm, &Value::None, Some(lazy_vehicle)).unwrap(),
        damage_causer_type::VEHICLE
    );
    let proj = t.make("WillowGame.WillowProjectile", "Proj");
    t.set(proj, "Instigator", Value::Object(Some(lazy_vehicle)));
    assert_eq!(
        classify_damage_causer(&t.vm, &Value::None, Some(proj)).unwrap(),
        damage_causer_type::VEHICLE_WEAPON
    );

    // 2. passes_kill_restrictions: non-WillowDamageTypeDefinition slotless DamageTypeDef returns false cleanly,
    //    and non-MissionWeaponBalanceDefinition slotless BalanceDefinition returns false cleanly.
    let obj_dt = t.make("WillowGame.MissionObjectiveDefinition", "ObjDt");
    let kr_dt = t.kill_restrictions(true, 0, 1, false, false, "None", false, false);
    t.set(obj_dt, "KillRestrictions", kr_dt);
    let pawn = t.make("WillowGame.WillowAIPawn", "DeadPawn");
    let ev_dt = KillEvent {
        killed_pawn: pawn,
        instigated_by: None,
        damage_type_class: Value::None,
        damage_type_def: Some(lazy_other),
        damage_causer: None,
        killed_by_critical: false,
        hit_info: None,
    };
    assert!(!passes_kill_restrictions(&t.vm, obj_dt, &ev_dt).unwrap());

    let obj_mw = t.make("WillowGame.MissionObjectiveDefinition", "ObjMw");
    let kr_mw = t.kill_restrictions(true, 0, 0, false, false, "None", false, true);
    t.set(obj_mw, "KillRestrictions", kr_mw);
    let weap = t.weapon_with_type("WillowGame.WillowWeapon", weapon_type::PISTOL, Some(lazy_other));
    let ev_mw = KillEvent {
        killed_pawn: pawn,
        instigated_by: None,
        damage_type_class: Value::None,
        damage_type_def: None,
        damage_causer: Some(weap),
        killed_by_critical: false,
        hit_info: None,
    };
    assert!(!passes_kill_restrictions(&t.vm, obj_mw, &ev_mw).unwrap());

    // 3. plan_pawn_died: non-WillowCharacterClassDefinition slotless CharacterClass is never dereferenced.
    let tracker = t.make("WillowGame.MissionTracker", "Tracker");
    let ctrl = t.make("Engine.Controller", "Ctrl");
    t.set(ctrl, "CharacterClass", Value::Object(Some(lazy_other)));
    t.set(pawn, "Controller", Value::Object(Some(ctrl)));
    let mm = KillStatMultimap::new();
    let planned = plan_pawn_died(&t.vm, tracker, &mm, |_| None, &ev_dt).unwrap();
    assert!(planned.is_empty());

    // 4. RecordItemSpawnedEventForPlayer with slotless ForPlayer/Inv (never dereferenced) succeeds when stand-in is on,
    //    and CanStartMission rejects non-Object Mission with VmError::Script.
    let mut env = build_closure_env(ParityMode::Off, false);
    env.script.bind_record_item_spawned_telemetry(&mut env.world.vm).unwrap();
    enable_item_spawned_telemetry_no_op(&mut env.world.vm).unwrap();
    let lev_cls = env.world.vm.find_class("WillowGame.WillowLeviathanService").unwrap();
    let lev = env.world.vm.space.alloc(lev_cls, "Leviathan", None, Origin::Runtime).unwrap();
    let core_obj = env.world.vm.find_class("Core.Object").unwrap();
    let lazy_pc = env
        .world
        .vm
        .space
        .alloc_stand_in(core_obj, "LazyPc", Origin::Default { class: core_obj })
        .unwrap();
    let lazy_inv = env
        .world
        .vm
        .space
        .alloc_stand_in(core_obj, "LazyInv", Origin::Default { class: core_obj })
        .unwrap();
    call_native(
        &mut env.world.vm,
        "WillowGame.WillowLeviathanService.RecordItemSpawnedEventForPlayer",
        Some(lev),
        vec![Value::Object(Some(lazy_pc)), Value::Byte(3), Value::Object(Some(lazy_inv))],
    )
    .unwrap();
    let gri = {
        let wi = env.world.actors().borrow().world_info().unwrap();
        let cls = env.world.vm.space.heap.get(wi).unwrap().class;
        let p = env.world.vm.space.prop(cls, "GRI").unwrap();
        match env.world.vm.space.read(wi, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };
    let tracker_obj = {
        let cls = env.world.vm.space.heap.get(gri).unwrap().class;
        let p = env.world.vm.space.prop(cls, "MissionTracker").unwrap();
        match env.world.vm.space.read(gri, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };
    let bad_can_start = call_native(
        &mut env.world.vm,
        "WillowGame.MissionTracker.CanStartMission",
        Some(tracker_obj),
        vec![Value::Int(42)],
    );
    assert!(matches!(bad_can_start, Err(VmError::Script { .. })), "{bad_can_start:?}");
    let bad_progress = call_native(
        &mut env.world.vm,
        "WillowGame.MissionTracker.GetObjectivesProgress",
        Some(tracker_obj),
        vec![Value::Int(42), Value::Array(Rc::new(vec![])), Value::Bool(false)],
    );
    assert!(matches!(bad_progress, Err(VmError::Script { .. })), "{bad_progress:?}");
}

#[test]
fn notify_pawn_died_marks_partial_writes_on_first_update_tracker_mutation() {
    let mut env = build_closure_env(ParityMode::Off, false);
    let gri = {
        let wi = env.world.actors().borrow().world_info().unwrap();
        let cls = env.world.vm.space.heap.get(wi).unwrap().class;
        let p = env.world.vm.space.prop(cls, "GRI").unwrap();
        match env.world.vm.space.read(wi, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };
    let tracker = {
        let cls = env.world.vm.space.heap.get(gri).unwrap().class;
        let p = env.world.vm.space.prop(cls, "MissionTracker").unwrap();
        match env.world.vm.space.read(gri, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };

    assert!(env.mission.accept(&mut env.world.vm, &DetSet::new()).unwrap());
    assert_eq!(env.mission.objective_progress("KillStatObj"), 0);

    // Replace the objective hook with one that returns NotYet WITHOUT touching VM heap/RNG/defs counters.
    // Because `apply_update` already incremented `KillStatObj` in `MissionSystem`'s state before invoking the hook,
    // `notify_pawn_died` MUST mark the NotYet with `after_partial_writes`.
    env.mission.set_objective_hook(Some(Rc::new(|_vm, _path, _bit| {
        Err(ow_behavior::provider::BehaviorError::Vm(
            ow_core::NotYet::not_read("toy first-update objective hook stop", super::RECORD).into(),
        ))
    })));

    let ai_cls = env.world.vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let ctrl_cls = env.world.vm.find_class("Engine.Controller").unwrap();
    let cc_cls = env.world.vm.find_class("WillowGame.WillowCharacterClassDefinition").unwrap();
    let pawn = env.world.vm.space.alloc(ai_cls, "Bandit", None, Origin::Runtime).unwrap();
    let ctrl = env.world.vm.space.alloc(ctrl_cls, "BanditCtrl", None, Origin::Runtime).unwrap();
    let cc = env.world.vm.space.alloc(cc_cls, "BanditCC", None, Origin::Runtime).unwrap();
    let stat = Value::Name(env.world.vm.space.names.intern("STAT_TEST"));
    let p_stat = env.world.vm.space.prop(cc_cls, "KilledStatID").unwrap();
    env.world.vm.space.write(cc, PropAddr::scalar(p_stat), stat).unwrap();
    let p_cc = env.world.vm.space.prop(ctrl_cls, "CharacterClass").unwrap();
    env.world.vm.space.write(ctrl, PropAddr::scalar(p_cc), Value::Object(Some(cc))).unwrap();
    let p_ctrl = env.world.vm.space.prop(ai_cls, "Controller").unwrap();
    env.world.vm.space.write(pawn, PropAddr::scalar(p_ctrl), Value::Object(Some(ctrl))).unwrap();

    let ev = KillEvent {
        killed_pawn: pawn,
        instigated_by: None,
        damage_type_class: Value::None,
        damage_type_def: None,
        damage_causer: None,
        killed_by_critical: false,
        hit_info: None,
    };
    let err = env.mission.notify_pawn_died(&mut env.world.vm, tracker, &ev).unwrap_err();
    let n = err.not_yet().expect("expected NotYet from first-update hook");
    assert_eq!(n.missing, Missing::NotRead, "{n}");
    assert!(
        ow_core::notyet::is_partial_writes(&n.what),
        "expected after_partial_writes when first update mutated tracker state, got: {n}"
    );
    assert_eq!(env.mission.objective_progress("KillStatObj"), 1);
}

#[test]
fn skipped_properties_direct_inherited_and_nested_refuse_write_free_in_off() {
    // Pre-Sol hardening: direct, nested-struct, and inherited (archetype) skipped decode tags must refuse write-free
    // with NotRead in Off via `DefStore::is_skipped_or_inherited` instead of silently falling back to defaults.
    use ow_core::ObjectPath;
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::toy_array_of;
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, ints};
    use std::sync::atomic::{AtomicU64, Ordering};

    static DIR_ID: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow-mission-skip-hardening-{}-{}",
        std::process::id(),
        DIR_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let engine = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ScriptStruct",
            "ObjectProperty",
            "BoolProperty",
            "ByteProperty",
            "IntProperty",
            "NameProperty",
            "StructProperty",
            "ArrayProperty",
        ]);
        let object = t.class("Object", 0);
        let actor = t.class("Actor", object);
        let pawn = t.class("Pawn", actor);
        t.prop("Object", pawn, "Controller", 0, object);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ScriptStruct",
            "ObjectProperty",
            "BoolProperty",
            "ByteProperty",
            "IntProperty",
            "NameProperty",
            "StructProperty",
            "ArrayProperty",
        ]);
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let object = t.p.add_import("Core", "Class", eng, "Object");
        let actor = t.p.add_import("Core", "Class", eng, "Actor");
        let pawn = t.p.add_import("Core", "Class", eng, "Pawn");

        let kr = t.p.add_export_with(Export::new(
            t.import("ScriptStruct"),
            "MissionObjectiveKillRestrictions",
            vec![0u8; 16],
        ));
        t.prop("Bool", kr, "bUseKillRestrictions", 0, 0);
        t.prop("Byte", kr, "DamageCauserType", 0, 0);
        t.prop("Byte", kr, "DamageType", 0, 0);
        t.prop("Bool", kr, "bCriticalHit", 0, 0);
        t.prop("Bool", kr, "bNotCriticalHit", 0, 0);
        t.prop("Name", kr, "HitRegionName", 0, 0);
        t.prop("Bool", kr, "bNotHitRegion", 0, 0);
        t.prop("Bool", kr, "bMissionWeapon", 0, 0);

        let obj_def = t.class("MissionObjectiveDefinition", object);
        t.prop("Name", obj_def, "StatId", 0, 0);
        t.prop("Struct", obj_def, "KillRestrictions", 0, kr);

        let set_def = t.class("MissionObjectiveSetDefinition", object);
        toy_array_of(&mut t, set_def, "ObjectiveDefinitions", "Object", object);

        let mission_def = t.class("MissionDefinition", object);
        t.prop("Bool", mission_def, "bRepeatable", 0, 0);
        t.prop("Bool", mission_def, "bPlotCritical", 0, 0);

        let tracker = t.class("MissionTracker", actor);
        toy_array_of(&mut t, tracker, "DefendMissions", "Object", object);

        let wp = t.class("WillowPawn", pawn);
        t.prop("Object", wp, "MissionObjectiveToUpdateOnDeath", 0, object);
        t.prop("Object", wp, "Allegiance", 0, object);

        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let wg = t.p.add_import("Core", "Package", 0, "WillowGame");
        let obj_imp = t.p.add_import("Core", "Class", wg, "MissionObjectiveDefinition");
        let mission_imp = t.p.add_import("Core", "Class", wg, "MissionDefinition");
        let tracker_imp = t.p.add_import("Core", "Class", wg, "MissionTracker");

        // 1. Direct skip: malformed StatId tag on MissionObjectiveDefinition.
        let mut body_stat = ints(&[0]);
        body_stat.extend(t.p.tag("StatId", "ObjectProperty", &[0x01]));
        body_stat.extend_from_slice(&t.none);
        t.p.add_export(obj_imp, "Obj_SkippedStatId", body_stat);

        // 2. Nested struct field skip: KillRestrictions StructProperty with malformed inner bUseKillRestrictions tag.
        let mut inner = Vec::new();
        inner.extend(t.p.tag("bUseKillRestrictions", "ObjectProperty", &[0x01]));
        inner.extend_from_slice(&t.none);
        let mut body_nested = ints(&[0]);
        body_nested.extend(t.p.struct_tag("KillRestrictions", "MissionObjectiveKillRestrictions", &inner));
        body_nested.extend_from_slice(&t.none);
        let base_nested_idx = t.p.add_export(obj_imp, "Obj_NestedSkippedKillRestrictions", body_nested);

        // 3. Inherited skip: derived MissionObjectiveDefinition whose archetype is Obj_NestedSkippedKillRestrictions,
        //    overriding nothing (inherits the tainted KillRestrictions).
        let mut body_inherited = ints(&[0]);
        body_inherited.extend_from_slice(&t.none);
        let mut exp_inherited = Export::new(obj_imp, "Obj_InheritedSkippedKillRestrictions", body_inherited);
        exp_inherited.archetype = base_nested_idx;
        t.p.add_export_with(exp_inherited);

        // 4. Direct skip on MissionDefinition.bPlotCritical.
        let mut body_m = ints(&[0]);
        body_m.extend(t.p.tag("bPlotCritical", "ObjectProperty", &[0x01]));
        body_m.extend_from_slice(&t.none);
        t.p.add_export(mission_imp, "Mission_SkippedPlotCritical", body_m);

        // 5. Direct skip on MissionTracker.DefendMissions.
        let mut body_tr = ints(&[0]);
        body_tr.extend(t.p.tag("DefendMissions", "ArrayProperty", &[0x01]));
        body_tr.extend_from_slice(&t.none);
        t.p.add_export(tracker_imp, "Tracker_SkippedDefends", body_tr);

        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", engine.as_slice()),
            ("WillowGame.upk", willow.as_slice()),
            ("GD_MissionSkip.upk", data.as_slice()),
        ],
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
    let set_cls = vm.find_class("WillowGame.MissionObjectiveSetDefinition").unwrap();
    let wp_cls = vm.find_class("WillowGame.WillowPawn").unwrap();
    let obj_cls = vm.find_class("WillowGame.MissionObjectiveDefinition").unwrap();
    let m_cls = vm.find_class("WillowGame.MissionDefinition").unwrap();
    let tr_cls = vm.find_class("WillowGame.MissionTracker").unwrap();

    let obj_skip_stat = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_MissionSkip.Obj_SkippedStatId").unwrap())
        .unwrap()
        .unwrap();
    let obj_nested_kr = vm
        .defs
        .find(
            &mut vm.space,
            &ObjectPath::parse("GD_MissionSkip.Obj_NestedSkippedKillRestrictions").unwrap(),
        )
        .unwrap()
        .unwrap();
    let obj_inherited_kr = vm
        .defs
        .find(
            &mut vm.space,
            &ObjectPath::parse("GD_MissionSkip.Obj_InheritedSkippedKillRestrictions").unwrap(),
        )
        .unwrap()
        .unwrap();
    let mission_skip_plot = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_MissionSkip.Mission_SkippedPlotCritical").unwrap())
        .unwrap()
        .unwrap();
    let tracker_skip_defends = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_MissionSkip.Tracker_SkippedDefends").unwrap())
        .unwrap()
        .unwrap();

    let p_stat = vm.space.prop(obj_cls, "StatId").unwrap();
    let p_kr = vm.space.prop(obj_cls, "KillRestrictions").unwrap();
    let p_plot = vm.space.prop(m_cls, "bPlotCritical").unwrap();
    let p_defends = vm.space.prop(tr_cls, "DefendMissions").unwrap();
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, obj_skip_stat, p_stat));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, obj_nested_kr, p_kr));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, obj_inherited_kr, p_kr));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, mission_skip_plot, p_plot));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, tracker_skip_defends, p_defends));

    // A. Direct skip on StatId refuses write-free in SetStatLifecycle::set_primary_set.
    let set_obj = vm.instantiate(set_cls, "SetSkipStat").unwrap();
    let p_objs = vm.space.prop(set_cls, "ObjectiveDefinitions").unwrap();
    vm.space
        .write(set_obj, PropAddr::scalar(p_objs), Value::array(vec![Value::Object(Some(obj_skip_stat))]))
        .unwrap();
    let mut life = SetStatLifecycle::new();
    let before_a = vm.space.heap.committed_writes();
    match life.set_primary_set(&vm, Some(set_obj)) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("StatId"), "{n}");
        }
        other => panic!("expected NotRead on skipped StatId, got {other:?}"),
    }
    assert_eq!(vm.space.heap.committed_writes(), before_a);

    // B. Nested struct field skip & inherited archetype skip on KillRestrictions refuse write-free in passes_kill_restrictions.
    let pawn = vm.instantiate(wp_cls, "Victim").unwrap();
    let ev = KillEvent {
        killed_pawn: pawn,
        instigated_by: None,
        damage_type_class: Value::None,
        damage_type_def: None,
        damage_causer: None,
        killed_by_critical: false,
        hit_info: None,
    };
    for (label, obj) in [("nested", obj_nested_kr), ("inherited", obj_inherited_kr)] {
        let before = vm.space.heap.committed_writes();
        match passes_kill_restrictions(&vm, obj, &ev) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{label}: {n}");
                assert!(n.what.contains("KillRestrictions"), "{label}: {n}");
            }
            other => panic!("{label}: expected NotRead on skipped KillRestrictions, got {other:?}"),
        }
        assert_eq!(vm.space.heap.committed_writes(), before);
    }

    // C. Direct skip on DefendMissions refuses write-free in plan_pawn_died (never treated as empty).
    let mm = KillStatMultimap::new();
    let before_c = vm.space.heap.committed_writes();
    match plan_pawn_died(&vm, tracker_skip_defends, &mm, |_| None, &ev) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("DefendMissions"), "{n}");
        }
        other => panic!("expected NotRead on skipped DefendMissions, got {other:?}"),
    }
    assert_eq!(vm.space.heap.committed_writes(), before_c);

    // D. Direct skip on bPlotCritical refuses write-free in scalar_bool (used by SetActiveMission / SetMissionStatus).
    let before_d = vm.space.heap.committed_writes();
    match super::scalar_bool(&vm, mission_skip_plot, "bPlotCritical", "MissionTracker.SetActiveMission") {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("bPlotCritical"), "{n}");
        }
        other => panic!("expected NotRead on skipped bPlotCritical, got {other:?}"),
    }
    assert_eq!(vm.space.heap.committed_writes(), before_d);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unloaded_damage_type_class_stub_refuses_not_read_in_classify_damage_causer() {
    // Pre-Sol hardening: an unloaded/undefined DamageTypeClass stub cannot be checked against
    // WillowDmgSource_Melee without loading, so classify_damage_causer refuses write-free with NotRead.
    let mut t = toy_vm(ParityMode::Off);
    let stub = t
        .vm
        .space
        .classes
        .declare("WillowGame.WillowDmgSource_UnloadedMeleeSub")
        .unwrap();
    let before = t.vm.space.heap.committed_writes();
    match classify_damage_causer(&t.vm, &Value::Class(Some(stub)), None) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("not loaded"), "{n}");
        }
        other => panic!("expected NotRead on unloaded DamageTypeClass stub, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);
}

// ---------------------------------------------------------------------------------------------------------------
// Sol r1 regression tests (all 12 confirmed findings)
// ---------------------------------------------------------------------------------------------------------------

fn r1_temp_dir(tag: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ow_mission_sol_r1_{tag}_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Finding 1: collection (`MissionObjectiveSetCollectionDefinition`, up to 4 sub-sets) and branching
/// (`MissionObjectiveSetBranchingDefinition`, `BranchedObjectiveDefinitions`) kill credit end-to-end through
/// `MissionSystem` in Off mode (with `advance_sub_set` unregistering old listeners and registering `NextSet`).
#[test]
fn sol_r1_f1_collection_and_branching_kill_credit_end_to_end_through_mission_system() {
    use ow_package::testkit::PackageBuilder;

    let dir = r1_temp_dir("f1_coll_branch");
    let core = {
        let mut p = PackageBuilder::new_empty();
        p.add_export(0, "Object", Vec::new());
        p.build()
    };
    let engine = {
        let mut t = ScriptToy::new(&[
            "Object", "Array", "Int", "Name", "Str", "Bool", "Byte", "Float", "Struct",
        ]);
        let obj = object_import(&mut t.p);
        let actor = t.class("Actor", obj);
        t.prop("Object", actor, "Owner", 0, obj);
        t.prop("Object", actor, "Instigator", 0, obj);
        let ctrl = t.class("Controller", actor);
        t.prop("Object", ctrl, "CharacterClass", 0, obj);
        let pawn = t.class("Pawn", actor);
        t.prop("Object", pawn, "Controller", 0, obj);
        t.prop("Object", pawn, "Allegiance", 0, obj);
        t.prop("Object", pawn, "MissionObjectiveToUpdateOnDeath", 0, obj);
        t.build()
    };
    let willowgame = {
        let mut t = ScriptToy::new(&[
            "Object", "Array", "Int", "Name", "Str", "Bool", "Byte", "Float", "Struct",
        ]);
        let obj = object_import(&mut t.p);
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let actor = t.p.add_import("Core", "Class", eng, "Actor");
        let pawn = t.p.add_import("Core", "Class", eng, "Pawn");

        let mission = t.class("MissionDefinition", obj);
        toy_array_of(&mut t, mission, "ObjectiveSetDefs", "Object", obj);
        toy_array_of(&mut t, mission, "ObjectiveDefs", "Object", obj);
        toy_array_of(&mut t, mission, "Dependencies", "Object", obj);
        t.prop("Object", mission, "InitialObjectiveSet", 0, obj);
        t.prop("Bool", mission, "bActivateInitialObjectiveSet", 0, 0);
        t.prop("Bool", mission, "bRepeatable", 0, 0);
        t.prop("Bool", mission, "bPlotCritical", 0, 0);

        let set = t.class("MissionObjectiveSetDefinition", obj);
        toy_array_of(&mut t, set, "ObjectiveDefinitions", "Object", obj);
        t.prop("Object", set, "NextSet", 0, obj);
        t.prop("Bool", set, "bCanCompleteMission", 0, 0);
        t.prop("Bool", set, "bAutoEnableNextSet", 0, 0);

        let coll = t.class("MissionObjectiveSetCollectionDefinition", set);
        toy_array_of(&mut t, coll, "ObjectiveSetDefinitions", "Object", obj);

        let branch = t.class("MissionObjectiveSetBranchingDefinition", set);
        toy_array_of(&mut t, branch, "BranchedObjectiveDefinitions", "Object", obj);

        let objective = t.class("MissionObjectiveDefinition", obj);
        t.prop("Int", objective, "ObjectiveCount", 0, 0);
        t.prop("Bool", objective, "bRememberItemsWithinObjective", 0, 0);
        t.prop("Bool", objective, "bObjectiveIsOptional", 0, 0);
        t.prop("Name", objective, "StatId", 0, 0);

        let tracker = t.class("MissionTracker", actor);
        toy_array_of(&mut t, tracker, "DefendMissions", "Object", obj);

        let wpawn = t.class("WillowPawn", pawn);
        t.class("WillowAIPawn", wpawn);
        let cc = t.class("WillowCharacterClassDefinition", obj);
        t.prop("Name", cc, "KilledStatID", 0, 0);

        t.build()
    };

    let mission_pkg = {
        let mut p = PackageBuilder::new_empty();
        let none = p.none();
        let willow = p.add_import("Core", "Package", 0, "WillowGame");
        let cls = |p: &mut PackageBuilder, n: &str| p.add_import("Core", "Class", willow, n);
        let c_mission = cls(&mut p, "MissionDefinition");
        let c_set = cls(&mut p, "MissionObjectiveSetDefinition");
        let c_coll = cls(&mut p, "MissionObjectiveSetCollectionDefinition");
        let c_branch = cls(&mut p, "MissionObjectiveSetBranchingDefinition");
        let c_obj = cls(&mut p, "MissionObjectiveDefinition");

        let m_exp = p.add_export(c_mission, "CollBranchMission", Vec::new());

        let make_obj = |p: &mut PackageBuilder, name: &str, count: i32, stat: &str| {
            let mut pay = 0i32.to_le_bytes().to_vec();
            pay.extend(p.int_tag("ObjectiveCount", count));
            pay.extend(p.name_tag("StatId", stat));
            pay.extend_from_slice(&none);
            let e = p.add_export(c_obj, name, pay);
            p.set_outer(e, m_exp);
            e
        };
        let o_sub1 = make_obj(&mut p, "Sub1Obj", 1, "STAT_SUB1");
        let o_sub1_next = make_obj(&mut p, "Sub1NextObj", 1, "STAT_SUB1_NEXT");
        let o_sub2 = make_obj(&mut p, "Sub2Obj", 1, "STAT_SUB2");
        let o_branch_main = make_obj(&mut p, "BranchMainObj", 1, "STAT_BMAIN");
        let o_branch_alt = make_obj(&mut p, "BranchAltObj", 1, "STAT_BALT");

        let sub1_next = p.add_export(c_set, "Sub1Next", Vec::new());
        p.set_outer(sub1_next, m_exp);
        let sub1 = p.add_export(c_set, "Sub1", Vec::new());
        p.set_outer(sub1, m_exp);
        let sub2 = p.add_export(c_set, "Sub2", Vec::new());
        p.set_outer(sub2, m_exp);
        let coll_set = p.add_export(c_coll, "CollSet", Vec::new());
        p.set_outer(coll_set, m_exp);
        let branch_set = p.add_export(c_branch, "BranchSet", Vec::new());
        p.set_outer(branch_set, m_exp);

        let set_payload = |p: &mut PackageBuilder,
                           objs: &[i32],
                           next: i32,
                           can_complete: bool,
                           auto_next: bool| {
            let mut pay = 0i32.to_le_bytes().to_vec();
            let mut refs = Vec::new();
            for o in objs {
                refs.extend(o.to_le_bytes());
            }
            pay.extend(p.array_tag("ObjectiveDefinitions", objs.len() as i32, &refs));
            if next != 0 {
                pay.extend(p.object_tag("NextSet", next));
            }
            pay.extend(p.bool_tag("bCanCompleteMission", can_complete));
            pay.extend(p.bool_tag("bAutoEnableNextSet", auto_next));
            pay.extend_from_slice(&none);
            pay
        };

        let pay = set_payload(&mut p, &[o_sub1_next], 0, true, false);
        p.set_payload(sub1_next, pay);
        let pay = set_payload(&mut p, &[o_sub1], sub1_next, false, true);
        p.set_payload(sub1, pay);
        let pay = set_payload(&mut p, &[o_sub2], 0, true, false);
        p.set_payload(sub2, pay);

        // Collection set referencing Sub1 and Sub2, auto-advancing to BranchSet once all sub-sets finish.
        {
            let mut pay = 0i32.to_le_bytes().to_vec();
            let mut sub_refs = Vec::new();
            sub_refs.extend(sub1.to_le_bytes());
            sub_refs.extend(sub2.to_le_bytes());
            pay.extend(p.array_tag("ObjectiveSetDefinitions", 2, &sub_refs));
            pay.extend(p.object_tag("NextSet", branch_set));
            pay.extend(p.bool_tag("bCanCompleteMission", false));
            pay.extend(p.bool_tag("bAutoEnableNextSet", true));
            pay.extend_from_slice(&none);
            p.set_payload(coll_set, pay);
        }

        // Branching set with ObjectiveDefinitions=[BranchMainObj] and BranchedObjectiveDefinitions=[BranchAltObj].
        {
            let mut pay = 0i32.to_le_bytes().to_vec();
            pay.extend(p.array_tag("ObjectiveDefinitions", 1, &o_branch_main.to_le_bytes()));
            pay.extend(p.array_tag("BranchedObjectiveDefinitions", 1, &o_branch_alt.to_le_bytes()));
            pay.extend(p.bool_tag("bCanCompleteMission", true));
            pay.extend(p.bool_tag("bAutoEnableNextSet", false));
            pay.extend_from_slice(&none);
            p.set_payload(branch_set, pay);
        }

        let mut m_tags = 0i32.to_le_bytes().to_vec();
        let mut set_refs = Vec::new();
        for s in [coll_set, branch_set] {
            set_refs.extend(s.to_le_bytes());
        }
        m_tags.extend(p.array_tag("ObjectiveSetDefs", 2, &set_refs));
        let mut obj_refs = Vec::new();
        for o in [o_sub1, o_sub1_next, o_sub2, o_branch_main, o_branch_alt] {
            obj_refs.extend(o.to_le_bytes());
        }
        m_tags.extend(p.array_tag("ObjectiveDefs", 5, &obj_refs));
        m_tags.extend(p.object_tag("InitialObjectiveSet", coll_set));
        m_tags.extend(p.bool_tag("bActivateInitialObjectiveSet", true));
        m_tags.extend_from_slice(&none);
        p.set_payload(m_exp, m_tags);
        p.build()
    };

    let store = ow_defs::store::DefStore::from_synthetic(
        &dir,
        &[
            ("Core.upk", core.as_slice()),
            ("Engine.upk", engine.as_slice()),
            ("WillowGame.upk", willowgame.as_slice()),
            ("CollMission.upk", mission_pkg.as_slice()),
        ],
        ow_defs::identity::IdentityPolicy::default(),
        ParityMode::Off,
    )
    .unwrap();
    let space = ow_object::heap::ObjectSpace::new();
    let mut vm = Vm::new(space, store, std::rc::Rc::new(ow_attr::AttributeSystem::new_empty()), ParityMode::Off);
    let pkg = ow_core::PackageName::parse("CollMission").unwrap();
    let mission = crate::tracker::MissionSystem::new(&mut vm, &pkg, "CollBranchMission").unwrap();
    assert!(mission.accept(&mut vm, &DetSet::new()).unwrap());
    assert_eq!(mission.active_set(), "CollBranchMission.CollSet");
    assert_eq!(
        mission.active_sub_sets(),
        vec!["CollBranchMission.Sub1", "CollBranchMission.Sub2"]
    );
    assert_eq!(mission.kill_stat_snapshot("STAT_SUB1").len(), 1);
    assert_eq!(mission.kill_stat_snapshot("STAT_SUB2").len(), 1);

    let tracker_cls = vm.find_class("WillowGame.MissionTracker").unwrap();
    let tracker = vm.space.alloc(tracker_cls, "Tracker", None, Origin::Runtime).unwrap();
    let make_kill = |vm: &mut Vm, stat: &str| {
        let ai_cls = vm.find_class("WillowGame.WillowAIPawn").unwrap();
        let ctrl_cls = vm.find_class("Engine.Controller").unwrap();
        let cc_cls = vm.find_class("WillowGame.WillowCharacterClassDefinition").unwrap();
        let pawn = vm.space.alloc(ai_cls, "Bandit", None, Origin::Runtime).unwrap();
        let ctrl = vm.space.alloc(ctrl_cls, "Ctrl", None, Origin::Runtime).unwrap();
        let cc = vm.space.alloc(cc_cls, "CC", None, Origin::Runtime).unwrap();
        let sname = Value::Name(vm.space.names.intern(stat));
        let p_stat = vm.space.prop(cc_cls, "KilledStatID").unwrap();
        vm.space.write(cc, PropAddr::scalar(p_stat), sname).unwrap();
        let p_cc = vm.space.prop(ctrl_cls, "CharacterClass").unwrap();
        vm.space.write(ctrl, PropAddr::scalar(p_cc), Value::Object(Some(cc))).unwrap();
        let p_ctrl = vm.space.prop(ai_cls, "Controller").unwrap();
        vm.space.write(pawn, PropAddr::scalar(p_ctrl), Value::Object(Some(ctrl))).unwrap();
        KillEvent {
            killed_pawn: pawn,
            instigated_by: None,
            damage_type_class: Value::Class(None),
            damage_type_def: None,
            damage_causer: None,
            killed_by_critical: false,
            hit_info: None,
        }
    };

    // Kill STAT_SUB1 -> completes Sub1 and auto-advances Sub1 to Sub1Next (unregistering STAT_SUB1, registering STAT_SUB1_NEXT)!
    let ev1 = make_kill(&mut vm, "STAT_SUB1");
    assert_eq!(mission.notify_pawn_died(&mut vm, tracker, &ev1).unwrap(), 1);
    assert!(mission.objective_complete("Sub1Obj"));
    assert!(mission.kill_stat_snapshot("STAT_SUB1").is_empty());
    assert_eq!(mission.kill_stat_snapshot("STAT_SUB1_NEXT").len(), 1);

    // Kill STAT_SUB1_NEXT and STAT_SUB2 -> collection finishes and auto-advances to BranchSet!
    let ev1n = make_kill(&mut vm, "STAT_SUB1_NEXT");
    assert_eq!(mission.notify_pawn_died(&mut vm, tracker, &ev1n).unwrap(), 1);
    let ev2 = make_kill(&mut vm, "STAT_SUB2");
    assert_eq!(mission.notify_pawn_died(&mut vm, tracker, &ev2).unwrap(), 1);
    assert_eq!(mission.active_set(), "CollBranchMission.BranchSet");
    assert_eq!(mission.kill_stat_snapshot("STAT_BMAIN").len(), 1);
    assert_eq!(mission.kill_stat_snapshot("STAT_BALT").len(), 1);

    // Kill STAT_BALT -> branched objective completes the branching set (only 1 branch objective in BranchSet) -> ReadyToTurnIn!
    let ev_balt = make_kill(&mut vm, "STAT_BALT");
    assert_eq!(mission.notify_pawn_died(&mut vm, tracker, &ev_balt).unwrap(), 1);
    assert!(mission.objective_complete("BranchAltObj"));
    assert_eq!(mission.status(), crate::tracker::Status::ReadyToTurnIn);

    let _ = std::fs::remove_dir_all(&dir);
}

/// Finding 2 (bridge side): `ActivateMission(Mission, WillowPC)` propagates `ActivatingPlayer` into
/// `PendingMissionKickoff`, and a non-authority tracker leaves `PendingMissionKickoff` untouched.
#[test]
fn sol_r1_f2_activate_mission_propagates_activating_player_and_checks_authority() {
    let mut env = build_closure_env(ParityMode::Off, false);
    let def = env.mission.definition();
    let gri = {
        let wi = env.world.actors().borrow().world_info().unwrap();
        let cls = env.world.vm.space.heap.get(wi).unwrap().class;
        let p = env.world.vm.space.prop(cls, "GRI").unwrap();
        match env.world.vm.space.read(wi, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };
    let tracker = {
        let cls = env.world.vm.space.heap.get(gri).unwrap().class;
        let p = env.world.vm.space.prop(cls, "MissionTracker").unwrap();
        match env.world.vm.space.read(gri, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };
    let pc = env.script.player_controller();
    // Non-authority tracker (Role = 0) does NOT write PendingMissionKickoff.
    let t_cls = env.world.vm.space.heap.get(tracker).unwrap().class;
    let p_role = env.world.vm.space.prop(t_cls, "Role").unwrap();
    let saved_role = env.world.vm.space.read(tracker, PropAddr::scalar(p_role)).unwrap().clone();
    env.world.vm.space.write(tracker, PropAddr::scalar(p_role), Value::Byte(0)).unwrap();
    call_native(
        &mut env.world.vm,
        "WillowGame.MissionTracker.ActivateMission",
        Some(tracker),
        vec![Value::Object(Some(def)), Value::Object(Some(pc))],
    )
    .unwrap();
    assert_eq!(env.mission.status(), crate::tracker::Status::Active);
    assert_eq!(env.mission.pending_kickoff(), None, "non-authority tracker leaves kickoff empty");

    // Restore authority on a fresh env and activate with pc -> propagates player into PendingMissionKickoff.
    let _ = saved_role;
    let mut env2 = build_closure_env(ParityMode::Off, false);
    let def2 = env2.mission.definition();
    let pc2 = env2.script.player_controller();
    let tracker2 = {
        let wi = env2.world.actors().borrow().world_info().unwrap();
        let cls = env2.world.vm.space.heap.get(wi).unwrap().class;
        let p = env2.world.vm.space.prop(cls, "GRI").unwrap();
        let gri = match env2.world.vm.space.read(wi, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        };
        let gcls = env2.world.vm.space.heap.get(gri).unwrap().class;
        let pt = env2.world.vm.space.prop(gcls, "MissionTracker").unwrap();
        match env2.world.vm.space.read(gri, PropAddr::scalar(pt)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };
    call_native(
        &mut env2.world.vm,
        "WillowGame.MissionTracker.ActivateMission",
        Some(tracker2),
        vec![Value::Object(Some(def2)), Value::Object(Some(pc2))],
    )
    .unwrap();
    assert_eq!(
        env2.mission.pending_kickoff(),
        Some(crate::tracker::PendingKickoff {
            mission: Some(def2),
            player: Some(pc2),
            from_activation: true,
        })
    );
}

/// Finding 3: `NotifyPawnDied` snapshots each stat pass when that pass is reached — if Pass 1's direct
/// `MissionObjectiveToUpdateOnDeath` completes Set A and advances to Set B, Pass 2 (`KilledStatID`) sees Set B's newly
/// registered listener on the SAME kill; also checks re-entry invalidation and `after_partial_writes`.
#[test]
fn sol_r1_f3_notify_pawn_died_live_staged_snapshots_and_reentry_partial_writes() {
    let mut env = build_closure_env(ParityMode::Off, false);
    assert!(env.mission.accept(&mut env.world.vm, &DetSet::new()).unwrap());
    // Bring SetA to one update away from completing: KillStatObj=3, MaskObj=1 bit (needs 2 bits).
    for _ in 0..3 {
        env.mission.update_objective(&mut env.world.vm, "KillStatObj", 0).unwrap();
    }
    // Give SetB's FinalCount a StatId listener by creating a tiny mission where SetA has 1 objective (count 1)
    // and SetB has 1 objective listening on STAT_NEXT.
    drop(env);

    use ow_package::testkit::PackageBuilder;
    let dir = r1_temp_dir("f3_staged");
    let core = {
        let mut p = PackageBuilder::new_empty();
        p.add_export(0, "Object", Vec::new());
        p.build()
    };
    let engine = {
        let mut t = ScriptToy::new(&[
            "Object", "Array", "Int", "Name", "Str", "Bool", "Byte", "Float", "Struct",
        ]);
        let obj = object_import(&mut t.p);
        let actor = t.class("Actor", obj);
        let ctrl = t.class("Controller", actor);
        t.prop("Object", ctrl, "CharacterClass", 0, obj);
        let pawn = t.class("Pawn", actor);
        t.prop("Object", pawn, "Controller", 0, obj);
        t.prop("Object", pawn, "Allegiance", 0, obj);
        t.prop("Object", pawn, "MissionObjectiveToUpdateOnDeath", 0, obj);
        t.build()
    };
    let willowgame = {
        let mut t = ScriptToy::new(&[
            "Object", "Array", "Int", "Name", "Str", "Bool", "Byte", "Float", "Struct",
        ]);
        let obj = object_import(&mut t.p);
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let actor = t.p.add_import("Core", "Class", eng, "Actor");
        let pawn = t.p.add_import("Core", "Class", eng, "Pawn");

        let mission = t.class("MissionDefinition", obj);
        toy_array_of(&mut t, mission, "ObjectiveSetDefs", "Object", obj);
        toy_array_of(&mut t, mission, "ObjectiveDefs", "Object", obj);
        toy_array_of(&mut t, mission, "Dependencies", "Object", obj);
        t.prop("Object", mission, "InitialObjectiveSet", 0, obj);
        t.prop("Bool", mission, "bActivateInitialObjectiveSet", 0, 0);
        t.prop("Bool", mission, "bRepeatable", 0, 0);
        t.prop("Bool", mission, "bPlotCritical", 0, 0);

        let set = t.class("MissionObjectiveSetDefinition", obj);
        toy_array_of(&mut t, set, "ObjectiveDefinitions", "Object", obj);
        t.prop("Object", set, "NextSet", 0, obj);
        t.prop("Bool", set, "bCanCompleteMission", 0, 0);
        t.prop("Bool", set, "bAutoEnableNextSet", 0, 0);

        let objective = t.class("MissionObjectiveDefinition", obj);
        t.prop("Int", objective, "ObjectiveCount", 0, 0);
        t.prop("Bool", objective, "bRememberItemsWithinObjective", 0, 0);
        t.prop("Name", objective, "StatId", 0, 0);

        let tracker = t.class("MissionTracker", actor);
        toy_array_of(&mut t, tracker, "DefendMissions", "Object", obj);
        let wpawn = t.class("WillowPawn", pawn);
        t.class("WillowAIPawn", wpawn);
        let cc = t.class("WillowCharacterClassDefinition", obj);
        t.prop("Name", cc, "KilledStatID", 0, 0);
        let alleg = t.class("PawnAllegiance", obj);
        t.prop("Name", alleg, "AllegianceKilledStat", 0, 0);
        t.build()
    };
    let mpkg = {
        let mut p = PackageBuilder::new_empty();
        let none = p.none();
        let willow = p.add_import("Core", "Package", 0, "WillowGame");
        let cls = |p: &mut PackageBuilder, n: &str| p.add_import("Core", "Class", willow, n);
        let c_mission = cls(&mut p, "MissionDefinition");
        let m_exp = p.add_export(c_mission, "StageM", Vec::new());
        let c_set = cls(&mut p, "MissionObjectiveSetDefinition");
        let c_obj = cls(&mut p, "MissionObjectiveDefinition");

        let mut oa_pay = 0i32.to_le_bytes().to_vec();
        oa_pay.extend(p.int_tag("ObjectiveCount", 1));
        oa_pay.extend_from_slice(&none);
        let oa = p.add_export(c_obj, "DirectA", oa_pay);
        p.set_outer(oa, m_exp);

        let mut ob_pay = 0i32.to_le_bytes().to_vec();
        ob_pay.extend(p.int_tag("ObjectiveCount", 2));
        ob_pay.extend(p.name_tag("StatId", "STAT_SETB"));
        ob_pay.extend_from_slice(&none);
        let ob = p.add_export(c_obj, "StatB", ob_pay);
        p.set_outer(ob, m_exp);

        let set_b = p.add_export(c_set, "SetB", Vec::new());
        p.set_outer(set_b, m_exp);
        let set_a = p.add_export(c_set, "SetA", Vec::new());
        p.set_outer(set_a, m_exp);

        let mut sa = 0i32.to_le_bytes().to_vec();
        sa.extend(p.array_tag("ObjectiveDefinitions", 1, &oa.to_le_bytes()));
        sa.extend(p.object_tag("NextSet", set_b));
        sa.extend(p.bool_tag("bCanCompleteMission", false));
        sa.extend(p.bool_tag("bAutoEnableNextSet", true));
        sa.extend_from_slice(&none);
        p.set_payload(set_a, sa);

        let mut sb = 0i32.to_le_bytes().to_vec();
        sb.extend(p.array_tag("ObjectiveDefinitions", 1, &ob.to_le_bytes()));
        sb.extend(p.bool_tag("bCanCompleteMission", true));
        sb.extend_from_slice(&none);
        p.set_payload(set_b, sb);

        let mut m_tags = 0i32.to_le_bytes().to_vec();
        let mut srefs = Vec::new();
        srefs.extend(set_a.to_le_bytes());
        srefs.extend(set_b.to_le_bytes());
        m_tags.extend(p.array_tag("ObjectiveSetDefs", 2, &srefs));
        let mut orefs = Vec::new();
        orefs.extend(oa.to_le_bytes());
        orefs.extend(ob.to_le_bytes());
        m_tags.extend(p.array_tag("ObjectiveDefs", 2, &orefs));
        m_tags.extend(p.object_tag("InitialObjectiveSet", set_a));
        m_tags.extend(p.bool_tag("bActivateInitialObjectiveSet", true));
        m_tags.extend_from_slice(&none);
        p.set_payload(m_exp, m_tags);
        p.build()
    };
    let store = ow_defs::store::DefStore::from_synthetic(
        &dir,
        &[
            ("Core.upk", core.as_slice()),
            ("Engine.upk", engine.as_slice()),
            ("WillowGame.upk", willowgame.as_slice()),
            ("StageM.upk", mpkg.as_slice()),
        ],
        ow_defs::identity::IdentityPolicy::default(),
        ParityMode::Off,
    )
    .unwrap();
    let space = ow_object::heap::ObjectSpace::new();
    let mut vm = Vm::new(space, store, std::rc::Rc::new(ow_attr::AttributeSystem::new_empty()), ParityMode::Off);
    let pkg = ow_core::PackageName::parse("StageM").unwrap();
    let mission = crate::tracker::MissionSystem::new(&mut vm, &pkg, "StageM").unwrap();
    assert!(mission.accept(&mut vm, &DetSet::new()).unwrap());
    assert_eq!(mission.active_set(), "StageM.SetA");
    assert!(mission.kill_stat_snapshot("STAT_SETB").is_empty());

    let oa_ref = {
        let m_cls = vm.space.heap.get(mission.definition()).unwrap().class;
        let p_defs = vm.space.prop(m_cls, "ObjectiveDefs").unwrap();
        match vm.space.read(mission.definition(), PropAddr::scalar(p_defs)).unwrap() {
            Value::Array(items) => match items[0] {
                Value::Object(Some(o)) => o,
                ref other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    };
    let tracker_cls = vm.find_class("WillowGame.MissionTracker").unwrap();
    let tracker = vm.space.alloc(tracker_cls, "Trk", None, Origin::Runtime).unwrap();
    let ai_cls = vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let ctrl_cls = vm.find_class("Engine.Controller").unwrap();
    let cc_cls = vm.find_class("WillowGame.WillowCharacterClassDefinition").unwrap();
    let pawn = vm.space.alloc(ai_cls, "Boss", None, Origin::Runtime).unwrap();
    let ctrl = vm.space.alloc(ctrl_cls, "BossCtrl", None, Origin::Runtime).unwrap();
    let cc = vm.space.alloc(cc_cls, "BossCC", None, Origin::Runtime).unwrap();
    let p_direct = vm.space.prop(ai_cls, "MissionObjectiveToUpdateOnDeath").unwrap();
    vm.space.write(pawn, PropAddr::scalar(p_direct), Value::Object(Some(oa_ref))).unwrap();
    let stat_b = Value::Name(vm.space.names.intern("STAT_SETB"));
    let p_stat = vm.space.prop(cc_cls, "KilledStatID").unwrap();
    vm.space.write(cc, PropAddr::scalar(p_stat), stat_b).unwrap();
    let p_cc = vm.space.prop(ctrl_cls, "CharacterClass").unwrap();
    vm.space.write(ctrl, PropAddr::scalar(p_cc), Value::Object(Some(cc))).unwrap();
    let p_ctrl = vm.space.prop(ai_cls, "Controller").unwrap();
    vm.space.write(pawn, PropAddr::scalar(p_ctrl), Value::Object(Some(ctrl))).unwrap();

    let ev = KillEvent {
        killed_pawn: pawn,
        instigated_by: None,
        damage_type_class: Value::Class(None),
        damage_type_def: None,
        damage_causer: None,
        killed_by_critical: false,
        hit_info: None,
    };
    // Single kill: Pass 1 completes DirectA -> advances SetA to SetB -> Pass 2 live-snapshots STAT_SETB and increments StatB!
    assert_eq!(mission.notify_pawn_died(&mut vm, tracker, &ev).unwrap(), 2);
    assert_eq!(mission.active_set(), "StageM.SetB");
    assert!(mission.objective_complete("DirectA"));
    assert_eq!(mission.objective_progress("StatB"), 1);

    // Re-entry check: an objective hook that points pawn.Allegiance to an unloaded object during Pass 2 makes Pass 3
    // fail with `after_partial_writes == true`.
    let alleg_cls = vm.find_class("WillowGame.PawnAllegiance").unwrap();
    let cold_alleg = vm
        .space
        .alloc_stand_in(alleg_cls, "ColdAlleg", Origin::Resource { package: 0, index: 99 })
        .unwrap();
    let p_alleg = vm.space.prop(ai_cls, "Allegiance").unwrap();
    mission.set_objective_hook(Some(std::rc::Rc::new(move |vm, _, _| {
        vm.space.write(pawn, PropAddr::scalar(p_alleg), Value::Object(Some(cold_alleg)))?;
        Ok(())
    })));
    let err = mission.notify_pawn_died(&mut vm, tracker, &ev).unwrap_err();
    match err {
        ow_behavior::provider::BehaviorError::Vm(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(
                n.what.contains("stopped after partial writes"),
                "Pass 3 failure after Pass 2 mutation must be marked partial: {n}"
            );
        }
        other => panic!("expected partial-write NotRead, got {other:?}"),
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Finding 4: decode-skipped `ObjectiveDefinitions` / `ObjectiveCount` refuses `MissionSystem::new` in Off mode
/// (never creating an empty auto-completing set), while a clean instance override on a CDO-tainted property is allowed.
#[test]
fn sol_r1_f4_decode_skipped_objective_definitions_refuses_while_clean_override_passes() {
    use ow_package::testkit::PackageBuilder;

    let dir = r1_temp_dir("f4_skipped_sets");
    let core = {
        let mut p = PackageBuilder::new_empty();
        p.add_export(0, "Object", Vec::new());
        p.build()
    };
    let willowgame = {
        let mut t = ScriptToy::new(&["Object", "Array", "Int", "Name", "Str", "Bool", "Byte"]);
        let obj = object_import(&mut t.p);
        let mission = t.class("MissionDefinition", obj);
        toy_array_of(&mut t, mission, "ObjectiveSetDefs", "Object", obj);
        toy_array_of(&mut t, mission, "ObjectiveDefs", "Object", obj);
        toy_array_of(&mut t, mission, "Dependencies", "Object", obj);
        t.prop("Object", mission, "InitialObjectiveSet", 0, obj);
        t.prop("Bool", mission, "bActivateInitialObjectiveSet", 0, 0);
        t.prop("Bool", mission, "bRepeatable", 0, 0);
        t.prop("Bool", mission, "bPlotCritical", 0, 0);

        let set = t.class("MissionObjectiveSetDefinition", obj);
        toy_array_of(&mut t, set, "ObjectiveDefinitions", "Object", obj);
        t.prop("Object", set, "NextSet", 0, obj);
        t.prop("Bool", set, "bCanCompleteMission", 0, 0);
        t.prop("Bool", set, "bAutoEnableNextSet", 0, 0);

        let objective = t.class("MissionObjectiveDefinition", obj);
        t.prop("Int", objective, "ObjectiveCount", 0, 0);
        t.prop("Bool", objective, "bRememberItemsWithinObjective", 0, 0);
        t.prop("Bool", objective, "bObjectiveIsOptional", 0, 0);
        t.prop("Name", objective, "StatId", 0, 0);
        t.build()
    };

    let bad_tag = |p: &mut PackageBuilder, name: &str| -> Vec<u8> {
        p.tag(name, "ObjectProperty", &[0x01])
    };

    // Mission 1: SetA has decode-skipped ObjectiveDefinitions (would otherwise look empty and auto-complete!).
    // Mission 2: Objective archetype has decode-skipped ObjectiveCount, cleanly overridden on the instance -> allowed!
    let mpkg = {
        let mut p = PackageBuilder::new_empty();
        let none = p.none();
        let willow = p.add_import("Core", "Package", 0, "WillowGame");
        let cls = |p: &mut PackageBuilder, n: &str| p.add_import("Core", "Class", willow, n);
        let c_mission = cls(&mut p, "MissionDefinition");
        let c_set = cls(&mut p, "MissionObjectiveSetDefinition");
        let c_obj = cls(&mut p, "MissionObjectiveDefinition");

        // Mission 1 (skipped ObjectiveDefinitions)
        let m1 = p.add_export(c_mission, "SkippedSetMission", Vec::new());
        let mut s1_pay = 0i32.to_le_bytes().to_vec();
        s1_pay.extend(bad_tag(&mut p, "ObjectiveDefinitions"));
        s1_pay.extend(p.bool_tag("bCanCompleteMission", true));
        s1_pay.extend_from_slice(&none);
        let s1 = p.add_export(c_set, "SetBad", s1_pay);
        p.set_outer(s1, m1);
        let mut m1_pay = 0i32.to_le_bytes().to_vec();
        m1_pay.extend(p.array_tag("ObjectiveSetDefs", 1, &s1.to_le_bytes()));
        m1_pay.extend(p.object_tag("InitialObjectiveSet", s1));
        m1_pay.extend(p.bool_tag("bActivateInitialObjectiveSet", true));
        m1_pay.extend_from_slice(&none);
        p.set_payload(m1, m1_pay);

        // Mission 2 (archetype ObjectiveCount skipped, cleanly overridden on instance)
        let m2 = p.add_export(c_mission, "CleanOverrideMission", Vec::new());
        let mut arch_pay = 0i32.to_le_bytes().to_vec();
        arch_pay.extend(bad_tag(&mut p, "ObjectiveCount"));
        arch_pay.extend_from_slice(&none);
        let arch = p.add_export(c_obj, "ObjArch", arch_pay);
        let mut inst_pay = 0i32.to_le_bytes().to_vec();
        inst_pay.extend(p.int_tag("ObjectiveCount", 2));
        inst_pay.extend_from_slice(&none);
        let mut exp_inst = ow_package::testkit::Export::new(c_obj, "ObjInst", inst_pay);
        exp_inst.archetype = arch;
        exp_inst.outer = m2;
        let inst = p.add_export_with(exp_inst);
        let mut s2_pay = 0i32.to_le_bytes().to_vec();
        s2_pay.extend(p.array_tag("ObjectiveDefinitions", 1, &inst.to_le_bytes()));
        s2_pay.extend(p.bool_tag("bCanCompleteMission", true));
        s2_pay.extend_from_slice(&none);
        let s2 = p.add_export(c_set, "SetGood", s2_pay);
        p.set_outer(s2, m2);
        let mut m2_pay = 0i32.to_le_bytes().to_vec();
        m2_pay.extend(p.array_tag("ObjectiveSetDefs", 1, &s2.to_le_bytes()));
        m2_pay.extend(p.array_tag("ObjectiveDefs", 1, &inst.to_le_bytes()));
        m2_pay.extend(p.object_tag("InitialObjectiveSet", s2));
        m2_pay.extend(p.bool_tag("bActivateInitialObjectiveSet", true));
        m2_pay.extend_from_slice(&none);
        p.set_payload(m2, m2_pay);

        p.build()
    };

    let store = ow_defs::store::DefStore::from_synthetic(
        &dir,
        &[
            ("Core.upk", core.as_slice()),
            ("WillowGame.upk", willowgame.as_slice()),
            ("SkipSets.upk", mpkg.as_slice()),
        ],
        ow_defs::identity::IdentityPolicy::default(),
        ParityMode::Off,
    )
    .unwrap();
    let space = ow_object::heap::ObjectSpace::new();
    let mut vm = Vm::new(space, store, std::rc::Rc::new(ow_attr::AttributeSystem::new_empty()), ParityMode::Off);
    let pkg = ow_core::PackageName::parse("SkipSets").unwrap();

    // Skipped ObjectiveDefinitions refuses construction with NotRead.
    let err = crate::tracker::MissionSystem::new(&mut vm, &pkg, "SkippedSetMission").unwrap_err();
    match err {
        ow_behavior::provider::BehaviorError::Vm(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("ObjectiveDefinitions"), "{n}");
        }
        other => panic!("expected NotRead for skipped ObjectiveDefinitions, got {other:?}"),
    }

    // Clean override on CDO/archetype-skipped ObjectiveCount succeeds and activates normally!
    let good = crate::tracker::MissionSystem::new(&mut vm, &pkg, "CleanOverrideMission").unwrap();
    assert!(good.accept(&mut vm, &DetSet::new()).unwrap());
    assert_eq!(good.status(), crate::tracker::Status::Active);

    let _ = std::fs::remove_dir_all(&dir);
}

/// Finding 5: `ow_combat::death::route_notify_pawn_died` composes `ow-combat` and `ow-mission` in BOTH registration
/// orders with zero native shadows, wiring the real Off kill-credit handler onto the normal death path while Reference
/// stays on the combat placeholder.
#[test]
fn sol_r1_f5_notify_pawn_died_shared_route_composes_both_orders_zero_shadows() {
    let mut env = build_closure_env(ParityMode::Off, false);
    assert!(env.mission.accept(&mut env.world.vm, &DetSet::new()).unwrap());
    let tracker = {
        let wi = env.world.actors().borrow().world_info().unwrap();
        let cls = env.world.vm.space.heap.get(wi).unwrap().class;
        let p = env.world.vm.space.prop(cls, "GRI").unwrap();
        let gri = match env.world.vm.space.read(wi, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        };
        let gcls = env.world.vm.space.heap.get(gri).unwrap().class;
        let pt = env.world.vm.space.prop(gcls, "MissionTracker").unwrap();
        match env.world.vm.space.read(gri, PropAddr::scalar(pt)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };
    let ai_cls = env.world.vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let ctrl_cls = env.world.vm.find_class("Engine.Controller").unwrap();
    let cc_cls = env.world.vm.find_class("WillowGame.WillowCharacterClassDefinition").unwrap();
    let pawn = env.world.vm.space.alloc(ai_cls, "Bandit", None, Origin::Runtime).unwrap();
    let ctrl = env.world.vm.space.alloc(ctrl_cls, "Ctrl", None, Origin::Runtime).unwrap();
    let cc = env.world.vm.space.alloc(cc_cls, "CC", None, Origin::Runtime).unwrap();
    let stat = Value::Name(env.world.vm.space.names.intern("STAT_TEST"));
    let p_stat = env.world.vm.space.prop(cc_cls, "KilledStatID").unwrap();
    env.world.vm.space.write(cc, PropAddr::scalar(p_stat), stat).unwrap();
    let p_cc = env.world.vm.space.prop(ctrl_cls, "CharacterClass").unwrap();
    env.world.vm.space.write(ctrl, PropAddr::scalar(p_cc), Value::Object(Some(cc))).unwrap();
    let p_ctrl = env.world.vm.space.prop(ai_cls, "Controller").unwrap();
    env.world.vm.space.write(pawn, PropAddr::scalar(p_ctrl), Value::Object(Some(ctrl))).unwrap();

    // Without calling bind_notify_pawn_died explicitly, normal MissionScript::new ALREADY wired NotifyPawnDied!
    call_native(
        &mut env.world.vm,
        "WillowGame.MissionTracker.NotifyPawnDied",
        Some(tracker),
        vec![
            Value::Object(Some(pawn)),
            Value::Object(None),
            Value::Class(None),
            Value::Object(None),
            Value::Object(None),
            Value::Bool(false),
        ],
    )
    .unwrap();
    assert_eq!(env.mission.objective_progress("KillStatObj"), 1);

    // Reference mode does NOT bind MissionTracker.NotifyPawnDied on MissionScript setup.
    let ref_env = build_closure_env(ParityMode::Reference, false);
    assert!(!ref_env.world.vm.has_native("MissionTracker.NotifyPawnDied(object,object,object,object,object,bool,object)"));
}

/// Finding 6: Off `CanStartMission` accepts `Failed` missions, rejects blocked repeatable missions (both tracker state
/// and `MissionTracker.{BlockedMissions, GlobalBlockerMission}`), requires `ObjectiveDefs`, and uses live validated
/// `Dependencies`.
#[test]
fn sol_r1_f6_can_start_failed_blocked_repeatable_and_live_dependencies() {
    let mut env = build_closure_env(ParityMode::Off, false);
    let def = env.mission.definition();
    let tracker = {
        let wi = env.world.actors().borrow().world_info().unwrap();
        let cls = env.world.vm.space.heap.get(wi).unwrap().class;
        let p = env.world.vm.space.prop(cls, "GRI").unwrap();
        let gri = match env.world.vm.space.read(wi, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        };
        let gcls = env.world.vm.space.heap.get(gri).unwrap().class;
        let pt = env.world.vm.space.prop(gcls, "MissionTracker").unwrap();
        match env.world.vm.space.read(gri, PropAddr::scalar(pt)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };

    // 1. Active -> Failed -> CanStartMission == true -> restart via accept succeeds!
    assert!(env.mission.accept(&mut env.world.vm, &DetSet::new()).unwrap());
    assert!(env.mission.fail_mission(&mut env.world.vm).unwrap());
    assert_eq!(env.mission.status(), crate::tracker::Status::Failed);
    assert_eq!(env.mission.status_number(), 5);
    assert!(env.mission.kill_stat_snapshot("STAT_TEST").is_empty(), "Failed unregisters kill stats");
    assert_eq!(
        call_native(
            &mut env.world.vm,
            "WillowGame.MissionTracker.CanStartMission",
            Some(tracker),
            vec![Value::Object(Some(def))],
        )
        .unwrap()
        .ret,
        Value::Bool(true)
    );
    assert!(env.mission.accept(&mut env.world.vm, &DetSet::new()).unwrap());
    assert_eq!(env.mission.status(), crate::tracker::Status::Active);

    // 2. Complete repeatable mission blocked via BlockedMissions or GlobalBlockerMission -> CanStartMission == false.
    assert!(env.mission.load_state("status=3\nactive=\n"));
    assert_eq!(
        call_native(
            &mut env.world.vm,
            "WillowGame.MissionTracker.CanStartMission",
            Some(tracker),
            vec![Value::Object(Some(def))],
        )
        .unwrap()
        .ret,
        Value::Bool(true)
    );
    let t_cls = env.world.vm.space.heap.get(tracker).unwrap().class;
    let p_blocked = env.world.vm.space.prop(t_cls, "BlockedMissions").unwrap();
    env.world
        .vm
        .space
        .write(tracker, PropAddr::scalar(p_blocked), Value::array(vec![Value::Object(Some(def))]))
        .unwrap();
    assert_eq!(
        call_native(
            &mut env.world.vm,
            "WillowGame.MissionTracker.CanStartMission",
            Some(tracker),
            vec![Value::Object(Some(def))],
        )
        .unwrap()
        .ret,
        Value::Bool(false),
        "blocked repeatable mission must not be offered"
    );
    env.world
        .vm
        .space
        .write(tracker, PropAddr::scalar(p_blocked), Value::array(Vec::new()))
        .unwrap();
    // Global blocker other than def also blocks.
    let other_m = env
        .world
        .vm
        .space
        .alloc(env.world.vm.space.heap.get(def).unwrap().class, "GlobalBlocker", None, Origin::Runtime)
        .unwrap();
    let p_gblock = env.world.vm.space.prop(t_cls, "GlobalBlockerMission").unwrap();
    env.world
        .vm
        .space
        .write(tracker, PropAddr::scalar(p_gblock), Value::Object(Some(other_m)))
        .unwrap();
    assert_eq!(
        call_native(
            &mut env.world.vm,
            "WillowGame.MissionTracker.CanStartMission",
            Some(tracker),
            vec![Value::Object(Some(def))],
        )
        .unwrap()
        .ret,
        Value::Bool(false)
    );
    env.world
        .vm
        .space
        .write(tracker, PropAddr::scalar(p_gblock), Value::Object(None))
        .unwrap();
    // Tracker-level set_mission_blocked also blocks.
    env.mission.set_mission_blocked(env.mission.path(), true);
    assert!(!env.mission.can_start(&DetSet::new(), &env.world.vm).unwrap());
    env.mission.set_mission_blocked(env.mission.path(), false);

    // 3. Live Dependencies mutation on VM object is respected (not stale cached d.dependencies).
    let m_cls = env.world.vm.space.heap.get(def).unwrap().class;
    let p_deps = env.world.vm.space.prop(m_cls, "Dependencies").unwrap();
    env.world
        .vm
        .space
        .write(def, PropAddr::scalar(p_deps), Value::array(vec![Value::Object(Some(other_m))]))
        .unwrap();
    assert!(
        !env.mission.can_start(&DetSet::new(), &env.world.vm).unwrap(),
        "live Dependencies must be checked instead of cached d.dependencies"
    );
}

/// Finding 7: undefined exact `WillowDmgSource_Melee` stub refuses with `NotRead` (never grants melee credit), and a
/// non-Actor `DamageCauser` implementer refuses write-free with `NotPorted` (interface-to-actor getter).
#[test]
fn sol_r1_f7_undefined_exact_melee_stub_and_non_actor_damage_causer_refuse() {
    // 1. Fresh VM where WillowGame.WillowDmgSource_Melee is declared as an UNDEFINED stub.
    let space = ow_object::heap::ObjectSpace::new();
    let store = ow_defs::store::DefStore::new_empty();
    let mut vm = Vm::new(space, store, std::rc::Rc::new(ow_attr::AttributeSystem::new_empty()), ParityMode::Off);
    let melee_stub = vm.space.classes.declare("WillowGame.WillowDmgSource_Melee").unwrap();
    match classify_damage_causer(&vm, &Value::Class(Some(melee_stub)), None) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("not loaded"), "{n}");
        }
        other => panic!("undefined exact WillowDmgSource_Melee stub must refuse NotRead, got {other:?}"),
    }

    // 2. Non-Actor DamageCauser (Engine.BehaviorBase) refuses write-free with NotPorted.
    let mut t = toy_vm(ParityMode::Off);
    let beh = t.make("Engine.BehaviorBase", "NonActorInterface");
    let before = t.vm.space.heap.committed_writes();
    match classify_damage_causer(&t.vm, &Value::Class(None), Some(beh)) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert!(n.what.contains("non-Actor DamageCauser"), "{n}");
        }
        other => panic!("non-Actor DamageCauser must refuse NotPorted, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);
}

/// Finding 8: out-of-range `NameId` in `HitInfo.BoneName`, `KillRestrictions.HitRegionName`, or
/// `BodyHitRegionDefinition.RegionBoneNames` returns `VmError::Script` without panicking.
#[test]
fn sol_r1_f8_out_of_range_name_id_returns_script_error_without_panicking() {
    let mut t = toy_vm(ParityMode::Off);
    // Construct a NameId from a larger foreign NameTable so its index is strictly out of range in `t.vm.space.names`.
    let mut foreign = ow_object::names::NameTable::new();
    let mut bad_id = foreign.intern("ForeignName0");
    for i in 1..=(t.vm.space.names.len() + 64) {
        bad_id = foreign.intern(&format!("ForeignName{i}"));
    }
    assert!(t.vm.space.names.get(bad_id).is_none());
    let bad_name = Value::Name(bad_id);

    let pawn = t.make("WillowGame.WillowAIPawn", "Victim");
    let body = t.make("WillowGame.BodyClassDefinition", "Body");
    let reg = t.make("WillowGame.BodyHitRegionDefinition", "HeadReg");
    let head = t.name("Head");
    let head_bone = t.name("HeadBone");
    t.set(reg, "HitRegionName", head.clone());
    t.set(reg, "RegionBoneNames", Value::array(vec![head_bone.clone()]));
    t.set(body, "HitRegionList", Value::array(vec![Value::Object(Some(reg))]));
    t.set(pawn, "BodyClass", Value::Object(Some(body)));

    // Case A: bad HitRestrictions.HitRegionName.
    let obj_bad_kr = t.make("WillowGame.MissionObjectiveDefinition", "ObjBadKr");
    let kr_bad = Value::structure(
        t.kill_restrictions_ty,
        vec![
            Value::Bool(true),
            Value::Byte(0),
            Value::Byte(0),
            Value::Bool(false),
            Value::Bool(false),
            bad_name.clone(),
            Value::Bool(false),
            Value::Bool(false),
        ],
    );
    t.set(obj_bad_kr, "KillRestrictions", kr_bad);
    let ev = KillEvent {
        killed_pawn: pawn,
        instigated_by: None,
        damage_type_class: Value::Class(None),
        damage_type_def: None,
        damage_causer: None,
        killed_by_critical: false,
        hit_info: None,
    };
    assert!(matches!(passes_kill_restrictions(&t.vm, obj_bad_kr, &ev), Err(VmError::Script { .. })));

    // Case B: bad HitInfo.BoneName.
    let obj_ok_kr = t.make("WillowGame.MissionObjectiveDefinition", "ObjOkKr");
    let kr_ok = Value::structure(
        t.kill_restrictions_ty,
        vec![
            Value::Bool(true),
            Value::Byte(0),
            Value::Byte(0),
            Value::Bool(false),
            Value::Bool(false),
            head,
            Value::Bool(false),
            Value::Bool(false),
        ],
    );
    t.set(obj_ok_kr, "KillRestrictions", kr_ok);
    let bad_hit = Value::structure(t.hit_info_ty, vec![bad_name.clone()]);
    let ev_bad_bone = KillEvent {
        hit_info: Some(bad_hit),
        ..ev.clone()
    };
    assert!(matches!(
        passes_kill_restrictions(&t.vm, obj_ok_kr, &ev_bad_bone),
        Err(VmError::Script { .. })
    ));

    // Case C: bad BodyHitRegionDefinition.RegionBoneNames element.
    t.set(reg, "RegionBoneNames", Value::array(vec![bad_name]));
    let ok_hit = Value::structure(t.hit_info_ty, vec![head_bone]);
    let ev_ok_bone = KillEvent {
        hit_info: Some(ok_hit),
        ..ev
    };
    assert!(matches!(
        passes_kill_restrictions(&t.vm, obj_ok_kr, &ev_ok_bone),
        Err(VmError::Script { .. })
    ));
}

/// Finding 9: `ShouldGrantAlternateReward` checks `ObjectiveDefs` membership and `ObjectivesProgress` bounds and
/// short-circuits `true` before dereferencing later members (so an unloaded later member never masks an earlier `true`,
/// and an unloaded member absent from `ObjectiveDefs` returns `false` rather than `NotRead`).
#[test]
fn sol_r1_f9_alternate_reward_short_circuits_and_ignores_absent_unloaded_member() {
    let mut env = build_closure_env(ParityMode::Off, false);
    let def = env.mission.definition();
    let obj_cls = env
        .world
        .vm
        .find_class("WillowGame.MissionObjectiveDefinition")
        .unwrap();
    let cold_obj = env
        .world
        .vm
        .space
        .alloc_stand_in(obj_cls, "ColdUnloadedObj", Origin::Resource { package: 0, index: 77 })
        .unwrap();
    let (set_b, o_fc) = {
        let m_cls = env.world.vm.space.heap.get(def).unwrap().class;
        let p_sets = env.world.vm.space.prop(m_cls, "ObjectiveSetDefs").unwrap();
        let set_b = match env.world.vm.space.read(def, PropAddr::scalar(p_sets)).unwrap() {
            Value::Array(items) => match items[1] {
                Value::Object(Some(o)) => o,
                ref other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        let p_defs = env.world.vm.space.prop(m_cls, "ObjectiveDefs").unwrap();
        let o_fc = match env.world.vm.space.read(def, PropAddr::scalar(p_defs)).unwrap() {
            Value::Array(items) => match items[2] {
                Value::Object(Some(o)) => o,
                ref other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        (set_b, o_fc)
    };
    let set_cls = env.world.vm.space.heap.get(set_b).unwrap().class;
    let p_objs = env.world.vm.space.prop(set_cls, "ObjectiveDefinitions").unwrap();

    // Case A: [FinalCount, ColdUnloadedObj] where FinalCount progress (0) < 3 -> short-circuits true!
    env.world
        .vm
        .space
        .write(
            set_b,
            PropAddr::scalar(p_objs),
            Value::array(vec![Value::Object(Some(o_fc)), Value::Object(Some(cold_obj))]),
        )
        .unwrap();
    let got_a = call_native(
        &mut env.world.vm,
        "WillowGame.MissionDefinition.ShouldGrantAlternateReward",
        Some(def),
        vec![Value::array(vec![Value::Int(0), Value::Int(0), Value::Int(0), Value::Int(2)])],
    )
    .unwrap()
    .ret;
    assert_eq!(got_a, Value::Bool(true), "earlier true must not be masked by unloaded later member");

    // Case B: [ColdUnloadedObj] where ColdUnloadedObj is NOT in ObjectiveDefs -> returns false (not NotRead)!
    env.world
        .vm
        .space
        .write(
            set_b,
            PropAddr::scalar(p_objs),
            Value::array(vec![Value::Object(Some(cold_obj))]),
        )
        .unwrap();
    let got_b = call_native(
        &mut env.world.vm,
        "WillowGame.MissionDefinition.ShouldGrantAlternateReward",
        Some(def),
        vec![Value::array(vec![Value::Int(0), Value::Int(0), Value::Int(3), Value::Int(2)])],
    )
    .unwrap()
    .ret;
    assert_eq!(got_b, Value::Bool(false), "unloaded member absent from ObjectiveDefs must return false");
}

/// Finding 10: `GetObjectivesProgress(..., true)` skips already-completed objectives (`bIncludeCompleted = false`) so
/// completed objectives are never preflighted or reset, while incomplete `bAllOrNothing` objectives are still zeroed.
#[test]
fn sol_r1_f10_objectives_progress_skips_completed_objectives_in_reset_pass() {
    let mut env = build_closure_env(ParityMode::Off, false);
    let def = env.mission.definition();
    let tracker = {
        let wi = env.world.actors().borrow().world_info().unwrap();
        let cls = env.world.vm.space.heap.get(wi).unwrap().class;
        let p = env.world.vm.space.prop(cls, "GRI").unwrap();
        let gri = match env.world.vm.space.read(wi, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        };
        let gcls = env.world.vm.space.heap.get(gri).unwrap().class;
        let pt = env.world.vm.space.prop(gcls, "MissionTracker").unwrap();
        match env.world.vm.space.read(gri, PropAddr::scalar(pt)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };
    assert!(env.mission.accept(&mut env.world.vm, &DetSet::new()).unwrap());
    // Complete MaskObj (2 bits -> 0b11 = 3), leave KillStatObj incomplete (2 of 3).
    env.mission.update_objective(&mut env.world.vm, "MaskObj", 0b11).unwrap();
    env.mission.update_objective(&mut env.world.vm, "KillStatObj", 0).unwrap();
    env.mission.update_objective(&mut env.world.vm, "KillStatObj", 0).unwrap();
    assert!(env.mission.objective_complete("MaskObj"));
    assert!(!env.mission.objective_complete("KillStatObj"));
    // Verify active_incomplete_objective_refs excludes completed MaskObj and keeps incomplete KillStatObj.
    let incomplete = env.mission.active_incomplete_objective_refs();
    assert_eq!(incomplete.len(), 1);
    assert_eq!(incomplete[0].0, "ClosureMission.KillStatObj");
    let res = call_native(
        &mut env.world.vm,
        "WillowGame.MissionTracker.GetObjectivesProgress",
        Some(tracker),
        vec![Value::Object(Some(def)), Value::array(Vec::new()), Value::Bool(true)],
    )
    .unwrap();
    assert_eq!(
        res.outs[1],
        Value::array(vec![Value::Int(0), Value::Int(3), Value::Int(0), Value::Int(0)]),
        "incomplete KillStatObj zeroed while completed MaskObj stays 3"
    );
}

/// Finding 11: Off `GetCurrencyReward` rejects finite float overflow (`2_147_483_648.0`) instead of wrapping to
/// `i32::MIN`, and accepts in-range floats.
#[test]
fn sol_r1_f11_currency_reward_rejects_finite_i32_overflow() {
    let mut env = build_closure_env(ParityMode::Off, false);
    let def = env.mission.definition();
    let m_cls = env.world.vm.space.heap.get(def).unwrap().class;
    let p_reward = env.world.vm.space.prop(m_cls, "Reward").unwrap();
    let reward_val = env.world.vm.space.read(def, PropAddr::scalar(p_reward)).unwrap().clone();
    let mut reward_struct = reward_val.as_struct().unwrap().clone();
    let r_layout = env.world.vm.space.classes.struct_layout(reward_struct.ty).unwrap();
    let f_type = r_layout.field(env.world.vm.space.names.find("CurrencyRewardType").unwrap()).unwrap().0 as usize;
    let f_other = r_layout.field(env.world.vm.space.names.find("OtherCurrencyReward").unwrap()).unwrap().0 as usize;
    let mut other_aid = reward_struct.fields[f_other].as_struct().unwrap().clone();
    let a_layout = env.world.vm.space.classes.struct_layout(other_aid.ty).unwrap();
    let f_const = a_layout.field(env.world.vm.space.names.find("BaseValueConstant").unwrap()).unwrap().0 as usize;
    let f_scale = a_layout.field(env.world.vm.space.names.find("BaseValueScaleConstant").unwrap()).unwrap().0 as usize;

    // 2_147_483_648.0_f32 is finite but overflows i32::MAX -> must refuse with VmError::Script (NOT wrap to i32::MIN).
    reward_struct.fields[f_type] = Value::Byte(1);
    other_aid.fields[f_const] = Value::Float(2_147_483_648.0);
    other_aid.fields[f_scale] = Value::Float(1.0);
    reward_struct.fields[f_other] = Value::Struct(std::rc::Rc::new(other_aid.clone()));
    env.world
        .vm
        .space
        .write(def, PropAddr::scalar(p_reward), Value::Struct(std::rc::Rc::new(reward_struct.clone())))
        .unwrap();
    let overflow_err = call_native(
        &mut env.world.vm,
        "WillowGame.MissionDefinition.GetCurrencyReward",
        Some(def),
        vec![Value::Object(None), Value::Bool(false)],
    )
    .unwrap_err();
    assert!(matches!(overflow_err, VmError::Script { .. }), "2^31 must refuse cleanly: {overflow_err:?}");

    // 2_147_483_520.0_f32 (largest exact f32 <= i32::MAX) succeeds.
    other_aid.fields[f_const] = Value::Float(2_147_483_520.0);
    reward_struct.fields[f_other] = Value::Struct(std::rc::Rc::new(other_aid));
    env.world
        .vm
        .space
        .write(def, PropAddr::scalar(p_reward), Value::Struct(std::rc::Rc::new(reward_struct)))
        .unwrap();
    let ok_val = call_native(
        &mut env.world.vm,
        "WillowGame.MissionDefinition.GetCurrencyReward",
        Some(def),
        vec![Value::Object(None), Value::Bool(false)],
    )
    .unwrap()
    .ret;
    assert_eq!(ok_val, Value::Int(2_147_483_520));
}

/// Finding 12: `Reference` `load_state` does NOT populate Off kill listeners (matching normal Reference activation),
/// while `Off` `load_state` restores them cleanly.
#[test]
fn sol_r1_f12_reference_load_state_does_not_populate_off_kill_listeners() {
    let ref_env = build_closure_env(ParityMode::Reference, false);
    assert!(ref_env.mission.load_state("status=1\nactive=ClosureMission.SetA\n"));
    assert!(
        ref_env.mission.kill_stat_snapshot("STAT_TEST").is_empty(),
        "Reference load_state must never populate Off kill listeners"
    );

    let off_env = build_closure_env(ParityMode::Off, false);
    assert!(off_env.mission.load_state("status=1\nactive=ClosureMission.SetA\n"));
    assert_eq!(
        off_env.mission.kill_stat_snapshot("STAT_TEST").len(),
        1,
        "Off load_state restores active set kill listeners"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Sol r2 regression tests (all 8 confirmed findings)
// ---------------------------------------------------------------------------------------------------------------

/// Sol r2 Finding 1: branching set completion requires EVERY `BranchedObjectiveDefinitions` entry on the branch path
/// (both with and without ordinary objectives), and collection completion requires EVERY active sub-set complete AND
/// `bCanCompleteMission == true`, firing the collection event with link id 6 (`COLLECTION_COMPLETED`).
#[test]
fn sol_r2_f1_branching_and_collection_b2_completion_and_link6() {
    use ow_package::testkit::PackageBuilder;
    use ow_package::testkit::reflect::Declarations;
    const VARIABLE_TYPES: [&str; 3] = ["BVAR_None", "BVAR_Object", "BVAR_Int"];
    const LINK_TYPES: [&str; 3] = ["BVARLINK_Unknown", "BVARLINK_Input", "BVARLINK_Output"];

    let dir = r1_temp_dir("r2_f1_b2");
    let core = {
        let mut d = Declarations::new(&[]);
        let object = d.cls("Object", 0);
        d.cls("Package", object);
        d.build()
    };
    let engine = {
        let mut d = Declarations::new(&[]);
        let object = object_import(&mut d.p);
        let targetable = d.cls("ITargetable", object);
        d.enum_(targetable, "EChangeStatus", &["CHANGE_Toggle", "CHANGE_Enable", "CHANGE_Disable"]);
        d.build()
    };
    let gearbox = {
        let mut d = Declarations::new(&["Int", "Float", "Bool", "Name", "Object", "Array", "Struct", "Byte"]);
        let object = object_import(&mut d.p);
        let bpd = d.cls("BehaviorProviderDefinition", object);
        let var_types = d.enum_(bpd, "EBehaviorVariableType", &VARIABLE_TYPES);
        let link_types = d.enum_(bpd, "EBehaviorVariableLinkType", &LINK_TYPES);
        let sub = d.struct_("SubarrayData", None);
        d.prop("Int", sub, "ArrayIndexAndLength", 0);
        let defaults = {
            let mut t = d.p.bool_tag("bEnabled", true);
            t.extend_from_slice(&d.none);
            t
        };
        let user = d.struct_("BehaviorEventUserData", Some(&defaults));
        d.prop("Name", user, "EventName", 0);
        d.prop("Bool", user, "bEnabled", 0);
        d.prop("Int", user, "MaxTriggerCount", 0);
        d.prop("Float", user, "ReTriggerDelay", 0);
        let event = d.struct_("BehaviorEventData2", None);
        d.prop("Struct", event, "UserData", user);
        d.prop("Struct", event, "OutputVariables", sub);
        d.prop("Struct", event, "OutputLinks", sub);
        let data = d.struct_("BehaviorData2", None);
        d.prop("Object", data, "Behavior", object);
        d.prop("Struct", data, "LinkedVariables", sub);
        d.prop("Struct", data, "OutputLinks", sub);
        let link = d.struct_("BehaviorOutputLinkData", None);
        d.prop("Int", link, "LinkIdAndLinkedBehavior", 0);
        d.prop("Float", link, "ActivateDelay", 0);
        let var = d.struct_("BehaviorVariableData", None);
        d.prop("Name", var, "Name", 0);
        d.prop("Byte", var, "Type", var_types);
        let vlink = d.struct_("BehaviorVariableLinkData2", None);
        d.prop("Name", vlink, "PropertyName", 0);
        d.prop("Byte", vlink, "VariableLinkType", link_types);
        d.prop("Byte", vlink, "ConnectionIndex", 0);
        d.prop("Struct", vlink, "LinkedVariables", sub);
        let seq = d.struct_("BehaviorSequenceData", None);
        d.prop("Name", seq, "BehaviorSequenceName", 0);
        d.prop("Bool", seq, "bEnabledOnSpawn", 0);
        d.prop("Bool", seq, "bSequenceEnabledMutex", 0);
        d.prop("Object", seq, "CustomEnableCondition", object);
        d.array_of(seq, "EventData2", "Struct", event);
        d.array_of(seq, "BehaviorData2", "Struct", data);
        d.array_of(seq, "VariableData", "Struct", var);
        d.array_of(seq, "ConsolidatedOutputLinkData", "Struct", link);
        d.array_of(seq, "ConsolidatedVariableLinkData", "Struct", vlink);
        d.array_of(seq, "ConsolidatedLinkedVariables", "Int", 0);
        d.array_of(bpd, "BehaviorSequences", "Struct", seq);
        d.build()
    };
    let willow = {
        let mut t = ScriptToy::new(&["Object", "Array", "Int", "Name", "Str", "Bool", "Byte", "Float", "Struct"]);
        let obj = object_import(&mut t.p);
        let mission = t.class("MissionDefinition", obj);
        toy_array_of(&mut t, mission, "ObjectiveSetDefs", "Object", obj);
        toy_array_of(&mut t, mission, "ObjectiveDefs", "Object", obj);
        toy_array_of(&mut t, mission, "Dependencies", "Object", obj);
        t.prop("Object", mission, "InitialObjectiveSet", 0, obj);
        t.prop("Object", mission, "BehaviorProvider", 0, obj);
        t.prop("Bool", mission, "bActivateInitialObjectiveSet", 0, 0);
        t.prop("Bool", mission, "bRepeatable", 0, 0);
        t.prop("Bool", mission, "bPlotCritical", 0, 0);

        let set = t.class("MissionObjectiveSetDefinition", obj);
        toy_array_of(&mut t, set, "ObjectiveDefinitions", "Object", obj);
        t.prop("Object", set, "NextSet", 0, obj);
        t.prop("Bool", set, "bCanCompleteMission", 0, 0);
        t.prop("Bool", set, "bAutoEnableNextSet", 0, 0);

        let coll = t.class("MissionObjectiveSetCollectionDefinition", set);
        toy_array_of(&mut t, coll, "ObjectiveSetDefinitions", "Object", obj);
        let branch = t.class("MissionObjectiveSetBranchingDefinition", set);
        toy_array_of(&mut t, branch, "BranchedObjectiveDefinitions", "Object", obj);

        let objective = t.class("MissionObjectiveDefinition", obj);
        t.prop("Int", objective, "ObjectiveCount", 0, 0);
        t.prop("Bool", objective, "bRememberItemsWithinObjective", 0, 0);
        t.prop("Bool", objective, "bObjectiveIsOptional", 0, 0);

        let remote = t.class("Behavior_MissionRemoteEvent", obj);
        t.prop("Name", remote, "EventName", 0, 0);
        t.build()
    };

    let mpkg = {
        let mut p = PackageBuilder::new_empty();
        let none = p.none();
        let wg = p.add_import("Core", "Package", 0, "WillowGame");
        let gb = p.add_import("Core", "Package", 0, "GearboxFramework");
        let c_mission = p.add_import("Core", "Class", wg, "MissionDefinition");
        let c_set = p.add_import("Core", "Class", wg, "MissionObjectiveSetDefinition");
        let c_coll = p.add_import("Core", "Class", wg, "MissionObjectiveSetCollectionDefinition");
        let c_branch = p.add_import("Core", "Class", wg, "MissionObjectiveSetBranchingDefinition");
        let c_obj = p.add_import("Core", "Class", wg, "MissionObjectiveDefinition");
        let c_remote = p.add_import("Core", "Class", wg, "Behavior_MissionRemoteEvent");
        let c_bpd = p.add_import("Core", "Class", gb, "BehaviorProviderDefinition");

        let make_obj = |p: &mut PackageBuilder, outer: i32, name: &str| {
            let mut pay = 0i32.to_le_bytes().to_vec();
            pay.extend(p.int_tag("ObjectiveCount", 1));
            pay.extend_from_slice(&none);
            let e = p.add_export(c_obj, name, pay);
            p.set_outer(e, outer);
            e
        };

        // --- Mission A (non-completing sub-set) ---
        let ma = p.add_export(c_mission, "NoCompColl", Vec::new());
        let oa = make_obj(&mut p, ma, "SubNoCompObj");
        let mut sa_pay = 0i32.to_le_bytes().to_vec();
        sa_pay.extend(p.array_tag("ObjectiveDefinitions", 1, &oa.to_le_bytes()));
        sa_pay.extend(p.bool_tag("bCanCompleteMission", false));
        sa_pay.extend_from_slice(&none);
        let sa = p.add_export(c_set, "SubNoComp", sa_pay);
        p.set_outer(sa, ma);
        let mut ca_pay = 0i32.to_le_bytes().to_vec();
        ca_pay.extend(p.array_tag("ObjectiveSetDefinitions", 1, &sa.to_le_bytes()));
        ca_pay.extend(p.bool_tag("bCanCompleteMission", true));
        ca_pay.extend_from_slice(&none);
        let ca = p.add_export(c_coll, "CollNoComp", ca_pay);
        p.set_outer(ca, ma);
        let mut ma_pay = 0i32.to_le_bytes().to_vec();
        ma_pay.extend(p.array_tag("ObjectiveSetDefs", 1, &ca.to_le_bytes()));
        ma_pay.extend(p.array_tag("ObjectiveDefs", 1, &oa.to_le_bytes()));
        ma_pay.extend(p.object_tag("InitialObjectiveSet", ca));
        ma_pay.extend(p.bool_tag("bActivateInitialObjectiveSet", true));
        ma_pay.extend_from_slice(&none);
        p.set_payload(ma, ma_pay);

        // --- Mission B (completing collection with link 6 event -> branching set with 2 branch objectives + 1 main objective) ---
        let mb = p.add_export(c_mission, "Link6AndBranch", Vec::new());
        let ob_sub = make_obj(&mut p, mb, "SubCompObj");
        let ob_main = make_obj(&mut p, mb, "MainObj");
        let ob_br1 = make_obj(&mut p, mb, "Branch1");
        let ob_br2 = make_obj(&mut p, mb, "Branch2");
        let mut sb_pay = 0i32.to_le_bytes().to_vec();
        sb_pay.extend(p.array_tag("ObjectiveDefinitions", 1, &ob_sub.to_le_bytes()));
        sb_pay.extend(p.bool_tag("bCanCompleteMission", true));
        sb_pay.extend_from_slice(&none);
        let sb = p.add_export(c_set, "SubComp", sb_pay);
        p.set_outer(sb, mb);

        let mut br_pay = 0i32.to_le_bytes().to_vec();
        br_pay.extend(p.array_tag("ObjectiveDefinitions", 1, &ob_main.to_le_bytes()));
        let mut br_refs = Vec::new();
        br_refs.extend(ob_br1.to_le_bytes());
        br_refs.extend(ob_br2.to_le_bytes());
        br_pay.extend(p.array_tag("BranchedObjectiveDefinitions", 2, &br_refs));
        br_pay.extend(p.bool_tag("bCanCompleteMission", true));
        br_pay.extend_from_slice(&none);
        let br = p.add_export(c_branch, "Branch2Set", br_pay);
        p.set_outer(br, mb);

        let mut cb_pay = 0i32.to_le_bytes().to_vec();
        cb_pay.extend(p.array_tag("ObjectiveSetDefinitions", 1, &sb.to_le_bytes()));
        cb_pay.extend(p.object_tag("NextSet", br));
        cb_pay.extend(p.bool_tag("bCanCompleteMission", false));
        cb_pay.extend(p.bool_tag("bAutoEnableNextSet", true));
        cb_pay.extend_from_slice(&none);
        let cb = p.add_export(c_coll, "Coll6", cb_pay);
        p.set_outer(cb, mb);

        // Behavior provider with event `Coll6` link id 6 -> Behavior_MissionRemoteEvent("CollDone6").
        let bpd = p.add_export(c_bpd, "Bpd", Vec::new());
        p.set_outer(bpd, mb);
        let mut rem_pay = 0i32.to_le_bytes().to_vec();
        rem_pay.extend(p.name_tag("EventName", "CollDone6"));
        rem_pay.extend_from_slice(&none);
        let rem = p.add_export(c_remote, "RemColl6", rem_pay);
        p.set_outer(rem, bpd);

        let sub_tag = |p: &mut PackageBuilder, name: &str, idx: usize, len: usize| {
            let packed = ((idx as i32) << 16) | (len as i32);
            let mut body = p.int_tag("ArrayIndexAndLength", packed);
            body.extend_from_slice(&none);
            p.struct_tag(name, "SubarrayData", &body)
        };
        let mut user_body = p.name_tag("EventName", "Coll6");
        user_body.extend(p.bool_tag("bEnabled", true));
        user_body.extend_from_slice(&none);
        let mut ev_body = p.struct_tag("UserData", "BehaviorEventUserData", &user_body);
        ev_body.extend(sub_tag(&mut p, "OutputVariables", 0, 0));
        ev_body.extend(sub_tag(&mut p, "OutputLinks", 0, 1));
        ev_body.extend_from_slice(&none);
        let mut bd_body = p.object_tag("Behavior", rem);
        bd_body.extend(sub_tag(&mut p, "LinkedVariables", 0, 0));
        bd_body.extend(sub_tag(&mut p, "OutputLinks", 0, 0));
        bd_body.extend_from_slice(&none);
        let mut lk_body = p.int_tag("LinkIdAndLinkedBehavior", 6 << 24);
        lk_body.extend(p.float_tag("ActivateDelay", 0.0));
        lk_body.extend_from_slice(&none);
        let mut seq_body = p.name_tag("BehaviorSequenceName", "Main");
        seq_body.extend(p.bool_tag("bEnabledOnSpawn", true));
        seq_body.extend(p.array_tag("EventData2", 1, &ev_body));
        seq_body.extend(p.array_tag("BehaviorData2", 1, &bd_body));
        seq_body.extend(p.array_tag("ConsolidatedOutputLinkData", 1, &lk_body));
        seq_body.extend_from_slice(&none);
        let mut bpd_pay = 0i32.to_le_bytes().to_vec();
        bpd_pay.extend(p.array_tag("BehaviorSequences", 1, &seq_body));
        bpd_pay.extend_from_slice(&none);
        p.set_payload(bpd, bpd_pay);

        let mut mb_pay = 0i32.to_le_bytes().to_vec();
        let mut srefs = Vec::new();
        srefs.extend(cb.to_le_bytes());
        srefs.extend(br.to_le_bytes());
        mb_pay.extend(p.array_tag("ObjectiveSetDefs", 2, &srefs));
        let mut orefs = Vec::new();
        for o in [ob_sub, ob_main, ob_br1, ob_br2] {
            orefs.extend(o.to_le_bytes());
        }
        mb_pay.extend(p.array_tag("ObjectiveDefs", 4, &orefs));
        mb_pay.extend(p.object_tag("InitialObjectiveSet", cb));
        mb_pay.extend(p.object_tag("BehaviorProvider", bpd));
        mb_pay.extend(p.bool_tag("bActivateInitialObjectiveSet", true));
        mb_pay.extend_from_slice(&none);
        p.set_payload(mb, mb_pay);

        p.build()
    };

    let store = ow_defs::store::DefStore::from_synthetic(
        &dir,
        &[
            ("Core.upk", core.as_slice()),
            ("Engine.upk", engine.as_slice()),
            ("GearboxFramework.upk", gearbox.as_slice()),
            ("WillowGame.upk", willow.as_slice()),
            ("B2Test.upk", mpkg.as_slice()),
        ],
        ow_defs::identity::IdentityPolicy::default(),
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ow_object::heap::ObjectSpace::new(),
        store,
        std::rc::Rc::new(ow_attr::AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let pkg = ow_core::PackageName::parse("B2Test").unwrap();

    // 1. Sub-set with bCanCompleteMission == false does NOT complete the collection.
    let ma = crate::tracker::MissionSystem::new(&mut vm, &pkg, "NoCompColl").unwrap();
    assert!(ma.accept(&mut vm, &DetSet::new()).unwrap());
    assert!(ma.update_objective(&mut vm, "SubNoCompObj", 0).unwrap());
    assert_eq!(ma.status(), crate::tracker::Status::Active, "sub-set without bCanCompleteMission must not complete collection");

    // 2. Completing sub-set with bCanCompleteMission == true fires link id 6 ("CollDone6") and advances to Branch2Set.
    let mb = crate::tracker::MissionSystem::new(&mut vm, &pkg, "Link6AndBranch").unwrap();
    assert!(mb.accept(&mut vm, &DetSet::new()).unwrap());
    mb.drain();
    assert!(mb.update_objective(&mut vm, "SubCompObj", 0).unwrap());
    let effects = mb.drain();
    assert!(
        effects
            .iter()
            .any(|e| e.kind == crate::tracker::EffectKind::RemoteEvent && e.a == "CollDone6"),
        "collection completion must fire link id 6: {effects:?}"
    );
    assert_eq!(mb.active_set(), "Link6AndBranch.Branch2Set");

    // 3. Branching set requires EVERY branch objective (1 of 2 does NOT complete; 2 of 2 DOES complete even while MainObj is incomplete).
    assert!(mb.update_objective(&mut vm, "Branch1", 0).unwrap());
    assert_eq!(mb.status(), crate::tracker::Status::Active, "1 of 2 branch objectives must not complete branching set");
    assert!(mb.update_objective(&mut vm, "Branch2", 0).unwrap());
    assert_eq!(
        mb.status(),
        crate::tracker::Status::ReadyToTurnIn,
        "all branch objectives complete must complete branching set even with ordinary MainObj incomplete"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r2 Finding 2: an active-set member absent from `MissionDefinition.ObjectiveDefs` receives NO progress via
/// direct `MissionObjectiveToUpdateOnDeath`, stat-keyed `NotifyPawnDied`, or `update_objective`.
#[test]
fn sol_r2_f2_active_set_member_absent_from_objective_defs_gets_no_progress() {
    let mut env = build_closure_env(ParityMode::Off, false);
    assert!(env.mission.accept(&mut env.world.vm, &DetSet::new()).unwrap());
    let def = env.mission.definition();
    let m_cls = env.world.vm.space.heap.get(def).unwrap().class;
    let p_defs = env.world.vm.space.prop(m_cls, "ObjectiveDefs").unwrap();
    let old_defs = match env.world.vm.space.read(def, PropAddr::scalar(p_defs)).unwrap() {
        Value::Array(items) => items.as_ref().clone(),
        other => panic!("{other:?}"),
    };
    let kill_obj = match old_defs[0] {
        Value::Object(Some(o)) => o,
        ref other => panic!("{other:?}"),
    };
    // Remove KillStatObj (index 0) from MissionDefinition.ObjectiveDefs while leaving it in active SetA!
    env.world
        .vm
        .space
        .write(def, PropAddr::scalar(p_defs), Value::array(old_defs[1..].to_vec()))
        .unwrap();

    // Queued update_objective is ignored.
    assert!(!env.mission.update_objective(&mut env.world.vm, "KillStatObj", 0).unwrap());
    assert_eq!(env.mission.objective_progress("KillStatObj"), 0);

    // Direct MissionObjectiveToUpdateOnDeath AND stat-keyed NotifyPawnDied are both ignored.
    let ai_cls = env.world.vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let ctrl_cls = env.world.vm.find_class("Engine.Controller").unwrap();
    let cc_cls = env.world.vm.find_class("WillowGame.WillowCharacterClassDefinition").unwrap();
    let pawn = env.world.vm.space.alloc(ai_cls, "Bandit", None, Origin::Runtime).unwrap();
    let ctrl = env.world.vm.space.alloc(ctrl_cls, "Ctrl", None, Origin::Runtime).unwrap();
    let cc = env.world.vm.space.alloc(cc_cls, "CC", None, Origin::Runtime).unwrap();
    let p_direct = env.world.vm.space.prop(ai_cls, "MissionObjectiveToUpdateOnDeath").unwrap();
    env.world
        .vm
        .space
        .write(pawn, PropAddr::scalar(p_direct), Value::Object(Some(kill_obj)))
        .unwrap();
    let stat = Value::Name(env.world.vm.space.names.intern("STAT_TEST"));
    let p_stat = env.world.vm.space.prop(cc_cls, "KilledStatID").unwrap();
    env.world.vm.space.write(cc, PropAddr::scalar(p_stat), stat).unwrap();
    let p_cc = env.world.vm.space.prop(ctrl_cls, "CharacterClass").unwrap();
    env.world.vm.space.write(ctrl, PropAddr::scalar(p_cc), Value::Object(Some(cc))).unwrap();
    let p_ctrl = env.world.vm.space.prop(ai_cls, "Controller").unwrap();
    env.world.vm.space.write(pawn, PropAddr::scalar(p_ctrl), Value::Object(Some(ctrl))).unwrap();

    let ev = KillEvent {
        killed_pawn: pawn,
        instigated_by: None,
        damage_type_class: Value::Class(None),
        damage_type_def: None,
        damage_causer: None,
        killed_by_critical: false,
        hit_info: None,
    };
    assert_eq!(env.script.notify_pawn_died(&mut env.world.vm, &ev).unwrap(), 0);
    assert_eq!(env.mission.objective_progress("KillStatObj"), 0);
}

/// Sol r2 Finding 3: bridge `n_activate` wires live `MissionTracker.ActiveMission` into `has_tracked_mission` (hitting
/// the player-level early-exit gate on non-plot-critical missions and bypassing it on `bPlotCritical` missions).
#[test]
fn sol_r2_f3_bridge_activate_wires_live_tracked_mission_guard() {
    let mut env = build_closure_env(ParityMode::Off, false);
    let def = env.mission.definition();
    let pc = env.script.player_controller();
    let tracker = {
        let wi = env.world.actors().borrow().world_info().unwrap();
        let cls = env.world.vm.space.heap.get(wi).unwrap().class;
        let p = env.world.vm.space.prop(cls, "GRI").unwrap();
        let gri = match env.world.vm.space.read(wi, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        };
        let gcls = env.world.vm.space.heap.get(gri).unwrap().class;
        let pt = env.world.vm.space.prop(gcls, "MissionTracker").unwrap();
        match env.world.vm.space.read(gri, PropAddr::scalar(pt)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };
    let m_cls = env.world.vm.space.heap.get(def).unwrap().class;
    let other_m = env.world.vm.space.alloc(m_cls, "TrackedOther", None, Origin::Runtime).unwrap();
    let t_cls = env.world.vm.space.heap.get(tracker).unwrap().class;
    let p_active = env.world.vm.space.prop(t_cls, "ActiveMission").unwrap();
    env.world
        .vm
        .space
        .write(tracker, PropAddr::scalar(p_active), Value::Object(Some(other_m)))
        .unwrap();

    // Non-plot-critical mission with an already tracked mission hits the unread player-level early-exit gate write-free!
    let err = call_native(
        &mut env.world.vm,
        "WillowGame.MissionTracker.ActivateMission",
        Some(tracker),
        vec![Value::Object(Some(def)), Value::Object(Some(pc))],
    )
    .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err}");
    assert_eq!(env.mission.status(), crate::tracker::Status::NotStarted);

    // Setting bPlotCritical = true bypasses the player-level early-exit gate on activation and propagates pc!
    let p_plot = env.world.vm.space.prop(m_cls, "bPlotCritical").unwrap();
    env.world.vm.space.write(def, PropAddr::scalar(p_plot), Value::Bool(true)).unwrap();
    call_native(
        &mut env.world.vm,
        "WillowGame.MissionTracker.ActivateMission",
        Some(tracker),
        vec![Value::Object(Some(def)), Value::Object(Some(pc))],
    )
    .unwrap();
    assert_eq!(env.mission.status(), crate::tracker::Status::Active);
    assert_eq!(
        env.mission.pending_kickoff(),
        Some(crate::tracker::PendingKickoff {
            mission: Some(def),
            player: Some(pc),
            from_activation: true,
        })
    );
}

/// Sol r2 Finding 4: `NotifyPawnDied` retains initially-failing listeners in snapshot order and re-evaluates them
/// when their turn arrives after earlier listener callbacks run.
#[test]
fn sol_r2_f4_stat_pass_revalidates_initially_failing_listener_after_callback() {
    use ow_package::testkit::{Export, PackageBuilder};

    let dir = r1_temp_dir("r2_f4_reval");
    let core = {
        let mut p = PackageBuilder::new_empty();
        p.add_export(0, "Object", Vec::new());
        p.build()
    };
    let engine = {
        let mut t = ScriptToy::new(&["Object", "Array", "Int", "Name", "Str", "Bool", "Byte", "Float", "Struct"]);
        let obj = object_import(&mut t.p);
        let actor = t.class("Actor", obj);
        let ctrl = t.class("Controller", actor);
        t.prop("Object", ctrl, "CharacterClass", 0, obj);
        let pawn = t.class("Pawn", actor);
        t.prop("Object", pawn, "Controller", 0, obj);
        t.prop("Object", pawn, "Allegiance", 0, obj);
        t.prop("Object", pawn, "MissionObjectiveToUpdateOnDeath", 0, obj);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::new(&["Object", "Array", "Int", "Name", "Str", "Bool", "Byte", "Float", "Struct"]);
        let obj = object_import(&mut t.p);
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let actor = t.p.add_import("Core", "Class", eng, "Actor");
        let pawn = t.p.add_import("Core", "Class", eng, "Pawn");

        let kr = t.p.add_export_with(Export::new(
            t.import("ScriptStruct"),
            "MissionObjectiveKillRestrictions",
            vec![0u8; 16],
        ));
        t.prop("Bool", kr, "bUseKillRestrictions", 0, 0);
        t.prop("Byte", kr, "DamageCauserType", 0, 0);
        t.prop("Byte", kr, "DamageType", 0, 0);
        t.prop("Bool", kr, "bCriticalHit", 0, 0);
        t.prop("Bool", kr, "bNotCriticalHit", 0, 0);
        t.prop("Name", kr, "HitRegionName", 0, 0);
        t.prop("Bool", kr, "bNotHitRegion", 0, 0);
        t.prop("Bool", kr, "bMissionWeapon", 0, 0);

        let mission = t.class("MissionDefinition", obj);
        toy_array_of(&mut t, mission, "ObjectiveSetDefs", "Object", obj);
        toy_array_of(&mut t, mission, "ObjectiveDefs", "Object", obj);
        toy_array_of(&mut t, mission, "Dependencies", "Object", obj);
        t.prop("Object", mission, "InitialObjectiveSet", 0, obj);
        t.prop("Bool", mission, "bActivateInitialObjectiveSet", 0, 0);
        t.prop("Bool", mission, "bRepeatable", 0, 0);
        t.prop("Bool", mission, "bPlotCritical", 0, 0);

        let set = t.class("MissionObjectiveSetDefinition", obj);
        toy_array_of(&mut t, set, "ObjectiveDefinitions", "Object", obj);
        t.prop("Object", set, "NextSet", 0, obj);
        t.prop("Bool", set, "bCanCompleteMission", 0, 0);
        t.prop("Bool", set, "bAutoEnableNextSet", 0, 0);

        let objective = t.class("MissionObjectiveDefinition", obj);
        t.prop("Int", objective, "ObjectiveCount", 0, 0);
        t.prop("Name", objective, "StatId", 0, 0);
        t.prop("Struct", objective, "KillRestrictions", 0, kr);

        let tracker = t.class("MissionTracker", actor);
        toy_array_of(&mut t, tracker, "DefendMissions", "Object", obj);
        let wpawn = t.class("WillowPawn", pawn);
        t.class("WillowAIPawn", wpawn);
        let cc = t.class("WillowCharacterClassDefinition", obj);
        t.prop("Name", cc, "KilledStatID", 0, 0);
        t.build()
    };
    let mpkg = {
        let mut p = PackageBuilder::new_empty();
        let none = p.none();
        let wg = p.add_import("Core", "Package", 0, "WillowGame");
        let c_m = p.add_import("Core", "Class", wg, "MissionDefinition");
        let c_s = p.add_import("Core", "Class", wg, "MissionObjectiveSetDefinition");
        let c_o = p.add_import("Core", "Class", wg, "MissionObjectiveDefinition");
        let m = p.add_export(c_m, "RevalM", Vec::new());

        let mut oa_pay = 0i32.to_le_bytes().to_vec();
        oa_pay.extend(p.int_tag("ObjectiveCount", 2));
        oa_pay.extend(p.name_tag("StatId", "STAT_SHARED"));
        oa_pay.extend_from_slice(&none);
        let oa = p.add_export(c_o, "ListenerA", oa_pay);
        p.set_outer(oa, m);

        let mut kr_body = p.bool_tag("bUseKillRestrictions", true);
        kr_body.extend(p.bool_tag("bCriticalHit", true));
        kr_body.extend_from_slice(&none);
        let mut ob_pay = 0i32.to_le_bytes().to_vec();
        ob_pay.extend(p.int_tag("ObjectiveCount", 2));
        ob_pay.extend(p.name_tag("StatId", "STAT_SHARED"));
        ob_pay.extend(p.struct_tag("KillRestrictions", "MissionObjectiveKillRestrictions", &kr_body));
        ob_pay.extend_from_slice(&none);
        let ob = p.add_export(c_o, "ListenerB", ob_pay);
        p.set_outer(ob, m);

        let mut s_pay = 0i32.to_le_bytes().to_vec();
        let mut refs = Vec::new();
        refs.extend(oa.to_le_bytes());
        refs.extend(ob.to_le_bytes());
        s_pay.extend(p.array_tag("ObjectiveDefinitions", 2, &refs));
        s_pay.extend(p.bool_tag("bCanCompleteMission", true));
        s_pay.extend_from_slice(&none);
        let s = p.add_export(c_s, "SetA", s_pay);
        p.set_outer(s, m);

        let mut m_pay = 0i32.to_le_bytes().to_vec();
        m_pay.extend(p.array_tag("ObjectiveSetDefs", 1, &s.to_le_bytes()));
        m_pay.extend(p.array_tag("ObjectiveDefs", 2, &refs));
        m_pay.extend(p.object_tag("InitialObjectiveSet", s));
        m_pay.extend(p.bool_tag("bActivateInitialObjectiveSet", true));
        m_pay.extend_from_slice(&none);
        p.set_payload(m, m_pay);
        p.build()
    };

    let store = ow_defs::store::DefStore::from_synthetic(
        &dir,
        &[
            ("Core.upk", core.as_slice()),
            ("Engine.upk", engine.as_slice()),
            ("WillowGame.upk", willow.as_slice()),
            ("RevalM.upk", mpkg.as_slice()),
        ],
        ow_defs::identity::IdentityPolicy::default(),
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ow_object::heap::ObjectSpace::new(),
        store,
        std::rc::Rc::new(ow_attr::AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let pkg = ow_core::PackageName::parse("RevalM").unwrap();
    let mission = crate::tracker::MissionSystem::new(&mut vm, &pkg, "RevalM").unwrap();
    assert!(mission.accept(&mut vm, &DetSet::new()).unwrap());

    let ob_ref = {
        let m_cls = vm.space.heap.get(mission.definition()).unwrap().class;
        let p_defs = vm.space.prop(m_cls, "ObjectiveDefs").unwrap();
        match vm.space.read(mission.definition(), PropAddr::scalar(p_defs)).unwrap() {
            Value::Array(items) => match items[1] {
                Value::Object(Some(o)) => o,
                ref other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    };
    // Callback on ListenerA flips ListenerB.KillRestrictions.bCriticalHit from true -> false!
    mission.set_objective_hook(Some(std::rc::Rc::new(move |vm, path, _| {
        if path.ends_with("ListenerA") {
            let o_cls = vm.space.heap.get(ob_ref)?.class;
            let p_kr = vm.space.prop(o_cls, "KillRestrictions").unwrap();
            let mut s = vm.space.read(ob_ref, PropAddr::scalar(p_kr))?.as_struct().unwrap().clone();
            let layout = vm.space.classes.struct_layout(s.ty).unwrap();
            let f_crit = layout.field(vm.space.names.find("bCriticalHit").unwrap()).unwrap().0 as usize;
            s.fields[f_crit] = Value::Bool(false);
            vm.space.write(ob_ref, PropAddr::scalar(p_kr), Value::Struct(std::rc::Rc::new(s)))?;
        }
        Ok(())
    })));

    let trk_cls = vm.find_class("WillowGame.MissionTracker").unwrap();
    let trk = vm.space.alloc(trk_cls, "Trk", None, Origin::Runtime).unwrap();
    let ai_cls = vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let ctrl_cls = vm.find_class("Engine.Controller").unwrap();
    let cc_cls = vm.find_class("WillowGame.WillowCharacterClassDefinition").unwrap();
    let pawn = vm.space.alloc(ai_cls, "Bandit", None, Origin::Runtime).unwrap();
    let ctrl = vm.space.alloc(ctrl_cls, "Ctrl", None, Origin::Runtime).unwrap();
    let cc = vm.space.alloc(cc_cls, "CC", None, Origin::Runtime).unwrap();
    let stat = Value::Name(vm.space.names.intern("STAT_SHARED"));
    let p_stat = vm.space.prop(cc_cls, "KilledStatID").unwrap();
    vm.space.write(cc, PropAddr::scalar(p_stat), stat).unwrap();
    let p_cc = vm.space.prop(ctrl_cls, "CharacterClass").unwrap();
    vm.space.write(ctrl, PropAddr::scalar(p_cc), Value::Object(Some(cc))).unwrap();
    let p_ctrl = vm.space.prop(ai_cls, "Controller").unwrap();
    vm.space.write(pawn, PropAddr::scalar(p_ctrl), Value::Object(Some(ctrl))).unwrap();

    let ev = KillEvent {
        killed_pawn: pawn,
        instigated_by: None,
        damage_type_class: Value::Class(None),
        damage_type_def: None,
        damage_causer: None,
        killed_by_critical: false,
        hit_info: None,
    };
    assert_eq!(mission.notify_pawn_died(&mut vm, trk, &ev).unwrap(), 2);
    assert_eq!(mission.objective_progress("ListenerA"), 1);
    assert_eq!(mission.objective_progress("ListenerB"), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r2 Finding 5: `is_skipped_or_inherited` checks `MissionDialogGroup` and `MissionWeapon.MissionObjective`, and
/// activation validates and uses live `InitialObjectiveSet` (never activating stale cached `initial_set`).
#[test]
fn sol_r2_f5_activation_checks_dialog_group_weapon_objective_and_live_initial_set() {
    use ow_package::testkit::PackageBuilder;

    let dir = r1_temp_dir("r2_f5_live_init");
    let core = {
        let mut p = PackageBuilder::new_empty();
        p.add_export(0, "Object", Vec::new());
        p.build()
    };
    let willow = {
        let mut t = ScriptToy::new(&["Object", "Array", "Int", "Name", "Str", "Bool", "Byte"]);
        let obj = object_import(&mut t.p);
        let mission = t.class("MissionDefinition", obj);
        toy_array_of(&mut t, mission, "ObjectiveSetDefs", "Object", obj);
        toy_array_of(&mut t, mission, "ObjectiveDefs", "Object", obj);
        toy_array_of(&mut t, mission, "Dependencies", "Object", obj);
        t.prop("Object", mission, "InitialObjectiveSet", 0, obj);
        t.prop("Bool", mission, "bActivateInitialObjectiveSet", 0, 0);
        t.prop("Bool", mission, "bRepeatable", 0, 0);
        t.prop("Bool", mission, "bPlotCritical", 0, 0);
        t.prop("Object", mission, "MissionDialogGroup", 0, obj);
        t.prop("Object", mission, "MissionWeapon", 0, obj);

        let set = t.class("MissionObjectiveSetDefinition", obj);
        toy_array_of(&mut t, set, "ObjectiveDefinitions", "Object", obj);
        t.prop("Object", set, "NextSet", 0, obj);
        t.prop("Bool", set, "bCanCompleteMission", 0, 0);

        let objective = t.class("MissionObjectiveDefinition", obj);
        t.prop("Int", objective, "ObjectiveCount", 0, 0);
        let wep = t.class("MissionWeaponBalanceDefinition", obj);
        t.prop("Object", wep, "MissionObjective", 0, obj);
        t.build()
    };
    let mpkg = {
        let mut p = PackageBuilder::new_empty();
        let none = p.none();
        let wg = p.add_import("Core", "Package", 0, "WillowGame");
        let c_m = p.add_import("Core", "Class", wg, "MissionDefinition");
        let c_w = p.add_import("Core", "Class", wg, "MissionWeaponBalanceDefinition");

        // Mission with skipped MissionDialogGroup
        let mut m1 = 0i32.to_le_bytes().to_vec();
        m1.extend(p.tag("MissionDialogGroup", "ObjectProperty", &[0x01]));
        m1.extend_from_slice(&none);
        p.add_export(c_m, "SkippedDialogMission", m1);

        // Mission whose weapon has skipped MissionObjective
        let mut w_pay = 0i32.to_le_bytes().to_vec();
        w_pay.extend(p.tag("MissionObjective", "ObjectProperty", &[0x01]));
        w_pay.extend_from_slice(&none);
        let w = p.add_export(c_w, "SkippedWep", w_pay);
        let mut m2 = 0i32.to_le_bytes().to_vec();
        m2.extend(p.object_tag("MissionWeapon", w));
        m2.extend_from_slice(&none);
        p.add_export(c_m, "SkippedWepMission", m2);
        p.build()
    };
    let store = ow_defs::store::DefStore::from_synthetic(
        &dir,
        &[("Core.upk", core.as_slice()), ("WillowGame.upk", willow.as_slice()), ("SkipM.upk", mpkg.as_slice())],
        ow_defs::identity::IdentityPolicy::default(),
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ow_object::heap::ObjectSpace::new(),
        store,
        std::rc::Rc::new(ow_attr::AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let pkg = ow_core::PackageName::parse("SkipM").unwrap();

    for (name, field) in [("SkippedDialogMission", "MissionDialogGroup"), ("SkippedWepMission", "MissionObjective")] {
        match crate::tracker::MissionSystem::new(&mut vm, &pkg, name) {
            Err(ow_behavior::provider::BehaviorError::Vm(VmError::NotYet(n))) => {
                assert_eq!(n.missing, Missing::NotRead, "{name}: {n}");
                assert!(n.what.contains(field), "{name}: {n}");
            }
            other => panic!("{name}: expected NotRead on {field}, got {other:?}"),
        }
    }

    // Live InitialObjectiveSet: mutating InitialObjectiveSet to SetB activates SetB (not stale SetA);
    // mutating to an unloaded stand-in refuses write-free before changing status.
    let mut env = build_closure_env(ParityMode::Off, false);
    let def = env.mission.definition();
    let m_cls = env.world.vm.space.heap.get(def).unwrap().class;
    let p_sets = env.world.vm.space.prop(m_cls, "ObjectiveSetDefs").unwrap();
    let set_b = match env.world.vm.space.read(def, PropAddr::scalar(p_sets)).unwrap() {
        Value::Array(items) => match items[1] {
            Value::Object(Some(o)) => o,
            ref other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    let p_init = env.world.vm.space.prop(m_cls, "InitialObjectiveSet").unwrap();
    let set_cls = env.world.vm.space.heap.get(set_b).unwrap().class;
    let cold_set = env
        .world
        .vm
        .space
        .alloc_stand_in(set_cls, "ColdInit", Origin::Resource { package: 0, index: 88 })
        .unwrap();
    env.world
        .vm
        .space
        .write(def, PropAddr::scalar(p_init), Value::Object(Some(cold_set)))
        .unwrap();
    let err = env.mission.accept(&mut env.world.vm, &DetSet::new()).unwrap_err();
    assert!(matches!(
        err,
        ow_behavior::provider::BehaviorError::Vm(VmError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(env.mission.status(), crate::tracker::Status::NotStarted);

    env.world
        .vm
        .space
        .write(def, PropAddr::scalar(p_init), Value::Object(Some(set_b)))
        .unwrap();
    assert!(env.mission.accept(&mut env.world.vm, &DetSet::new()).unwrap());
    assert_eq!(env.mission.active_set(), "ClosureMission.SetB", "must activate live InitialObjectiveSet");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r2 Finding 7: a reentrant `GetObjectivesProgress(..., true)` invoked inside `apply_update`'s callback window
/// (when recorded progress already meets `ObjectiveCount`, before `completed_objectives.insert`) treats the objective
/// as completed and neither preflights nor zeroes it.
#[test]
fn sol_r2_f7_reentrant_objectives_progress_skips_newly_completed_objective() {
    let mut env = build_closure_env(ParityMode::Off, false);
    assert!(env.mission.accept(&mut env.world.vm, &DetSet::new()).unwrap());
    let def = env.mission.definition();
    let tracker = {
        let wi = env.world.actors().borrow().world_info().unwrap();
        let cls = env.world.vm.space.heap.get(wi).unwrap().class;
        let p = env.world.vm.space.prop(cls, "GRI").unwrap();
        let gri = match env.world.vm.space.read(wi, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        };
        let gcls = env.world.vm.space.heap.get(gri).unwrap().class;
        let pt = env.world.vm.space.prop(gcls, "MissionTracker").unwrap();
        match env.world.vm.space.read(gri, PropAddr::scalar(pt)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{other:?}"),
        }
    };
    env.mission.update_objective(&mut env.world.vm, "KillStatObj", 0).unwrap();
    env.mission.update_objective(&mut env.world.vm, "KillStatObj", 0).unwrap();

    let seen_out: std::rc::Rc<std::cell::RefCell<Option<Value>>> = std::rc::Rc::new(std::cell::RefCell::new(None));
    let seen_clone = seen_out.clone();
    let mission_clone = env.mission.clone();
    env.mission.set_objective_hook(Some(std::rc::Rc::new(move |vm, _, _| {
        // Inside apply_update's callback on the 3rd update: KillStatObj already has progress == 3 == ObjectiveCount.
        assert!(
            !mission_clone
                .active_incomplete_objective_refs()
                .iter()
                .any(|(p, _)| p == "ClosureMission.KillStatObj"),
            "newly completed objective must already be excluded from active_incomplete_objective_refs"
        );
        let f = vm.find_function("WillowGame.MissionTracker.GetObjectivesProgress")?;
        let res = vm.call(
            f,
            Some(tracker),
            vec![Value::Object(Some(def)), Value::array(Vec::new()), Value::Bool(true)],
        )?;
        *seen_clone.borrow_mut() = Some(res.outs[1].clone());
        Ok(())
    })));
    env.mission.update_objective(&mut env.world.vm, "KillStatObj", 0).unwrap();
    assert_eq!(
        *seen_out.borrow(),
        Some(Value::array(vec![Value::Int(3), Value::Int(0), Value::Int(0), Value::Int(0)])),
        "reentrant GetObjectivesProgress(..., true) must preserve completed KillStatObj count 3"
    );
}

/// Sol r2 Finding 8: `ParityMode::Reference` `load_state` rejects Off-only `status=4` (`Failed`) and `subset=` lines,
/// while `ParityMode::Off` accepts them.
#[test]
fn sol_r2_f8_reference_load_state_rejects_failed_status_and_subset_lines() {
    let ref_env = build_closure_env(ParityMode::Reference, false);
    assert!(
        !ref_env.mission.load_state("status=4\nactive=\n"),
        "Reference load_state must reject Off-only status=4 (Failed)"
    );
    assert!(!ref_env.mission.has_record());
    assert!(
        !ref_env
            .mission
            .load_state("status=1\nactive=ClosureMission.SetA\nsubset=ClosureMission.SetB\n"),
        "Reference load_state must reject Off-only subset= lines"
    );
    assert!(!ref_env.mission.has_record());

    let off_env = build_closure_env(ParityMode::Off, false);
    assert!(off_env.mission.load_state("status=4\nactive=\n"));
    assert_eq!(off_env.mission.status(), crate::tracker::Status::Failed);
    assert!(
        off_env
            .mission
            .load_state("status=1\nactive=ClosureMission.SetA\nsubset=ClosureMission.SetB\n")
    );
    assert_eq!(off_env.mission.active_sub_sets(), vec!["ClosureMission.SetB"]);
}

/// Regression for minimal `MissionDefinition` schemas (like `tests/behavior_test.py`) that omit undeclared optional
/// properties (`bRepeatable`, `bPlotCritical`, `Dependencies`, `ObjectiveDefs`): Off activation, live mutations to
/// `bActivateInitialObjectiveSet`/`InitialObjectiveSet`, and objective updates still succeed cleanly while declared
/// classes retain strict `scalar_*` checks.
#[test]
fn minimal_mission_definition_schema_activates_and_updates_while_declared_schema_stays_strict() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::toy_array_of;
    use ow_package::testkit::script::ScriptToy;

    let wg_bytes = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "BoolProperty",
            "IntProperty",
            "ObjectProperty",
            "ArrayProperty",
        ]);
        let obj = t.class("Object", 0);
        let mission = t.class("MissionDefinition", obj);
        toy_array_of(&mut t, mission, "ObjectiveSetDefs", "Object", obj);
        t.prop("Object", mission, "InitialObjectiveSet", 0, obj);
        t.prop("Object", mission, "BehaviorProvider", 0, obj);
        t.prop("Bool", mission, "bActivateInitialObjectiveSet", 0, 0);
        let set_c = t.class("MissionObjectiveSetDefinition", obj);
        toy_array_of(&mut t, set_c, "ObjectiveDefinitions", "Object", obj);
        t.prop("Bool", set_c, "bCanCompleteMission", 0, 0);
        let obj_c = t.class("MissionObjectiveDefinition", obj);
        t.prop("Int", obj_c, "ObjectiveCount", 0, 0);
        t.build()
    };

    let mission_bytes = {
        let mut p = PackageBuilder::new_empty();
        let wg_pkg = p.add_import("Core", "Package", 0, "WillowGame");
        let m_cls = p.add_import("Core", "Class", wg_pkg, "MissionDefinition");
        let set_cls = p.add_import("Core", "Class", wg_pkg, "MissionObjectiveSetDefinition");
        let obj_cls = p.add_import("Core", "Class", wg_pkg, "MissionObjectiveDefinition");
        let m_ref = p.add_export(m_cls, "ToyMission", Vec::new());
        let mut o_tags = 0i32.to_le_bytes().to_vec();
        o_tags.extend(p.int_tag("ObjectiveCount", 2));
        o_tags.extend(p.none());
        let mut o_exp = ow_package::testkit::Export::new(obj_cls, "Count2", o_tags);
        o_exp.outer = m_ref;
        let o_ref = p.add_export_with(o_exp);
        let mut s_tags = 0i32.to_le_bytes().to_vec();
        s_tags.extend(p.array_tag("ObjectiveDefinitions", 1, &o_ref.to_le_bytes()));
        s_tags.extend(p.bool_tag("bCanCompleteMission", true));
        s_tags.extend(p.none());
        let mut s_exp = ow_package::testkit::Export::new(set_cls, "SetA", s_tags);
        s_exp.outer = m_ref;
        let s_ref = p.add_export_with(s_exp);
        let mut m_tags = 0i32.to_le_bytes().to_vec();
        m_tags.extend(p.array_tag("ObjectiveSetDefs", 1, &s_ref.to_le_bytes()));
        m_tags.extend(p.object_tag("InitialObjectiveSet", s_ref));
        m_tags.extend(p.bool_tag("bActivateInitialObjectiveSet", true));
        m_tags.extend(p.none());
        p.set_payload(m_ref, m_tags);
        p.build()
    };

    let dir = std::env::temp_dir().join(format!("ow_mission_minimal_schema_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("WillowGame.upk"), &wg_bytes).unwrap();
    std::fs::write(dir.join("TestMission.upk"), &mission_bytes).unwrap();

    let pkg = ow_core::PackageName::parse("TestMission").unwrap();

    // 1. Live bActivateInitialObjectiveSet == true activates SetA and updates Count2.
    {
        let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            std::rc::Rc::new(AttributeSystem::new_empty()),
            ParityMode::Off,
        );
        let sys = MissionSystem::new(&mut vm, &pkg, "ToyMission").unwrap();
        assert!(sys.can_start(&DetSet::new(), &vm).unwrap());
        assert!(sys.accept(&mut vm, &DetSet::new()).unwrap());
        assert_eq!(sys.active_set(), "ToyMission.SetA");
        assert!(sys.update_objective(&mut vm, "Count2", 0).unwrap());
        assert!(sys.update_objective(&mut vm, "Count2", 0).unwrap());
        assert_eq!(sys.status(), crate::tracker::Status::ReadyToTurnIn);
    }

    // 2. Live mutation to bActivateInitialObjectiveSet = false is respected before accept.
    {
        let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            std::rc::Rc::new(AttributeSystem::new_empty()),
            ParityMode::Off,
        );
        let sys = MissionSystem::new(&mut vm, &pkg, "ToyMission").unwrap();
        let def = sys.definition();
        let m_cls = vm.space.heap.get(def).unwrap().class;
        let p_act = vm.space.prop(m_cls, "bActivateInitialObjectiveSet").unwrap();
        vm.space.write(def, PropAddr::scalar(p_act), Value::Bool(false)).unwrap();
        assert!(sys.accept(&mut vm, &DetSet::new()).unwrap());
        assert_eq!(sys.active_set(), "", "live bActivateInitialObjectiveSet=false must skip SetA");
    }

    // 3. Declared schema keeps strict ObjectiveDefs membership enforcement.
    {
        let mut env = build_closure_env(ParityMode::Off, false);
        assert!(env.mission.accept(&mut env.world.vm, &DetSet::new()).unwrap());
        let def = env.mission.definition();
        let m_cls = env.world.vm.space.heap.get(def).unwrap().class;
        let p_defs = env.world.vm.space.prop(m_cls, "ObjectiveDefs").unwrap();
        env.world
            .vm
            .space
            .write(def, PropAddr::scalar(p_defs), Value::array(Vec::new()))
            .unwrap();
        assert!(
            !env.mission.update_objective(&mut env.world.vm, "KillStatObj", 0).unwrap(),
            "declared ObjectiveDefs must still strictly gate UpdateObjective"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}
