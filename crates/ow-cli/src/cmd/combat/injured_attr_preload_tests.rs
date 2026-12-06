//! Synthetic tests of the injured-definition attribute preload (lane IMPL-L13-INJURED-ATTR-PRELOAD, AGENTS.md rule 9):
//! every package, class, and object name is invented. Covers full preloading, idempotency (already-loaded handles log
//! nothing), cycle protection, depth and object caps, stand-in skips, missing property no-op, and `ParityMode::Reference`
//! no-op. AI-assisted (Antigravity / Gemini 4 Neon).

use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::Vm;

use super::{injured_attr_preload_line, preload_injured_attributes, preload_with_limits};

static NEXT: AtomicU32 = AtomicU32::new(0);

fn obj_list(t: &mut ScriptToy, name: &str, items: &[i32]) -> Vec<u8> {
    let mut value = i32::try_from(items.len()).unwrap().to_le_bytes().to_vec();
    for i in items {
        value.extend_from_slice(&i.to_le_bytes());
    }
    t.p.tag(name, "ArrayProperty", &value)
}

fn export(t: &mut ScriptToy, class: i32, name: &str, tags: Vec<u8>) -> i32 {
    let mut payload = 0i32.to_le_bytes().to_vec();
    payload.extend(tags);
    payload.extend_from_slice(&t.none);
    t.p.add_export(class, name, payload)
}

fn init_struct_bytes(t: &mut ScriptToy, base_attr: i32, init_def: i32) -> Vec<u8> {
    let mut out = Vec::new();
    if base_attr != 0 {
        out.extend(t.p.object_tag("BaseValueAttribute", base_attr));
    }
    if init_def != 0 {
        out.extend(t.p.object_tag("InitializationDefinition", init_def));
    }
    out.extend_from_slice(&t.none);
    out
}

fn struct_prop_tag(t: &mut ScriptToy, prop: &str, struct_name: &str, body: Vec<u8>) -> Vec<u8> {
    t.p.struct_tag(prop, struct_name, &body)
}

fn effect_array_tag(t: &mut ScriptToy, prop: &str, entries: &[(i32, i32, i32)]) -> Vec<u8> {
    let mut body = i32::try_from(entries.len()).unwrap().to_le_bytes().to_vec();
    for &(attr, base_attr, init_def) in entries {
        if attr != 0 {
            body.extend(t.p.object_tag("AttributeToModify", attr));
        }
        if base_attr != 0 || init_def != 0 {
            let init_body = init_struct_bytes(t, base_attr, init_def);
            body.extend(struct_prop_tag(t, "BaseModifierValue", "ToyInitData", init_body));
        }
        body.extend_from_slice(&t.none);
    }
    t.p.tag(prop, "ArrayProperty", &body)
}

/// Builds a synthetic package with an injured definition, two attribute modifiers (with context/value resolvers,
/// resources, and an initialization definition), behavior lists (attribute effect + skill + resource refill), and an
/// unrelated asset that must stay unloaded.
fn main_package() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty", "ArrayProperty", "ScriptStruct", "StructProperty"]);
    let object = t.class("Object", 0);

    let init_data = toy_struct(&mut t, object, "ToyInitData", None);
    t.prop("Object", init_data, "BaseValueAttribute", 0, object);
    t.prop("Object", init_data, "InitializationDefinition", 0, object);

    let formula_st = toy_struct(&mut t, object, "ToyFormula", None);
    t.prop("Struct", formula_st, "Multiplier", 0, init_data);

    let effect_st = toy_struct(&mut t, object, "ToyEffectData", None);
    t.prop("Object", effect_st, "AttributeToModify", 0, object);
    t.prop("Struct", effect_st, "BaseModifierValue", 0, init_data);

    let init_def_cls = t.class("ToyInitDef", object);
    t.prop("Struct", init_def_cls, "ValueFormula", 0, formula_st);

    let res_cls = t.class("ToyResource", object);
    t.prop("Object", res_cls, "ResourceContextResolver", 0, object);

    let resolver_cls = t.class("ToyResolver", object);
    t.prop("Object", resolver_cls, "Resource", 0, object);
    t.prop("Struct", resolver_cls, "DefaultValue", 0, init_data);

    let attr_cls = t.class("ToyAttribute", object);
    toy_array_of(&mut t, attr_cls, "ContextResolverChain", "Object", object);
    toy_array_of(&mut t, attr_cls, "ValueResolverChain", "Object", object);
    t.prop("Object", attr_cls, "Resource", 0, object);
    t.prop("Struct", attr_cls, "BaseValue", 0, init_data);

    let skill_cls = t.class("ToySkillDef", object);
    toy_array_of(&mut t, skill_cls, "SkillEffectDefinitions", "Struct", effect_st);

    let beh_cls = t.class("ToyBehavior", object);
    toy_array_of(&mut t, beh_cls, "AttributeEffects", "Struct", effect_st);
    t.prop("Object", beh_cls, "AttributeEffect", 0, object);
    t.prop("Struct", beh_cls, "Percentage", 0, init_data);
    t.prop("Object", beh_cls, "Resource", 0, object);

    let injured_cls = t.class("ToyInjuredDef", object);
    toy_array_of(&mut t, injured_cls, "InjuredAttributeModifiers", "Struct", effect_st);
    toy_array_of(&mut t, injured_cls, "InjuredBehaviors", "Object", object);
    toy_array_of(&mut t, injured_cls, "KilledEnemyBehaviors", "Object", object);
    toy_array_of(&mut t, injured_cls, "ResurrectedBehaviors", "Object", object);
    t.prop("Object", injured_cls, "UnrelatedAsset", 0, object);

    let class_def_cls = t.class("ToyPlayerClassDef", object);
    t.prop("Object", class_def_cls, "CharacterInjuredDefinition", 0, object);

    let plain_class_cls = t.class("ToyNoInjuredClassDef", object);

    // Leaf objects.
    let res_owner = export(&mut t, resolver_cls, "OwnerCtxResolver_1", Vec::new());
    let tags = t.p.object_tag("ResourceContextResolver", res_owner);
    let res_health = export(&mut t, res_cls, "Res_Health", tags);
    let tags = t.p.object_tag("Resource", res_health);
    let ctx_health = export(&mut t, resolver_cls, "Ctx_Health", tags);
    let val_health = export(&mut t, resolver_cls, "Val_Health", Vec::new());

    // Attribute 1: direct InjuredAttributeModifiers target with context+value chains and resource.
    let mut tags = obj_list(&mut t, "ContextResolverChain", &[ctx_health]);
    tags.extend(obj_list(&mut t, "ValueResolverChain", &[val_health]));
    tags.extend(t.p.object_tag("Resource", res_health));
    let attr_regen = export(&mut t, attr_cls, "Attr_RegenStop", tags);

    // Attribute 2: via BaseModifierValue.InitializationDefinition -> ValueFormula.Multiplier.BaseValueAttribute,
    // plus DesignerAttributeDefinition.BaseValue -> Attr_FromDesignerBase (LOW-1).
    let attr_from_designer = export(&mut t, attr_cls, "Attr_FromDesignerBase", Vec::new());
    let val_formula_attr = export(&mut t, resolver_cls, "Val_Formula", Vec::new());
    let tags = obj_list(&mut t, "ValueResolverChain", &[val_formula_attr]);
    let attr_formula = export(&mut t, attr_cls, "Attr_FromFormula", tags);
    let mult_body = init_struct_bytes(&mut t, attr_formula, 0);
    let mut formula_body = struct_prop_tag(&mut t, "Multiplier", "ToyInitData", mult_body);
    formula_body.extend_from_slice(&t.none);
    let tags = struct_prop_tag(&mut t, "ValueFormula", "ToyFormula", formula_body);
    let init_def = export(&mut t, init_def_cls, "InitDef_Scale", tags);
    let designer_base_body = init_struct_bytes(&mut t, attr_from_designer, 0);
    let tags = struct_prop_tag(&mut t, "BaseValue", "ToyInitData", designer_base_body);
    let attr_shield = export(&mut t, attr_cls, "Attr_ShieldStop", tags);

    // Behaviors in InjuredBehaviors (reached by injured.BeginState): overlay, attribute effects + skill, resource refill.
    let beh_overlay = export(&mut t, beh_cls, "Beh_Overlay", Vec::new());
    let attr_skill = export(&mut t, attr_cls, "Attr_SkillBoost", Vec::new());
    let tags = effect_array_tag(&mut t, "SkillEffectDefinitions", &[(attr_skill, 0, 0)]);
    let skill_def = export(&mut t, skill_cls, "Skill_SecondWind", tags);
    let attr_beh_base = export(&mut t, attr_cls, "Attr_RevivePct", Vec::new());
    let attr_beh_target = export(&mut t, attr_cls, "Attr_HealthNow", Vec::new());
    let mut tags = effect_array_tag(&mut t, "AttributeEffects", &[(attr_beh_target, attr_beh_base, 0)]);
    tags.extend(t.p.object_tag("AttributeEffect", skill_def));
    let beh_attr = export(&mut t, beh_cls, "Beh_InjuredAttrs", tags);

    let attr_refill_pct = export(&mut t, attr_cls, "Attr_AmmoPct", Vec::new());
    let res_ammo = export(&mut t, res_cls, "Res_Ammo", Vec::new());
    let pct_body = init_struct_bytes(&mut t, attr_refill_pct, 0);
    let mut tags = struct_prop_tag(&mut t, "Percentage", "ToyInitData", pct_body);
    tags.extend(t.p.object_tag("Resource", res_ammo));
    let beh_refill = export(&mut t, beh_cls, "Beh_Refill", tags);

    // Behaviors in post-FFYL lists NOT reached by injured.BeginState must stay unloaded (MED-2).
    let beh_killed_unused = export(&mut t, beh_cls, "Beh_KilledUnused", Vec::new());
    let beh_resurrect_unused = export(&mut t, beh_cls, "Beh_ResurrectUnused", Vec::new());

    let unrelated = export(&mut t, object, "Unrelated_FX", Vec::new());

    let mut tags = effect_array_tag(
        &mut t,
        "InjuredAttributeModifiers",
        &[(attr_regen, 0, 0), (attr_shield, 0, init_def)],
    );
    tags.extend(obj_list(&mut t, "InjuredBehaviors", &[beh_overlay, beh_attr, beh_refill]));
    tags.extend(obj_list(&mut t, "KilledEnemyBehaviors", &[beh_killed_unused]));
    tags.extend(obj_list(&mut t, "ResurrectedBehaviors", &[beh_resurrect_unused]));
    tags.extend(t.p.object_tag("UnrelatedAsset", unrelated));
    let injured_def = export(&mut t, injured_cls, "InjuredDef_Toy", tags);

    let tags = t.p.object_tag("CharacterInjuredDefinition", injured_def);
    export(&mut t, class_def_cls, "PlayerClass_Toy", tags);
    export(&mut t, plain_class_cls, "PlayerClass_NoInjured", Vec::new());
    t.build()
}

/// Builds a synthetic package with a cyclic attribute/resolver graph and a deep chain for depth-cap testing.
fn cycle_and_depth_package() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty", "ArrayProperty", "ScriptStruct", "StructProperty"]);
    let object = t.class("Object", 0);

    let init_data = toy_struct(&mut t, object, "ToyInitData", None);
    t.prop("Object", init_data, "BaseValueAttribute", 0, object);
    t.prop("Object", init_data, "InitializationDefinition", 0, object);

    let effect_st = toy_struct(&mut t, object, "ToyEffectData", None);
    t.prop("Object", effect_st, "AttributeToModify", 0, object);
    t.prop("Struct", effect_st, "BaseModifierValue", 0, init_data);

    let resolver_cls = t.class("ToyResolver", object);
    t.prop("Struct", resolver_cls, "DefaultValue", 0, init_data);

    let attr_cls = t.class("ToyAttribute", object);
    toy_array_of(&mut t, attr_cls, "ValueResolverChain", "Object", object);

    let injured_cls = t.class("ToyInjuredDef", object);
    toy_array_of(&mut t, injured_cls, "InjuredAttributeModifiers", "Struct", effect_st);

    let class_def_cls = t.class("ToyPlayerClassDef", object);
    t.prop("Object", class_def_cls, "CharacterInjuredDefinition", 0, object);

    // Cycle: CycleAttr -> CycleResolver -> DefaultValue.BaseValueAttribute -> CycleAttr.
    let cycle_attr_idx = t.p.next_export();
    let cycle_res_idx = cycle_attr_idx + 1;
    let tags = obj_list(&mut t, "ValueResolverChain", &[cycle_res_idx]);
    let actual_attr = export(&mut t, attr_cls, "CycleAttr", tags);
    assert_eq!(actual_attr, cycle_attr_idx);
    let cyc_body = init_struct_bytes(&mut t, cycle_attr_idx, 0);
    let tags = struct_prop_tag(&mut t, "DefaultValue", "ToyInitData", cyc_body);
    let actual_res = export(&mut t, resolver_cls, "CycleResolver", tags);
    assert_eq!(actual_res, cycle_res_idx);

    let tags = effect_array_tag(&mut t, "InjuredAttributeModifiers", &[(cycle_attr_idx, 0, 0)]);
    let cycle_injured = export(&mut t, injured_cls, "InjuredDef_Cycle", tags);
    let tags = t.p.object_tag("CharacterInjuredDefinition", cycle_injured);
    export(&mut t, class_def_cls, "PlayerClass_Cycle", tags);

    // Deep chain: DepthAttr_0 -> DepthRes_0 -> DepthAttr_1 -> DepthRes_1 -> DepthAttr_2 -> DepthRes_2 -> DepthAttr_3.
    let leaf = export(&mut t, attr_cls, "DepthAttr_3", Vec::new());
    let b = init_struct_bytes(&mut t, leaf, 0);
    let tags = struct_prop_tag(&mut t, "DefaultValue", "ToyInitData", b);
    let r2 = export(&mut t, resolver_cls, "DepthRes_2", tags);
    let tags = obj_list(&mut t, "ValueResolverChain", &[r2]);
    let a2 = export(&mut t, attr_cls, "DepthAttr_2", tags);
    let b = init_struct_bytes(&mut t, a2, 0);
    let tags = struct_prop_tag(&mut t, "DefaultValue", "ToyInitData", b);
    let r1 = export(&mut t, resolver_cls, "DepthRes_1", tags);
    let tags = obj_list(&mut t, "ValueResolverChain", &[r1]);
    let a1 = export(&mut t, attr_cls, "DepthAttr_1", tags);
    let b = init_struct_bytes(&mut t, a1, 0);
    let tags = struct_prop_tag(&mut t, "DefaultValue", "ToyInitData", b);
    let r0 = export(&mut t, resolver_cls, "DepthRes_0", tags);
    let tags = obj_list(&mut t, "ValueResolverChain", &[r0]);
    let a0 = export(&mut t, attr_cls, "DepthAttr_0", tags);
    let tags = effect_array_tag(&mut t, "InjuredAttributeModifiers", &[(a0, 0, 0)]);
    let deep_injured = export(&mut t, injured_cls, "InjuredDef_Deep", tags);
    let tags = t.p.object_tag("CharacterInjuredDefinition", deep_injured);
    export(&mut t, class_def_cls, "PlayerClass_Deep", tags);
    t.build()
}

struct Fx {
    vm: Vm,
    dir: std::path::PathBuf,
    class_def: ObjRef,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn open(pkg_name: &str, bytes: &[u8], class_path: &str, mode: ParityMode) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-cli-injured-attr-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(&dir, &[(pkg_name, bytes)], IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    let path = ObjectPath::parse(class_path).unwrap();
    let class_def = vm.defs.find(&mut vm.space, &path).unwrap().expect("found");
    vm.log.clear();
    Fx { vm, dir, class_def }
}

fn slot(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let class = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

fn obj(v: &Value) -> ObjRef {
    match v {
        Value::Object(Some(o)) => *o,
        other => panic!("expected Object(Some), got {other:?}"),
    }
}

fn harness(vm: &Vm) -> Vec<String> {
    vm.log.iter().filter(|l| l.starts_with("harness input:")).cloned().collect()
}

#[test]
fn off_preloads_injured_attributes_and_behaviors_idempotently() {
    let bytes = main_package();
    let mut x = open("GD_ToyInjured.upk", &bytes, "GD_ToyInjured.PlayerClass_Toy", ParityMode::Off);
    let before = x.vm.defs.load_transitions();
    let n = preload_injured_attributes(&mut x.vm, x.class_def).unwrap();
    let expected = [
        "InjuredDef_Toy",
        "Attr_RegenStop",
        "Ctx_Health",
        "Res_Health",
        "OwnerCtxResolver_1",
        "Val_Health",
        "Attr_ShieldStop",
        "Attr_FromDesignerBase",
        "InitDef_Scale",
        "Attr_FromFormula",
        "Val_Formula",
        "Beh_Overlay",
        "Beh_InjuredAttrs",
        "Attr_HealthNow",
        "Attr_RevivePct",
        "Skill_SecondWind",
        "Attr_SkillBoost",
        "Beh_Refill",
        "Attr_AmmoPct",
        "Res_Ammo",
    ];
    assert_eq!(n, expected.len());
    assert_eq!(x.vm.defs.load_transitions() - before, n as u64, "exact load count");
    let mut want: Vec<String> = expected
        .iter()
        .map(|name| injured_attr_preload_line(&format!("GD_ToyInjured.{name}")))
        .collect();
    want.push(format!("harness input: set-up preload: {} injured attribute/behavior objects loaded", expected.len()));
    assert_eq!(harness(&x.vm), want);

    // Unrelated visual/audio/interaction asset and unreached post-FFYL behavior lists stay unloaded (MED-2).
    let injured_def = obj(&slot(&x.vm, x.class_def, "CharacterInjuredDefinition"));
    let unrelated = obj(&slot(&x.vm, injured_def, "UnrelatedAsset"));
    assert!(x.vm.defs.is_unloaded(&x.vm.space, unrelated), "unrelated asset stays unloaded");
    let killed_beh = obj(&slot(&x.vm, injured_def, "KilledEnemyBehaviors").elements().unwrap()[0]);
    let resurrect_beh = obj(&slot(&x.vm, injured_def, "ResurrectedBehaviors").elements().unwrap()[0]);
    assert!(x.vm.defs.is_unloaded(&x.vm.space, killed_beh), "KilledEnemyBehaviors stays unloaded");
    assert!(x.vm.defs.is_unloaded(&x.vm.space, resurrect_beh), "ResurrectedBehaviors stays unloaded");

    // Idempotency: second call loads nothing and logs nothing.
    let loads_after = x.vm.defs.load_transitions();
    x.vm.log.clear();
    assert_eq!(preload_injured_attributes(&mut x.vm, x.class_def).unwrap(), 0);
    assert_eq!(x.vm.defs.load_transitions(), loads_after);
    assert!(harness(&x.vm).is_empty(), "second call must log nothing: {:?}", x.vm.log);
}

#[test]
fn already_loaded_handles_log_nothing_while_unloaded_children_still_load() {
    let bytes = main_package();
    let mut x = open("GD_ToyInjured.upk", &bytes, "GD_ToyInjured.PlayerClass_Toy", ParityMode::Off);
    let injured_def = obj(&slot(&x.vm, x.class_def, "CharacterInjuredDefinition"));
    x.vm.defs.ensure_loaded(&mut x.vm.space, injured_def).unwrap();
    x.vm.log.clear();

    let n = preload_injured_attributes(&mut x.vm, x.class_def).unwrap();
    assert_eq!(n, 19, "all 19 children loaded; already-loaded InjuredDef_Toy not counted");
    let lines = harness(&x.vm);
    assert!(!lines.iter().any(|l| l.contains("InjuredDef_Toy")), "already-loaded handle must not be logged: {lines:?}");
    assert!(lines.iter().any(|l| l.contains("Attr_RegenStop")), "unloaded child still loads: {lines:?}");
}

#[test]
fn cycle_terminates_cleanly_and_depth_and_object_caps_stop_walk() {
    let bytes = cycle_and_depth_package();

    // 1. Cycle: InjuredDef_Cycle -> CycleAttr -> CycleResolver -> CycleAttr terminates with 3 loads.
    let mut x = open("GD_ToyCycle.upk", &bytes, "GD_ToyCycle.PlayerClass_Cycle", ParityMode::Off);
    let n = preload_injured_attributes(&mut x.vm, x.class_def).unwrap();
    assert_eq!(n, 3);
    let lines = harness(&x.vm);
    assert_eq!(lines.iter().filter(|l| l.contains("CycleAttr")).count(), 1);
    assert_eq!(lines.iter().filter(|l| l.contains("CycleResolver")).count(), 1);

    // 2. Depth cap: max_depth = 3 loads InjuredDef_Deep (0), DepthAttr_0 (1), DepthRes_0 (2), stops before DepthAttr_1 (3).
    let mut d = open("GD_ToyCycle.upk", &bytes, "GD_ToyCycle.PlayerClass_Deep", ParityMode::Off);
    let n_depth = preload_with_limits(&mut d.vm, d.class_def, 3, 256).unwrap();
    assert_eq!(n_depth, 3);
    let d_lines = harness(&d.vm);
    assert!(
        d_lines.iter().any(|l| l.contains("hit the 3-level depth cap; stopped")),
        "expected depth cap log line: {d_lines:?}"
    );
    let deep_def = obj(&slot(&d.vm, d.class_def, "CharacterInjuredDefinition"));
    let mods = slot(&d.vm, deep_def, "InjuredAttributeModifiers");
    let a0 = obj(&super::super::struct_field(&d.vm, &mods.elements().unwrap()[0], "AttributeToModify").unwrap());
    let r0 = obj(&slot(&d.vm, a0, "ValueResolverChain").elements().unwrap()[0]);
    let a1 = obj(&super::super::struct_field(&d.vm, &slot(&d.vm, r0, "DefaultValue"), "BaseValueAttribute").unwrap());
    assert!(d.vm.defs.is_unloaded(&d.vm.space, a1), "handle beyond depth cap must stay unloaded");

    // 3. Object cap: max_objects = 2 loads InjuredDef_Deep + DepthAttr_0, stops before DepthRes_0.
    let mut c = open("GD_ToyCycle.upk", &bytes, "GD_ToyCycle.PlayerClass_Deep", ParityMode::Off);
    let n_cap = preload_with_limits(&mut c.vm, c.class_def, 8, 2).unwrap();
    assert_eq!(n_cap, 2);
    let c_lines = harness(&c.vm);
    assert!(
        c_lines.iter().any(|l| l.contains("hit the 2-object cap; stopped")),
        "expected object cap log line: {c_lines:?}"
    );
}

#[test]
fn missing_property_is_silent_and_stand_in_is_skipped() {
    let bytes = main_package();
    let mut x = open("GD_ToyInjured.upk", &bytes, "GD_ToyInjured.PlayerClass_NoInjured", ParityMode::Off);
    let before = x.vm.defs.load_transitions();
    assert_eq!(preload_injured_attributes(&mut x.vm, x.class_def).unwrap(), 0);
    assert_eq!(x.vm.defs.load_transitions(), before);
    assert!(harness(&x.vm).is_empty());

    // Stand-in behavior in InjuredBehaviors is logged as skipped while later entries in InjuredBehaviors still load.
    let mut y = open("GD_ToyInjured.upk", &bytes, "GD_ToyInjured.PlayerClass_Toy", ParityMode::Off);
    let injured_def = obj(&slot(&y.vm, y.class_def, "CharacterInjuredDefinition"));
    y.vm.defs.ensure_loaded(&mut y.vm.space, injured_def).unwrap();
    let existing = slot(&y.vm, injured_def, "InjuredBehaviors").elements().unwrap().to_vec();
    let beh_cls = y.vm.find_class("GD_ToyInjured.ToyBehavior").unwrap();
    let stand_in = y.vm.space.alloc_stand_in(beh_cls, "StandIn_Beh", Origin::Default { class: beh_cls }).unwrap();
    let p = y.vm.space.prop(y.vm.space.heap.get(injured_def).unwrap().class, "InjuredBehaviors").unwrap();
    let mut with_stand_in = vec![Value::Object(Some(stand_in))];
    with_stand_in.extend(existing);
    *y.vm.space.slot_mut(injured_def, PropAddr::scalar(p)).unwrap() = Value::array(with_stand_in);
    y.vm.log.clear();
    preload_injured_attributes(&mut y.vm, y.class_def).unwrap();
    let lines = harness(&y.vm);
    assert!(
        lines.iter().any(|l| l.contains("the injured behavior") && l.ends_with("is not resident; skipped")),
        "{lines:?}"
    );
    assert!(lines.iter().any(|l| l.contains("Beh_InjuredAttrs")), "later entries still preload: {lines:?}");
}

/// LOW-2: an object first visited at `max_depth - 1` (so its children are cut off by the depth cap) is re-walked
/// when reached later at a strictly shallower depth, loading its children regardless of visit order.
#[test]
fn shallower_revisit_re_walks_object_previously_cut_off_by_depth_cap() {
    let bytes = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty", "ArrayProperty", "ScriptStruct", "StructProperty"]);
        let object = t.class("Object", 0);
        let init_data = toy_struct(&mut t, object, "ToyInitData", None);
        t.prop("Object", init_data, "BaseValueAttribute", 0, object);
        t.prop("Object", init_data, "InitializationDefinition", 0, object);
        let effect_st = toy_struct(&mut t, object, "ToyEffectData", None);
        t.prop("Object", effect_st, "AttributeToModify", 0, object);
        t.prop("Struct", effect_st, "BaseModifierValue", 0, init_data);
        let resolver_cls = t.class("ToyResolver", object);
        t.prop("Struct", resolver_cls, "DefaultValue", 0, init_data);
        let attr_cls = t.class("ToyAttribute", object);
        toy_array_of(&mut t, attr_cls, "ValueResolverChain", "Object", object);
        let injured_cls = t.class("ToyInjuredDef", object);
        toy_array_of(&mut t, injured_cls, "InjuredAttributeModifiers", "Struct", effect_st);
        let class_def_cls = t.class("ToyPlayerClassDef", object);
        t.prop("Object", class_def_cls, "CharacterInjuredDefinition", 0, object);

        // SharedChild <- SharedAttr.
        // Entry 0 reaches SharedAttr at depth 3 (= max_depth - 1 for max_depth=4): AttrDeep (1) -> ResDeep (2) -> SharedAttr (3),
        //   so SharedChild (4) is cut off by max_depth=4.
        // Entry 1 reaches SharedAttr directly at depth 1, so SharedAttr must re-walk and load SharedChild at depth 2!
        let shared_child = export(&mut t, resolver_cls, "SharedChild", Vec::new());
        let tags = obj_list(&mut t, "ValueResolverChain", &[shared_child]);
        let shared_attr = export(&mut t, attr_cls, "SharedAttr", tags);
        let b = init_struct_bytes(&mut t, shared_attr, 0);
        let tags = struct_prop_tag(&mut t, "DefaultValue", "ToyInitData", b);
        let res_deep = export(&mut t, resolver_cls, "ResDeep", tags);
        let tags = obj_list(&mut t, "ValueResolverChain", &[res_deep]);
        let attr_deep = export(&mut t, attr_cls, "AttrDeep", tags);

        let tags = effect_array_tag(&mut t, "InjuredAttributeModifiers", &[(attr_deep, 0, 0), (shared_attr, 0, 0)]);
        let injured = export(&mut t, injured_cls, "InjuredDef_Order", tags);
        let tags = t.p.object_tag("CharacterInjuredDefinition", injured);
        export(&mut t, class_def_cls, "PlayerClass_Order", tags);
        t.build()
    };

    let mut x = open("GD_ToyOrder.upk", &bytes, "GD_ToyOrder.PlayerClass_Order", ParityMode::Off);
    let n = preload_with_limits(&mut x.vm, x.class_def, 4, 256).unwrap();
    // Loads: InjuredDef_Order, AttrDeep, ResDeep, SharedAttr, SharedChild (5 total; SharedAttr logged once).
    assert_eq!(n, 5);
    let lines = harness(&x.vm);
    assert_eq!(lines.iter().filter(|l| l.contains("SharedAttr")).count(), 1, "SharedAttr loaded once: {lines:?}");
    assert_eq!(lines.iter().filter(|l| l.contains("SharedChild")).count(), 1, "SharedChild loaded via shallower revisit: {lines:?}");
}

#[test]
fn reference_mode_is_a_complete_no_op() {
    let bytes = main_package();
    let mut x = open("GD_ToyInjured.upk", &bytes, "GD_ToyInjured.PlayerClass_Toy", ParityMode::Reference);
    let before_loads = x.vm.defs.load_transitions();
    let before_writes = x.vm.space.heap.committed_writes();
    assert_eq!(preload_injured_attributes(&mut x.vm, x.class_def).unwrap(), 0);
    assert_eq!(x.vm.defs.load_transitions(), before_loads);
    assert_eq!(x.vm.space.heap.committed_writes(), before_writes);
    assert!(x.vm.log.is_empty(), "Reference must log nothing: {:?}", x.vm.log);
    let injured_def = obj(&slot(&x.vm, x.class_def, "CharacterInjuredDefinition"));
    assert!(x.vm.defs.is_unloaded(&x.vm.space, injured_def), "Reference must leave handle unloaded");
}
