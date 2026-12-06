//! NATIVE_LINKS_3_4_TAIL.md section 11, tests 2 to 5, and section 4.2's plain reads, on invented classes (AGENTS.md
//! rule 9: the class and field names are the packages'; every value is invented). AI-assisted (Claude Code).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::*;

struct Fx {
    vm: Vm,
    play_through: StructId,
    io_grade: StructId,
    io_grade_mods: StructId,
    veh_grade: StructId,
    veh_grade_mods: StructId,
    fixup_row: StructId,
    ach_row: StructId,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn fx() -> Fx {
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: object };
    let props = vec![decl(&mut vm, "GRI", o.clone()), decl(&mut vm, "WorldInfo", o.clone())];
    let actor = vm.space.classes.define("Engine.Actor", Some(object), props).unwrap();
    let wi_props = vec![decl(&mut vm, "TimeSeconds", PropKind::Float), decl(&mut vm, "Game", o.clone())];
    vm.space.classes.define("Engine.WorldInfo", Some(actor), wi_props).unwrap();
    let gi_props = vec![decl(&mut vm, "GlobalSkillManager", o.clone())];
    vm.space.classes.define("WillowGame.WillowGameInfo", Some(actor), gi_props).unwrap();
    let props = vec![decl(&mut vm, "CurrentPlaythrough", PropKind::Int)];
    vm.space.classes.define("WillowGame.WillowGameReplicationInfo", Some(actor), props).unwrap();
    vm.space.classes.define("Engine.GameReplicationInfo", Some(actor), vec![]).unwrap();
    // The pipeline's reads.
    let props = vec![
        decl(&mut vm, "BarrelSourceTime", PropKind::Float),
        decl(&mut vm, "PlantSourceTime", PropKind::Float),
        decl(&mut vm, "bCanHitFriendly", PropKind::Bool),
    ];
    vm.space.classes.define("Engine.DamagePipeline", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "BarrelSourceTime", PropKind::Int)];
    vm.space.classes.define("Test.BadPipeline", Some(object), props).unwrap();
    // The balance classes (all 8 subclasses plus one invented unknown class).
    let props = vec![decl(&mut vm, "DisplayName", PropKind::Str)];
    let play_through = vm.space.classes.define_struct("WillowGame.AIPawnBalanceDefinition.PlayThroughData", None, props).unwrap();
    let base = vm.space.classes.define("Engine.BaseBalanceDefinition", Some(object), vec![]).unwrap();
    let byte = PropKind::Byte { enum_: None };
    let props = vec![
        decl(&mut vm, "PlayThroughs", PropKind::Array(Box::new(PropKind::Struct(play_through)))),
        decl(&mut vm, "FixupAIPawnNameIndex", PropKind::Int),
        decl(&mut vm, "HasLookedUpFixupIndex", byte.clone()),
    ];
    vm.space.classes.define("WillowGame.AIPawnBalanceDefinition", Some(base), props).unwrap();
    let p = vec![decl(&mut vm, "DisplayName", PropKind::Str)];
    let io_grade_mods = vm.space.classes.define_struct("WillowGame.InteractiveObjectGradeModifierData", None, p).unwrap();
    let p = vec![decl(&mut vm, "GradeModifiers", PropKind::Struct(io_grade_mods))];
    let io_grade = vm.space.classes.define_struct("WillowGame.InteractiveObjectGameStageGradeWeightData", None, p).unwrap();
    let p = vec![
        decl(&mut vm, "Grades", PropKind::Array(Box::new(PropKind::Struct(io_grade)))),
        decl(&mut vm, "DefaultDisplayName", PropKind::Str),
    ];
    vm.space.classes.define("WillowGame.InteractiveObjectBalanceDefinition", Some(base), p).unwrap();
    let p = vec![decl(&mut vm, "DisplayName", PropKind::Str)];
    let veh_grade_mods = vm.space.classes.define_struct("WillowGame.VehicleGradeModifierData", None, p).unwrap();
    let p = vec![decl(&mut vm, "GradeModifiers", PropKind::Struct(veh_grade_mods))];
    let veh_grade = vm.space.classes.define_struct("WillowGame.VehicleGameStageGradeWeightData", None, p).unwrap();
    let p = vec![decl(&mut vm, "Grades", PropKind::Array(Box::new(PropKind::Struct(veh_grade))))];
    vm.space.classes.define("WillowGame.VehicleBalanceDefinition", Some(base), p).unwrap();
    let inv_bal = vm.space.classes.define("WillowGame.InventoryBalanceDefinition", Some(base), vec![]).unwrap();
    let weap_bal = vm.space.classes.define("WillowGame.WeaponBalanceDefinition", Some(inv_bal), vec![]).unwrap();
    vm.space.classes.define("WillowGame.MissionWeaponBalanceDefinition", Some(weap_bal), vec![]).unwrap();
    let item_bal = vm.space.classes.define("WillowGame.ItemBalanceDefinition", Some(inv_bal), vec![]).unwrap();
    vm.space.classes.define("WillowGame.ClassModBalanceDefinition", Some(item_bal), vec![]).unwrap();
    vm.space.classes.define("Test.OtherBalance", Some(base), vec![]).unwrap();
    // UVHM fixup tables.
    let p = vec![
        decl(&mut vm, "AIPawnBalanceDefinitionFullObjectName", PropKind::Str),
        decl(&mut vm, "DisplayName", PropKind::Str),
    ];
    let fixup_row = vm.space.classes.define_struct("WillowGame.AIPawnPlaythroughThreeData", None, p).unwrap();
    let p = vec![decl(&mut vm, "PlayThroughThree", PropKind::Array(Box::new(PropKind::Struct(fixup_row))))];
    vm.space.classes.define("WillowGame.DownloadableFixupAIPawnNamesDefinition", Some(object), p).unwrap();
    let p = vec![decl(&mut vm, "NewAIPawnNamesForThisPlayThrough", o.clone())];
    vm.space.classes.define("WillowGame.BalanceModifierDefinition", Some(object), p).unwrap();
    // PlayerStats, SkillManager, PlayerClass, SkillTree, and Controller.
    let p = vec![decl(&mut vm, "Type", byte.clone()), decl(&mut vm, "Value1", PropKind::Int)];
    let settings_data = vm.space.classes.define_struct("Engine.Settings.SettingsData", None, p).unwrap();
    let p = vec![decl(&mut vm, "Id", PropKind::Name), decl(&mut vm, "Data", PropKind::Struct(settings_data))];
    let stat_prop = vm.space.classes.define_struct("WillowGame.WillowStatProperty", None, p).unwrap();
    let p = vec![decl(&mut vm, "StatProperties", PropKind::Array(Box::new(PropKind::Struct(stat_prop))))];
    vm.space.classes.define("WillowGame.WillowBaseStats", Some(object), p).unwrap();
    let p = vec![
        decl(&mut vm, "Definition", o.clone()),
        decl(&mut vm, "SkillInstigator", o.clone()),
        decl(&mut vm, "SkillState", byte.clone()),
    ];
    vm.space.classes.define("WillowGame.Skill", Some(object), p).unwrap();
    let p = vec![decl(&mut vm, "ActiveSkills", PropKind::Array(Box::new(o.clone())))];
    vm.space.classes.define("WillowGame.SkillEffectManager", Some(object), p).unwrap();
    let p = vec![decl(&mut vm, "ActionSkill", o.clone())];
    vm.space.classes.define("WillowGame.PlayerSkillTree", Some(object), p).unwrap();
    let p = vec![decl(&mut vm, "CharacterName", PropKind::Str)];
    vm.space.classes.define("WillowGame.PlayerNameIdentifierDefinition", Some(object), p).unwrap();
    let p = vec![decl(&mut vm, "CharacterNameId", o.clone())];
    vm.space.classes.define("WillowGame.PlayerClassDefinition", Some(object), p).unwrap();
    let p = vec![decl(&mut vm, "VictimName", PropKind::Str), decl(&mut vm, "VictimKillTime", PropKind::Float)];
    let speed_kill = vm.space.classes.define_struct("WillowGame.WillowPlayerController.SpeedKillData", None, p).unwrap();
    let props = vec![
        decl(&mut vm, "PlayerStats", o.clone()),
        decl(&mut vm, "PlayerClass", o.clone()),
        decl(&mut vm, "PlayerSkillTree", o.clone()),
        decl(&mut vm, "RecentKillHistory", PropKind::Array(Box::new(PropKind::Struct(speed_kill)))),
        decl(&mut vm, "CurrKillingSpree", PropKind::Int),
    ];
    vm.space.classes.define("WillowGame.WillowPlayerController", Some(actor), props).unwrap();
    let props = vec![decl(&mut vm, "MyActionSkill", o.clone())];
    vm.space.classes.define("WillowGame.WillowPawn", Some(actor), props).unwrap();
    vm.space.classes.define("WillowGame.WillowDialogGlobalsDefinition", Some(object), vec![]).unwrap();
    let p = vec![
        decl(&mut vm, "UnlockType", byte.clone()),
        decl(&mut vm, "Achievement", byte),
        decl(&mut vm, "StringData", PropKind::Str),
        decl(&mut vm, "IntData", PropKind::Int),
    ];
    let ach_row = vm.space.classes.define_struct("WillowGame.AchievementUnlockData", None, p).unwrap();
    let props = vec![
        decl(&mut vm, "Dialog", o.clone()),
        decl(&mut vm, "MaxTimeBetweenSpreeKills", PropKind::Float),
        decl(&mut vm, "AchievementData", PropKind::Array(Box::new(PropKind::Struct(ach_row)))),
    ];
    vm.space.classes.define("WillowGame.GlobalsDefinition", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "Dialog", PropKind::Int)];
    vm.space.classes.define("Test.BadDefinition", Some(object), props).unwrap();
    let props = vec![
        decl(&mut vm, "TheGlobalsDefinition", o.clone()),
        decl(&mut vm, "PlayThroughBasedBalanceModifiers", PropKind::Array(Box::new(o))),
    ];
    vm.space.classes.define("WillowGame.WillowGlobals", Some(object), props).unwrap();
    Fx { vm, play_through, io_grade, io_grade_mods, veh_grade, veh_grade_mods, fixup_row, ach_row }
}

impl Fx {
    fn class(&self, path: &str) -> ClassId {
        self.vm.space.classes.by_path(path).unwrap()
    }
    fn make(&mut self, path: &str) -> ObjRef {
        let c = self.class(path);
        self.vm.space.alloc(c, "Toy", None, Origin::Runtime).unwrap()
    }
    fn lazy(&mut self, path: &str) -> ObjRef {
        let c = self.class(path);
        self.vm.space.alloc_stand_in(c, "Lazy", Origin::Default { class: c }).unwrap()
    }
    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }
    fn get(&self, o: ObjRef, name: &str) -> Value {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }
    /// A world: a world info whose GRI is a Willow replication info at `playthrough` (None: no replication info), and
    /// a globals object (`globals` false: none). Answers the globals object.
    fn world(&mut self, playthrough: Option<i32>, globals: bool) -> Option<ObjRef> {
        let actor = self.class("Engine.Actor");
        let info = self.make("Engine.WorldInfo");
        if let Some(p) = playthrough {
            let gri = self.make("WillowGame.WillowGameReplicationInfo");
            self.set(gri, "CurrentPlaythrough", Value::Int(p));
            self.set(info, "GRI", Value::Object(Some(gri)));
        }
        let mut actors = ow_world::actors::Actors::new(actor);
        actors.place_world_info(info).unwrap();
        self.vm.add_service(actors).unwrap();
        let q = ow_world::query::install(&mut self.vm).unwrap();
        if !globals {
            return None;
        }
        let g = self.make("WillowGame.WillowGlobals");
        q.borrow_mut().set_globals(g);
        Some(g)
    }
    fn balance(&mut self, names: &[&str]) -> ObjRef {
        let b = self.make("WillowGame.AIPawnBalanceDefinition");
        let entries = names
            .iter()
            .map(|n| Value::structure(self.play_through, vec![Value::Str((*n).into())]))
            .collect();
        self.set(b, "PlayThroughs", Value::array(entries));
        b
    }
    fn marks(&self) -> (u64, u64, u64) {
        (self.vm.space.heap.committed_writes(), self.vm.rng.draws(), self.vm.defs.load_transitions())
    }
}

fn not_read<T: std::fmt::Debug>(r: Result<T, VmError>) -> String {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            n.what.to_string()
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_pipeline_reads_are_its_declared_fields() {
    let mut x = fx();
    let p = x.make("Engine.DamagePipeline");
    x.set(p, "BarrelSourceTime", Value::Float(1.5));
    x.set(p, "bCanHitFriendly", Value::Bool(true));
    assert_eq!(float(&x.vm, p, "BarrelSourceTime", "t").unwrap(), 1.5);
    assert!(boolean(&x.vm, p, "bCanHitFriendly", "t").unwrap());
    let bad = x.make("Test.BadPipeline");
    assert!(matches!(float(&x.vm, bad, "BarrelSourceTime", "t"), Err(VmError::Script { .. })), "an int is a data error");
    assert!(matches!(float(&x.vm, bad, "PlantSourceTime", "t"), Err(VmError::Script { .. })), "undeclared");
}

// Test 2.
#[test]
fn get_display_name_at_grade_by_its_own_playthrough_source() {
    for (playthrough, want) in [(Some(0), "Normal"), (Some(1), "True"), (None, "Normal"), (Some(-3), "")] {
        let mut x = fx();
        x.world(playthrough, true);
        let b = x.balance(&["Normal", "True"]);
        assert_eq!(display_name(&mut x.vm, b).unwrap(), want, "{playthrough:?}");
    }
    // Beyond the list: the last entry; an empty list: an empty string.
    let mut x = fx();
    x.world(Some(1), true);
    let one = x.balance(&["Only"]);
    assert_eq!(display_name(&mut x.vm, one).unwrap(), "Only");
    let none = x.balance(&[]);
    assert_eq!(display_name(&mut x.vm, none).unwrap(), "");
    // No globals object: an empty string.
    let mut x = fx();
    x.world(Some(0), false);
    let b = x.balance(&["Normal"]);
    assert_eq!(display_name(&mut x.vm, b).unwrap(), "");
    // Playthrough 2 without a fixup definition falls through to PlayThroughs[clamped].DisplayName cleanly.
    let mut x = fx();
    x.world(Some(2), true);
    let b = x.balance(&["Normal", "True", "Ultimate"]);
    let before = x.marks();
    assert_eq!(display_name(&mut x.vm, b).unwrap(), "Ultimate");
    assert_eq!(x.marks(), before, "no fixup table present -> zero writes");
    // The base class and all 5 inventory subclasses: pure-virtual log + ""; unknown class outside the 8: NotRead.
    for cls in [
        "Engine.BaseBalanceDefinition",
        "WillowGame.InventoryBalanceDefinition",
        "WillowGame.WeaponBalanceDefinition",
        "WillowGame.MissionWeaponBalanceDefinition",
        "WillowGame.ItemBalanceDefinition",
        "WillowGame.ClassModBalanceDefinition",
    ] {
        let log_before = x.vm.log.len();
        let obj = x.make(cls);
        assert_eq!(display_name(&mut x.vm, obj).unwrap(), "", "{cls}");
        assert_eq!(x.vm.log.len(), log_before + 1, "{cls}: pure-virtual log");
    }
    let other = x.make("Test.OtherBalance");
    assert!(not_read(display_name(&mut x.vm, other)).starts_with(OTHER_BALANCE));
}

/// InteractiveObjectBalanceDefinition & VehicleBalanceDefinition grade display names, plus UVHM PT >= 2
/// AIPawnBalanceDefinition fixup table matching, caching, and fallback (sections 3.1-3.2; UNVERIFIED).
#[test]
fn get_display_name_at_grade_subclasses_and_uvhm_fixup() {
    let mut x = fx();
    let globals = x.world(Some(2), true).unwrap();

    // InteractiveObjectBalanceDefinition: non-empty grade wins, empty or OOB falls back to DefaultDisplayName.
    let io = x.make("WillowGame.InteractiveObjectBalanceDefinition");
    x.set(io, "DefaultDisplayName", Value::Str("DefaultChest".into()));
    let io_grades = vec![
        Value::structure(x.io_grade, vec![Value::structure(x.io_grade_mods, vec![Value::Str("RedChest".into())])]),
        Value::structure(x.io_grade, vec![Value::structure(x.io_grade_mods, vec![Value::Str("".into())])]),
    ];
    x.set(io, "Grades", Value::array(io_grades));
    assert_eq!(display_name_at_grade(&mut x.vm, io, 0).unwrap(), "RedChest");
    assert_eq!(display_name_at_grade(&mut x.vm, io, 1).unwrap(), "DefaultChest", "empty grade falls back");
    assert_eq!(display_name_at_grade(&mut x.vm, io, -1).unwrap(), "DefaultChest", "negative OOB falls back");
    assert_eq!(display_name_at_grade(&mut x.vm, io, 5).unwrap(), "DefaultChest", "high OOB falls back");

    // VehicleBalanceDefinition: in-bounds grade name, else "".
    let veh = x.make("WillowGame.VehicleBalanceDefinition");
    let veh_grades = vec![Value::structure(
        x.veh_grade,
        vec![Value::structure(x.veh_grade_mods, vec![Value::Str("Runner".into())])],
    )];
    x.set(veh, "Grades", Value::array(veh_grades));
    assert_eq!(display_name_at_grade(&mut x.vm, veh, 0).unwrap(), "Runner");
    assert_eq!(display_name_at_grade(&mut x.vm, veh, 1).unwrap(), "");
    assert_eq!(display_name_at_grade(&mut x.vm, veh, -1).unwrap(), "");

    // AIPawnBalanceDefinition UVHM fixup table (PT >= 2): give each balance a Core.Package outer so PathName works.
    let fixup = x.make("WillowGame.DownloadableFixupAIPawnNamesDefinition");
    let obj_cls = x.class("Core.Object");
    let pkg_cls = x.vm.space.classes.define("Core.Package", Some(obj_cls), vec![]).unwrap();
    let pkg = x.vm.space.alloc(pkg_cls, "GD_ToyEnemies", None, Origin::Runtime).unwrap();
    let c_ai = x.class("WillowGame.AIPawnBalanceDefinition");
    let matched_bal = x.vm.space.alloc(c_ai, "ToyEnemy_Matched", Some(pkg), Origin::Runtime).unwrap();
    let empty_bal = x.vm.space.alloc(c_ai, "ToyEnemy_EmptyFixup", Some(pkg), Origin::Runtime).unwrap();
    let missing_bal = x.vm.space.alloc(c_ai, "ToyEnemy_Missing", Some(pkg), Origin::Runtime).unwrap();
    for b in [matched_bal, empty_bal, missing_bal] {
        let entries = ["Normal", "True", "Ultimate"]
            .iter()
            .map(|n| Value::structure(x.play_through, vec![Value::Str((*n).into())]))
            .collect();
        x.set(b, "PlayThroughs", Value::array(entries));
    }
    let rows = vec![
        Value::structure(
            x.fixup_row,
            vec![Value::Str("gd_toyenemies.toyenemy_matched".into()), Value::Str("UVHM Fixed Name".into())],
        ),
        Value::structure(x.fixup_row, vec![Value::Str("GD_ToyEnemies.ToyEnemy_EmptyFixup".into()), Value::Str("".into())]),
    ];
    x.set(fixup, "PlayThroughThree", Value::array(rows));
    let mod2 = x.make("WillowGame.BalanceModifierDefinition");
    x.set(mod2, "NewAIPawnNamesForThisPlayThrough", Value::Object(Some(fixup)));
    x.set(
        globals,
        "PlayThroughBasedBalanceModifiers",
        Value::array(vec![Value::Object(None), Value::Object(None), Value::Object(Some(mod2))]),
    );

    // Case-insensitive PathName match caches index 0 and HasLookedUpFixupIndex = 1.
    assert_eq!(display_name(&mut x.vm, matched_bal).unwrap(), "UVHM Fixed Name");
    assert_eq!(x.get(matched_bal, "FixupAIPawnNameIndex"), Value::Int(0));
    assert_eq!(x.get(matched_bal, "HasLookedUpFixupIndex"), Value::Byte(1));
    // Second call uses cached index with zero writes.
    let before = x.marks();
    assert_eq!(display_name(&mut x.vm, matched_bal).unwrap(), "UVHM Fixed Name");
    assert_eq!(x.marks(), before, "cached lookup writes nothing");

    // Empty fixup DisplayName caches index 1 and falls back to PlayThroughs[2].DisplayName.
    assert_eq!(display_name(&mut x.vm, empty_bal).unwrap(), "Ultimate");
    assert_eq!(x.get(empty_bal, "FixupAIPawnNameIndex"), Value::Int(1));
    assert_eq!(x.get(empty_bal, "HasLookedUpFixupIndex"), Value::Byte(1));

    // No match caches -1 and falls back to PlayThroughs[2].DisplayName.
    assert_eq!(display_name(&mut x.vm, missing_bal).unwrap(), "Ultimate");
    assert_eq!(x.get(missing_bal, "FixupAIPawnNameIndex"), Value::Int(-1));
    assert_eq!(x.get(missing_bal, "HasLookedUpFixupIndex"), Value::Byte(1));
}

// Test 3, with review r1 of #822, item 7: `PlayerStats` None is nothing before the globals are looked at.
#[test]
fn notify_killed_enemy_s_gates() {
    let mut x = fx();
    let globals = x.world(Some(0), true).unwrap();
    let controller = x.make("WillowGame.WillowPlayerController");
    let info = x.make("Engine.WorldInfo");
    x.set(controller, "WorldInfo", Value::Object(Some(info)));
    // PlayerStats None: nothing, even with the globals cold (no definition yet, then a lazy one).
    let before = x.marks();
    notify_killed_enemy(&mut x.vm, controller).unwrap();
    let lazy = x.lazy("WillowGame.GlobalsDefinition");
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(lazy)));
    notify_killed_enemy(&mut x.vm, controller).unwrap();
    // PlayerStats set with cold globals: the definition's NotRead, nothing drawn or loaded.
    let stats = x.make("Core.Object");
    x.set(controller, "PlayerStats", Value::Object(Some(stats)));
    assert!(not_read(notify_killed_enemy(&mut x.vm, controller)).contains("WillowGame.GlobalsDefinition"));
    x.set(globals, "TheGlobalsDefinition", Value::Object(None));
    assert_eq!(not_read(notify_killed_enemy(&mut x.vm, controller)), DEFINITION_COLD, "its first load");
    assert_eq!((x.marks().1, x.marks().2), (before.1, before.2), "nothing drawn or loaded");
    // A built definition with a bare Core.Object PlayerStats (no StatProperties): explicit NotPorted storage boundary.
    let definition = x.make("WillowGame.GlobalsDefinition");
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(definition)));
    let before_set = x.marks();
    match notify_killed_enemy(&mut x.vm, controller).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted, "{n}");
            assert_eq!(n.what, PLAYER_STATS_STORAGE);
        }
        other => panic!("expected NotPorted for unmodelled PlayerStats storage, got {other:?}"),
    }
    assert_eq!(x.marks(), before_set, "write-free refusal");
    // No WorldInfo: nothing, before the definition is read.
    x.set(controller, "WorldInfo", Value::Object(None));
    x.set(globals, "TheGlobalsDefinition", Value::Object(None));
    notify_killed_enemy(&mut x.vm, controller).unwrap();
}

/// Full `NotifyKilledEnemy` Stages 1-3: action-skill kill stat + `AUT_ActionSkillKill`, `RecentKillHistory` prepend
/// and 25-entry cap, `CurrKillingSpree` + `STAT_PLAYER_KILLS_HIGHEST_SPREE` high-water mark, `AUT_SpeedyKills` timed
/// multi-kill parsing/matching, and Approved Hub Ruling R2 (`HeadlessPresentation`).
#[test]
fn notify_killed_enemy_stages_one_two_and_three() {
    let mut x = fx();
    let globals = x.world(Some(0), true).unwrap();
    let info = x.make("Engine.WorldInfo");
    let game = x.make("WillowGame.WillowGameInfo");
    let skill_mgr = x.make("WillowGame.SkillEffectManager");
    x.set(game, "GlobalSkillManager", Value::Object(Some(skill_mgr)));
    x.set(info, "Game", Value::Object(Some(game)));
    x.set(info, "TimeSeconds", Value::Float(10.0));

    let definition = x.make("WillowGame.GlobalsDefinition");
    x.set(definition, "MaxTimeBetweenSpreeKills", Value::Float(5.0));
    let ach_entries = vec![
        // Stage 1: AUT_ActionSkillKill (7), Maya, threshold 2 -> achievement 11.
        Value::structure(
            x.ach_row,
            vec![Value::Byte(AUT_ACTION_SKILL_KILL), Value::Byte(11), Value::Str("Maya".into()), Value::Int(2)],
        ),
        // Stage 3: AUT_SpeedyKills (10), "3-Skag" within 10s -> achievement 22.
        Value::structure(
            x.ach_row,
            vec![Value::Byte(AUT_SPEEDY_KILLS), Value::Byte(22), Value::Str("3-Skag".into()), Value::Int(10)],
        ),
        // Malformed StringData (missing '-' and '-' at index 0) must be skipped cleanly.
        Value::structure(
            x.ach_row,
            vec![Value::Byte(AUT_SPEEDY_KILLS), Value::Byte(33), Value::Str("NoDash".into()), Value::Int(10)],
        ),
        Value::structure(
            x.ach_row,
            vec![Value::Byte(AUT_SPEEDY_KILLS), Value::Byte(34), Value::Str("-Skag".into()), Value::Int(10)],
        ),
    ];
    x.set(definition, "AchievementData", Value::array(ach_entries));
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(definition)));

    let controller = x.make("WillowGame.WillowPlayerController");
    let stats = x.make("WillowGame.WillowBaseStats");
    let tree = x.make("WillowGame.PlayerSkillTree");
    let action_def = x.make("Core.Object");
    x.set(tree, "ActionSkill", Value::Object(Some(action_def)));
    let p_cls = x.make("WillowGame.PlayerClassDefinition");
    let name_id = x.make("WillowGame.PlayerNameIdentifierDefinition");
    x.set(name_id, "CharacterName", Value::Str("MAYA".into()));
    x.set(p_cls, "CharacterNameId", Value::Object(Some(name_id)));

    x.set(controller, "WorldInfo", Value::Object(Some(info)));
    x.set(controller, "PlayerStats", Value::Object(Some(stats)));
    x.set(controller, "PlayerClass", Value::Object(Some(p_cls)));
    x.set(controller, "PlayerSkillTree", Value::Object(Some(tree)));

    // Active action skill owned by controller.
    let active_skill = x.make("WillowGame.Skill");
    x.set(active_skill, "Definition", Value::Object(Some(action_def)));
    x.set(active_skill, "SkillInstigator", Value::Object(Some(controller)));
    x.set(active_skill, "SkillState", Value::Byte(1));
    x.set(skill_mgr, "ActiveSkills", Value::array(vec![Value::Object(Some(active_skill))]));

    let read_stat = |x: &Fx, name: &str| -> i32 {
        read_stat_storage_schema(&x.vm, stats, "test").unwrap().get_int(&x.vm, name, "test").unwrap()
    };

    // Kill 1 (t=10.0): action skill active -> STAT_ACTION_SKILL_KILLS = 1 (below threshold 2), spree = 1, best = 1.
    notify_killed_enemy_named(&mut x.vm, controller, "Skag").unwrap();
    assert_eq!(read_stat(&x, STAT_ACTION_SKILL_KILLS), 1);
    assert_eq!(read_stat(&x, STAT_HIGHEST_SPREE), 1);
    assert_eq!(x.get(controller, "CurrKillingSpree"), Value::Int(1));

    // Kill 2 (t=14.0, gap 4.0 < 5.0): triggers AUT_ActionSkillKill (total 2 >= 2), WITHOUT HeadlessPresentation ->
    // refuses with LayerAbsent BEFORE any write (zero partial writes!).
    x.set(info, "TimeSeconds", Value::Float(14.0));
    let before = x.marks();
    match notify_killed_enemy_named(&mut x.vm, controller, "skag").unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::LayerAbsent("online achievement subsystem"), "{n}");
            assert_eq!(n.what, ACHIEVEMENT_UNLOCK_NOT_PORTED);
        }
        other => panic!("expected LayerAbsent without HeadlessPresentation, got {other:?}"),
    }
    assert_eq!(x.marks(), before, "achievement refusal wrote nothing");
    assert!(x.vm.native_shadows().is_empty(), "zero native shadows");

    // Enable HeadlessPresentation (Approved Hub Ruling R2) and retry Kill 2: commits stats, spree=2, logs ach 11.
    crate::bleed_natives::enable_headless_presentation(&mut x.vm).unwrap();
    let logged = x.vm.log.len();
    notify_killed_enemy_named(&mut x.vm, controller, "skag").unwrap();
    assert_eq!(read_stat(&x, STAT_ACTION_SKILL_KILLS), 2);
    assert_eq!(read_stat(&x, STAT_HIGHEST_SPREE), 2);
    assert_eq!(x.get(controller, "CurrKillingSpree"), Value::Int(2));
    assert_eq!(&x.vm.log[logged..], [achievement_headless_line(11)]);

    // Kill 3 (t=19.0, gap == 5.0 >= MaxTimeBetweenSpreeKills): spree resets to 1 (best stays 2), action skill
    // deactivated so STAT_ACTION_SKILL_KILLS stays 2, but 3 Skags within [9.0, 19.0] unlocks AUT_SpeedyKills (22)!
    x.set(active_skill, "SkillState", Value::Byte(0));
    x.set(info, "TimeSeconds", Value::Float(19.0));
    let logged = x.vm.log.len();
    notify_killed_enemy_named(&mut x.vm, controller, "SKAG").unwrap();
    assert_eq!(read_stat(&x, STAT_ACTION_SKILL_KILLS), 2, "inactive action skill did not increment stat");
    assert_eq!(read_stat(&x, STAT_HIGHEST_SPREE), 2, "reset spree did not lower high-water mark");
    assert_eq!(x.get(controller, "CurrKillingSpree"), Value::Int(1), "elapsed == MaxTimeBetweenSpreeKills resets spree");
    assert_eq!(&x.vm.log[logged..], [achievement_headless_line(22)], "AUT_SpeedyKills matched 3 Skags within 10s");

    // RecentKillHistory prepends newest at index 0 and caps at 25 entries.
    for i in 0..30 {
        x.set(info, "TimeSeconds", Value::Float(100.0 + i as f32));
        notify_killed_enemy_named(&mut x.vm, controller, &format!("Bandit_{i}")).unwrap();
    }
    let Value::Array(hist) = x.get(controller, "RecentKillHistory") else {
        panic!("expected array");
    };
    assert_eq!(hist.len(), RECENT_KILL_HISTORY_CAP, "capped at 25");
    assert_eq!(
        struct_member(&x.vm, &hist[0], "VictimName", "test").unwrap().1,
        Value::Str("Bandit_29".into()),
        "newest kill at index 0"
    );
    assert_eq!(
        struct_member(&x.vm, &hist[24], "VictimName", "test").unwrap().1,
        Value::Str("Bandit_5".into()),
        "oldest kept kill at index 24"
    );
}

// Test 4.
#[test]
fn is_action_skill_running_is_my_action_skill_set() {
    let mut x = fx();
    let pawn = x.make("WillowGame.WillowPawn");
    assert_eq!(object(&x.vm, pawn, "MyActionSkill", "t").unwrap(), None);
    let skill = x.make("Core.Object");
    x.set(pawn, "MyActionSkill", Value::Object(Some(skill)));
    assert_eq!(object(&x.vm, pawn, "MyActionSkill", "t").unwrap(), Some(skill));
}

// Test 5.
#[test]
fn the_dialog_globals_from_the_globals_definition() {
    let mut x = fx();
    let globals = x.world(Some(0), true).unwrap();
    assert_eq!(dialog_globals(&x.vm).unwrap(), None, "no definition: None");
    let definition = x.make("WillowGame.GlobalsDefinition");
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(definition)));
    assert_eq!(dialog_globals(&x.vm).unwrap(), None, "no Dialog: None");
    let other = x.make("Core.Object");
    x.set(definition, "Dialog", Value::Object(Some(other)));
    assert_eq!(dialog_globals(&x.vm).unwrap(), None, "another class: None");
    let dialog = x.make("WillowGame.WillowDialogGlobalsDefinition");
    x.set(definition, "Dialog", Value::Object(Some(dialog)));
    assert_eq!(dialog_globals(&x.vm).unwrap(), Some(dialog));
    // A globals definition not built (a stand-in short of its slots): NotRead, nothing loaded.
    let lazy = x.lazy("WillowGame.GlobalsDefinition");
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(lazy)));
    let before = x.marks();
    assert!(not_read(dialog_globals(&x.vm)).contains("WillowGame.GlobalsDefinition"));
    assert_eq!(x.marks(), before);
    // A definition declaring Dialog as an int: a data error.
    let bad = x.make("Test.BadDefinition");
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(bad)));
    assert!(matches!(dialog_globals(&x.vm), Err(VmError::Script { .. })));
    // Reference: the set-up preload does nothing.
    x.vm.parity = ParityMode::Reference;
    assert_eq!(preload_dialog_globals(&mut x.vm).unwrap(), 0);
}

/// A VM over the combat run's fixture (which declares `WillowDialogGlobalsDefinition.Get`), no pack registered.
fn fixture_vm(dir: &std::path::Path, mode: ParityMode) -> Vm {
    let files = crate::run::fixture::files();
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let defs =
        DefStore::from_synthetic(dir, &refs, ow_defs::identity::IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    ow_vm::natives_core::register(&mut vm).unwrap();
    vm
}

fn call_get(vm: &mut Vm) -> Value {
    let f = vm.find_function(DIALOG_GLOBALS_GET).unwrap();
    vm.call(f, None, Vec::new()).unwrap().ret
}

/// Review r1 of #822, item 8 & review r2, item 1: `Get` has one owner. In `Off` with `WorldQuery` installed, both
/// registration orders use the resident world lookup (zero loads, never invoking the mission callback); without
/// `WorldQuery` (standalone mission world) and in `Reference`, the routed mission callback answers.
#[test]
fn the_dialog_globals_get_has_one_owner_in_either_registration_order() {
    let dir = std::env::temp_dir().join(format!("ow-combat-dialog-get-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let body = |tag: i32| -> ow_vm::api::NativeFn { Rc::new(move |_| Ok(Value::Int(tag))) };
    let panic_body = || -> ow_vm::api::NativeFn { Rc::new(|_| panic!("mission callback must not run in Off with WorldQuery")) };

    // Combined Off world (WorldQuery installed): both registration orders prefer resident world lookup with zero loads.
    for (sub, combat_first) in [("off_cf", true), ("off_mf", false)] {
        let mut vm = fixture_vm(&dir.join(sub), ParityMode::Off);
        ow_world::query::install(&mut vm).unwrap();
        if combat_first {
            register(&mut vm).unwrap();
            route_dialog_globals(&mut vm, panic_body()).unwrap();
        } else {
            route_dialog_globals(&mut vm, panic_body()).unwrap();
            register(&mut vm).unwrap();
        }
        let loads_before = vm.defs.load_transitions();
        assert_eq!(call_get(&mut vm), Value::Object(None));
        assert_eq!(vm.defs.load_transitions(), loads_before, "zero loads in Off ({sub})");
    }

    // Standalone Off world without WorldQuery: the mission route answers in both registration orders.
    let mut vm = fixture_vm(&dir.join("a"), ParityMode::Off);
    register(&mut vm).unwrap();
    route_dialog_globals(&mut vm, body(7)).unwrap();
    assert_eq!(call_get(&mut vm), Value::Int(7));
    // Duplicate mission route is refused.
    assert!(matches!(route_dialog_globals(&mut vm, body(11)), Err(VmError::Registration { .. })));

    let mut vm = fixture_vm(&dir.join("b"), ParityMode::Off);
    route_dialog_globals(&mut vm, body(8)).unwrap();
    register(&mut vm).unwrap();
    assert_eq!(call_get(&mut vm), Value::Int(8));

    // Reference mode (even with WorldQuery installed): the mission route answers.
    let mut vm = fixture_vm(&dir.join("ref"), ParityMode::Reference);
    ow_world::query::install(&mut vm).unwrap();
    route_dialog_globals(&mut vm, body(12)).unwrap();
    register(&mut vm).unwrap();
    assert_eq!(call_get(&mut vm), Value::Int(12));

    // Combat alone: its own rule (no globals object in this VM: None).
    let mut vm = fixture_vm(&dir.join("c"), ParityMode::Off);
    register(&mut vm).unwrap();
    ow_world::query::install(&mut vm).unwrap();
    assert_eq!(call_get(&mut vm), Value::Object(None));

    // Another owner bound it first: the route refuses as the bridge's own binding did.
    let mut vm = fixture_vm(&dir.join("d"), ParityMode::Off);
    let f = vm.find_function(DIALOG_GLOBALS_GET).unwrap();
    vm.register_native_for(f, body(9)).unwrap();
    assert!(matches!(route_dialog_globals(&mut vm, body(10)), Err(VmError::Registration { .. })));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parse_c_atoi_clamps_overflowing_negative_and_positive_strings() {
    assert_eq!(parse_c_atoi("-99999999999999999999"), i32::MIN);
    assert_eq!(parse_c_atoi("99999999999999999999"), i32::MAX);
    assert_eq!(parse_c_atoi("-2147483648"), i32::MIN);
    assert_eq!(parse_c_atoi("2147483647"), i32::MAX);
    assert_eq!(parse_c_atoi("  -2147483649xyz"), i32::MIN);
    assert_eq!(parse_c_atoi("  +2147483648xyz"), i32::MAX);
}

/// Pre-Sol audit (#878): `NotifyKilledEnemy` checks residency on Stage 1 objects (`WorldInfo.Game`,
/// `GlobalSkillManager`, `PlayerClass`) only when Stage 1 actually dereferences them.
#[test]
fn notify_killed_enemy_defers_stage1_residency_to_dereference() {
    let mut x = fx();
    let globals = x.world(Some(0), true).unwrap();
    let info = x.make("Engine.WorldInfo");
    let lazy_game = x.lazy("WillowGame.WillowGameInfo");
    x.set(info, "Game", Value::Object(Some(lazy_game)));
    x.set(info, "TimeSeconds", Value::Float(10.0));

    let definition = x.make("WillowGame.GlobalsDefinition");
    x.set(definition, "MaxTimeBetweenSpreeKills", Value::Float(5.0));
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(definition)));

    let controller = x.make("WillowGame.WillowPlayerController");
    let stats = x.make("WillowGame.WillowBaseStats");
    x.set(controller, "WorldInfo", Value::Object(Some(info)));
    x.set(controller, "PlayerStats", Value::Object(Some(stats)));
    // PlayerClass & PlayerSkillTree are None: WorldInfo.Game is never dereferenced.
    notify_killed_enemy_named(&mut x.vm, controller, "Skag").unwrap();
    assert_eq!(x.get(controller, "CurrKillingSpree"), Value::Int(1));

    // Resident Game + SkillManager with no active skills, and slotless PlayerClass: PlayerClass is never dereferenced.
    let game = x.make("WillowGame.WillowGameInfo");
    let skill_mgr = x.make("WillowGame.SkillEffectManager");
    x.set(game, "GlobalSkillManager", Value::Object(Some(skill_mgr)));
    x.set(info, "Game", Value::Object(Some(game)));
    let tree = x.make("WillowGame.PlayerSkillTree");
    let action_def = x.make("Core.Object");
    x.set(tree, "ActionSkill", Value::Object(Some(action_def)));
    let lazy_player_class = x.lazy("WillowGame.PlayerClassDefinition");
    x.set(controller, "PlayerClass", Value::Object(Some(lazy_player_class)));
    x.set(controller, "PlayerSkillTree", Value::Object(Some(tree)));
    x.set(info, "TimeSeconds", Value::Float(11.0));
    notify_killed_enemy_named(&mut x.vm, controller, "Skag").unwrap();
    assert_eq!(x.get(controller, "CurrKillingSpree"), Value::Int(2));
}
