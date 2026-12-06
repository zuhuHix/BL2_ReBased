//! `New` with five operands (decision 2026-11-26, NEW-FIVE-OPERANDS; NATIVE_TOUCH_COMPONENT_TEMPLATE.md sections 3.1,
//! 3.3 and 6) and option B's template copy (decision 2026-11-26-14, IMPL-NEW-TEMPLATE-COPY) on invented packages
//! (AGENTS.md rule 9): `Core` (an `Object` declaring `ObjectArchetype`, a `Foo` holding the calls, `Thing` and
//! `SubThing` with no decodable class body, three classes with real bodies and chosen flags, `Plain` holding an int, a
//! transient int and an array of objects, a lazy `Thing` reached through a holder, and the native `Op(int)`, which
//! logs its argument and answers one operand) and `Engine` (an `Actor`, and `Remote`, which nothing loads). The
//! component-instancing pass (NATIVE_NEW_COMPONENT_INSTANCING.md section 5) runs on `Holds`, a bit-23 class on a bit-23
//! `HoldsBase`, whose fields are of the component class `Gadget` (a `Core.Component`), a struct holding one, `Thing`
//! and `Engine.Remote`. AI-assisted (Claude Code).

use ow_object::heap::Origin;
use ow_object::ids::ClassId;
use ow_package::testkit::reflect::{ClassBodySpec, class_body, toy_struct};

use super::*;
use crate::interp::eval::{
    NEW_CLASSIFY_NOT_LOADED, NEW_CONFIG, NEW_DEFAULT_NOT_BUILT, NEW_INSTANCING, NEW_TEMPLATE_NOT_LOADED,
    NEW_TEMPLATE_OTHER_CLASS,
};

const HAS_COMPONENTS: u32 = 0x0080_0000;
const PER_OBJECT_CONFIG: u32 = 0x0000_0400;
const CLASS_CONFIG: u32 = 1 << 2;
const CLASS_LOCALIZED: u32 = 1 << 5;
/// Property flags (`CPF_Native`, `PropertyDecl::TRANSIENT`, `CPF_Config`).
const CPF_NATIVE: u64 = 1 << 12;
const TRANSIENT: u64 = 0x2000;
const CPF_CONFIG: u64 = 1 << 14;

/// `New(o, n, f, c, t)` with each operand written by `operand(a, i)`.
fn new_of(a: &mut Asm, operand: impl Fn(&mut Asm, usize)) {
    a.raw(&[0x11]);
    for i in 0..5 {
        operand(a, i);
    }
}

fn core() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "IntProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
    ]);
    let object = t.class("Object", 0);
    t.prop("Object", object, "ObjectArchetype", 0, object);
    let foo = t.class("Foo", object);
    let thing = t.class("Thing", object);
    t.prop("Int", thing, "Count", 0, 0);
    let sub = t.class("SubThing", thing);
    let holder = t.class("Holder", object);
    t.prop("Object", holder, "Held", 0, thing);
    // Classes with a real body and chosen class flags, each with its default object export.
    let real_on = |t: &mut ScriptToy, super_: i32, name: &str, flags: u32, tags: &[u8]| -> i32 {
        let at = t.p.next_export();
        let spec = ClassBodySpec { flags, ..ClassBodySpec::new(super_, object, at + 1) };
        let body = class_body(&mut t.p, &spec);
        let mut export = Export::new(0, name, body);
        export.super_ = super_;
        t.p.add_export_with(export);
        let mut payload = ints(&[0]);
        payload.extend_from_slice(tags);
        payload.extend_from_slice(&t.none);
        t.p.add_export(at, &format!("Default__{name}"), payload);
        at
    };
    let real = |t: &mut ScriptToy, name: &str, flags: u32, tags: &[u8]| real_on(t, object, name, flags, tags);
    // The component class, Gadget (real body + CDO for owned instancing), DistributionFloat, and a struct holding one.
    let component = t.class("Component", object);
    let mut g_tags = t.p.int_tag("Val", 11);
    g_tags.extend(t.p.int_tag("TempVal", 33));
    let gadget = real_on(&mut t, component, "Gadget", 2, &g_tags);
    t.prop("Int", gadget, "Val", 0, 0);
    t.prop("Int", gadget, "TempVal", TRANSIENT, 0);
    let dist_float = real_on(&mut t, component, "DistributionFloat", 2, &[]);
    let gadget_box = toy_struct(&mut t, object, "GadgetBox", None);
    t.prop("Object", gadget_box, "Inside", 0, gadget);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let remote = t.p.add_import("Core", "Class", engine, "Remote");
    // Plain's class default: Count 5, Temp (transient) 2.
    let mut tags = t.p.int_tag("Count", 5);
    tags.extend(t.p.int_tag("Temp", 2));
    let plain = real(&mut t, "Plain", 2, &tags);
    t.prop("Int", plain, "Count", 0, 0);
    t.prop("Int", plain, "Temp", TRANSIENT, 0);
    let inner = t.prop("Object", 0, "ItemsInner", 0, object);
    let items = t.prop("Array", plain, "Items", 0, inner);
    t.p.set_outer(inner, items);
    t.prop("Object", plain, "Gear", 0, gadget);
    // SubPlain extends Plain: Extra (non-transient, CDO 42) and SubTemp (transient, CDO 77) for superclass template test.
    let mut sub_tags = t.p.int_tag("Count", 5);
    sub_tags.extend(t.p.int_tag("Temp", 2));
    sub_tags.extend(t.p.int_tag("Extra", 42));
    sub_tags.extend(t.p.int_tag("SubTemp", 77));
    let sub_plain = real_on(&mut t, plain, "SubPlain", 2, &sub_tags);
    t.prop("Int", sub_plain, "Extra", 0, 0);
    t.prop("Int", sub_plain, "SubTemp", TRANSIENT, 0);
    // Holds (bit 23) on HoldsBase (bit 23).
    let holds_base = real(&mut t, "HoldsBase", 2 | HAS_COMPONENTS, &[]);
    t.prop("Object", holds_base, "BaseFar", 0, remote);
    let holds = real_on(&mut t, holds_base, "Holds", 2 | HAS_COMPONENTS, &[]);
    t.prop("Object", holds, "Part", 0, gadget);
    t.prop("Object", holds, "Part2", 0, gadget);
    t.prop("Object", holds, "NativePart", CPF_NATIVE, gadget);
    t.prop("Object", holds, "Dist", 0, dist_float);
    let part_inner = t.prop("Object", 0, "PartsInner", 0, gadget);
    let parts = t.prop("Array", holds, "Parts", 0, part_inner);
    t.p.set_outer(part_inner, parts);
    t.prop("Struct", holds, "Box", 0, gadget_box);
    t.prop("Object", holds, "TempPart", TRANSIENT, gadget);
    t.prop("Object", holds, "Other", 0, thing);
    t.prop("Object", holds, "Far", 0, remote);
    let comp = real(&mut t, "Comp", 2 | HAS_COMPONENTS, &[]);
    // Bit 10 alone (no CLASS_Config, no CLASS_Localized) -> no-op.
    let config = real(&mut t, "Config", 2 | PER_OBJECT_CONFIG, &[]);
    // Bit 10 + CLASS_Config + CPF_Config prop -> NotPorted(NEW_CONFIG).
    let config_real = real(&mut t, "ConfigReal", 2 | PER_OBJECT_CONFIG | CLASS_CONFIG, &[]);
    t.prop("Int", config_real, "CfgVal", CPF_CONFIG, 0);
    // Bit 10 + CLASS_Localized -> NotPorted(NEW_CONFIG).
    let localized_config = real(&mut t, "LocalizedConfig", 2 | PER_OBJECT_CONFIG | CLASS_LOCALIZED, &[]);
    // A lazy Thing behind a holder.
    let mut empty = ints(&[0]);
    empty.extend_from_slice(&t.none);
    let lazy = t.p.add_export(thing, "Thing_Lazy", empty);
    let mut h = ints(&[0]);
    h.extend(t.p.object_tag("Held", lazy));
    h.extend_from_slice(&t.none);
    t.p.add_export(holder, "HolderObject", h);
    let actor = t.p.add_import("Core", "Class", engine, "Actor");
    let op = t
        .function(foo, "Op", &[param("Int", "Which", 0)], None, &[], &spec(FUNC_NATIVE | FUNC_FINAL | FUNC_PUBLIC, "Op"), |_| None)
        .function;
    let call_op = move |a: &mut Asm, n: i32| {
        a.raw(&[0x1C]).reference(op).int_const(n).raw(&[0x16]);
    };
    let result = Some(("Object", object));
    let ordered = |class_op: i32| {
        move |_: &FunctionIds, a: &mut Asm| {
            returns(a, |a| new_of(a, |a, i| call_op(a, [0, 1, 2, class_op, 4][i])));
        }
    };
    script(&mut t, foo, "Ordered", &[], result, &[], ordered(3));
    script(&mut t, foo, "OrderedNoClass", &[], result, &[], ordered(5));
    let plain_new = |class: i32| {
        move |_: &FunctionIds, a: &mut Asm| {
            returns(a, |a| {
                new_of(a, |a, i| match i {
                    0 => {
                        a.raw(&[0x2A]);
                    }
                    3 => {
                        a.raw(&[0x20]).reference(class);
                    }
                    _ => {
                        a.raw(&[0x0B]);
                    }
                })
            });
        }
    };
    script(&mut t, foo, "Make", &[], result, &[], plain_new(thing));
    script(&mut t, foo, "MakeActor", &[], result, &[], plain_new(actor));
    script(&mut t, foo, "MakeHoldsBare", &[], result, &[], plain_new(holds));
    script(&mut t, foo, "MakeConfigBare", &[], result, &[], plain_new(config));
    script(&mut t, foo, "MakeConfigRealBare", &[], result, &[], plain_new(config_real));
    // Test 8: a parameter of component type on Holds is not a field.
    let g_param = [Param { type_ref: gadget, ..param("Object", "G", 0) }];
    let use_spec = spec(FUNC_NATIVE | FUNC_FINAL | FUNC_PUBLIC, "Use");
    t.function(holds, "Use", &g_param, None, &[], &use_spec, |_| None);
    let t_param = [Param { type_ref: object, ..param("Object", "T", 0) }];
    for (name, class) in [
        ("MakeThing", thing),
        ("MakePlain", plain),
        ("MakeSubPlain", sub_plain),
        ("MakeComp", comp),
        ("MakeConfig", config),
        ("MakeConfigReal", config_real),
        ("MakeLocalizedConfig", localized_config),
        ("MakeHolds", holds),
    ] {
        script(&mut t, foo, name, &t_param, result, &[], |ids, a| {
            let template = ids.get("T");
            returns(a, |a| {
                new_of(a, |a, i| match i {
                    0 => {
                        a.raw(&[0x2A]);
                    }
                    3 => {
                        a.raw(&[0x20]).reference(class);
                    }
                    4 => {
                        a.local(template);
                    }
                    _ => {
                        a.raw(&[0x0B]);
                    }
                })
            });
        });
    }
    // Synthetic cooked templates with direct and archetype-inherited decode skips on `Count`.
    let mut bad_plain = ints(&[0]);
    bad_plain.extend_from_slice(&t.p.str_tag("Count", "bad-type"));
    bad_plain.extend_from_slice(&t.none);
    let skipped_plain = t.p.add_export(plain, "SkippedPlain", bad_plain);
    let mut inh_payload = ints(&[0]);
    inh_payload.extend_from_slice(&t.none);
    let mut inh_exp = Export::new(plain, "InheritedSkippedPlain", inh_payload);
    inh_exp.archetype = skipped_plain;
    t.p.add_export_with(inh_exp);
    let mut clean_payload = ints(&[0]);
    clean_payload.extend_from_slice(&t.p.int_tag("Count", 42));
    clean_payload.extend_from_slice(&t.none);
    let mut clean_exp = Export::new(plain, "CleanOverridePlain", clean_payload);
    clean_exp.archetype = skipped_plain;
    t.p.add_export_with(clean_exp);
    let _ = sub;
    t.build()
}

fn engine() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "Function"]);
    let core = t.p.add_import("Core", "Package", 0, "Core");
    let object = t.p.add_import("Core", "Class", core, "Object");
    t.class("Actor", object);
    t.class("Remote", object);
    t.build()
}

/// A VM over both packages in `mode`, with `Foo.Op(int)` bound: it logs `op <n>` and answers operand `n` (0: no outer,
/// 1 and 2: None, 3: the class `Core.Thing`, 4: no template, 5: no class).
fn run(mode: ParityMode) -> Run {
    let dir = std::env::temp_dir().join(format!("ow-vm-new-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let (c, e) = (core(), engine());
    let defs =
        DefStore::from_synthetic(&dir, &[("Core.upk", &c), ("Engine.upk", &e)], IdentityPolicy::FirstInScanOrder, mode)
            .unwrap();
    let mut vm =
        Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode).with_stub_policy(StubPolicy::LogAndZero);
    natives_core::register(&mut vm).unwrap();
    vm.register_native(
        "Foo.Op(int)",
        Rc::new(|c: &mut crate::api::NativeCall<'_>| {
            let n = match c.arg(0)? {
                Value::Int(n) => *n,
                other => panic!("{other:?}"),
            };
            c.vm.log.push(format!("op {n}"));
            Ok(match n {
                3 => Value::Class(Some(c.vm.find_class("Core.Thing")?)),
                5 => Value::Class(None),
                2 => Value::Int(0),
                _ => Value::Object(None),
            })
        }),
    )
    .unwrap();
    for class in [
        "Core.Foo",
        "Core.Thing",
        "Core.SubThing",
        "Core.Plain",
        "Core.SubPlain",
        "Core.Comp",
        "Core.Config",
        "Core.ConfigReal",
        "Core.LocalizedConfig",
        "Core.Gadget",
        "Core.DistributionFloat",
        "Core.Holds",
        "Engine.Actor",
    ] {
        vm.find_class(class).unwrap();
    }
    Run { vm, dir }
}

impl Run {
    fn ops(&mut self) -> Vec<String> {
        let ops = self.vm.log.iter().filter(|l| l.starts_with("op ")).cloned().collect();
        self.vm.log.clear();
        ops
    }

    fn make(&mut self, function: &str, args: Vec<Value>) -> Result<Value, VmError> {
        let foo = self.object("Core.Foo");
        self.call(&format!("Core.Foo.{function}"), Some(foo), args).map(|r| r.ret)
    }

    /// Writes, loads, class-code loads, the name table and the object count.
    fn marks(&self) -> (u64, u64, u64, usize, usize) {
        let vm = &self.vm;
        (
            vm.space.heap.committed_writes(),
            vm.defs.load_transitions(),
            vm.class_code_loads(),
            vm.space.names.len(),
            vm.space.heap.handles().len(),
        )
    }

    fn class(&mut self, path: &str) -> ClassId {
        self.vm.find_class(path).unwrap()
    }

    /// A template refusal of `function` on `template`: its text and kind, with nothing made, written, loaded or
    /// interned.
    fn refused(&mut self, function: &str, template: ObjRef, missing: Missing, what: &str) {
        let foo = self.object("Core.Foo");
        let f = self.vm.find_function(&format!("Core.Foo.{function}")).unwrap();
        let before = self.marks();
        let n = not_yet(self.vm.call(f, Some(foo), vec![Value::Object(Some(template))]));
        assert_eq!((&n.missing, &*n.what), (&missing, what), "{function}");
        assert_eq!(self.marks(), before, "{function}: nothing made, written, loaded or interned");
    }

    fn built(&mut self, path: &str) {
        self.vm.defs.class_default(&mut self.vm.space, path).unwrap();
    }
}

fn object_of(v: &Value) -> ObjRef {
    match v {
        Value::Object(Some(o)) => *o,
        other => panic!("{other:?}"),
    }
}

/// Test 10: Off evaluates outer, name, flags, class, template in that order; with no class, the other four too.
#[test]
fn off_evaluates_the_five_operands_in_order() {
    let mut r = run(ParityMode::Off);
    let made = r.make("Ordered", vec![]).unwrap();
    assert_eq!(r.ops(), ["op 0", "op 1", "op 2", "op 3", "op 4"]);
    let thing = r.class("Core.Thing");
    assert_eq!(r.vm.space.heap.get(object_of(&made)).unwrap().class, thing);
    assert_eq!(r.make("OrderedNoClass", vec![]).unwrap(), Value::Object(None));
    assert_eq!(r.ops(), ["op 0", "op 1", "op 2", "op 5", "op 4"], "no class: the other four are still evaluated");
}

/// Reference keeps the C++ order (its decoder reads four operands): the class, then (for a class) the outer, then the
/// template as the C++ next statement; name and flags are not evaluated.
#[test]
fn reference_keeps_the_four_operand_order() {
    let mut r = run(ParityMode::Reference);
    r.make("Ordered", vec![]).unwrap();
    assert_eq!(r.ops(), ["op 3", "op 0", "op 4"]);
    assert_eq!(r.make("OrderedNoClass", vec![]).unwrap(), Value::Object(None));
    assert_eq!(r.ops(), ["op 5", "op 4"]);
    // A template is evaluated and dropped: the object is made from the class defaults, as before.
    let thing = r.class("Core.Thing");
    let template = r.vm.instantiate(thing, "T").unwrap();
    let made = r.make("MakeThing", vec![Value::Object(Some(template))]).unwrap();
    assert_eq!(r.vm.space.heap.get(object_of(&made)).unwrap().class, thing);
}

/// Test 5: no template gives the class defaults, as before.
#[test]
fn no_template_is_the_class_defaults() {
    let mut r = run(ParityMode::Off);
    let made = object_of(&r.make("Make", vec![]).unwrap());
    let thing = r.class("Core.Thing");
    assert_eq!(r.vm.space.heap.get(made).unwrap().class, thing);
}

/// Test 6: an `Actor` class is None with the script error logged, and no object of it is made.
#[test]
fn an_actor_class_is_none_with_the_error_logged() {
    let mut r = run(ParityMode::Off);
    let actor = r.class("Engine.Actor");
    assert_eq!(r.make("MakeActor", vec![]).unwrap(), Value::Object(None));
    assert!(r.vm.log.iter().any(|l| l.contains("use Spawn")), "{:?}", r.vm.log);
    let heap = &r.vm.space.heap;
    assert!(
        !heap.handles().into_iter().any(|o| heap.get(o).is_ok_and(|x| x.class == actor && !matches!(x.origin, Origin::Default { .. }))),
        "no Actor made"
    );
}

/// Tests 4, 8 and 9, and section 3.3's order: an unloaded template, then a class default not built, then a template of
/// another class, then the class flags (a template every check passes is copied: the tests below).
#[test]
fn a_template_is_refused_by_the_first_check_that_fails() {
    let mut r = run(ParityMode::Off);
    // An unloaded store handle.
    let path = ObjectPath::parse("Core.HolderObject").unwrap();
    let holder = r.vm.defs.find(&mut r.vm.space, &path).unwrap().unwrap();
    let p = r.vm.space.prop(r.vm.space.heap.get(holder).unwrap().class, "Held").unwrap();
    let lazy = object_of(&r.vm.space.read(holder, PropAddr::scalar(p)).unwrap().clone());
    assert!(r.vm.defs.is_unloaded(&r.vm.space, lazy));
    r.refused("MakeThing", lazy, Missing::NotPorted, NEW_TEMPLATE_NOT_LOADED);
    assert!(r.vm.defs.is_unloaded(&r.vm.space, lazy), "still unloaded");
    // A resident template, the class default not built yet.
    let thing = r.class("Core.Thing");
    let own = r.vm.instantiate(thing, "OwnThing").unwrap();
    r.refused("MakeThing", own, Missing::NotPorted, NEW_DEFAULT_NOT_BUILT);
    // The default built; a template of a strict subclass is NotPorted.
    r.built("Core.Thing");
    let sub = r.class("Core.SubThing");
    let sub_template = r.vm.instantiate(sub, "Sub").unwrap();
    r.refused("MakeThing", sub_template, Missing::NotPorted, NEW_TEMPLATE_OTHER_CLASS);
    // Thing's body does not decode, so its flags cannot rule the instancing step out (NotPorted).
    r.refused("MakeThing", own, Missing::NotPorted, NEW_INSTANCING);
    // §4: bit 10 alone (no CLASS_Config, no CLASS_Localized) is a pure no-op and succeeds.
    r.built("Core.Config");
    let c = r.class("Core.Config");
    let template = r.vm.instantiate(c, "Template").unwrap();
    let foo = r.object("Core.Foo");
    r.make_on(foo, "MakeConfig", template);
    // Bit 10 + CLASS_Config + CPF_Config property -> NotPorted(NEW_CONFIG).
    r.built("Core.ConfigReal");
    let cr = r.class("Core.ConfigReal");
    let cr_tpl = r.vm.instantiate(cr, "CrTpl").unwrap();
    r.refused("MakeConfigReal", cr_tpl, Missing::NotPorted, NEW_CONFIG);
    // Bit 10 + CLASS_Localized -> NotPorted(NEW_CONFIG).
    r.built("Core.LocalizedConfig");
    let lc = r.class("Core.LocalizedConfig");
    let lc_tpl = r.vm.instantiate(lc, "LcTpl").unwrap();
    r.refused("MakeLocalizedConfig", lc_tpl, Missing::NotPorted, NEW_CONFIG);
    // Bit 23 with no object field: the pass has nothing to check, so the object is made.
    r.built("Core.Comp");
    let c = r.class("Core.Comp");
    let template = r.vm.instantiate(c, "Template").unwrap();
    let foo = r.object("Core.Foo");
    r.make_on(foo, "MakeComp", template);
}

impl Run {
    /// `Core.Foo.<function>(template)` on one `Foo` object (`make` makes a new `Foo` each call).
    fn make_on(&mut self, foo: ObjRef, function: &str, template: ObjRef) -> ObjRef {
        let f = self.vm.find_function(&format!("Core.Foo.{function}")).unwrap();
        object_of(&self.vm.call(f, Some(foo), vec![Value::Object(Some(template))]).unwrap().ret)
    }

    fn slot(&self, o: ObjRef, name: &str) -> usize {
        let class = self.vm.space.heap.get(o).unwrap().class;
        self.vm.space.prop(class, name).unwrap_or_else(|| panic!("no {name}")).slot as usize
    }

    fn get(&self, o: ObjRef, name: &str) -> Value {
        self.vm.space.heap.get(o).unwrap().slots[self.slot(o, name)].clone()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let s = self.slot(o, name);
        self.vm.space.heap.get_mut(o).unwrap().slots[s] = v;
    }

    /// A `Plain` template (its default built) with `Count` 7, `Temp` 9, `Items` [a, b] and its own `ObjectArchetype`
    /// set to `Foo`'s object, and the two element objects.
    fn plain_template(&mut self) -> (ObjRef, ObjRef, ObjRef) {
        self.built("Core.Plain");
        let plain = self.class("Core.Plain");
        let thing = self.class("Core.Thing");
        let template = self.vm.instantiate(plain, "PlainTemplate").unwrap();
        let (a, b) = (self.vm.instantiate(thing, "A").unwrap(), self.vm.instantiate(thing, "B").unwrap());
        let foo = self.object("Core.Foo");
        self.set(template, "Count", Value::Int(7));
        self.set(template, "Temp", Value::Int(9));
        self.set(template, "Items", Value::array(vec![Value::Object(Some(a)), Value::Object(Some(b))]));
        self.set(template, "ObjectArchetype", Value::Object(Some(foo)));
        (template, a, b)
    }
}

/// Tests 1 and 2: a template of the exact class, bits 23 and 10 clear, is copied. Its values come over (`Count` 7),
/// the transient field comes from the class default (`Temp` 2, not 9), the archetype is the template (the heap field
/// and the declared `ObjectArchetype` slot), and a None outer leaves it unset. The writes are the made object and its
/// one generated name; nothing is loaded and no class code is loaded.
#[test]
fn a_template_is_copied_with_its_transient_fields_from_the_class_default() {
    let mut r = run(ParityMode::Off);
    let (template, _, _) = r.plain_template();
    let foo = r.object("Core.Foo");
    let before = r.marks();
    let made = r.make_on(foo, "MakePlain", template);
    let after = r.marks();
    assert_ne!(made, template);
    let plain = r.class("Core.Plain");
    assert_eq!(r.vm.space.heap.get(made).unwrap().class, plain);
    assert_eq!(r.get(made, "Count"), Value::Int(7), "from the template");
    assert_eq!(r.get(made, "Temp"), Value::Int(2), "transient: from the class default");
    assert_eq!(r.get(template, "Temp"), Value::Int(9), "the template is unchanged");
    assert_eq!(r.vm.space.heap.get(made).unwrap().archetype, Some(template));
    assert_eq!(r.get(made, "ObjectArchetype"), Value::Object(Some(template)), "the declared slot too");
    assert_eq!(r.vm.space.heap.get(made).unwrap().outer, None, "the outer operand is None");
    assert!(after.0 > before.0, "writes counted");
    assert_eq!((after.1, after.2), (before.1, before.2), "nothing loaded, no class code loaded");
    assert_eq!(after.3, before.3 + 1, "one generated name interned");
    assert_eq!(after.4, before.4 + 1, "one object made");
}

/// Test 3: the template's array is the made object's own array with the same elements (the element objects shared,
/// not duplicated); changing one array leaves the other alone.
#[test]
fn a_template_s_array_is_copied_not_shared() {
    let mut r = run(ParityMode::Off);
    let (template, a, b) = r.plain_template();
    let foo = r.object("Core.Foo");
    let made = r.make_on(foo, "MakePlain", template);
    let both = Value::array(vec![Value::Object(Some(a)), Value::Object(Some(b))]);
    assert_eq!(r.get(made, "Items"), both);
    let s = r.slot(made, "Items");
    r.vm.space.heap.get_mut(made).unwrap().slots[s].array_mut().unwrap().pop();
    assert_eq!(r.get(made, "Items"), Value::array(vec![Value::Object(Some(a))]), "changed in place");
    assert_eq!(r.get(template, "Items"), both, "the template's array is untouched");
    let objects = r.vm.space.heap.handles().len();
    let again = r.make_on(foo, "MakePlain", template);
    assert_eq!(r.vm.space.heap.handles().len(), objects + 1, "the elements are not duplicated");
    assert_eq!(r.get(again, "Items"), both);
}

/// No template: the heap archetype stays unset (the class default's values, as before).
#[test]
fn no_template_leaves_the_archetype_unset() {
    let mut r = run(ParityMode::Off);
    let made = object_of(&r.make("Make", vec![]).unwrap());
    assert_eq!(r.vm.space.heap.get(made).unwrap().archetype, None);
}

/// Reference is unchanged: a template is evaluated and dropped, so the object holds the class defaults.
#[test]
fn reference_drops_the_template() {
    let mut r = run(ParityMode::Reference);
    let (template, _, _) = r.plain_template();
    let made = object_of(&r.make("MakePlain", vec![Value::Object(Some(template))]).unwrap());
    assert_eq!(r.get(made, "Count"), Value::Int(5), "the class default's value");
    assert_eq!(r.vm.space.heap.get(made).unwrap().archetype, None);
}

// The component-instancing pass (NATIVE_NEW_COMPONENT_INSTANCING.md section 5, decision 2026-11-26-14).

impl Run {
    /// A `Holds` template (its default built) with every object field None, and a `Gadget`.
    fn holds_template(&mut self) -> (ObjRef, ObjRef) {
        self.built("Core.Holds");
        let holds = self.class("Core.Holds");
        let gadget = self.class("Core.Gadget");
        let template = self.vm.instantiate(holds, "HoldsTemplate").unwrap();
        let g = self.vm.instantiate(gadget, "G").unwrap();
        (template, g)
    }

    /// `Core.Foo.<function>()` (no template) refused with `what` (`NotPorted`): nothing made, written, loaded or interned.
    fn refused_bare(&mut self, function: &str, what: &str) {
        let foo = self.object("Core.Foo");
        let f = self.vm.find_function(&format!("Core.Foo.{function}")).unwrap();
        let before = self.marks();
        let n = not_yet(self.vm.call(f, Some(foo), vec![]));
        assert_eq!((&n.missing, &*n.what), (&Missing::NotPorted, what), "{function}");
        assert!(!n.what.starts_with("stopped after partial writes"), "{}", n.what);
        assert_eq!(self.marks(), before, "{function}: nothing made, written, loaded or interned");
    }
}

/// Tests 1, 3 (empty), 8, 10 (None) and 12: a bit-23 template whose component fields are None, whose array is empty,
/// whose unloaded-class field is None and whose non-component field holds an object is made; a component-typed
/// parameter of the class never takes part.
#[test]
fn a_bit_23_template_with_no_component_value_is_made() {
    let mut r = run(ParityMode::Off);
    let (template, _) = r.holds_template();
    let thing = r.class("Core.Thing");
    let other = r.vm.instantiate(thing, "OtherThing").unwrap();
    r.set(template, "Other", Value::Object(Some(other)));
    let foo = r.object("Core.Foo");
    let made = r.make_on(foo, "MakeHolds", template);
    assert_eq!(r.get(made, "Part"), Value::Object(None));
    assert_eq!(r.get(made, "Other"), Value::Object(Some(other)), "test 12: copied as is");
}

/// §5.2: external (non-owned) components in `Part`, `Parts`, `Box` are left unchanged; fields whose declared
/// class is not loaded (`Far`, `BaseFar`) refuse with `NotPorted(NEW_CLASSIFY_NOT_LOADED)` before anything is made.
#[test]
fn a_non_none_component_value_is_refused_before_anything_is_made() {
    // 1. External non-owned components (outer != template) are preserved unchanged as shared references.
    for set in [
        (|r, t, g| r.set(t, "Part", Value::Object(Some(g)))) as fn(&mut Run, ObjRef, ObjRef),
        |r, t, g| r.set(t, "Parts", Value::array(vec![Value::Object(None), Value::Object(Some(g))])),
        |r, t, g| {
            let s = r.slot(t, "Box");
            r.vm.space.heap.get_mut(t).unwrap().slots[s].struct_mut().unwrap().fields[0] = Value::Object(Some(g));
        },
    ] {
        let mut r = run(ParityMode::Off);
        let (template, g) = r.holds_template();
        assert_eq!(r.vm.space.heap.get(g).unwrap().outer, None, "external component");
        set(&mut r, template, g);
        let foo = r.object("Core.Foo");
        let objs_before = r.vm.space.heap.handles().len();
        let made = r.make_on(foo, "MakeHolds", template);
        assert_eq!(r.vm.space.heap.handles().len(), objs_before + 1, "external component not duplicated");
        assert_ne!(made, template);
    }

    // 2. Unloaded declared classes (Far, BaseFar) refuse with NotPorted before anything is made.
    for field in ["Far", "BaseFar"] {
        let mut r = run(ParityMode::Off);
        let (template, g) = r.holds_template();
        r.set(template, field, Value::Object(Some(g)));
        let remote = r.vm.space.classes.by_path("Engine.Remote");
        assert!(
            remote.is_none_or(|c| !r.vm.space.classes.get_layout(c).is_some_and(|l| l.is_defined())),
            "Engine.Remote is not loaded"
        );
        r.refused("MakeHolds", template, Missing::NotPorted, NEW_CLASSIFY_NOT_LOADED);
    }
}

/// Superclass fields are visited first: `HoldsBase.BaseFar` (unloaded class) is met before owned `Holds.Part`
/// (whose `Gadget` CDO is not built yet), both `NotPorted`.
#[test]
fn the_super_class_s_field_is_met_first() {
    let mut r = run(ParityMode::Off);
    let (template, g) = r.holds_template();
    r.vm.space.heap.get_mut(g).unwrap().outer = Some(template);
    r.set(template, "Part", Value::Object(Some(g)));
    r.set(template, "BaseFar", Value::Object(Some(g)));
    r.refused("MakeHolds", template, Missing::NotPorted, NEW_CLASSIFY_NOT_LOADED);
    r.set(template, "BaseFar", Value::Object(None));
    // Gadget's CDO is not built yet -> preflight refuses NotPorted(NEW_DEFAULT_NOT_BUILT) write-free.
    r.refused("MakeHolds", template, Missing::NotPorted, NEW_DEFAULT_NOT_BUILT);
}

/// Test 5: a transient component field set on the template but None on the class default is made: its would-be value
/// is the class default's.
#[test]
fn a_transient_component_value_comes_from_the_class_default() {
    let mut r = run(ParityMode::Off);
    let (template, g) = r.holds_template();
    r.set(template, "TempPart", Value::Object(Some(g)));
    let foo = r.object("Core.Foo");
    let made = r.make_on(foo, "MakeHolds", template);
    assert_eq!(r.get(made, "TempPart"), Value::Object(None));
}

/// Test 6: a class without bit 23 whose template holds a component reference is made, the reference copied as is.
#[test]
fn without_bit_23_a_component_reference_is_copied() {
    let mut r = run(ParityMode::Off);
    let (template, _, _) = r.plain_template();
    let gadget = r.class("Core.Gadget");
    let g = r.vm.instantiate(gadget, "G").unwrap();
    r.set(template, "Gear", Value::Object(Some(g)));
    let foo = r.object("Core.Foo");
    let made = r.make_on(foo, "MakePlain", template);
    assert_eq!(r.get(made, "Gear"), Value::Object(Some(g)));
}

/// The no-template path checks the class default's values: unbuilt CDO -> `NotPorted(NEW_DEFAULT_NOT_BUILT)`;
/// owned subobject on CDO -> instanced with `outer = Some(made)` and `archetype = Some(sub)`; bit 10 alone -> no-op;
/// bit 10 + `CLASS_Config` + `CPF_Config` -> `NotPorted(NEW_CONFIG)`.
#[test]
fn the_no_template_path_checks_the_class_default_s_values() {
    let mut r = run(ParityMode::Off);
    r.refused_bare("MakeHoldsBare", NEW_DEFAULT_NOT_BUILT);
    r.built("Core.Holds");
    let made = object_of(&r.make("MakeHoldsBare", vec![]).unwrap());
    let holds = r.class("Core.Holds");
    assert_eq!(r.vm.space.heap.get(made).unwrap().class, holds);
    let default = r.vm.defs.class_default(&mut r.vm.space, "Core.Holds").unwrap();
    let gadget = r.class("Core.Gadget");
    let g = r.vm.instantiate(gadget, "G").unwrap();
    r.vm.space.heap.get_mut(g).unwrap().outer = Some(default);
    r.set(default, "Part", Value::Object(Some(g)));
    // Gadget CDO not built yet -> refused write-free.
    r.refused_bare("MakeHoldsBare", NEW_DEFAULT_NOT_BUILT);
    // Build Gadget CDO -> owned component on CDO is instanced cleanly.
    r.built("Core.Gadget");
    let made2 = object_of(&r.make("MakeHoldsBare", vec![]).unwrap());
    let inst_g = object_of(&r.get(made2, "Part"));
    assert_ne!(inst_g, g);
    assert_eq!(r.vm.space.heap.get(inst_g).unwrap().outer, Some(made2));
    assert_eq!(r.vm.space.heap.get(inst_g).unwrap().archetype, Some(g));
    // Bit 10 alone is a no-op; bit 10 + CLASS_Config + CPF_Config is NotPorted(NEW_CONFIG).
    r.built("Core.Config");
    let _ = object_of(&r.make("MakeConfigBare", vec![]).unwrap());
    r.built("Core.ConfigReal");
    r.refused_bare("MakeConfigRealBare", NEW_CONFIG);
}

/// `NATIVE_VM_INTERP_EVAL_GAPS.md` §3.2: strict superclass template (`new SubPlain(plain_template)`) copies inherited
/// non-transient properties from `plain_template`, leaves derived non-transient properties (`Extra`) zeroed (NOT from
/// `SubPlain` CDO's 42), resets both inherited and derived transient properties (`Temp`, `SubTemp`) from `SubPlain`'s
/// CDO, and sets `ObjectArchetype` to `plain_template`.
#[test]
fn strict_superclass_template_copies_inherited_zeroes_derived_and_resets_transients() {
    let mut r = run(ParityMode::Off);
    let (plain_tpl, _, _) = r.plain_template();
    r.built("Core.SubPlain");
    let foo = r.object("Core.Foo");
    let made = r.make_on(foo, "MakeSubPlain", plain_tpl);
    let sub_plain = r.class("Core.SubPlain");
    assert_eq!(r.vm.space.heap.get(made).unwrap().class, sub_plain);
    assert_eq!(r.get(made, "Count"), Value::Int(7), "inherited non-transient copied from Plain template");
    assert_eq!(r.get(made, "Temp"), Value::Int(2), "inherited transient reset from SubPlain CDO");
    assert_eq!(r.get(made, "Extra"), Value::Int(0), "derived non-transient stays zeroed, not CDO 42");
    assert_eq!(r.get(made, "SubTemp"), Value::Int(77), "derived transient reset from SubPlain CDO");
    assert_eq!(r.vm.space.heap.get(made).unwrap().archetype, Some(plain_tpl));
    assert_eq!(r.get(made, "ObjectArchetype"), Value::Object(Some(plain_tpl)));
}

/// `NATIVE_VM_INTERP_EVAL_GAPS.md` §5.2: component instancing graph instances owned components recursively with
/// deduplication across fields/arrays/structs, strips owned `DistributionFloat` to `None`, skips `CPF_Native` fields,
/// and preserves external non-owned components unchanged.
#[test]
fn owned_components_instanced_deduped_distributions_stripped_and_native_skipped() {
    let mut r = run(ParityMode::Off);
    r.built("Core.Gadget");
    r.built("Core.DistributionFloat");
    let (template, owned_g) = r.holds_template();
    r.vm.space.heap.get_mut(owned_g).unwrap().outer = Some(template);
    r.set(owned_g, "Val", Value::Int(99));
    r.set(owned_g, "TempVal", Value::Int(88));

    let gadget = r.class("Core.Gadget");
    let ext_g = r.vm.instantiate(gadget, "ExternalG").unwrap();
    let native_g = r.vm.instantiate(gadget, "NativeOwnedG").unwrap();
    r.vm.space.heap.get_mut(native_g).unwrap().outer = Some(template);
    let dist_cls = r.class("Core.DistributionFloat");
    let dist = r.vm.instantiate(dist_cls, "OwnedDist").unwrap();
    r.vm.space.heap.get_mut(dist).unwrap().outer = Some(template);

    // Part, Part2, Parts[0], and Box.Inside all point to `owned_g` (should dedup to ONE fresh copy);
    // Parts[1] points to external `ext_g` (kept as-is); NativePart skipped; Dist cleared to None.
    r.set(template, "Part", Value::Object(Some(owned_g)));
    r.set(template, "Part2", Value::Object(Some(owned_g)));
    r.set(template, "Parts", Value::array(vec![Value::Object(Some(owned_g)), Value::Object(Some(ext_g))]));
    let box_slot = r.slot(template, "Box");
    r.vm.space.heap.get_mut(template).unwrap().slots[box_slot].struct_mut().unwrap().fields[0] =
        Value::Object(Some(owned_g));
    r.set(template, "NativePart", Value::Object(Some(native_g)));
    r.set(template, "Dist", Value::Object(Some(dist)));

    let foo = r.object("Core.Foo");
    let objs_before = r.vm.space.heap.handles().len();
    let made = r.make_on(foo, "MakeHolds", template);
    // Exactly 2 new objects: `made` + ONE deduplicated copy of `owned_g`.
    assert_eq!(r.vm.space.heap.handles().len(), objs_before + 2);
    let inst_g = object_of(&r.get(made, "Part"));
    assert_ne!(inst_g, owned_g);
    assert_eq!(r.get(made, "Part2"), Value::Object(Some(inst_g)), "deduped across scalar fields");
    assert_eq!(
        r.get(made, "Parts"),
        Value::array(vec![Value::Object(Some(inst_g)), Value::Object(Some(ext_g))]),
        "owned deduped, external preserved"
    );
    let box_val = r.get(made, "Box");
    assert_eq!(box_val.as_struct().unwrap().fields[0], Value::Object(Some(inst_g)), "deduped in struct");
    assert_eq!(r.get(made, "NativePart"), Value::Object(Some(native_g)), "CPF_Native field skipped");
    assert_eq!(r.get(made, "Dist"), Value::Object(None), "owned DistributionFloat stripped to None");
    assert_eq!(r.vm.space.heap.get(inst_g).unwrap().outer, Some(made));
    assert_eq!(r.vm.space.heap.get(inst_g).unwrap().archetype, Some(owned_g));
    assert_eq!(r.get(inst_g, "Val"), Value::Int(99), "non-transient copied from template subobject");
    assert_eq!(r.get(inst_g, "TempVal"), Value::Int(33), "transient reset from Gadget CDO");
}

/// Wave 4 Class H hardening (#951): stale `template` or subobject/`Outer` handles propagate `VmError::Heap`
/// write-free instead of being swallowed or misclassified as `NEW_TEMPLATE_OTHER_CLASS`, and cyclic `Outer` chains
/// refuse with `VmError::Script` write-free instead of silently returning `false`.
#[test]
fn stale_handles_and_outer_cycle_refuse_write_free() {
    // 1. Stale template handle propagates `VmError::Heap` write-free.
    {
        let mut r = run(ParityMode::Off);
        r.built("Core.Plain");
        let plain = r.class("Core.Plain");
        let stale_tpl = r.vm.instantiate(plain, "StalePlain").unwrap();
        r.vm.space.heap.free(stale_tpl).unwrap();
        let foo = r.object("Core.Foo");
        let f = r.vm.find_function("Core.Foo.MakePlain").unwrap();
        let before = r.marks();
        let err = r.vm.call(f, Some(foo), vec![Value::Object(Some(stale_tpl))]).unwrap_err();
        assert!(matches!(err, VmError::Heap(_)), "expected VmError::Heap for stale template, got {err:?}");
        assert_eq!(r.marks(), before, "stale template refusal must be write-free");
    }

    // 2. Stale component subobject handle in template propagates `VmError::Heap` write-free.
    {
        let mut r = run(ParityMode::Off);
        r.built("Core.Gadget");
        let (template, owned_g) = r.holds_template();
        r.vm.space.heap.free(owned_g).unwrap();
        let part_slot = r.slot(template, "Part");
        r.vm.space.heap.get_mut(template).unwrap().slots[part_slot] = Value::Object(Some(owned_g));
        let foo = r.object("Core.Foo");
        let f = r.vm.find_function("Core.Foo.MakeHolds").unwrap();
        let before = r.marks();
        let err = r.vm.call(f, Some(foo), vec![Value::Object(Some(template))]).unwrap_err();
        assert!(matches!(err, VmError::Heap(_)), "expected VmError::Heap for stale subobject, got {err:?}");
        assert_eq!(r.marks(), before, "stale subobject refusal must be write-free");
    }

    // 3. Stale `Outer` handle along a component's `Outer` chain propagates `VmError::Heap` write-free.
    {
        let mut r = run(ParityMode::Off);
        r.built("Core.Gadget");
        let (template, owned_g) = r.holds_template();
        let gadget = r.class("Core.Gadget");
        let stale_mid = r.vm.instantiate(gadget, "StaleMid").unwrap();
        r.vm.space.heap.free(stale_mid).unwrap();
        r.vm.space.heap.get_mut(owned_g).unwrap().outer = Some(stale_mid);
        r.set(template, "Part", Value::Object(Some(owned_g)));
        let foo = r.object("Core.Foo");
        let f = r.vm.find_function("Core.Foo.MakeHolds").unwrap();
        let before = r.marks();
        let err = r.vm.call(f, Some(foo), vec![Value::Object(Some(template))]).unwrap_err();
        assert!(matches!(err, VmError::Heap(_)), "expected VmError::Heap for stale Outer, got {err:?}");
        assert_eq!(r.marks(), before, "stale Outer refusal must be write-free");
    }

    // 4. Cyclic `Outer` chain refuses with `VmError::Script` write-free instead of silently returning `false`.
    {
        let mut r = run(ParityMode::Off);
        r.built("Core.Gadget");
        let (template, g1) = r.holds_template();
        let gadget = r.class("Core.Gadget");
        let g2 = r.vm.instantiate(gadget, "CycleG2").unwrap();
        r.vm.space.heap.get_mut(g1).unwrap().outer = Some(g2);
        r.vm.space.heap.get_mut(g2).unwrap().outer = Some(g1);
        r.set(template, "Part", Value::Object(Some(g1)));
        let foo = r.object("Core.Foo");
        let f = r.vm.find_function("Core.Foo.MakeHolds").unwrap();
        let before = r.marks();
        let err = r.vm.call(f, Some(foo), vec![Value::Object(Some(template))]).unwrap_err();
        match err {
            VmError::Script { message, .. } => assert!(message.contains("Outer chain"), "{message}"),
            other => panic!("expected VmError::Script for cyclic Outer chain, got {other:?}"),
        }
        assert_eq!(r.marks(), before, "cyclic Outer chain refusal must be write-free");
    }
}

/// Regression (#951 cross-lane audit): when an owned subobject's `Outer` is itself an owned
/// `CLASS_HasComponents` subobject that references the child back, instancing must deduplicate the child
/// to a single instance; and when an owned subobject's `Outer` is an owned distribution missing its CDO,
/// preflight must refuse write-free instead of failing after partial writes.
#[test]
fn parent_outer_backreference_dedups_and_distribution_outer_preflights_write_free() {
    // 1. Parent outer with CLASS_HasComponents referencing child back -> single deduplicated child.
    {
        let mut r = run(ParityMode::Off);
        r.built("Core.Gadget");
        let (template, child) = r.holds_template();
        let holds = r.class("Core.Holds");
        let parent_holds = r.vm.instantiate(holds, "ParentHolds").unwrap();
        r.vm.space.heap.get_mut(parent_holds).unwrap().outer = Some(template);
        r.vm.space.heap.get_mut(child).unwrap().outer = Some(parent_holds);
        r.set(parent_holds, "Part", Value::Object(Some(child)));
        r.set(template, "Part", Value::Object(Some(child)));

        let foo = r.object("Core.Foo");
        let objs_before = r.vm.space.heap.handles().len();
        let made = r.make_on(foo, "MakeHolds", template);
        // Exactly 3 new objects: `made`, `inst_parent`, and ONE deduplicated `inst_child`.
        assert_eq!(r.vm.space.heap.handles().len(), objs_before + 3);
        let inst_child = object_of(&r.get(made, "Part"));
        assert_ne!(inst_child, child);
        let inst_parent = r.vm.space.heap.get(inst_child).unwrap().outer.expect("inst_child outer");
        assert_ne!(inst_parent, parent_holds);
        assert_eq!(r.vm.space.heap.get(inst_parent).unwrap().outer, Some(made));
        assert_eq!(
            r.get(inst_parent, "Part"),
            Value::Object(Some(inst_child)),
            "parent's reference to child must share the single deduplicated instance"
        );
    }

    // 2. Non-distribution subobject whose Outer is an owned DistributionFloat missing its CDO -> write-free NotPorted.
    {
        let mut r = run(ParityMode::Off);
        r.built("Core.Gadget");
        let (template, child) = r.holds_template();
        let dist_class = r.class("Core.DistributionFloat");
        let dist_outer = r.vm.instantiate(dist_class, "DistOuter").unwrap();
        r.vm.space.heap.get_mut(dist_outer).unwrap().outer = Some(template);
        r.vm.space.heap.get_mut(child).unwrap().outer = Some(dist_outer);
        r.set(template, "Part", Value::Object(Some(child)));

        let foo = r.object("Core.Foo");
        let f = r.vm.find_function("Core.Foo.MakeHolds").unwrap();
        let before = r.marks();
        let n = not_yet(r.vm.call(f, Some(foo), vec![Value::Object(Some(template))]));
        assert_eq!(n.missing, Missing::NotPorted);
        assert_eq!(n.what, NEW_DEFAULT_NOT_BUILT, "distribution-outer CDO check must be write-free");
        assert_eq!(r.marks(), before, "must not allocate or write before refusing");
    }
}

/// Regression (#951 skip-guard hardening): direct, cooked-archetype-inherited, and runtime-archetype-inherited
/// decode-skipped properties on a `new` template refuse write-free with `Missing::NotRead`, and an owned component
/// whose class layout is undefined refuses write-free with `NotPorted(NEW_CLASSIFY_NOT_LOADED)`.
#[test]
fn skipped_template_properties_propagate_taint_and_undefined_subobject_class_refuses_write_free() {
    // 1. Direct cooked decode skip on `Count`: per #927 (`inherit_skipped_taints_from_template`), `new` copies the
    //    template and propagates the per-slot skipped taint onto the constructed object.
    {
        let mut r = run(ParityMode::Off);
        r.built("Core.Plain");
        let skipped = r
            .vm
            .defs
            .find(&mut r.vm.space, &ObjectPath::parse("Core.SkippedPlain").unwrap())
            .unwrap()
            .unwrap();
        let foo = r.object("Core.Foo");
        let f = r.vm.find_function("Core.Foo.MakePlain").unwrap();
        let made = match r.vm.call(f, Some(foo), vec![Value::Object(Some(skipped))]).unwrap().ret {
            Value::Object(Some(o)) => o,
            other => panic!("expected constructed Plain object, got {other:?}"),
        };
        let plain_cls = r.vm.space.heap.get(made).unwrap().class;
        let p_count = r.vm.space.prop(plain_cls, "Count").unwrap();
        assert!(
            r.vm.defs.is_skipped_or_inherited(&r.vm.space, made, p_count),
            "direct decode-skip taint on Count must propagate to constructed copy"
        );
    }

    // 2. Cooked archetype-inherited decode skip on `Count` propagates to constructed copy.
    {
        let mut r = run(ParityMode::Off);
        r.built("Core.Plain");
        let inh = r
            .vm
            .defs
            .find(&mut r.vm.space, &ObjectPath::parse("Core.InheritedSkippedPlain").unwrap())
            .unwrap()
            .unwrap();
        let foo = r.object("Core.Foo");
        let f = r.vm.find_function("Core.Foo.MakePlain").unwrap();
        let made = match r.vm.call(f, Some(foo), vec![Value::Object(Some(inh))]).unwrap().ret {
            Value::Object(Some(o)) => o,
            other => panic!("expected constructed Plain object, got {other:?}"),
        };
        let plain_cls = r.vm.space.heap.get(made).unwrap().class;
        let p_count = r.vm.space.prop(plain_cls, "Count").unwrap();
        assert!(
            r.vm.defs.is_skipped_or_inherited(&r.vm.space, made, p_count),
            "archetype-inherited decode-skip taint on Count must propagate to constructed copy"
        );
    }

    // 3. Derived export with clean whole-slot override on `Count` clears ancestor taint and constructs cleanly.
    {
        let mut r = run(ParityMode::Off);
        r.built("Core.Plain");
        let clean = r
            .vm
            .defs
            .find(&mut r.vm.space, &ObjectPath::parse("Core.CleanOverridePlain").unwrap())
            .unwrap()
            .unwrap();
        let foo = r.object("Core.Foo");
        let f = r.vm.find_function("Core.Foo.MakePlain").unwrap();
        let made = match r.vm.call(f, Some(foo), vec![Value::Object(Some(clean))]).unwrap().ret {
            Value::Object(Some(o)) => o,
            other => panic!("expected constructed Plain object, got {other:?}"),
        };
        let plain_cls = r.vm.space.heap.get(made).unwrap().class;
        let p_count = r.vm.space.prop(plain_cls, "Count").unwrap();
        assert!(
            !r.vm.defs.is_skipped_or_inherited(&r.vm.space, made, p_count),
            "clean override on Count must leave constructed copy untainted"
        );
        let count_slot = r.slot(made, "Count");
        assert_eq!(r.vm.space.heap.get(made).unwrap().slots[count_slot], Value::Int(42));
    }

    // 4. Owned component whose runtime class is an undefined stub refuses write-free (`NEW_CLASSIFY_NOT_LOADED`).
    {
        let mut r = run(ParityMode::Off);
        let (template, owned_g) = r.holds_template();
        let undef_cls = r.vm.space.classes.declare("Core.UndefinedSubComp").unwrap();
        r.vm.space.heap.get_mut(owned_g).unwrap().class = undef_cls;
        r.vm.space.heap.get_mut(owned_g).unwrap().outer = Some(template);
        let part_slot = r.slot(template, "Part");
        r.vm.space.heap.get_mut(template).unwrap().slots[part_slot] = Value::Object(Some(owned_g));
        let foo = r.object("Core.Foo");
        let f = r.vm.find_function("Core.Foo.MakeHolds").unwrap();
        let before = r.marks();
        let n = not_yet(r.vm.call(f, Some(foo), vec![Value::Object(Some(template))]));
        assert_eq!(n.missing, Missing::NotPorted);
        assert_eq!(n.what, NEW_CLASSIFY_NOT_LOADED);
        assert_eq!(r.marks(), before, "undefined subobject class refusal must be write-free");
    }
}
