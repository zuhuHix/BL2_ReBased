//! Tests of the class route's two natives (`NATIVE_PLAYER_CLASS.md` sections 2 and 3; closed by
//! `NATIVE_CLASS_ROUTE_GAPS.md`, decision `2026-12-05-67`) on an invented `GearboxFramework` package (AGENTS.md rule
//! 9: invented classes, objects and values), in both parity modes. AI-assisted (Claude Code, Antigravity).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
use ow_vm::api::{NativePack, Vm};
use ow_vm::error::VmError;

use super::*;
use crate::world::pawn_data;

const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
const NATIVE: u32 = 0x400 | 0x20000;
const STATIC: u32 = 0x2000;
static NEXT: AtomicU32 = AtomicU32::new(0);

/// The fields the toy context's `RunStreamingDataEvent` writes, in its parameters' order.
const GOT: [&str; 5] = ["GotName", "GotPayload", "GotFound", "GotInt", "GotFloat"];

fn package() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ObjectProperty",
        "ClassProperty",
        "StrProperty",
        "NameProperty",
        "IntProperty",
        "FloatProperty",
    ]);
    let object = t.class("Object", 0);
    let native = |t: &mut ScriptToy, owner: i32, name: &str, params: &[Param], result, flags| {
        t.function(
            owner,
            name,
            params,
            result,
            &[],
            &FunctionSpec::new(flags, name),
            |_| None,
        );
    };
    let definition = t.class("GBXDefinition", object);
    let get = t.function(
        definition,
        "GetDefinition",
        &[
            Param {
                type_ref: object,
                ..Param::new("Class", "DefinitionClass")
            },
            Param::new("Str", "DefinitionName"),
        ],
        Some(("Object", object)),
        &[],
        &FunctionSpec::new(NATIVE | STATIC, "GetDefinition"),
        |_| None,
    );
    // A ClassProperty names its class and its meta class: the toy helper writes one word, so the parameter's payload
    // is written in full here (the shape ow-vm's tests use).
    let tail = ow_package::testkit::ints(&[t.import("Class"), object]);
    let none = t.none;
    t.p.set_payload(
        get.get("DefinitionClass"),
        ow_package::testkit::reflect::property_payload(&none, 1, 0x80, &tail),
    );
    let class_definition = t.class("PlayerClassDefinition", definition);
    let thing = t.class("Thing", object);
    let manager = t.class("WillowPlayerPawnDataManager", object);
    let obj = |name: &str| Param {
        type_ref: object,
        ..Param::new("Object", name)
    };
    native(
        &mut t,
        manager,
        "LoadPlayerPawnDataAsync",
        &[
            Param::new("Str", "PawnDataPath"),
            obj("PlayerContext"),
            obj("Payload"),
            obj("Instigator"),
            Param::new("Int", "IntParam"),
            Param::new("Float", "FloatParam"),
            Param::new("Name", "CallbackCustomEventName"),
        ],
        None,
        NATIVE,
    );
    let report = |t: &mut ScriptToy, owner: i32, fields: Option<[i32; 5]>| {
        let params = [
            Param::new("Name", "EventName"),
            obj("EventInstigator"),
            obj("OtherEventParticipant"),
            Param::new("Int", "IntParam"),
            Param::new("Float", "FloatParam"),
        ];
        t.function(
            owner,
            "RunStreamingDataEvent",
            &params,
            None,
            &[],
            &FunctionSpec::new(SCRIPT, "RunStreamingDataEvent"),
            |ids| {
                let mut a = Asm::new();
                if let Some(fields) = fields {
                    let names = [
                        "EventName",
                        "EventInstigator",
                        "OtherEventParticipant",
                        "IntParam",
                        "FloatParam",
                    ];
                    for (field, param) in fields.into_iter().zip(names) {
                        a.stmt().raw(&[0x0F]).instance(field).local(ids.get(param));
                    }
                }
                a.stmt().return_nothing();
                a.end();
                Some(a)
            },
        );
    };
    // The interface, named and shaped as the installed one (one function); the structural rule finds implementers.
    let iface = t.class("IStreamingDataEvent", object);
    report(&mut t, iface, None);
    let context = t.class("ToyController", object);
    let kinds = ["Name", "Object", "Object", "Int", "Float"];
    let mut fields = [0i32; 5];
    for (i, (name, kind)) in GOT.iter().zip(kinds).enumerate() {
        fields[i] = t.prop(
            kind,
            context,
            name,
            0,
            if kind == "Object" { object } else { 0 },
        );
    }
    report(&mut t, context, Some(fields));
    t.class("ToyBystander", object);
    // A class with a mismatched RunStreamingDataEvent signature (int instead of name as param 0).
    let bad_sig = t.class("ToyBadSigController", object);
    t.function(
        bad_sig,
        "RunStreamingDataEvent",
        &[
            Param::new("Int", "WrongFirst"),
            obj("EventInstigator"),
            obj("OtherEventParticipant"),
            Param::new("Int", "IntParam"),
            Param::new("Float", "FloatParam"),
        ],
        None,
        &[],
        &FunctionSpec::new(SCRIPT, "RunStreamingDataEvent"),
        |_| {
            let mut a = Asm::new();
            a.stmt().return_nothing();
            a.end();
            Some(a)
        },
    );
    // A delegating pawn class whose QueryInterface delegates to its Controller.
    let pawn_cls = t.class("ToyDelegatingPawn", object);
    t.prop("Object", pawn_cls, "Controller", 0, object);
    // Invented data exports: a class definition and a pawn archetype.
    for (class, name) in [
        (class_definition, "ToyClassDef"),
        (thing, "ToyPawn"),
        (thing, "ToyOther"),
    ] {
        let mut payload = 0i32.to_le_bytes().to_vec();
        payload.extend_from_slice(&t.none);
        t.p.add_export(class, name, payload);
    }
    // Review of #431: a class this file exports under an outer group, and a definition of it.
    let core = t.p.add_import("Core", "Package", 0, "Core");
    let package_class = t.p.add_import("Core", "Class", core, "Package");
    let mut payload = 0i32.to_le_bytes().to_vec();
    payload.extend_from_slice(&t.none);
    let group = t.p.add_export(package_class, "ToyGroup", payload.clone());
    let nested = t.class("NestedDefinition", definition);
    t.p.set_outer(nested, group);
    t.p.add_export(nested, "ToyNested", payload);
    t.p.build()
}

/// A second file holding a cooked copy of `GearboxFramework.ToyClassDef` (inside a `GearboxFramework` package export)
/// of another class. The store scans it after `GearboxFramework.upk`, so the policy picks the original.
fn copy_package() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty"]);
    let object = t.class("Object", 0);
    let other = t.class("OtherDefinition", object);
    let core = t.p.add_import("Core", "Package", 0, "Core");
    let package_class = t.p.add_import("Core", "Class", core, "Package");
    let mut payload = 0i32.to_le_bytes().to_vec();
    payload.extend_from_slice(&t.none);
    let group = t.p.add_export(package_class, "GearboxFramework", payload.clone());
    let copy = t.p.add_export(other, "ToyClassDef", payload);
    t.p.set_outer(copy, group);
    t.p.build()
}

struct Fx {
    vm: Vm,
    dir: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fx(mode: ParityMode) -> Fx {
    fx_with(mode, false)
}

/// [`fx`], with the cooked copy file too when `copy` is set.
fn fx_with(mode: ParityMode, copy: bool) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-world-class-route-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let bytes = package();
    let copied = copy_package();
    let mut files: Vec<(&str, &[u8])> = vec![("GearboxFramework.upk", &bytes)];
    if copy {
        files.push(("ZzCopy.upk", &copied));
    }
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        mode,
    );
    vm.audit_native_shadows();
    pawn_data::Pack.register(&mut vm).unwrap();
    assert!(
        vm.native_shadows().is_empty(),
        "pawn_data::Pack::register must incur zero native shadows: {:?}",
        vm.native_shadows()
    );
    Fx { vm, dir }
}

impl Fx {
    fn class(&mut self, name: &str) -> ClassId {
        self.vm
            .find_class(&format!("GearboxFramework.{name}"))
            .unwrap()
    }

    fn make(&mut self, name: &str) -> ObjRef {
        let c = self.class(name);
        ow_vm::interp::instantiate_from_defaults(&mut self.vm, c).unwrap()
    }

    fn load(&mut self, path: &str) -> ObjRef {
        let p = ObjectPath::parse(path).unwrap();
        self.vm.defs.find(&mut self.vm.space, &p).unwrap().unwrap()
    }

    fn get_definition(&mut self, class: Option<ClassId>, name: &str) -> Result<Value, VmError> {
        let f = self
            .vm
            .find_function("GearboxFramework.GBXDefinition.GetDefinition")?;
        Ok(self
            .vm
            .call(f, None, vec![Value::Class(class), Value::Str(name.into())])?
            .ret)
    }

    fn load_async(
        &mut self,
        manager: ObjRef,
        path: &str,
        context: Option<ObjRef>,
        payload: Option<ObjRef>,
    ) -> Result<Value, VmError> {
        let f = self.vm.find_function(
            "GearboxFramework.WillowPlayerPawnDataManager.LoadPlayerPawnDataAsync",
        )?;
        let event = Value::Name(self.vm.space.names.intern("SwitchPlayerClass"));
        let args = vec![
            Value::Str(path.into()),
            Value::Object(context),
            Value::Object(payload),
            Value::Object(None),
            Value::Int(7),
            Value::Float(0.5),
            event,
        ];
        Ok(self.vm.call(f, Some(manager), args)?.ret)
    }

    fn got(&self, o: ObjRef) -> Vec<Value> {
        let class = self.vm.space.heap.get(o).unwrap().class;
        GOT.iter()
            .map(|n| {
                let p = self.vm.space.prop(class, n).unwrap();
                self.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
            })
            .collect()
    }
}

fn not_ported(r: &Result<Value, VmError>) -> bool {
    matches!(r, Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted)
}

#[test]
fn get_definition_supports_exact_and_subclass_isa_in_memory_and_from_store() {
    let mut x = fx(ParityMode::Off);
    let class = x.class("PlayerClassDefinition");
    let base = x.class("GBXDefinition");
    let thing = x.class("Thing");
    assert_eq!(
        x.get_definition(None, "GearboxFramework.ToyClassDef").unwrap(),
        Value::Object(None),
        "no class"
    );
    assert_eq!(
        x.get_definition(Some(class), "").unwrap(),
        Value::Object(None),
        "an empty name"
    );
    // Cold load via superclass IsA(GBXDefinition): loads PlayerClassDefinition subclass and returns it.
    let loaded = x
        .get_definition(Some(base), "GearboxFramework.ToyClassDef")
        .unwrap();
    let Value::Object(Some(o)) = loaded else {
        panic!("expected subclass load, got {loaded:?}")
    };
    assert!(!x.vm.defs.is_unloaded(&x.vm.space, o), "loaded");
    // Exact class and superclass both match in memory, case-insensitively, including Class'...' wrapper.
    assert_eq!(
        x.get_definition(Some(class), "gearboxframework.TOYCLASSDEF").unwrap(),
        Value::Object(Some(o)),
        "exact class in memory, any case"
    );
    assert_eq!(
        x.get_definition(Some(base), "PlayerClassDefinition'GearboxFramework.ToyClassDef'").unwrap(),
        Value::Object(Some(o)),
        "Class'...' wrapper in memory"
    );
    // Unrelated class in memory at that path is skipped and returns None (never refuses).
    assert_eq!(
        x.get_definition(Some(thing), "GearboxFramework.ToyClassDef").unwrap(),
        Value::Object(None),
        "unrelated class returns None"
    );
    // Missing dotted path and unparseable dotted path return None (Step 3 retry misses in indexed DefStore).
    assert_eq!(
        x.get_definition(Some(class), "GearboxFramework.Missing").unwrap(),
        Value::Object(None),
        "missing dotted path"
    );
    assert_eq!(
        x.get_definition(Some(class), "GearboxFramework..Bad").unwrap(),
        Value::Object(None),
        "unparseable dotted path"
    );
}

#[test]
fn get_definition_bare_name_matches_live_isa_newest_first_and_never_loads_disk() {
    let mut x = fx(ParityMode::Off);
    let base = x.class("GBXDefinition");
    let class = x.class("PlayerClassDefinition");
    let thing = x.class("Thing");

    // Cold export on disk: bare name cannot load from disk -> None, and nothing loaded.
    assert_eq!(
        x.get_definition(Some(class), "ToyClassDef").unwrap(),
        Value::Object(None)
    );
    assert_eq!(x.vm.space.live(class).count(), 0, "bare name must not load from disk");

    // Load ToyClassDef into memory: bare name finds it via both exact class and superclass GBXDefinition.
    let disk_obj = x.load("GearboxFramework.ToyClassDef");
    assert_eq!(
        x.get_definition(Some(class), "toyclassdef").unwrap(),
        Value::Object(Some(disk_obj))
    );
    assert_eq!(
        x.get_definition(Some(base), "ToyClassDef").unwrap(),
        Value::Object(Some(disk_obj))
    );

    // Allocate an unrelated Thing with the same bare name: skipped for GBXDefinition / PlayerClassDefinition.
    let unrelated = x
        .vm
        .space
        .alloc(thing, "ToyClassDef", None, Origin::Runtime)
        .unwrap();
    assert_eq!(
        x.get_definition(Some(base), "ToyClassDef").unwrap(),
        Value::Object(Some(disk_obj)),
        "unrelated newer class skipped"
    );
    assert_eq!(
        x.get_definition(Some(thing), "ToyClassDef").unwrap(),
        Value::Object(Some(unrelated))
    );

    // Allocate a newer live PlayerClassDefinition with the same bare name: newest allocated wins.
    let newer = x
        .vm
        .space
        .alloc(class, "ToyClassDef", None, Origin::Runtime)
        .unwrap();
    assert_eq!(
        x.get_definition(Some(base), "ToyClassDef").unwrap(),
        Value::Object(Some(newer)),
        "newest live IsA match wins"
    );
}

#[test]
fn get_definition_skips_top_level_and_refuses_unnameable_non_top_level_as_not_ported() {
    let mut x = fx(ParityMode::Off);
    let class = x.class("PlayerClassDefinition");
    // Top-level runtime object (Outer == None) sharing the leaf name does NOT block dotted lookup or refuse.
    let top = x
        .vm
        .space
        .alloc(class, "ToyClassDef", None, Origin::Runtime)
        .unwrap();
    let loaded = x
        .get_definition(Some(class), "GearboxFramework.ToyClassDef")
        .unwrap();
    let Value::Object(Some(disk_obj)) = loaded else {
        panic!("expected disk object despite top-level leaf match, got {loaded:?}")
    };
    assert_ne!(disk_obj, top);

    // Non-top-level runtime object (Outer == Some(top), where top has Outer == None) has an unnameable path ->
    // NotPorted (not NotRead), and loads nothing from disk for a cold target.
    let mut x2 = fx(ParityMode::Off);
    let class2 = x2.class("PlayerClassDefinition");
    let parent = x2
        .vm
        .space
        .alloc(class2, "UnnamedParent", None, Origin::Runtime)
        .unwrap();
    x2.vm
        .space
        .alloc(class2, "ToyClassDef", Some(parent), Origin::Runtime)
        .unwrap();
    let r = x2.get_definition(Some(class2), "GearboxFramework.ToyClassDef");
    assert!(not_ported(&r), "unnameable non-top-level must be NotPorted, got {r:?}");
    assert_eq!(
        x2.vm.space.live(class2).count(),
        2,
        "store loaded nothing: only the two runtime objects are live"
    );
}

#[test]
fn get_definition_wrong_class_and_synthetic_class_load_nothing() {
    let mut x = fx(ParityMode::Off);
    let thing = x.class("Thing");
    // Cold export of PlayerClassDefinition asked as unrelated Thing: returns None without loading.
    assert_eq!(
        x.get_definition(Some(thing), "GearboxFramework.ToyClassDef").unwrap(),
        Value::Object(None)
    );
    let class = x.class("PlayerClassDefinition");
    assert_eq!(x.vm.space.live(class).count(), 0, "unrelated export must not be loaded");

    // Synthetic class with no CodeIndex package export: returns None on mismatch without loading.
    let obj_cls = x.class("Object");
    let synth = x
        .vm
        .space
        .classes
        .define("Toy.SyntheticOnlyDef", Some(obj_cls), vec![])
        .unwrap();
    assert_eq!(
        x.get_definition(Some(synth), "GearboxFramework.ToyClassDef").unwrap(),
        Value::Object(None)
    );
    assert_eq!(x.vm.space.live(class).count(), 0, "synthetic class mismatch must not load");
}

#[test]
fn load_async_reports_at_once_for_an_object_in_memory_and_via_query_interface() {
    let mut x = fx(ParityMode::Off);
    let manager = x.make("WillowPlayerPawnDataManager");
    let context = x.make("ToyController");
    let payload = x.load("GearboxFramework.ToyClassDef");
    let pawn = x.load("GearboxFramework.ToyPawn");
    assert_eq!(
        x.load_async(manager, "GearboxFramework.ToyPawn", Some(context), Some(payload)).unwrap(),
        Value::None
    );
    let event = Value::Name(x.vm.space.names.intern("SwitchPlayerClass"));
    assert_eq!(
        x.got(context),
        vec![
            event.clone(),
            Value::Object(Some(payload)),
            Value::Object(Some(pawn)),
            Value::Int(7),
            Value::Float(0.5)
        ],
        "direct implementer: name, payload, found, int, float"
    );

    // Delegating PlayerContext via QueryInterface (Pawn delegating IStreamingDataEvent to its Controller).
    let delegating_cls = x.class("ToyDelegatingPawn");
    let delegating_pawn = x.make("ToyDelegatingPawn");
    let ctrl2 = x.make("ToyController");
    let ctrl_prop = x.vm.space.prop(delegating_cls, "Controller").unwrap();
    x.vm.space
        .write(delegating_pawn, PropAddr::scalar(ctrl_prop), Value::Object(Some(ctrl2)))
        .unwrap();
    x.vm.register_interface_rule(
        delegating_cls,
        Rc::new(move |vm, this, iface| {
            let c_prop = vm.space.prop(delegating_cls, "Controller").unwrap();
            if let Value::Object(Some(ctrl)) = *vm.space.read(this, PropAddr::scalar(c_prop))? {
                return vm.query_interface(ctrl, iface);
            }
            Ok(None)
        }),
    )
    .unwrap();
    assert_eq!(
        x.load_async(manager, "GearboxFramework.ToyPawn", Some(delegating_pawn), Some(payload)).unwrap(),
        Value::None
    );
    assert_eq!(
        x.got(ctrl2),
        vec![
            event,
            Value::Object(Some(payload)),
            Value::Object(Some(pawn)),
            Value::Int(7),
            Value::Float(0.5)
        ],
        "QueryInterface-delegated controller received RunStreamingDataEvent"
    );
}

#[test]
fn load_async_bare_paths_async_misses_and_declining_context() {
    let mut x = fx(ParityMode::Off);
    let manager = x.make("WillowPlayerPawnDataManager");
    let context = x.make("ToyController");
    let empty = x.got(context);

    // Bare path with a loaded PACKAGED object of that name: packaged object has non-null Outer, so bare path
    // does NOT match and is an exact no-op.
    x.load("GearboxFramework.ToyPawn");
    assert_eq!(
        x.load_async(manager, "ToyPawn", Some(context), None).unwrap(),
        Value::None
    );
    assert_eq!(x.got(context), empty, "bare path must not match packaged export");

    // Bare path with a live TOP-LEVEL (Outer == None) runtime object: matches and delivers synchronous callback.
    let thing = x.class("Thing");
    let top_obj = x
        .vm
        .space
        .alloc(thing, "TopLevelBareObj", None, Origin::Runtime)
        .unwrap();
    assert_eq!(
        x.load_async(manager, "toplevelbareobj", Some(context), None).unwrap(),
        Value::None
    );
    let event = Value::Name(x.vm.space.names.intern("SwitchPlayerClass"));
    assert_eq!(
        x.got(context),
        vec![
            event,
            Value::Object(None),
            Value::Object(Some(top_obj)),
            Value::Int(7),
            Value::Float(0.5)
        ],
        "top-level Outer==None bare match delivers callback"
    );

    // Dotted path held by package (unloaded) or missing: NotPorted (async package streaming not ported).
    let ctx2 = x.make("ToyController");
    let empty2 = x.got(ctx2);
    assert!(not_ported(&x.load_async(
        manager,
        "GearboxFramework.ToyOther",
        Some(ctx2),
        None
    )));
    assert!(not_ported(&x.load_async(
        manager,
        "GearboxFramework.Missing",
        Some(ctx2),
        None
    )));
    assert_eq!(x.got(ctx2), empty2, "no report on NotPorted miss");

    // In memory, context whose QueryInterface(IStreamingDataEvent) returns None: clean no-op (no NotRead).
    let bystander = x.make("ToyBystander");
    assert_eq!(
        x.load_async(manager, "GearboxFramework.ToyPawn", Some(bystander), None).unwrap(),
        Value::None
    );

    // In memory, no context: clean no-op.
    assert_eq!(
        x.load_async(manager, "GearboxFramework.ToyPawn", None, None).unwrap(),
        Value::None
    );
}

#[test]
fn load_async_bad_callback_signature_and_bad_args_are_script_errors() {
    let mut x = fx(ParityMode::Off);
    let manager = x.make("WillowPlayerPawnDataManager");
    x.load("GearboxFramework.ToyPawn");

    // Mismatched RunStreamingDataEvent parameter kinds -> VmError::Script (zero calls).
    let bad_ctx = x.make("ToyBadSigController");
    let r = x.load_async(manager, "GearboxFramework.ToyPawn", Some(bad_ctx), None);
    assert!(
        matches!(&r, Err(VmError::Script { message, .. }) if message.contains("RunStreamingDataEvent")),
        "bad callback signature must be VmError::Script, got {r:?}"
    );

    // Wrong argument kinds for PlayerContext (arg 1) and Instigator (arg 3).
    let f = x
        .vm
        .find_function("GearboxFramework.WillowPlayerPawnDataManager.LoadPlayerPawnDataAsync")
        .unwrap();
    let event = Value::Name(x.vm.space.names.intern("SwitchPlayerClass"));
    for (bad_idx, args, needle) in [
        (
            1,
            vec![
                Value::Str("GearboxFramework.ToyPawn".into()),
                Value::Int(3),
                Value::Object(None),
                Value::Object(None),
                Value::Int(0),
                Value::Float(0.0),
                event.clone(),
            ],
            "expected an object",
        ),
        (
            3,
            vec![
                Value::Str("GearboxFramework.ToyPawn".into()),
                Value::Object(None),
                Value::Object(None),
                Value::Int(3),
                Value::Int(0),
                Value::Float(0.0),
                event,
            ],
            "argument 3",
        ),
    ] {
        let r = x.vm.call(f, Some(manager), args).map(|d| d.ret);
        assert!(
            matches!(&r, Err(VmError::Script { message, .. }) if message.contains(needle)),
            "arg {bad_idx}: {r:?}"
        );
    }

    // Slotless stand-in target implementing IStreamingDataEvent -> NotPorted before calling script.
    let ctrl_cls = x.class("ToyController");
    let stand_in = x
        .vm
        .space
        .alloc_stand_in(ctrl_cls, "LazyCtrl", Origin::Resource { package: 0, index: 1 })
        .unwrap();
    let r = x.load_async(manager, "GearboxFramework.ToyPawn", Some(stand_in), None);
    assert!(not_ported(&r), "slotless target must refuse NotPorted, got {r:?}");
}

#[test]
fn reference_leaves_both_unbound() {
    let x = fx(ParityMode::Reference);
    assert!(!x.vm.has_native(GET_DEFINITION));
    assert!(!x.vm.has_native(LOAD_ASYNC));
}

/// Review of #431, item 1: a duplicate holder of another class that the identity policy does not pick does not refuse
/// the lookup; the store loads the holder it picks, of the requested class.
#[test]
fn a_duplicate_holder_the_policy_does_not_pick_does_not_refuse() {
    let mut x = fx_with(ParityMode::Off, true);
    let class = x.class("PlayerClassDefinition");
    let found = x
        .get_definition(Some(class), "GearboxFramework.ToyClassDef")
        .unwrap();
    let Value::Object(Some(o)) = found else {
        panic!("{found:?}")
    };
    assert_eq!(x.vm.space.heap.get(o).unwrap().class, class);
}

/// The nested class's path as reflection names it (its outer group included); the holder records name it
/// `ToyGroup.NestedDefinition`, which a comparison of path text would not match.
const NESTED: &str = "GearboxFramework.ToyGroup.NestedDefinition";

/// Review of #431, item 2 + IsA closure: a class exported under an outer group is compared as a class (both exact
/// match and superclass `GBXDefinition` `IsA` match succeed).
#[test]
fn a_class_under_an_outer_compares_as_the_class_and_supports_isa() {
    let mut x = fx(ParityMode::Off);
    let nested = x.vm.find_class(NESTED).expect("the nested class");
    let found = x
        .get_definition(Some(nested), "GearboxFramework.ToyNested")
        .unwrap();
    let Value::Object(Some(o)) = found else {
        panic!("{found:?}")
    };
    assert_eq!(x.vm.space.heap.get(o).unwrap().class, nested);

    // Cold load asked via superclass GBXDefinition succeeds via CodeIndex::is_child_of.
    let mut x = fx(ParityMode::Off);
    let base = x.class("GBXDefinition");
    let nested = x.vm.find_class(NESTED).expect("the nested class");
    let found = x
        .get_definition(Some(base), "GearboxFramework.ToyNested")
        .unwrap();
    let Value::Object(Some(o)) = found else {
        panic!("expected superclass load of nested definition, got {found:?}")
    };
    assert_eq!(x.vm.space.heap.get(o).unwrap().class, nested);
}

/// COLD-CLASS-AUDIT: a cold context whose class does not implement `IStreamingDataEvent` returns `Ok(Value::None)`
/// cleanly with zero class code loads, zero heap writes, zero RNG draws, and zero store load transitions.
#[test]
fn load_async_with_a_cold_context_loads_no_code() {
    let mut x = fx(ParityMode::Off);
    let manager = x.make("WillowPlayerPawnDataManager");
    x.load("GearboxFramework.ToyPawn");
    let vm = &mut x.vm;
    let (code, store) = vm.defs.code_mut();
    let key = code.find_class(store, "GearboxFramework.ToyBystander").unwrap();
    let c = code
        .define_layout(store, &mut vm.space.names, &mut vm.space.classes, key)
        .unwrap();
    assert!(!vm.class_code_loaded(c), "starts cold");
    let bystander = vm.space.alloc(c, "Cold", None, Origin::Runtime).unwrap();
    let marks = |vm: &ow_vm::api::Vm| {
        (
            vm.class_code_loads(),
            vm.space.heap.committed_writes(),
            vm.rng.draws(),
            vm.defs.load_transitions(),
        )
    };
    let before = marks(&x.vm);
    let r = x.load_async(manager, "GearboxFramework.ToyPawn", Some(bystander), None);
    assert_eq!(r.unwrap(), Value::None);
    assert_eq!(marks(&x.vm), before, "no code load, write, draw or store load");
}

#[test]
fn load_async_non_scalar_callback_param_is_script_error() {
    let mut x = fx(ParityMode::Off);
    let manager = x.make("WillowPlayerPawnDataManager");
    x.load("GearboxFramework.ToyPawn");
    let obj_cls = x.class("Object");
    let bad_cls = x
        .vm
        .space
        .classes
        .define("Toy.ArrayDimCallback", Some(obj_cls), vec![])
        .unwrap();
    x.vm.register_interface_rule(
        bad_cls,
        Rc::new(|_vm, this, _iface| Ok(Some(this))),
    )
    .unwrap();
    let mk_p = |vm: &mut Vm, n: &str, k: PropKind, dim: i32| {
        let mut d = PropertyDecl::new(vm.space.names.intern(n), k).with_flags(PropertyDecl::PARAM);
        d.array_dim = dim;
        d
    };
    let params = vec![
        mk_p(&mut x.vm, "EventName", PropKind::Name, 2),
        mk_p(&mut x.vm, "EventInstigator", PropKind::Object { class: obj_cls }, 1),
        mk_p(&mut x.vm, "OtherEventParticipant", PropKind::Object { class: obj_cls }, 1),
        mk_p(&mut x.vm, "IntParam", PropKind::Int, 1),
        mk_p(&mut x.vm, "FloatParam", PropKind::Float, 1),
    ];
    let decl = ow_vm::api::FunctionDecl::native(
        ObjectPath::parse("Toy.ArrayDimCallback.RunStreamingDataEvent").unwrap(),
        "ArrayDimCallback.RunStreamingDataEvent",
    )
    .with_owner(bad_cls)
    .with_params(params);
    let f = x.vm.declare_function(decl).unwrap();
    x.vm.declare_method(bad_cls, "RunStreamingDataEvent", None, f)
        .unwrap();
    let bad_obj = x
        .vm
        .space
        .alloc(bad_cls, "BadArrDim", None, Origin::Runtime)
        .unwrap();
    let r = x.load_async(manager, "GearboxFramework.ToyPawn", Some(bad_obj), None);
    assert!(
        matches!(&r, Err(VmError::Script { message, .. }) if message.contains("RunStreamingDataEvent")),
        "array_dim != 1 callback param must be VmError::Script, got {r:?}"
    );
}

/// Fleet hardening: a trailing `RunStreamingDataEvent` parameter (`&params[5..]`) whose struct layout is only
/// forward-declared (undefined) returns `VmError::Script` write-free instead of panicking inside `zero_value`.
#[test]
fn run_streaming_data_event_rejects_undefined_trailing_struct_param_write_free() {
    let mut x = fx(ParityMode::Off);
    let manager = x.make("WillowPlayerPawnDataManager");
    x.load("GearboxFramework.ToyPawn");
    let obj_cls = x.class("Object");
    let bad_cls = x
        .vm
        .space
        .classes
        .define("Toy.ForwardTrailingCallback", Some(obj_cls), vec![])
        .unwrap();
    x.vm.register_interface_rule(
        bad_cls,
        Rc::new(|_vm, this, _iface| Ok(Some(this))),
    )
    .unwrap();
    let forward_sid = x
        .vm
        .space
        .classes
        .declare_struct("Toy.ForwardTrailingParamStruct")
        .unwrap();
    let mk_p = |vm: &mut Vm, n: &str, k: PropKind| {
        PropertyDecl::new(vm.space.names.intern(n), k).with_flags(PropertyDecl::PARAM)
    };
    let params = vec![
        mk_p(&mut x.vm, "EventName", PropKind::Name),
        mk_p(&mut x.vm, "EventInstigator", PropKind::Object { class: obj_cls }),
        mk_p(&mut x.vm, "OtherEventParticipant", PropKind::Object { class: obj_cls }),
        mk_p(&mut x.vm, "IntParam", PropKind::Int),
        mk_p(&mut x.vm, "FloatParam", PropKind::Float),
        mk_p(&mut x.vm, "ExtraForwardStruct", PropKind::Struct(forward_sid)),
    ];
    let decl = ow_vm::api::FunctionDecl::native(
        ObjectPath::parse("Toy.ForwardTrailingCallback.RunStreamingDataEvent").unwrap(),
        "ForwardTrailingCallback.RunStreamingDataEvent",
    )
    .with_owner(bad_cls)
    .with_params(params);
    let f = x.vm.declare_function(decl).unwrap();
    x.vm.declare_method(bad_cls, "RunStreamingDataEvent", None, f)
        .unwrap();
    x.vm.register_native_for(f, Rc::new(|_| Ok(Value::None)))
        .unwrap();
    let bad_obj = x
        .vm
        .space
        .alloc(bad_cls, "BadTrailing", None, Origin::Runtime)
        .unwrap();
    let before_writes = x.vm.space.heap.committed_writes();
    let r = x.load_async(manager, "GearboxFramework.ToyPawn", Some(bad_obj), None);
    assert!(
        matches!(&r, Err(VmError::Script { message, .. }) if message.contains("not defined")),
        "forward-declared trailing struct param must fail with VmError::Script, got {r:?}"
    );
    assert_eq!(x.vm.space.heap.committed_writes(), before_writes);
}

/// Pre-Sol audit (#939): pending-kill actors (`bDeleteMe == true`) are skipped by in-memory bare-name and top-level
/// lookups (`NATIVE_CLASS_ROUTE_GAPS.md` §1.1), falling back to an older live match or `None`.
#[test]
fn in_memory_lookups_skip_pending_kill_actors() {
    let mut x = fx(ParityMode::Off);
    let obj_cls = x.class("Object");
    let del_prop = PropertyDecl::new(x.vm.space.names.intern("bDeleteMe"), PropKind::Bool);
    let actor_cls = x
        .vm
        .space
        .classes
        .define("Toy.PendingKillActor", Some(obj_cls), vec![del_prop])
        .unwrap();
    let older = x
        .vm
        .space
        .alloc(actor_cls, "SharedActor", None, Origin::Runtime)
        .unwrap();
    let newer = x
        .vm
        .space
        .alloc(actor_cls, "SharedActor", None, Origin::Runtime)
        .unwrap();
    let p_del = x.vm.space.prop(actor_cls, "bDeleteMe").unwrap();
    x.vm.space
        .write(newer, ow_object::ids::PropAddr::scalar(p_del), Value::Bool(true))
        .unwrap();
    // Newer has bDeleteMe == true -> skipped, so GetDefinition returns `older`.
    assert_eq!(
        x.get_definition(Some(actor_cls), "SharedActor").unwrap(),
        Value::Object(Some(older))
    );
    // Mark older pending-kill too -> bare-name lookup returns None, and LoadPlayerPawnDataAsync bare path is a no-op.
    x.vm.space
        .write(older, ow_object::ids::PropAddr::scalar(p_del), Value::Bool(true))
        .unwrap();
    assert_eq!(
        x.get_definition(Some(actor_cls), "SharedActor").unwrap(),
        Value::Object(None)
    );
    let manager = x.make("WillowPlayerPawnDataManager");
    let pc = x.make("ToyController");
    let empty = x.got(pc);
    assert_eq!(
        x.load_async(manager, "SharedActor", Some(pc), None).unwrap(),
        Value::None
    );
    assert_eq!(x.got(pc), empty, "pending-kill top-level actor must not trigger callback");
}

/// Pre-Sol audit (#939): a trailing `RunStreamingDataEvent` parameter (`&params[5..]`) with `array_dim != 1` is
/// rejected with `VmError::Script` write-free instead of passing a scalar zero value.
#[test]
fn run_streaming_data_event_rejects_non_scalar_trailing_param_write_free() {
    let mut x = fx(ParityMode::Off);
    let manager = x.make("WillowPlayerPawnDataManager");
    x.load("GearboxFramework.ToyPawn");
    let obj_cls = x.class("Object");
    let bad_cls = x
        .vm
        .space
        .classes
        .define("Toy.ArrayTrailingCallback", Some(obj_cls), vec![])
        .unwrap();
    x.vm.register_interface_rule(
        bad_cls,
        Rc::new(|_vm, this, _iface| Ok(Some(this))),
    )
    .unwrap();
    let mk_p = |vm: &mut Vm, n: &str, k: PropKind| {
        PropertyDecl::new(vm.space.names.intern(n), k).with_flags(PropertyDecl::PARAM)
    };
    let mut trailing = mk_p(&mut x.vm, "ExtraFixedArray", PropKind::Int);
    trailing.array_dim = 2;
    let params = vec![
        mk_p(&mut x.vm, "EventName", PropKind::Name),
        mk_p(&mut x.vm, "EventInstigator", PropKind::Object { class: obj_cls }),
        mk_p(&mut x.vm, "OtherEventParticipant", PropKind::Object { class: obj_cls }),
        mk_p(&mut x.vm, "IntParam", PropKind::Int),
        mk_p(&mut x.vm, "FloatParam", PropKind::Float),
        trailing,
    ];
    let decl = ow_vm::api::FunctionDecl::native(
        ObjectPath::parse("Toy.ArrayTrailingCallback.RunStreamingDataEvent").unwrap(),
        "ArrayTrailingCallback.RunStreamingDataEvent",
    )
    .with_owner(bad_cls)
    .with_params(params);
    let f = x.vm.declare_function(decl).unwrap();
    x.vm.declare_method(bad_cls, "RunStreamingDataEvent", None, f)
        .unwrap();
    x.vm.register_native_for(f, Rc::new(|_| Ok(Value::None)))
        .unwrap();
    let bad_obj = x
        .vm
        .space
        .alloc(bad_cls, "BadTrailingArray", None, Origin::Runtime)
        .unwrap();
    let before_writes = x.vm.space.heap.committed_writes();
    let r = x.load_async(manager, "GearboxFramework.ToyPawn", Some(bad_obj), None);
    assert!(
        matches!(&r, Err(VmError::Script { message, .. }) if message.contains("array_dim")),
        "non-scalar trailing param must fail with VmError::Script, got {r:?}"
    );
    assert_eq!(x.vm.space.heap.committed_writes(), before_writes);
}

/// Pre-Sol hardening (PR #939): direct and inherited skipped-decode tags (`DefStore::is_skipped_or_inherited`) on
/// `bDeleteMe` refuse write-free with typed `NotRead` in `in_memory_bare` (while a clean child override succeeds).
#[test]
fn pre_sol_hardening_skipped_bdeleteme_refuses_not_read() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::Declarations;

    static SKIP_N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow_class_route_skip_{}_{}",
        std::process::id(),
        SKIP_N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let core_pkg = {
        let mut d = Declarations::new(&[]);
        let obj = d.cls("Object", 0);
        d.default_object(obj, "Object");
        d.build()
    };
    let gbx_pkg = {
        let mut d = Declarations::new(&["Bool"]);
        let core_imp = d.p.add_import("Core", "Package", 0, "Core");
        let obj_imp = d.p.add_import("Core", "Class", core_imp, "Object");
        let def_cls = d.cls("GBXDefinition", obj_imp);
        d.prop("Bool", def_cls, "bDeleteMe", 0);
        d.default_object(def_cls, "GBXDefinition");
        let none = d.none;

        let mut arch_body = 0i32.to_le_bytes().to_vec();
        // Type mismatch (`IntProperty` for declared `BoolProperty`) causes DefStore to skip bDeleteMe.
        arch_body.extend(d.p.tag("bDeleteMe", "IntProperty", &1i32.to_le_bytes()));
        arch_body.extend_from_slice(&none);
        let arch_idx = d.p.add_export(def_cls, "ArchSkippedDef", arch_body);

        let mut inh_body = 0i32.to_le_bytes().to_vec();
        inh_body.extend_from_slice(&none);
        let mut inh = Export::new(def_cls, "ChildInheritedDef", inh_body);
        inh.archetype = arch_idx;
        d.p.add_export_with(inh);

        let mut clean_body = 0i32.to_le_bytes().to_vec();
        clean_body.extend(d.p.bool_tag("bDeleteMe", false));
        clean_body.extend_from_slice(&none);
        let mut clean = Export::new(def_cls, "ChildCleanDef", clean_body);
        clean.archetype = arch_idx;
        d.p.add_export_with(clean);

        d.build()
    };
    std::fs::write(dir.join("Core.upk"), core_pkg).unwrap();
    std::fs::write(dir.join("GearboxFramework.upk"), gbx_pkg).unwrap();

    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let _direct = vm.defs.find(&mut vm.space, &ObjectPath::parse("GearboxFramework.ArchSkippedDef").unwrap()).unwrap().unwrap();
    let _inherited = vm.defs.find(&mut vm.space, &ObjectPath::parse("GearboxFramework.ChildInheritedDef").unwrap()).unwrap().unwrap();
    let clean = vm.defs.find(&mut vm.space, &ObjectPath::parse("GearboxFramework.ChildCleanDef").unwrap()).unwrap().unwrap();
    let def_cls = vm.space.heap.get(clean).unwrap().class;

    for (label, name) in [("direct skipped", "ArchSkippedDef"), ("inherited skipped", "ChildInheritedDef")] {
        match in_memory_bare(&vm, name, def_cls) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{label}: {n:?}");
                assert!(n.what.contains("bDeleteMe"), "{label}: {n:?}");
            }
            other => panic!("{label}: expected NotRead, got {other:?}"),
        }
    }
    assert_eq!(in_memory_bare(&vm, "ChildCleanDef", def_cls).unwrap(), Some(clean));

    let _ = std::fs::remove_dir_all(&dir);
}
