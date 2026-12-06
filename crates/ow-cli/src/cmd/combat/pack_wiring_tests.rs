//! Every native pack the slice gate wires, registered together on one VM, with no duplicate key and no silent shadow.
//! #744's landing check: `WillowPawn.InitializeBehaviorProviders()` was bound by both ow-world and the kernel pack,
//! which only an installed run met, because no test registered both. Lane PLACEHOLDER-SHADOWS: a key one pack binds
//! and another gives up (a keep-existing check, an `is_bound` guard, or a swallowed refusal) is caught too, through the
//! VM's shadow audit (`ow_vm::api::audit_new_vms`). AI-assisted (Claude Code).
//!
//! The packages are invented (AGENTS.md rule 9). They declare, as the game's do, the natives the packs bind by their
//! declaration (`kernel::natives::bind` and `ow_combat::hit::bind` bind only declared functions), and the two script
//! functions the inventory pack overrides, so every pack registers here as it does in the installed run. They also
//! declare `ResolveContext`, `AddAttributeModifier` and `Actor.Trace` with their game parameters (lane
//! SHADOW-AUDIT-FOLLOWUPS-2), so the test meets the three allowed shadows itself, and fails if `ow_combat::hit::bind`
//! loses `#[track_caller]`.

use std::sync::atomic::{AtomicU32, Ordering};

use ow_core::ParityMode;
use ow_package::testkit::reflect::toy_struct;
use ow_package::testkit::script::{Asm, CPF_OPT, CPF_OUT, FunctionSpec, Param, ScriptToy};
use ow_vm::api::{NativePack, audit_new_vms};
use ow_vm::error::VmError;

use super::super::{shared_wrapper_shadow, world};

const NATIVE: u32 = 0x400 | 0x20000;
const NATIVE_ITERATOR: u32 = 0x400 | 0x20000 | 0x4;
const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
static NEXT: AtomicU32 = AtomicU32::new(0);

fn script_function(t: &mut ScriptToy, owner: i32, name: &str) {
    t.function(owner, name, &[], None, &[], &FunctionSpec::new(SCRIPT, name), |_| {
        let mut a = Asm::new();
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
}

fn native_function(t: &mut ScriptToy, owner: i32, name: &str) {
    t.function(owner, name, &[], None, &[], &FunctionSpec::new(NATIVE, name), |_| None);
}

/// `WillowGame`: `WillowPawn` with its native `InitializeBehaviorProviders()`, `WillowPlayerController` with its native
/// `UpdateInputContext()`, and `WillowWeapon` with the script `CalculateWeaponBaseValues()`.
fn willow_game() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "BoolProperty",
        "ByteProperty",
        "IntProperty",
        "FloatProperty",
        "ObjectProperty",
        "ClassProperty",
    ]);
    let object = t.class("Object", 0);
    let pawn = t.class("WillowPawn", object);
    native_function(&mut t, pawn, "InitializeBehaviorProviders");
    let skill_tree = t.class("PlayerSkillTree", object);
    t.function(
        skill_tree,
        "Initialize",
        &[Param { type_ref: object, ..Param::new("Object", "SkillTreeDef") }],
        None,
        &[],
        &FunctionSpec::new(NATIVE, "Initialize"),
        |_| None,
    );
    t.function(
        skill_tree,
        "HasTrainedASkillOfType",
        &[Param::new("Byte", "SkillType")],
        Some(("Bool", 0)),
        &[],
        &FunctionSpec::new(NATIVE, "HasTrainedASkillOfType"),
        |_| None,
    );
    let controller = t.class("WillowPlayerController", object);
    t.prop("Float", controller, "KillSkillTimeRemaining", 0, 0);
    t.prop("Float", controller, "DurationOfLastKillSkillActivation", 0, 0);
    t.prop("Float", controller, "KillSkillDurationMultiplier", 0, 0);
    t.prop("Object", controller, "PlayerSkillTree", 0, skill_tree);
    t.prop("Bool", controller, "bNetDirty", 0, 0);
    native_function(&mut t, controller, "UpdateInputContext");
    // Review r1 of #852 (MED-2): Off progression natives owned by ow_combat::xp inside hit::Pack.
    native_with(&mut t, controller, "ExpEarn", &[
        ("Int", "Exp", 0, 0),
        ("Byte", "Source", 0, 0),
        ("Byte", "ExpType", CPF_OPT, 0),
    ]);
    native_with(&mut t, controller, "GetMaxExpLevel", &[]);
    native_with(&mut t, controller, "GetExpPointsRequiredForLevel", &[("Int", "Level", 0, 0)]);
    native_with(&mut t, controller, "GetExpPoints", &[]);
    native_function(&mut t, controller, "UpdateLcdExp");
    // Lane IMPL-COMBAT-GET-INVENTORY-PAWN: GetInventoryPawn declared so combat::world() and ow_inventory::manager::Pack
    // both exercise register_get_inventory_pawn with zero duplicate registration and zero shadow-audit record.
    native_function(&mut t, controller, "GetInventoryPawn");
    t.function(
        controller,
        "NotifyInstinctSkillAction",
        &[Param::new("Byte", "Action")],
        None,
        &[],
        &FunctionSpec::new(NATIVE, "NotifyInstinctSkillAction"),
        |_| None,
    );
    t.function(
        controller,
        "UpdateKillSkills",
        &[Param::new("Bool", "bActivate")],
        Some(("Bool", 0)),
        &[],
        &FunctionSpec::new(SCRIPT, "UpdateKillSkills"),
        |_| {
            let mut a = Asm::new();
            // Return(True): opcode 0x04 followed by True (0x27).
            a.stmt().raw(&[0x04, 0x27]);
            a.end();
            Some(a)
        },
    );
    let exp_pool = t.class("ExperienceResourcePool", object);
    native_with(&mut t, exp_pool, "ApplyExpPointsToExpLevel", &[("Bool", "bCheated", CPF_OPT, 0)]);
    let leviathan = t.class("WillowLeviathanService", object);
    native_function(&mut t, leviathan, "RecordPointsEarnedEventForPlayer");
    native_function(&mut t, leviathan, "RecordPlayerCharacterGainedLevelEventForPlayer");
    let weapon = t.class("WillowWeapon", object);
    script_function(&mut t, weapon, "CalculateWeaponBaseValues");
    // Lane IMPL-COMBAT-INVENTORY-ITERATORS: ItemActors declared so combat::world() and ow_inventory::manager::Pack
    // both exercise register_iterators with zero duplicate registration.
    let inv_mgr = t.class("WillowInventoryManager", object);
    let item_params = vec![
        Param { type_ref: object, ..Param::new("Class", "BaseClass") },
        Param { flags: CPF_OUT, type_ref: object, ..Param::new("Object", "Item") },
        Param { flags: CPF_OPT, ..Param::new("Bool", "bOnlyReadied") },
    ];
    t.function(inv_mgr, "ItemActors", &item_params, None, &[], &FunctionSpec::new(NATIVE_ITERATOR, "ItemActors"), |_| None);
    // Lane IMPL-COMBAT-AWARENESS-WIRING: declare the three awareness natives so combat::world() binds them in Off
    // with zero shadows and leaves them unbound in Reference.
    let mind = t.class("WillowMind", object);
    native_with(&mut t, mind, "NotifyAttackedBy", &[("Object", "Attacker", 0, object), ("Bool", "bDamaged", 0, 0)]);
    native_with(&mut t, mind, "IsAwareOfTarget", &[("Object", "PotentialTarget", 0, object)]);
    let ai_comp = t.class("WillowAIComponent", object);
    native_with(&mut t, ai_comp, "GetThreatLevel", &[("Object", "Target", 0, object)]);
    t.build()
}

/// A native with these declared parameters (each `(kind, name, extra flags, type reference)`).
fn native_with(t: &mut ScriptToy, owner: i32, name: &str, params: &[(&str, &str, u64, i32)]) {
    let declared: Vec<Param> =
        params.iter().map(|&(kind, n, flags, type_ref)| Param { flags, type_ref, ..Param::new(kind, n) }).collect();
    t.function(owner, name, &declared, None, &[], &FunctionSpec::new(NATIVE, name), |_| None);
}

/// `Engine`: the classes the world's set-up looks up, and `AttributeEffect` with the script `ApplyAttributeEffects()`.
/// Also the three keys two packs bind to one implementation each (`combat::shared_wrapper_shadow`):
/// `AttributeDefinitionBase.ResolveContext(object)`, `AttributeDefinitionBase.AddAttributeModifier(object,object,bool)`
/// and `Actor.Trace` with the game's ten parameters (the `Vector` and `TraceHitInfo` structs invented here).
fn engine() -> Vec<u8> {
    let mut t = ScriptToy::new(&["Object", "Bool", "Int", "Float", "Struct", "Class"]);
    let object = t.class("Object", 0);
    let vector = toy_struct(&mut t, object, "Vector", None);
    for f in ["X", "Y", "Z"] {
        t.prop("Float", vector, f, 0, 0);
    }
    let info = toy_struct(&mut t, object, "TraceHitInfo", None);
    t.prop("Float", info, "ToyField", 0, 0);
    let actor = t.class("Actor", object);
    native_with(&mut t, actor, "Trace", &[
        ("Struct", "HitLocation", CPF_OUT, vector),
        ("Struct", "HitNormal", CPF_OUT, vector),
        ("Struct", "TraceEnd", 0, vector),
        ("Struct", "TraceStart", CPF_OPT, vector),
        ("Bool", "bTraceActors", CPF_OPT, 0),
        ("Struct", "Extent", CPF_OPT, vector),
        ("Struct", "HitInfo", CPF_OPT | CPF_OUT, info),
        ("Int", "ExtraTraceFlags", CPF_OPT, 0),
        ("Bool", "bTraceBulletListeners", CPF_OPT, 0),
        ("Object", "BulletListenerSource", CPF_OPT, object),
    ]);
    // Lane FIX-IS-PLAYER-PAWN-AND-UNBOUND-KEYS: the arms' attach, which the combat world now binds itself.
    native_with(&mut t, actor, "AttachComponent", &[("Object", "NewComponent", 0, object)]);
    let pawn = t.class("Pawn", actor);
    native_with(&mut t, pawn, "IsAliveAndWell", &[]);
    let effect = t.class("AttributeEffect", object);
    script_function(&mut t, effect, "ApplyAttributeEffects");
    let attribute = t.class("AttributeDefinitionBase", object);
    native_with(&mut t, attribute, "ResolveContext", &[("Object", "ContextSource", 0, object)]);
    native_with(&mut t, attribute, "AddAttributeModifier", &[
        ("Object", "Context", 0, object),
        ("Object", "Modifier", 0, object),
        ("Bool", "bAllowDuplicate", 0, 0),
    ]);
    // Lane IMPL-COMBAT-INVENTORY-ITERATORS: InventoryActors declared so combat::world() and ow_inventory::manager::Pack
    // both exercise register_iterators with zero duplicate registration.
    let inv_mgr = t.class("InventoryManager", object);
    let inv_params = vec![
        Param { type_ref: object, ..Param::new("Class", "BaseClass") },
        Param { flags: CPF_OUT, type_ref: object, ..Param::new("Object", "Inv") },
        Param { flags: CPF_OPT, ..Param::new("Bool", "bOnlyReadied") },
    ];
    t.function(
        inv_mgr,
        "InventoryActors",
        &inv_params,
        None,
        &[],
        &FunctionSpec::new(NATIVE_ITERATOR, "InventoryActors"),
        |_| None,
    );
    t.build()
}

/// `GearboxFramework`: `GearboxPawn.GetSMComponent` and `SpecialMoveComponent` / `SpecialMoveDefinition` natives
/// (lane IMPL-COMBAT-SPECIAL-MOVE-WIRING) so `combat::world()` and `ow_skills::action_skill::Pack` both exercise
/// `special_move::register` and `register_get_sm_component` with zero duplicate error and zero extra shadow.
fn gearbox_framework() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "BoolProperty",
        "FloatProperty",
        "NameProperty",
        "ObjectProperty",
        "ClassProperty",
        "InterfaceProperty",
    ]);
    let object = t.class("Object", 0);
    let pawn = t.class("GearboxPawn", object);
    native_with(&mut t, pawn, "GetSMComponent", &[]);
    let def = t.class("SpecialMoveDefinition", object);
    native_with(&mut t, def, "GetSMDToPlay", &[("Interface", "SMI", 0, object)]);
    native_with(&mut t, def, "IsLocalAuthority", &[("Interface", "SMI", 0, object)]);
    let comp = t.class("SpecialMoveComponent", object);
    let play_params = [
        ("Object", "NewSMD", 0, object),
        ("Float", "PlayRateScale", CPF_OPT, 0),
        ("Float", "Duration", CPF_OPT, 0),
        ("Name", "CallbackName", CPF_OPT, 0),
        ("Object", "CallbackObject", CPF_OPT, object),
        ("Object", "Data", CPF_OPT, object),
    ];
    native_with(&mut t, comp, "Play", &play_params);
    native_with(&mut t, comp, "PlayLocal", &play_params);
    native_with(&mut t, comp, "Queue", &play_params);
    native_with(&mut t, comp, "GetSMNode", &[]);
    native_with(&mut t, comp, "IsPlayingClass", &[("Class", "SMClass", 0, object)]);
    t.build()
}

#[test]
fn the_slice_gate_s_packs_register_together_with_no_duplicate_key() {
    let dir = std::env::temp_dir().join(format!(
        "ow-cli-pack-wiring-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("WillowGame.upk"), willow_game()).unwrap();
    std::fs::write(dir.join("Engine.upk"), engine()).unwrap();
    std::fs::write(dir.join("GearboxFramework.upk"), gearbox_framework()).unwrap();
    audit_new_vms(true);
    // link 1's world (`--combat-run`): the world's own natives, then its packs, the kernel pack among them.
    let built = world(&dir, ParityMode::Off);
    audit_new_vms(false);
    let mut world = built.expect("the combat-run world registers with no duplicate key");
    // The packs the equip, pickup, skill-tree and cast links add, on the same VM.
    ow_inventory::manager::Pack.register(&mut world.vm).expect("the inventory pack");
    ow_skills::tree::Pack.register(&mut world.vm).expect("the skill tree pack");
    ow_skills::action_skill::Pack.register(&mut world.vm).expect("the action skill pack");
    let all = world.vm.native_shadows();
    let shadows: Vec<_> = all.iter().filter(|s| !shared_wrapper_shadow(s)).collect();
    assert!(shadows.is_empty(), "keys one pack bound and another gave up: {shadows:#?}");
    // The allowance arms met here: the helper's #[track_caller] names the action skill file. `ResolveContext` (lane
    // IMPL-LINKS-5-13-14-TAIL) and `AddAttributeModifier` (lane IMPL-COMBAT-ADD-MODIFIER-AND-PROT-TIMER) are the combat
    // world's own bindings, which both later packs give up, so each shows twice.
    let mut allowed: Vec<&str> = all.iter().filter(|s| shared_wrapper_shadow(s)).map(|s| s.key.as_str()).collect();
    allowed.sort_unstable();
    let mut want = vec![
        ow_inventory::equip::natives::ADD_MODIFIER,
        ow_inventory::equip::natives::ADD_MODIFIER,
        super::super::ACTOR_TRACE_KEY,
        super::super::PAWN_IS_ALIVE_AND_WELL_KEY,
        ow_inventory::equip::natives::RESOLVE_CONTEXT,
        ow_inventory::equip::natives::RESOLVE_CONTEXT,
    ];
    want.sort_unstable();
    assert_eq!(allowed, want, "the allowed shadows, met by this test's packs");
    let combat_bound = all
        .iter()
        .filter(|s| s.key == ow_inventory::equip::natives::RESOLVE_CONTEXT)
        .all(|s| s.bound_by.replace('\\', "/").ends_with("ow-combat/src/links5_13_14.rs"));
    assert!(combat_bound, "the combat world binds ResolveContext first: {all:#?}");
    let combat_add_bound = all
        .iter()
        .filter(|s| s.key == ow_inventory::equip::natives::ADD_MODIFIER)
        .all(|s| s.bound_by.replace('\\', "/").ends_with("ow-combat/src/protection_timer.rs"));
    assert!(combat_add_bound, "the combat world binds AddAttributeModifier first: {all:#?}");
    // Checked after `native_shadows()` because `is_bound` / `has_native` record shadow checks under audit_new_vms.
    let sm_play = world.vm.find_function("GearboxFramework.SpecialMoveComponent.Play").unwrap();
    assert!(world.vm.is_bound(sm_play), "SpecialMoveComponent.Play is bound in Off");
    assert!(
        world.vm.has_native(ow_skills::action_skill::GET_SM_COMPONENT),
        "GearboxPawn.GetSMComponent is bound in Off"
    );
    // The key answers with the kernel pack's rule: its declaration check, not a placeholder's NotRead.
    let class = world.vm.find_class("WillowGame.WillowPawn").unwrap();
    let pawn = world.vm.instantiate(class, "Pawn").unwrap();
    let f = world.vm.find_function("WillowGame.WillowPawn.InitializeBehaviorProviders").unwrap();
    match world.vm.call(f, Some(pawn), vec![]) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("declares no ConsumerHandle"), "{message}"),
        other => panic!("expected the kernel rule's declaration check, got {other:?}"),
    }
    drop(world);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Lane FIX-IS-PLAYER-PAWN-AND-UNBOUND-KEYS: link 1's combat world binds `Actor.AttachComponent` (ow-inventory's
/// rule, through `bind_engine_attach`), `Pawn.IsPlayerPawn()` and the two `MaterialInstanceConstant` keys in Off, and
/// none of them in Reference. The inventory pack registered after it reuses the binding (no shadow: the test above).
#[test]
fn the_combat_world_binds_the_three_once_unbound_keys_in_off_only() {
    use ow_inventory::equip::material_instances::{MIC_SET_PARENT, MIC_SET_VECTOR_PARAMETER_VALUE};
    use ow_world::world::render_hooks::IS_PLAYER_PAWN;
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let dir = std::env::temp_dir().join(format!(
            "ow-cli-pack-wiring-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("WillowGame.upk"), willow_game()).unwrap();
        std::fs::write(dir.join("Engine.upk"), engine()).unwrap();
        let mut world = world(&dir, mode).expect("the combat-run world");
        let off = mode == ParityMode::Off;
        let attach = world.vm.find_function("Engine.Actor.AttachComponent").unwrap();
        assert_eq!(world.vm.is_bound(attach), off, "Actor.AttachComponent in {mode:?}");
        for path in [
            ow_ai::awareness::vm::NOTIFY_ATTACKED_BY,
            ow_ai::awareness::vm::IS_AWARE,
            ow_ai::awareness::vm::GET_THREAT,
        ] {
            let f = world.vm.find_function(path).unwrap();
            assert_eq!(world.vm.is_bound(f), off, "{path} in {mode:?}");
        }
        for key in [IS_PLAYER_PAWN, MIC_SET_PARENT, MIC_SET_VECTOR_PARAMETER_VALUE] {
            assert_eq!(world.vm.has_native(key), off, "{key} in {mode:?}");
        }
        let tree_init = world.vm.find_function("WillowGame.PlayerSkillTree.Initialize").unwrap();
        assert_eq!(world.vm.is_bound(tree_init), off, "PlayerSkillTree.Initialize in {mode:?}");
        let has_trained = world.vm.find_function("WillowGame.PlayerSkillTree.HasTrainedASkillOfType").unwrap();
        assert_eq!(world.vm.is_bound(has_trained), off, "PlayerSkillTree.HasTrainedASkillOfType in {mode:?}");
        drop(world);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// PR #855 r2/r3: `ow-cli`'s Off combat world (`combat::world`) binds both `PlayerSkillTree.Initialize` and
/// `PlayerSkillTree.HasTrainedASkillOfType` via `ow_skills::tree::init::Pack` so a tree populated through the
/// native `PlayerSkillTree.Initialize` entry point drives `WillowPlayerController.NotifyInstinctSkillAction(ISA_KilledEnemy)`
/// end to end, writing the seeded nonzero kill-skill duration to both `KillSkillTimeRemaining` and
/// `DurationOfLastKillSkillActivation` on fresh activation with zero shadows and Reference unchanged.
#[test]
fn off_combat_world_runs_kill_skill_path_through_bound_has_trained_a_skill_of_type() {
    use std::rc::Rc;

    use ow_object::heap::Origin;
    use ow_object::ids::PropAddr;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::{StructValue, Value};

    let dir = std::env::temp_dir().join(format!(
        "ow-cli-kill-skill-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("WillowGame.upk"), willow_game()).unwrap();
    std::fs::write(dir.join("Engine.upk"), engine()).unwrap();

    let mut w = world(&dir, ParityMode::Off).expect("combat world Off");
    let pc_cls = w.vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let tree_cls = w.vm.find_class("WillowGame.PlayerSkillTree").unwrap();
    let obj_cls = w.vm.find_class("WillowGame.Object").unwrap();

    let e_skill_type = {
        let names = [
            "SKILL_TYPE_Passive",
            "SKILL_TYPE_Action",
            "SKILL_TYPE_ActionAugment",
            "SKILL_TYPE_Kill",
            "SKILL_TYPE_Proficiency",
        ]
        .into_iter()
        .map(|n| w.vm.space.names.intern(n))
        .collect();
        w.vm.space.classes.define_enum("WillowGame.SkillDefinition.ESkillType", names).unwrap()
    };
    let e_dur_type = {
        let names = ["DURATION_Infinite", "DURATION_Timed"]
            .into_iter()
            .map(|n| w.vm.space.names.intern(n))
            .collect();
        w.vm.space.classes.define_enum("WillowGame.SkillDefinition.EDurationType", names).unwrap()
    };
    let d = |vm: &mut ow_vm::api::Vm, name: &str, kind: PropKind| PropertyDecl::new(vm.space.names.intern(name), kind);
    let skill_props = vec![
        d(&mut w.vm, "SkillName", PropKind::Str),
        d(&mut w.vm, "SkillType", PropKind::Byte { enum_: Some(e_skill_type) }),
        d(&mut w.vm, "DurationType", PropKind::Byte { enum_: Some(e_dur_type) }),
        d(&mut w.vm, "MaxGrade", PropKind::Int),
        d(&mut w.vm, "bSubjectToGradeRules", PropKind::Bool),
        d(&mut w.vm, "InitialDuration", PropKind::Float),
        d(&mut w.vm, "DefaultStartingGrade", PropKind::Int),
        d(&mut w.vm, "bCanBeToggledOff", PropKind::Bool),
        d(&mut w.vm, "ActionSkillArchetype", PropKind::Object { class: obj_cls }),
        d(&mut w.vm, "SkillEffectDefinitions", PropKind::Array(Box::new(PropKind::Object { class: obj_cls }))),
        d(&mut w.vm, "SkillConstraints", PropKind::Array(Box::new(PropKind::Object { class: obj_cls }))),
        d(&mut w.vm, "SkillEffectPresentations", PropKind::Array(Box::new(PropKind::Object { class: obj_cls }))),
    ];
    let skill_cls = w
        .vm
        .space
        .classes
        .define("Test.KillSkillDef", Some(obj_cls), skill_props)
        .unwrap();

    // Synthetic SkillTreeDefinition + SkillTreeBranchDefinition for `PlayerSkillTree.Initialize`.
    let tier_fields = vec![
        d(&mut w.vm, "Skills", PropKind::Array(Box::new(PropKind::Object { class: obj_cls }))),
        d(&mut w.vm, "PointsToUnlockNextTier", PropKind::Int),
    ];
    let tier_sid = w
        .vm
        .space
        .classes
        .define_struct("Test.SkillTreeTier", None, tier_fields)
        .unwrap();
    let branch_props = vec![
        d(&mut w.vm, "Layout", PropKind::Object { class: obj_cls }),
        d(&mut w.vm, "Tiers", PropKind::Array(Box::new(PropKind::Struct(tier_sid)))),
        d(&mut w.vm, "Children", PropKind::Array(Box::new(PropKind::Object { class: obj_cls }))),
    ];
    let branch_cls = w
        .vm
        .space
        .classes
        .define("Test.SkillTreeBranchDefinition", Some(obj_cls), branch_props)
        .unwrap();
    let tree_def_props = vec![d(&mut w.vm, "Root", PropKind::Object { class: branch_cls })];
    let tree_def_cls = w
        .vm
        .space
        .classes
        .define("WillowGame.SkillTreeDefinition", Some(obj_cls), tree_def_props)
        .unwrap();

    // Seed a nonzero kill-skill duration (7.0s for 1 player) via GlobalsDefinition.KillSkillDurationsPerPlayers,
    // plus WeaponProficiencySkills (empty array) required by `PlayerSkillTree.Initialize` in Off.
    let ksd_fields = vec![
        d(&mut w.vm, "Players", PropKind::Int),
        d(&mut w.vm, "Duration", PropKind::Float),
    ];
    let ksd_sid = w
        .vm
        .space
        .classes
        .define_struct("WillowGame.GlobalsDefinition.KillSkillDuration", None, ksd_fields)
        .unwrap();
    let gdef_props = vec![
        d(
            &mut w.vm,
            "KillSkillDurationsPerPlayers",
            PropKind::Array(Box::new(PropKind::Struct(ksd_sid))),
        ),
        d(
            &mut w.vm,
            "WeaponProficiencySkills",
            PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
        ),
    ];
    let gdef_cls = w
        .vm
        .space
        .classes
        .define("WillowGame.GlobalsDefinition", Some(obj_cls), gdef_props)
        .unwrap();
    let globals_props = vec![d(&mut w.vm, "TheGlobalsDefinition", PropKind::Object { class: gdef_cls })];
    let globals_cls = w
        .vm
        .space
        .classes
        .define("WillowGame.WillowGlobals", Some(obj_cls), globals_props)
        .unwrap();
    let gdef = w.vm.space.alloc(gdef_cls, "ToyGlobalsDef", None, Origin::Runtime).unwrap();
    let globals = w.vm.space.alloc(globals_cls, "ToyGlobals", None, Origin::Runtime).unwrap();
    let p_ksd = w.vm.space.prop(gdef_cls, "KillSkillDurationsPerPlayers").unwrap();
    let ksd_row = Value::Struct(Rc::new(StructValue {
        ty: ksd_sid,
        fields: vec![Value::Int(1), Value::Float(7.0)],
    }));
    w.vm.space.write(gdef, PropAddr::scalar(p_ksd), Value::array(vec![ksd_row])).unwrap();
    let p_the_gdef = w.vm.space.prop(globals_cls, "TheGlobalsDefinition").unwrap();
    w.vm.space.write(globals, PropAddr::scalar(p_the_gdef), Value::Object(Some(gdef))).unwrap();
    w.query().borrow_mut().set_globals(globals);

    let make_tree_def = |vm: &mut ow_vm::api::Vm, tag: &str, default_grade: i32| {
        let skill = vm.space.alloc(skill_cls, &format!("WreckSkill_{tag}"), None, Origin::Runtime).unwrap();
        let p_type = vm.space.prop(skill_cls, "SkillType").unwrap();
        let p_max = vm.space.prop(skill_cls, "MaxGrade").unwrap();
        let p_start = vm.space.prop(skill_cls, "DefaultStartingGrade").unwrap();
        vm.space.write(skill, PropAddr::scalar(p_type), Value::Byte(3)).unwrap();
        vm.space.write(skill, PropAddr::scalar(p_max), Value::Int(5)).unwrap();
        vm.space.write(skill, PropAddr::scalar(p_start), Value::Int(default_grade)).unwrap();

        let branch = vm.space.alloc(branch_cls, &format!("RootBranch_{tag}"), None, Origin::Runtime).unwrap();
        let p_tiers = vm.space.prop(branch_cls, "Tiers").unwrap();
        let tier = Value::Struct(Rc::new(StructValue {
            ty: tier_sid,
            fields: vec![Value::array(vec![Value::Object(Some(skill))]), Value::Int(5)],
        }));
        vm.space.write(branch, PropAddr::scalar(p_tiers), Value::array(vec![tier])).unwrap();

        let tree_def = vm.space.alloc(tree_def_cls, &format!("TreeDef_{tag}"), None, Origin::Runtime).unwrap();
        let p_root = vm.space.prop(tree_def_cls, "Root").unwrap();
        vm.space.write(tree_def, PropAddr::scalar(p_root), Value::Object(Some(branch))).unwrap();
        tree_def
    };

    let pc = w.vm.instantiate(pc_cls, "MayaPC").unwrap();
    let f_tree_init = w.vm.find_function("WillowGame.PlayerSkillTree.Initialize").unwrap();
    let f_notify = w.vm.find_function(ow_combat::second_wind::NOTIFY_INSTINCT_SKILL_ACTION).unwrap();

    let p_tree = w.vm.space.prop(pc_cls, "PlayerSkillTree").unwrap();
    let p_rem = w.vm.space.prop(pc_cls, "KillSkillTimeRemaining").unwrap();
    let p_last_dur = w.vm.space.prop(pc_cls, "DurationOfLastKillSkillActivation").unwrap();
    let p_mult = w.vm.space.prop(pc_cls, "KillSkillDurationMultiplier").unwrap();
    let p_dirty = w.vm.space.prop(pc_cls, "bNetDirty").unwrap();

    // 1. Initialize an untrained tree through the native `PlayerSkillTree.Initialize` entry point:
    //    HasTrainedASkillOfType(3) -> false; clears KillSkillTimeRemaining to 0.0 and sets bNetDirty.
    let untrained_def = make_tree_def(&mut w.vm, "Untrained", 0);
    let untrained_tree = w.vm.instantiate(tree_cls, "MayaTreeUntrained").unwrap();
    w.vm.call(f_tree_init, Some(untrained_tree), vec![Value::Object(Some(untrained_def))]).unwrap();
    w.vm.space.write(pc, PropAddr::scalar(p_tree), Value::Object(Some(untrained_tree))).unwrap();
    w.vm.space.write(pc, PropAddr::scalar(p_rem), Value::Float(4.0)).unwrap();
    w.vm.space.write(pc, PropAddr::scalar(p_mult), Value::Float(1.5)).unwrap();
    w.vm.space.write(pc, PropAddr::scalar(p_dirty), Value::Bool(false)).unwrap();
    w.vm.call(f_notify, Some(pc), vec![Value::Byte(ow_combat::second_wind::ISA_KILLED_ENEMY)]).unwrap();
    assert_eq!(*w.vm.space.read(pc, PropAddr::scalar(p_rem)).unwrap(), Value::Float(0.0));
    assert_eq!(*w.vm.space.read(pc, PropAddr::scalar(p_dirty)).unwrap(), Value::Bool(true));

    // 2. Initialize a trained tree (DefaultStartingGrade = 1) through native `PlayerSkillTree.Initialize`:
    //    HasTrainedASkillOfType(3) -> true; activates kill skills from 0.0 and writes 7.0 * 1.5 = 10.5
    //    to BOTH `KillSkillTimeRemaining` and `DurationOfLastKillSkillActivation` plus `bNetDirty = true`.
    let trained_def = make_tree_def(&mut w.vm, "Trained", 1);
    let trained_tree = w.vm.instantiate(tree_cls, "MayaTreeTrained").unwrap();
    w.vm.call(f_tree_init, Some(trained_tree), vec![Value::Object(Some(trained_def))]).unwrap();
    w.vm.space.write(pc, PropAddr::scalar(p_tree), Value::Object(Some(trained_tree))).unwrap();
    w.vm.space.write(pc, PropAddr::scalar(p_last_dur), Value::Float(0.0)).unwrap();
    w.vm.space.write(pc, PropAddr::scalar(p_dirty), Value::Bool(false)).unwrap();
    w.vm.call(f_notify, Some(pc), vec![Value::Byte(ow_combat::second_wind::ISA_KILLED_ENEMY)]).unwrap();
    assert_eq!(*w.vm.space.read(pc, PropAddr::scalar(p_rem)).unwrap(), Value::Float(10.5));
    assert_eq!(*w.vm.space.read(pc, PropAddr::scalar(p_last_dur)).unwrap(), Value::Float(10.5));
    assert_eq!(*w.vm.space.read(pc, PropAddr::scalar(p_dirty)).unwrap(), Value::Bool(true));

    drop(w);
    let _ = std::fs::remove_dir_all(&dir);
}
