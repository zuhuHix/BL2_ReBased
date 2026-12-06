//! Synthetic unit tests for the four Maya native context resolvers in `ParityMode::Off` and `ParityMode::Reference`
//! preservation (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` sections 3.1-3.4; AGENTS.md rule 9: invented classes, objects
//! and values only).

use std::sync::atomic::{AtomicU32, Ordering};

use ow_core::ParityMode;
use ow_defs::identity::IdentityPolicy;
use ow_object::ids::ClassId;
use ow_object::layout::{PropKind, PropertyDecl};
use ow_package::testkit::reflect::{CLASS_INTERFACE, ClassBodySpec, Declarations, class_body};

use super::*;

static TAG: AtomicU32 = AtomicU32::new(0);

const SKILL_RESOLVER: &str = "WillowGame.SkillAttributeContextResolver";
const WILLOW_MIND_RESOLVER: &str = "WillowGame.WillowMindAttributeContextResolver";
const STATUS_EFFECT_RESOLVER: &str = "WillowGame.StatusEffectChanceModifierResolver";
const PROFICIENCY_RESOLVER: &str = "WillowGame.CurrentProficiencySkillAttributeContextResolver";

struct MayaWorld {
    w: World,
    sys: AttributeSystem,
    object: ClassId,
    actor: ClassId,
    pawn: ClassId,
    ai_pawn: ClassId,
    controller: ClassId,
    wpc: ClassId,
    mind: ClassId,
    world_info_c: ClassId,
    game_info_c: ClassId,
    willow_game_c: ClassId,
    manager_c: ClassId,
    skill_c: ClassId,
    skill_def_c: ClassId,
    tree_c: ClassId,
}

fn maya_world() -> MayaWorld {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let actor_id = space.classes.declare("Engine.Actor").unwrap();
    let wi_id = space.classes.declare("Engine.WorldInfo").unwrap();
    let pawn_id = space.classes.declare("Engine.Pawn").unwrap();
    let ctrl_id = space.classes.declare("Engine.Controller").unwrap();
    let mind_id = space.classes.declare("WillowGame.WillowMind").unwrap();
    let game_id = space.classes.declare("Engine.GameInfo").unwrap();
    let mgr_id = space.classes.declare("WillowGame.SkillEffectManager").unwrap();
    let skill_id = space.classes.declare("WillowGame.Skill").unwrap();
    let def_id = space.classes.declare("WillowGame.SkillDefinition").unwrap();
    let tree_id = space.classes.declare("WillowGame.PlayerSkillTree").unwrap();

    let d = |s: &mut ObjectSpace, name: &str, kind: PropKind| PropertyDecl::new(s.names.intern(name), kind);
    let actor_props = vec![
        d(&mut space, "Owner", obj_kind(actor_id)),
        d(&mut space, "WorldInfo", obj_kind(wi_id)),
        d(&mut space, "Role", PropKind::Byte { enum_: None }),
    ];
    let actor = space.classes.define("Engine.Actor", Some(object), actor_props).unwrap();
    let wi_props = vec![d(&mut space, "Game", obj_kind(game_id))];
    let world_info_c = space.classes.define("Engine.WorldInfo", Some(actor), wi_props).unwrap();
    let game_info_c = space.classes.define("Engine.GameInfo", Some(actor), vec![]).unwrap();
    let wg_props = vec![d(&mut space, "GlobalSkillManager", obj_kind(mgr_id))];
    let willow_game_c = space
        .classes
        .define("WillowGame.WillowGameInfo", Some(game_info_c), wg_props)
        .unwrap();
    let pawn_props = vec![d(&mut space, "Controller", obj_kind(ctrl_id))];
    let pawn = space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();
    let ai_props = vec![d(&mut space, "MyWillowMind", obj_kind(mind_id))];
    let ai_pawn = space
        .classes
        .define("WillowGame.WillowAIPawn", Some(pawn), ai_props)
        .unwrap();
    let ctrl_props = vec![d(&mut space, "Pawn", obj_kind(pawn_id))];
    let controller = space
        .classes
        .define("Engine.Controller", Some(actor), ctrl_props)
        .unwrap();
    let pc = space
        .classes
        .define("Engine.PlayerController", Some(controller), vec![])
        .unwrap();
    let wpc_props = vec![d(&mut space, "PlayerSkillTree", obj_kind(tree_id))];
    let wpc = space
        .classes
        .define("WillowGame.WillowPlayerController", Some(pc), wpc_props)
        .unwrap();
    let mind = space
        .classes
        .define("WillowGame.WillowMind", Some(controller), vec![])
        .unwrap();
    let mgr_props = vec![d(
        &mut space,
        "ActiveSkills",
        PropKind::Array(Box::new(obj_kind(skill_id))),
    )];
    let manager_c = space
        .classes
        .define("WillowGame.SkillEffectManager", Some(actor), mgr_props)
        .unwrap();
    let skill_props = vec![
        d(&mut space, "Definition", obj_kind(def_id)),
        d(&mut space, "SkillInstigator", obj_kind(ctrl_id)),
        d(&mut space, "SkillState", PropKind::Byte { enum_: None }),
    ];
    let skill_c = space
        .classes
        .define("WillowGame.Skill", Some(object), skill_props)
        .unwrap();
    let skill_def_c = space
        .classes
        .define("WillowGame.SkillDefinition", Some(object), vec![])
        .unwrap();
    let tree_c = space
        .classes
        .define("WillowGame.PlayerSkillTree", Some(object), vec![])
        .unwrap();

    let globals = space.alloc(object, "Globals", None, Origin::Runtime).unwrap();
    let chain_kind = PropKind::Array(Box::new(obj_kind(object)));
    let def_props = vec![
        ("ContextResolverChain", chain_kind.clone()),
        ("ValueResolverChain", chain_kind),
    ];
    let attr_class = resolver_class(&mut space, object, "Test.AttributeDefinition", def_props);
    let attr = space.alloc(attr_class, "Att_Maya", None, Origin::Runtime).unwrap();

    let w = World {
        space,
        defs: None,
        globals: Some(globals),
        attr,
        game_info: None,
        queries: Vec::new(),
        slots: GlobalSlots::default(),
        scripts: Vec::new(),
        script_calls: Vec::new(),
    };
    MayaWorld {
        w,
        sys: AttributeSystem::standard().unwrap(),
        object,
        actor,
        pawn,
        ai_pawn,
        controller,
        wpc,
        mind,
        world_info_c,
        game_info_c,
        willow_game_c,
        manager_c,
        skill_c,
        skill_def_c,
        tree_c,
    }
}

fn make_skill(m: &mut MayaWorld, name: &str, def: Option<ObjRef>, instigator: Option<ObjRef>, state: u8) -> ObjRef {
    let s = m.w.obj(m.skill_c, name);
    m.w.set(s, "Definition", Value::Object(def));
    m.w.set(s, "SkillInstigator", Value::Object(instigator));
    m.w.set(s, "SkillState", Value::Byte(state));
    s
}

// ---------------------------------------------------------------------------------------------------------------
// Section 3.1: SkillAttributeContextResolver
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn skill_resolver_off_covers_none_passthrough_by_object_and_by_path_and_all_states() {
    let mut m = maya_world();
    let path_struct_props = vec![
        PropertyDecl::new(m.w.space.names.intern("PathComponentNames"), PropKind::Name).with_array_dim(6),
        PropertyDecl::new(
            m.w.space.names.intern("IsSubobjectMask"),
            PropKind::Byte { enum_: None },
        ),
    ];
    let path_struct = m
        .w
        .space
        .classes
        .define_struct("Core.Object.NameBasedObjectPath", None, path_struct_props)
        .unwrap();
    let make_path = |space: &mut ObjectSpace, slots: [&str; 6]| {
        let mut fields: Vec<Value> = slots
            .into_iter()
            .map(|n| Value::Name(space.names.intern(n)))
            .collect();
        fields.push(Value::Byte(0));
        Value::structure(path_struct, fields)
    };
    let r = m.w.resolver(
        m.object,
        SKILL_RESOLVER,
        vec![
            ("AssociatedSkill", obj_kind(m.skill_def_c)),
            ("AssociatedSkillPathName", PropKind::Struct(path_struct)),
        ],
    );
    let wi = m.w.obj(m.world_info_c, "WorldInfo_0");
    let game = m.w.obj(m.willow_game_c, "WillowGameInfo_0");
    let mgr = m.w.obj(m.manager_c, "SkillEffectManager_0");
    m.w.link(wi, "Game", game);
    m.w.link(game, "GlobalSkillManager", mgr);

    let ctrl = m.w.obj(m.wpc, "WPC_0");
    let other_ctrl = m.w.obj(m.wpc, "WPC_1");
    m.w.link(ctrl, "WorldInfo", wi);

    let def_a = m.w.obj(m.skill_def_c, "Skill_Converge");
    let def_b = m.w.obj(m.skill_def_c, "Skill_Wreck");
    // Same ObjectName in a different SkillDefinition object still matches by ObjectName!
    let def_a_alias = m.w.obj(m.skill_def_c, "skill_converge");

    let s_other = make_skill(&mut m, "Skill_Other", Some(def_a), Some(other_ctrl), 1);
    let s_no_def = make_skill(&mut m, "Skill_NoDef", None, Some(ctrl), 1);
    // Paused (2) and Deactivated (0) entries both match: GetActiveSkillForInstigatorByName ignores SkillState.
    let s_paused = make_skill(&mut m, "Skill_A_Paused", Some(def_a_alias), Some(ctrl), 2);
    let s_second = make_skill(&mut m, "Skill_A_Active", Some(def_a), Some(ctrl), 1);
    let s_deactivated = make_skill(&mut m, "Skill_B_Deactivated", Some(def_b), Some(ctrl), 0);
    m.w.set(
        mgr,
        "ActiveSkills",
        Value::array(vec![
            Value::Object(None),
            Value::Object(Some(s_other)),
            Value::Object(Some(s_no_def)),
            Value::Object(Some(s_paused)),
            Value::Object(Some(s_second)),
            Value::Object(Some(s_deactivated)),
        ]),
    );

    // 1. None -> None.
    assert_eq!(walk(&m.sys, &[Some(r)], None, &mut m.w), Ok(None));

    // 2. Non-Controller (e.g. Skill or Pawn) -> Source unchanged.
    let pawn = m.w.obj(m.pawn, "Pawn_0");
    assert_eq!(walk(&m.sys, &[Some(r)], Some(s_paused), &mut m.w), Ok(Some(s_paused)));
    assert_eq!(walk(&m.sys, &[Some(r)], Some(pawn), &mut m.w), Ok(Some(pawn)));

    // 3. Controller with WorldInfo == None -> Source unchanged.
    assert_eq!(walk(&m.sys, &[Some(r)], Some(other_ctrl), &mut m.w), Ok(Some(other_ctrl)));

    // 4. AssociatedSkill != None -> matches first entry by Definition.ObjectName (case-insensitive) regardless of SkillState.
    m.w.link(r, "AssociatedSkill", def_a);
    assert_eq!(walk(&m.sys, &[Some(r)], Some(ctrl), &mut m.w), Ok(Some(s_paused)));

    // 5. AssociatedSkill == None -> reads AssociatedSkillPathName.PathComponentNames[5] (reconciled #848 §3.1).
    m.w.set(r, "AssociatedSkill", Value::Object(None));
    for leaf in ["Skill_Wreck", "SKILL_WRECK"] {
        let v = make_path(&mut m.w.space, ["GD_Siren_Skills", "Harmony", "None", "None", "None", leaf]);
        m.w.set(r, "AssociatedSkillPathName", v);
        assert_eq!(
            walk(&m.sys, &[Some(r)], Some(ctrl), &mut m.w),
            Ok(Some(s_deactivated)),
            "leaf={leaf}"
        );
    }

    // Slot 5 empty / "None" / unmatched -> None (even when earlier slots hold a matching skill name).
    for slots in [
        ["None", "None", "None", "None", "None", ""],
        ["Skill_Wreck", "Skill_Wreck", "Skill_Wreck", "Skill_Wreck", "Skill_Wreck", "None"],
        ["GD_Siren_Skills", "Motion", "None", "None", "None", "Nonexistent"],
    ] {
        let v = make_path(&mut m.w.space, slots);
        m.w.set(r, "AssociatedSkillPathName", v);
        assert_eq!(walk(&m.sys, &[Some(r)], Some(ctrl), &mut m.w), Ok(None), "slots={slots:?}");
    }

    // Malformed PathComponentNames (array_dim < 6) and non-struct AssociatedSkillPathName -> BadData.
    let short_props = vec![
        PropertyDecl::new(m.w.space.names.intern("PathComponentNames"), PropKind::Name).with_array_dim(3),
    ];
    let short_struct = m
        .w
        .space
        .classes
        .define_struct("Test.ShortNameBasedObjectPath", None, short_props)
        .unwrap();
    let bad_short = m.w.resolver(
        m.object,
        "Test.ShortPathSkillResolver",
        vec![
            ("AssociatedSkill", obj_kind(m.skill_def_c)),
            ("AssociatedSkillPathName", PropKind::Struct(short_struct)),
        ],
    );
    assert!(matches!(
        crate::context_resolvers::maya::skill_off(bad_short, Some(ctrl), &mut crate::api::EvalCx::new(&mut m.w)),
        Err(AttrError::BadData { .. })
    ));
    let bad_str = m.w.resolver(
        m.object,
        "Test.StrPathSkillResolver",
        vec![
            ("AssociatedSkill", obj_kind(m.skill_def_c)),
            ("AssociatedSkillPathName", PropKind::Str),
        ],
    );
    assert!(matches!(
        crate::context_resolvers::maya::skill_off(bad_str, Some(ctrl), &mut crate::api::EvalCx::new(&mut m.w)),
        Err(AttrError::BadData { .. })
    ));

    // 6. WorldInfo.Game == None or non-WillowGameInfo -> None.
    let plain_game = m.w.obj(m.game_info_c, "PlainGame");
    m.w.link(wi, "Game", plain_game);
    m.w.link(r, "AssociatedSkill", def_a);
    assert_eq!(walk(&m.sys, &[Some(r)], Some(ctrl), &mut m.w), Ok(None));
    m.w.set(wi, "Game", Value::Object(None));
    assert_eq!(walk(&m.sys, &[Some(r)], Some(ctrl), &mut m.w), Ok(None));

    // 7. GlobalSkillManager == None: non-authority (Role != 3) -> None; authority (Role == 3) -> NotPorted.
    m.w.link(wi, "Game", game);
    m.w.set(game, "GlobalSkillManager", Value::Object(None));
    m.w.set(game, "Role", Value::Byte(2));
    assert_eq!(walk(&m.sys, &[Some(r)], Some(ctrl), &mut m.w), Ok(None));
    m.w.set(game, "Role", Value::Byte(3));
    assert_eq!(missing(walk(&m.sys, &[Some(r)], Some(ctrl), &mut m.w)), Missing::NotPorted);

    // 8. Reference mode unchanged: NotRead for any source, None for None.
    m.w.defs = Some(reference_store());
    assert_eq!(missing(walk(&m.sys, &[Some(r)], Some(ctrl), &mut m.w)), Missing::NotRead);
    assert_eq!(walk(&m.sys, &[Some(r)], None, &mut m.w), Ok(None));
}

#[test]
fn skill_resolver_rejects_non_scalar_array_dim_and_non_resident_objects() {
    let mut m = maya_world();
    let bad_assoc = PropertyDecl::new(m.w.space.names.intern("AssociatedSkill"), obj_kind(m.skill_def_c))
        .with_array_dim(2);
    let r_class = m
        .w
        .space
        .classes
        .define(SKILL_RESOLVER, Some(m.object), vec![bad_assoc])
        .unwrap();
    let r = m.w.obj(r_class, "BadSkillResolver");
    let wi = m.w.obj(m.world_info_c, "WI");
    let game = m.w.obj(m.willow_game_c, "WG");
    let mgr = m.w.obj(m.manager_c, "Mgr");
    let ctrl = m.w.obj(m.wpc, "WPC");
    m.w.link(wi, "Game", game);
    m.w.link(game, "GlobalSkillManager", mgr);
    m.w.link(ctrl, "WorldInfo", wi);

    let err = walk(&m.sys, &[Some(r)], Some(ctrl), &mut m.w);
    assert!(matches!(err, Err(AttrError::BadData { .. })), "array_dim != 1: {err:?}");

    // Short-slot (non-resident) Controller refuses NotRead without loading.
    let stand_in_ctrl = m
        .w
        .space
        .alloc_stand_in(
            m.wpc,
            "ColdCtrl",
            Origin::Resource {
                package: Default::default(),
                index: 1,
            },
        )
        .unwrap();
    assert_eq!(
        missing(walk(&m.sys, &[Some(r)], Some(stand_in_ctrl), &mut m.w)),
        Missing::NotRead
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Section 3.2: WillowMindAttributeContextResolver
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn willow_mind_off_resolves_mind_any_pawn_controller_owner_recursion_and_cycle_guard() {
    let mut m = maya_world();
    let r = m.w.resolver(m.object, WILLOW_MIND_RESOLVER, vec![]);

    let mind = m.w.obj(m.mind, "Mind_0");
    let wpc = m.w.obj(m.wpc, "WPC_0");
    // A plain Engine.Pawn (not WillowAIPawn) whose Controller is a WillowMind: Off resolves it via Pawn.Controller!
    let plain_pawn = m.w.obj(m.pawn, "PlainPawn");
    m.w.link(plain_pawn, "Controller", mind);
    // A WillowAIPawn with MyWillowMind set to None, Controller set to mind: Off resolves via Controller!
    let ai_pawn = m.w.obj(m.ai_pawn, "AIPawn");
    m.w.link(ai_pawn, "Controller", mind);
    // A Pawn whose Controller is a WPC (not WillowMind) even with Owner=mind: Pawn branch does NOT fall through to Owner.
    let player_pawn = m.w.obj(m.pawn, "PlayerPawn");
    m.w.link(player_pawn, "Controller", wpc);
    m.w.link(player_pawn, "Owner", mind);
    // Non-pawn Actor chain: projectile -> weapon -> plain_pawn -> mind via Actor.Owner recursion.
    let weapon = m.w.obj(m.actor, "Weapon_0");
    let projectile = m.w.obj(m.actor, "Projectile_0");
    m.w.link(weapon, "Owner", plain_pawn);
    m.w.link(projectile, "Owner", weapon);
    // Non-actor Object -> None.
    let thing = m.w.obj(m.object, "Thing_0");

    assert_eq!(walk(&m.sys, &[Some(r)], None, &mut m.w), Ok(None));
    assert_eq!(walk(&m.sys, &[Some(r)], Some(mind), &mut m.w), Ok(Some(mind)));
    assert_eq!(walk(&m.sys, &[Some(r)], Some(plain_pawn), &mut m.w), Ok(Some(mind)));
    assert_eq!(walk(&m.sys, &[Some(r)], Some(ai_pawn), &mut m.w), Ok(Some(mind)));
    assert_eq!(walk(&m.sys, &[Some(r)], Some(player_pawn), &mut m.w), Ok(None));
    assert_eq!(walk(&m.sys, &[Some(r)], Some(projectile), &mut m.w), Ok(Some(mind)));
    assert_eq!(walk(&m.sys, &[Some(r)], Some(thing), &mut m.w), Ok(None));

    // Actor.Owner cycle -> BadData (cycle-guarded).
    let a = m.w.obj(m.actor, "CycleA");
    let b = m.w.obj(m.actor, "CycleB");
    m.w.link(a, "Owner", b);
    m.w.link(b, "Owner", a);
    assert!(matches!(
        walk(&m.sys, &[Some(r)], Some(a), &mut m.w),
        Err(AttrError::BadData { .. })
    ));

    // Reference mode unchanged: uses WillowAIPawn.MyWillowMind only (plain_pawn and projectile return None;
    // ai_pawn with MyWillowMind == None returns None even though Controller == mind!).
    m.w.defs = Some(reference_store());
    assert_eq!(walk(&m.sys, &[Some(r)], Some(mind), &mut m.w), Ok(Some(mind)));
    assert_eq!(walk(&m.sys, &[Some(r)], Some(plain_pawn), &mut m.w), Ok(None));
    assert_eq!(walk(&m.sys, &[Some(r)], Some(projectile), &mut m.w), Ok(None));
    assert_eq!(walk(&m.sys, &[Some(r)], Some(ai_pawn), &mut m.w), Ok(None));
    m.w.link(ai_pawn, "MyWillowMind", mind);
    assert_eq!(walk(&m.sys, &[Some(r)], Some(ai_pawn), &mut m.w), Ok(Some(mind)));
}

// ---------------------------------------------------------------------------------------------------------------
// Section 3.3: StatusEffectChanceModifierResolver
// ---------------------------------------------------------------------------------------------------------------

fn status_effect_package() -> Vec<u8> {
    let mut d = Declarations::with_imports(&["Class", "Function", "StructProperty"]);
    let base_body = class_body(&mut d.p, &ClassBodySpec::new(0, 1, 2));
    let base = d.p.add_export(0, "TestBase", base_body);
    d.default_object(base, "TestBase");
    let iface = d.real_class("IStatusEffectTarget", base, base, 2 | CLASS_INTERFACE, &[], None);
    let comp = d.real_class("StatusEffectsComponent", base, base, 2, &[], None);
    let _comp_child = d.real_class("ToyStatusEffectsCompChild", comp, base, 2, &[], None);
    let target = d.real_class("ToyStatusTarget", base, base, 2, &[iface], None);
    d.real_class("ToyStatusTargetChild", target, base, 2, &[], None);
    d.real_class("ToyPlainActor", base, base, 2, &[], None);
    d.build()
}

#[test]
fn status_effect_chance_off_handles_component_interface_dispatch_cold_refusal_and_reference() {
    let dir = std::env::temp_dir().join(format!(
        "ow-attr-maya-status-{}-{}",
        std::process::id(),
        TAG.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let pkg = status_effect_package();
    let defs = DefStore::from_synthetic(
        &dir,
        &[("WillowGame.upk", pkg.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut s = scene();
    s.w.defs = Some(defs);
    let r = registered(&mut s, STATUS_EFFECT_RESOLVER, vec![]);

    // Load component and target classes (leave IStatusEffectTarget cold first to verify cold refusal!).
    let comp_c = s
        .w
        .defs
        .as_mut()
        .unwrap()
        .class_id(&mut s.w.space, "WillowGame.StatusEffectsComponent")
        .unwrap();
    let comp_child_c = s
        .w
        .defs
        .as_mut()
        .unwrap()
        .class_id(&mut s.w.space, "WillowGame.ToyStatusEffectsCompChild")
        .unwrap();
    let target_c = s
        .w
        .defs
        .as_mut()
        .unwrap()
        .class_id(&mut s.w.space, "WillowGame.ToyStatusTarget")
        .unwrap();
    let target_child_c = s
        .w
        .defs
        .as_mut()
        .unwrap()
        .class_id(&mut s.w.space, "WillowGame.ToyStatusTargetChild")
        .unwrap();
    let plain_c = s
        .w
        .defs
        .as_mut()
        .unwrap()
        .class_id(&mut s.w.space, "WillowGame.ToyPlainActor")
        .unwrap();

    let comp = s.w.obj(comp_c, "Comp_0");
    let comp_child = s.w.obj(comp_child_c, "CompChild_0");
    let target = s.w.obj(target_c, "Target_0");
    let target_child = s.w.obj(target_child_c, "TargetChild_0");
    let plain = s.w.obj(plain_c, "Plain_0");

    // 1. None -> None.
    assert_eq!(walk(&s.sys, &[Some(r)], None, &mut s.w), Ok(None));

    // 2. StatusEffectsComponent (and subclass) -> returns itself even while IStatusEffectTarget is cold!
    let loads_before = s.w.defs.as_ref().unwrap().load_transitions();
    assert_eq!(walk(&s.sys, &[Some(r)], Some(comp), &mut s.w), Ok(Some(comp)));
    assert_eq!(walk(&s.sys, &[Some(r)], Some(comp_child), &mut s.w), Ok(Some(comp_child)));
    assert_eq!(s.w.defs.as_ref().unwrap().load_transitions(), loads_before);

    // 3. While IStatusEffectTarget is cold (not loaded into ClassTable), non-component source refuses NotRead with 0 loads!
    assert_eq!(missing(walk(&s.sys, &[Some(r)], Some(target), &mut s.w)), Missing::NotRead);
    assert_eq!(s.w.defs.as_ref().unwrap().load_transitions(), loads_before);

    // 4. Load IStatusEffectTarget, but leave target's interface table entries unresolved -> NotRead with 0 loads!
    let iface_c = s
        .w
        .defs
        .as_mut()
        .unwrap()
        .class_id(&mut s.w.space, STATUS_EFFECT_TARGET_INTERFACE)
        .unwrap();
    let loads_after_iface = s.w.defs.as_ref().unwrap().load_transitions();
    assert_eq!(missing(walk(&s.sys, &[Some(r)], Some(target), &mut s.w)), Missing::NotRead);
    assert_eq!(s.w.defs.as_ref().unwrap().load_transitions(), loads_after_iface);

    // 5. Resolve interface tables (set-up step), then verify strict read-only dispatch!
    {
        let defs = s.w.defs.as_mut().unwrap();
        let (code, store) = defs.code_mut();
        for cid in [target_c, target_child_c, plain_c, iface_c] {
            if let Some(k) = code.key_of(cid) {
                code.resolve_interfaces(store, k);
            }
        }
    }
    let loads_resolved = s.w.defs.as_ref().unwrap().load_transitions();
    // Plain actor does not implement IStatusEffectTarget -> None (no engine_query needed).
    assert_eq!(walk(&s.sys, &[Some(r)], Some(plain), &mut s.w), Ok(None));
    // Target implements IStatusEffectTarget, query returns None when not in table.
    assert_eq!(walk(&s.sys, &[Some(r)], Some(target), &mut s.w), Ok(None));
    // Wire query answers for target and inherited target_child.
    s.w.queries.push(((EngineQuery::StatusEffectsComponent, target), comp));
    s.w.queries
        .push(((EngineQuery::StatusEffectsComponent, target_child), comp_child));
    assert_eq!(walk(&s.sys, &[Some(r)], Some(target), &mut s.w), Ok(Some(comp)));
    assert_eq!(
        walk(&s.sys, &[Some(r)], Some(target_child), &mut s.w),
        Ok(Some(comp_child))
    );
    assert_eq!(s.w.defs.as_ref().unwrap().load_transitions(), loads_resolved);

    // 6. Reference mode unchanged: NotRead for any source (even StatusEffectsComponent), None for None.
    s.w.defs = Some(reference_store());
    assert_eq!(missing(walk(&s.sys, &[Some(r)], Some(comp), &mut s.w)), Missing::NotRead);
    assert_eq!(missing(walk(&s.sys, &[Some(r)], Some(target), &mut s.w)), Missing::NotRead);
    assert_eq!(walk(&s.sys, &[Some(r)], None, &mut s.w), Ok(None));

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------------------------------------------
// Section 3.4: CurrentProficiencySkillAttributeContextResolver
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn current_proficiency_skill_off_covers_none_passthrough_active_lookup_and_reference() {
    let mut m = maya_world();
    let r = m.w.resolver(m.object, PROFICIENCY_RESOLVER, vec![]);

    let wi = m.w.obj(m.world_info_c, "WorldInfo_0");
    let game = m.w.obj(m.willow_game_c, "WillowGameInfo_0");
    let mgr = m.w.obj(m.manager_c, "SkillEffectManager_0");
    m.w.link(wi, "Game", game);
    m.w.link(game, "GlobalSkillManager", mgr);

    let wpc = m.w.obj(m.wpc, "WPC_0");
    let other_wpc = m.w.obj(m.wpc, "WPC_1");
    let tree = m.w.obj(m.tree_c, "PlayerSkillTree_0");
    let plain_ctrl = m.w.obj(m.controller, "PlainController");
    let pawn = m.w.obj(m.pawn, "Pawn_0");

    let prof_def = m.w.obj(m.skill_def_c, "Skill_Proficiency_SMG");
    let prof_skill_other = make_skill(&mut m, "Prof_Other", Some(prof_def), Some(other_wpc), 1);
    let prof_skill = make_skill(&mut m, "Prof_Mine", Some(prof_def), Some(wpc), 2);
    m.w.set(
        mgr,
        "ActiveSkills",
        Value::array(vec![
            Value::Object(Some(prof_skill_other)),
            Value::Object(Some(prof_skill)),
        ]),
    );

    // 1. None -> None.
    assert_eq!(walk(&m.sys, &[Some(r)], None, &mut m.w), Ok(None));

    // 2. Non-WPC (plain Controller or Pawn) -> Source unchanged.
    assert_eq!(walk(&m.sys, &[Some(r)], Some(plain_ctrl), &mut m.w), Ok(Some(plain_ctrl)));
    assert_eq!(walk(&m.sys, &[Some(r)], Some(pawn), &mut m.w), Ok(Some(pawn)));

    // 3. WPC with WorldInfo == None -> Source unchanged.
    assert_eq!(walk(&m.sys, &[Some(r)], Some(wpc), &mut m.w), Ok(Some(wpc)));

    // 4. WPC with WorldInfo set but PlayerSkillTree == None -> Source unchanged.
    m.w.link(wpc, "WorldInfo", wi);
    assert_eq!(walk(&m.sys, &[Some(r)], Some(wpc), &mut m.w), Ok(Some(wpc)));

    // 5. WPC with WorldInfo and PlayerSkillTree, but no trained proficiency -> None.
    m.w.link(wpc, "PlayerSkillTree", tree);
    assert_eq!(walk(&m.sys, &[Some(r)], Some(wpc), &mut m.w), Ok(None));

    // 6. First trained SKILL_TYPE_Proficiency definition returned by tree query -> matched in SkillEffectManager!
    m.w.queries
        .push(((EngineQuery::CurrentProficiencySkillDefinition, tree), prof_def));
    assert_eq!(walk(&m.sys, &[Some(r)], Some(wpc), &mut m.w), Ok(Some(prof_skill)));

    // 7. WorldInfo.Game == None -> None.
    m.w.set(wi, "Game", Value::Object(None));
    assert_eq!(walk(&m.sys, &[Some(r)], Some(wpc), &mut m.w), Ok(None));

    // 8. Reference mode unchanged: NotRead (even on None), naming SECTION_5_UNREAD.
    m.w.defs = Some(reference_store());
    for src in [Some(wpc), None] {
        match walk(&m.sys, &[Some(r)], src, &mut m.w) {
            Err(AttrError::NotYet(n)) => {
                assert_eq!((n.missing, n.record), (Missing::NotRead, SECTION_5_UNREAD));
            }
            other => panic!("Reference ({src:?}): expected NotRead, got {other:?}"),
        }
    }
}

#[test]
fn resolve_read_only_matches_off_and_reference_for_all_four_maya_resolvers() {
    use crate::api::ReadOnlyAttrWorld;

    struct RoView<'a> {
        w: &'a World,
        parity: ParityMode,
    }
    impl ReadOnlyAttrWorld for RoView<'_> {
        fn space(&self) -> &ow_object::heap::ObjectSpace {
            &self.w.space
        }
        fn defs(&self) -> Option<&ow_defs::DefStore> {
            self.w.defs.as_ref()
        }
        fn globals(&self) -> Result<ObjRef, AttrError> {
            Err(AttrError::World("no globals".into()))
        }
        fn game_info(&self) -> Result<Option<ObjRef>, AttrError> {
            Ok(None)
        }
        fn engine_query(&self, q: EngineQuery, source: ObjRef) -> Result<Option<ObjRef>, AttrError> {
            Ok(self.w.queries.iter().find(|((k, s), _)| *k == q && *s == source).map(|(_, v)| *v))
        }
        fn parity(&self) -> ParityMode {
            self.parity
        }
    }

    let mut m = maya_world();
    let wi = m.w.obj(m.world_info_c, "WorldInfo_0");
    let game = m.w.obj(m.willow_game_c, "WillowGameInfo_0");
    let mgr = m.w.obj(m.manager_c, "SkillEffectManager_0");
    m.w.link(wi, "Game", game);
    m.w.link(game, "GlobalSkillManager", mgr);

    let mind = m.w.obj(m.mind, "Mind_0");
    let pawn = m.w.obj(m.pawn, "Pawn_0");
    let weapon = m.w.obj(m.actor, "Weapon_0");
    m.w.link(pawn, "Controller", mind);
    m.w.link(weapon, "Owner", pawn);

    let wpc = m.w.obj(m.wpc, "WPC_0");
    let tree = m.w.obj(m.tree_c, "PlayerSkillTree_0");
    m.w.link(wpc, "WorldInfo", wi);
    m.w.link(wpc, "PlayerSkillTree", tree);
    let skill_def = m.w.obj(m.skill_def_c, "Skill_Phaselock");
    let skill = make_skill(&mut m, "Active_Phaselock", Some(skill_def), Some(wpc), 1);
    m.w.set(mgr, "ActiveSkills", Value::array(vec![Value::Object(Some(skill))]));
    m.w.queries
        .push(((EngineQuery::CurrentProficiencySkillDefinition, tree), skill_def));

    let status_comp_c = m.w.space.classes.define(STATUS_EFFECTS_COMPONENT, Some(m.object), vec![]).unwrap();
    let comp = m.w.obj(status_comp_c, "StatusComp_0");
    let attr = m.w.obj(m.object, "DummyAttr");

    let mind_res_c = resolver_class(&mut m.w.space, m.object, WILLOW_MIND_RESOLVER, vec![]);
    let skill_res_c = resolver_class(
        &mut m.w.space,
        m.object,
        SKILL_RESOLVER,
        vec![("AssociatedSkill", obj_kind(m.skill_def_c))],
    );
    let status_res_c = resolver_class(&mut m.w.space, m.object, STATUS_EFFECT_RESOLVER, vec![]);
    let prof_res_c = resolver_class(&mut m.w.space, m.object, PROFICIENCY_RESOLVER, vec![]);
    let r_mind = m.w.obj(mind_res_c, "MindRes");
    let r_skill = m.w.obj(skill_res_c, "SkillRes");
    m.w.link(r_skill, "AssociatedSkill", skill_def);
    let r_status = m.w.obj(status_res_c, "StatusRes");
    let r_prof = m.w.obj(prof_res_c, "ProfRes");

    let off = RoView { w: &m.w, parity: ParityMode::Off };
    let r_mind_impl = m.sys.context_resolver(&m.w.space, r_mind).unwrap();
    let r_skill_impl = m.sys.context_resolver(&m.w.space, r_skill).unwrap();
    let r_status_impl = m.sys.context_resolver(&m.w.space, r_status).unwrap();
    let r_prof_impl = m.sys.context_resolver(&m.w.space, r_prof).unwrap();

    // Off: all 4 resolvers match resolve() via resolve_read_only.
    assert_eq!(r_mind_impl.resolve_read_only(&m.sys, r_mind, attr, Some(weapon), &off), Ok(Some(mind)));
    assert_eq!(r_skill_impl.resolve_read_only(&m.sys, r_skill, attr, Some(wpc), &off), Ok(Some(skill)));
    assert_eq!(r_status_impl.resolve_read_only(&m.sys, r_status, attr, Some(comp), &off), Ok(Some(comp)));
    assert_eq!(r_prof_impl.resolve_read_only(&m.sys, r_prof, attr, Some(wpc), &off), Ok(Some(skill)));

    // Reference: WillowMind uses C++ stand-in (None for Weapon->Pawn), Skill/Status/Prof return NotRead.
    let ref_view = RoView { w: &m.w, parity: ParityMode::Reference };
    assert_eq!(r_mind_impl.resolve_read_only(&m.sys, r_mind, attr, Some(weapon), &ref_view), Ok(None));
    assert!(matches!(
        r_skill_impl.resolve_read_only(&m.sys, r_skill, attr, Some(wpc), &ref_view),
        Err(AttrError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        r_status_impl.resolve_read_only(&m.sys, r_status, attr, Some(comp), &ref_view),
        Err(AttrError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        r_prof_impl.resolve_read_only(&m.sys, r_prof, attr, None, &ref_view),
        Err(AttrError::NotYet(n)) if n.missing == Missing::NotRead && n.record == SECTION_5_UNREAD
    ));
}

#[test]
fn skill_resolver_off_refuses_direct_inherited_and_nested_skipped_properties() {
    use ow_core::ObjectPath;
    use ow_package::testkit::{Export, ints, script::ScriptToy};

    let dir = std::env::temp_dir().join(format!(
        "ow-attr-maya-skipped-{}-{}",
        std::process::id(),
        TAG.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let willow_pkg = {
        use ow_package::testkit::reflect::PropSpec;
        let mut d = Declarations::new(&["Object", "Struct", "Name"]);
        let obj = d.cls("Object", 0);
        let path_struct = d.struct_("NameBasedObjectPath", None);
        let mut p_spec = PropSpec::new("Name", path_struct, "PathComponentNames");
        p_spec.dim = 6;
        d.prop_with(&p_spec);
        let resolver_c = d.cls("SkillAttributeContextResolver", obj);
        d.prop("Object", resolver_c, "AssociatedSkill", obj);
        d.prop("Struct", resolver_c, "AssociatedSkillPathName", path_struct);
        d.build()
    };

    let data_pkg = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let pkg = t.p.add_import("Core", "Package", 0, "WillowGame");
        let res_imp = t.p.add_import("Core", "Class", pkg, "SkillAttributeContextResolver");

        // 1. Direct skip on AssociatedSkill (malformed 1-byte ObjectProperty tag).
        let mut arch_body = ints(&[0]);
        arch_body.extend(t.p.tag("AssociatedSkill", "ObjectProperty", &[0x01]));
        arch_body.extend_from_slice(&t.none);
        let arch = t.p.add_export(res_imp, "Arch_SkippedAssoc", arch_body);

        // 2. Child inherits skipped AssociatedSkill from archetype (own export skips nothing).
        let mut child_body = ints(&[0]);
        child_body.extend_from_slice(&t.none);
        let mut child_exp = Export::new(res_imp, "Child_InheritsSkippedAssoc", child_body);
        child_exp.archetype = arch;
        t.p.add_export_with(child_exp);

        // 3. Nested struct decode skip inside AssociatedSkillPathName (malformed NameProperty inside struct taints
        //    the enclosing AssociatedSkillPathName property; AssociatedSkill is None).
        let mut nested_body = t.p.tag("PathComponentNames", "NameProperty", &[0x01]);
        nested_body.extend_from_slice(&t.none);
        let mut path_body = ints(&[0]);
        path_body.extend(t.p.struct_tag("AssociatedSkillPathName", "NameBasedObjectPath", &nested_body));
        path_body.extend_from_slice(&t.none);
        t.p.add_export(res_imp, "Res_SkippedPath", path_body);

        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("WillowGame.upk", willow_pkg.as_slice()), ("GD_MayaSkip.upk", data_pkg.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();

    let mut m = maya_world();
    m.w.defs = Some(defs);

    let res_direct = m
        .w
        .defs
        .as_mut()
        .unwrap()
        .find(&mut m.w.space, &ObjectPath::parse("GD_MayaSkip.Arch_SkippedAssoc").unwrap())
        .unwrap()
        .unwrap();
    let res_inherited = m
        .w
        .defs
        .as_mut()
        .unwrap()
        .find(
            &mut m.w.space,
            &ObjectPath::parse("GD_MayaSkip.Child_InheritsSkippedAssoc").unwrap(),
        )
        .unwrap()
        .unwrap();
    let res_path = m
        .w
        .defs
        .as_mut()
        .unwrap()
        .find(&mut m.w.space, &ObjectPath::parse("GD_MayaSkip.Res_SkippedPath").unwrap())
        .unwrap()
        .unwrap();

    let res_cls = m.w.space.heap.get(res_direct).unwrap().class;
    let p_assoc = m.w.space.prop(res_cls, "AssociatedSkill").unwrap();
    let p_path = m.w.space.prop(res_cls, "AssociatedSkillPathName").unwrap();
    assert!(m.w.defs.as_ref().unwrap().is_skipped_or_inherited(&m.w.space, res_direct, p_assoc));
    assert!(m.w.defs.as_ref().unwrap().is_skipped_or_inherited(&m.w.space, res_inherited, p_assoc));
    assert!(m.w.defs.as_ref().unwrap().is_skipped_or_inherited(&m.w.space, res_path, p_path));

    let wi = m.w.obj(m.world_info_c, "WI");
    let game = m.w.obj(m.willow_game_c, "WG");
    let mgr = m.w.obj(m.manager_c, "Mgr");
    let ctrl = m.w.obj(m.controller, "Ctrl");
    m.w.link(ctrl, "WorldInfo", wi);
    m.w.link(wi, "Game", game);
    m.w.link(game, "GlobalSkillManager", mgr);

    let attr = m.w.obj(m.object, "Attr");
    for (label, resolver) in [
        ("direct AssociatedSkill skip", res_direct),
        ("inherited AssociatedSkill skip", res_inherited),
        ("nested skipped AssociatedSkillPathName", res_path),
    ] {
        let r_impl = m.sys.context_resolver(&m.w.space, resolver).unwrap();
        let before_writes = m.w.space.heap.committed_writes();
        let before_loads = m.w.defs.as_ref().unwrap().load_transitions();
        let err = {
            let mut cx = EvalCx::new(&mut m.w);
            r_impl.resolve(&m.sys, resolver, attr, Some(ctrl), &mut cx).unwrap_err()
        };
        assert!(
            matches!(err, AttrError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("skipped")),
            "{label}: expected NotRead for skipped property, got {err:?}"
        );
        assert_eq!(m.w.space.heap.committed_writes(), before_writes, "{label}: 0 writes");
        assert_eq!(m.w.defs.as_ref().unwrap().load_transitions(), before_loads, "{label}: 0 loads");
    }

    let _ = std::fs::remove_dir_all(&dir);
}
