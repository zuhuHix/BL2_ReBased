//! NATIVE_UPDATE_AMMO_COUNTS_AND_TAKE.md sections 3.3, 3.4, 3.5 and 3.7 and
//! NATIVE_GESTALT_AND_ACTOR_TAKE_GAPS.md section 3 on invented classes (AGENTS.md rule 9: invented objects and values,
//! the class and field names the packages'). Every refusal before a write leaves #518's counters, `class_code_loads`
//! and the name table unchanged. AI-assisted (Claude Code / Antigravity).

use std::cell::Cell;
use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{Arg, FunctionDecl, NativeCall, Vm};
use ow_vm::error::VmError;

use super::*;

const GAINED_CHILD: &str = "Test.ToyOwner.GainedChild(object)";

struct Fx {
    vm: Vm,
    list: FuncId,
    noise: FuncId,
    vehicle: FuncId,
    set_owner: FuncId,
    /// What the toy owner's `GainedChild` does: flip a component's `bOwnerNoSee`, append a component to
    /// `AllComponents`, assign a component's `Owner`, or move the owner on.
    flip: Rc<Cell<Option<ObjRef>>>,
    append: Rc<Cell<Option<ObjRef>>>,
    assign_comp_owner: Rc<Cell<Option<(ObjRef, ObjRef)>>>,
    reown: Rc<Cell<Option<ObjRef>>>,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn param(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    decl(vm, name, kind).with_flags(PropertyDecl::PARAM)
}

fn fx_in(mode: ParityMode) -> Fx {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), mode);
    let o = PropKind::Object { class: object };
    let objects = PropKind::Array(Box::new(o.clone()));
    let props = vec![
        decl(&mut vm, "Owner", o.clone()),
        decl(&mut vm, "bStatic", PropKind::Bool),
        decl(&mut vm, "bTickIsDisabled", PropKind::Bool),
        decl(&mut vm, "bDeleteMe", PropKind::Bool),
        decl(&mut vm, "Components", objects.clone()),
        decl(&mut vm, "AllComponents", objects),
        decl(&mut vm, "bOnlyOwnerSee", PropKind::Bool),
        decl(&mut vm, "bNetDirty", PropKind::Bool),
    ];
    let actor = vm.space.classes.define("Engine.Actor", Some(object), props).unwrap();
    let owner_class = vm.space.classes.define("Test.ToyOwner", Some(actor), vec![]).unwrap();
    let props = vec![decl(&mut vm, "Pawn", o.clone())];
    let controller = vm.space.classes.define("Engine.Controller", Some(actor), props).unwrap();
    let props = vec![decl(&mut vm, "DrivenVehicle", o.clone())];
    let pawn = vm.space.classes.define("Engine.Pawn", Some(actor), props).unwrap();
    let scout = vm.space.classes.define("Engine.Scout", Some(pawn), vec![]).unwrap();
    let willow = vm.space.classes.define("WillowGame.WillowPawn", Some(pawn), vec![]).unwrap();
    let ai_pawn = vm.space.classes.define("WillowGame.WillowAIPawn", Some(willow), vec![]).unwrap();
    let turret_actor = vm.space.classes.define("WillowGame.DeployableTurretActor", Some(willow), vec![]).unwrap();
    vm.space.classes.define("Test.ToyScriptPawn", Some(willow), vec![]).unwrap();
    let vehicle = vm.space.classes.define("Engine.Vehicle", Some(pawn), vec![]).unwrap();
    let svehicle = vm.space.classes.define("Engine.SVehicle", Some(vehicle), vec![]).unwrap();
    let wvb = vm.space.classes.define("WillowGame.WillowVehicleBase", Some(svehicle), vec![]).unwrap();
    let wv = vm.space.classes.define("WillowGame.WillowVehicle", Some(wvb), vec![]).unwrap();
    let wv_wheeled = vm.space.classes.define("WillowGame.WillowVehicle_WheeledVehicle", Some(wv), vec![]).unwrap();
    // Script-only vehicle subclass (matches WillowVehicle_Turret in cooked WillowGame.upk).
    vm.space.classes.define("WillowGame.WillowVehicle_Turret", Some(wv), vec![]).unwrap();
    for c in [pawn, scout, willow, ai_pawn, turret_actor, vehicle, svehicle, wvb, wv, wv_wheeled] {
        vm.space.classes.mark_native(c).unwrap();
    }
    let props = vec![
        decl(&mut vm, "Owner", PropKind::Object { class: actor }),
        decl(&mut vm, "bNeedsReattach", PropKind::Bool),
    ];
    let base = vm.space.classes.define("Engine.ActorComponent", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "bOnlyOwnerSee", PropKind::Bool), decl(&mut vm, "bOwnerNoSee", PropKind::Bool)];
    let primitive = vm.space.classes.define("Engine.PrimitiveComponent", Some(base), props).unwrap();
    vm.space.classes.define("Engine.SkeletalMeshComponent", Some(primitive), vec![]).unwrap();
    vm.space.classes.define("Engine.ToyLightComponent", Some(base), vec![]).unwrap();
    let declare = |vm: &mut Vm, path: &str, key: &str, owner: ClassId, params: Vec<PropertyDecl>, result: Option<PropertyDecl>| {
        let mut d = FunctionDecl::native(ObjectPath::parse(path).unwrap(), key).with_owner(owner).with_params(params);
        d.result = result;
        vm.declare_function(d).unwrap()
    };
    let p = vec![
        param(&mut vm, "BaseClass", PropKind::Class { meta: object }),
        param(&mut vm, "Component", PropKind::Object { class: base }).with_flags(PropertyDecl::PARAM | PropertyDecl::OUT),
    ];
    let list = declare(&mut vm, "Engine.Actor.ComponentList", COMPONENT_LIST, actor, p, None);
    let p = vec![param(&mut vm, "Loudness", PropKind::Float), param(&mut vm, "NoiseType", PropKind::Name)];
    let noise = declare(&mut vm, "Engine.Actor.MakeNoise", MAKE_NOISE, actor, p, None);
    let p = vec![param(&mut vm, "bCheckDrivenVehicle", PropKind::Bool)];
    let ret = decl(&mut vm, "ReturnValue", PropKind::Bool);
    let vehicle_fn = declare(&mut vm, "Engine.Controller.IsUsingVehicle", IS_USING_VEHICLE, controller, p, Some(ret));
    let p = vec![param(&mut vm, "NewOwner", PropKind::Object { class: actor })];
    let set_owner = declare(&mut vm, "Engine.Actor.SetOwner", SET_OWNER, actor, p, None);
    let p = vec![param(&mut vm, "Other", PropKind::Object { class: actor })];
    let gained = declare(&mut vm, "Test.ToyOwner.GainedChild", GAINED_CHILD, owner_class, p, None);
    vm.declare_method(owner_class, "GainedChild", None, gained).unwrap();
    let (flip, append, assign_comp_owner, reown) = (
        Rc::new(Cell::new(None::<ObjRef>)),
        Rc::new(Cell::new(None::<ObjRef>)),
        Rc::new(Cell::new(None::<(ObjRef, ObjRef)>)),
        Rc::new(Cell::new(None::<ObjRef>)),
    );
    if mode == ParityMode::Off {
        register(&mut vm).unwrap();
        let (f, a, ao, r) = (flip.clone(), append.clone(), assign_comp_owner.clone(), reown.clone());
        vm.register_native(
            GAINED_CHILD,
            Rc::new(move |c: &mut NativeCall<'_>| {
                let Value::Object(Some(child)) = c.arg(0)?.clone() else { panic!("child") };
                if let Some(component) = f.get() {
                    let p = c.vm.space.prop(c.vm.space.heap.get(component)?.class, "bOwnerNoSee").unwrap();
                    c.vm.space.write(component, PropAddr::scalar(p), Value::Bool(true))?;
                }
                if let Some(added) = a.get() {
                    let p = c.vm.space.prop(c.vm.space.heap.get(child)?.class, "AllComponents").unwrap();
                    let mut items = c.vm.space.read(child, PropAddr::scalar(p))?.elements().unwrap().to_vec();
                    items.push(Value::Object(Some(added)));
                    c.vm.space.write(child, PropAddr::scalar(p), Value::array(items))?;
                }
                if let Some((component, comp_owner)) = ao.get() {
                    let p = c.vm.space.prop(c.vm.space.heap.get(component)?.class, "Owner").unwrap();
                    c.vm.space.write(component, PropAddr::scalar(p), Value::Object(Some(comp_owner)))?;
                }
                if let Some(other) = r.get() {
                    let p = c.vm.space.prop(c.vm.space.heap.get(child)?.class, "Owner").unwrap();
                    c.vm.space.write(child, PropAddr::scalar(p), Value::Object(Some(other)))?;
                }
                Ok(Value::None)
            }),
        )
        .unwrap();
    }
    Fx { vm, list, noise, vehicle: vehicle_fn, set_owner, flip, append, assign_comp_owner, reown }
}

fn fx() -> Fx {
    fx_in(ParityMode::Off)
}

impl Fx {
    fn make(&mut self, path: &str) -> ObjRef {
        let class = self.vm.space.classes.by_path(path).unwrap();
        self.vm.space.alloc(class, "Toy", None, Origin::Runtime).unwrap()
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

    fn marks(&self) -> (u64, u64, u64, u64, usize) {
        let vm = &self.vm;
        (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads(), vm.space.names.len())
    }

    fn list_of(&mut self, o: ObjRef, name: &str, items: &[Option<ObjRef>]) {
        self.set(o, name, Value::array(items.iter().map(|c| Value::Object(*c)).collect()));
    }

    /// `ComponentList` on `actor` with `base` (a class path or None), as a `foreach` starts it.
    fn component_list(&mut self, actor: ObjRef, base: Option<&str>) -> ow_vm::api::IteratorResult {
        let base = base.map(|p| self.vm.space.classes.by_path(p).unwrap());
        let it = self.vm.iterator_for(self.list).expect("bound in Off");
        let args = vec![Arg::new(Value::Class(base), false, true), Arg::new(Value::Object(None), true, true)];
        let before = self.marks();
        let r = it(&mut NativeCall::new(&mut self.vm, self.list, Some(actor), args)).unwrap();
        assert_eq!(self.marks(), before, "ComponentList writes nothing");
        r
    }

    /// Pulls all items from `ComponentList` on `actor` with `base` (supports both empty and lazy iterators).
    fn drain_component_list(&mut self, actor: ObjRef, base: Option<&str>) -> Vec<Value> {
        let r = self.component_list(actor, base);
        let Some(step) = r.step else {
            return r.items;
        };
        assert!(!r.skip_pending_kill, "ComponentList must use lazy_including_pending_kill");
        let mut out = Vec::new();
        while let Some(v) = step(&self.vm).unwrap() {
            out.push(v);
        }
        out
    }

    fn vehicle(&mut self, controller: ObjRef, check: bool) -> Result<Value, VmError> {
        let before = self.marks();
        let r = self.vm.call(self.vehicle, Some(controller), vec![Value::Bool(check)]).map(|o| o.ret);
        assert_eq!(self.marks(), before, "IsUsingVehicle writes, loads and interns nothing");
        r
    }

    fn set_owner(&mut self, actor: ObjRef, owner: Option<ObjRef>) -> Result<(), VmError> {
        self.vm.call(self.set_owner, Some(actor), vec![Value::Object(owner)]).map(|_| ())
    }

    /// A primitive component owned by `comp_owner` (or ownerless when `None`) with its two owner-visibility flags.
    fn primitive(&mut self, comp_owner: Option<ObjRef>, only_owner: bool, owner_no: bool) -> ObjRef {
        let c = self.make("Engine.SkeletalMeshComponent");
        self.set(c, "Owner", Value::Object(comp_owner));
        self.set(c, "bOnlyOwnerSee", Value::Bool(only_owner));
        self.set(c, "bOwnerNoSee", Value::Bool(owner_no));
        c
    }
}

fn not_ported(e: VmError) -> (String, bool) {
    match e {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted, "{n}");
            (n.what.to_string(), ow_core::notyet::is_partial_writes(&n.what))
        }
        other => panic!("expected NotYet(NotPorted), got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// ComponentList and MakeNoise
// ---------------------------------------------------------------------------------------------------------------

/// 3.3: a None class iterates nothing; otherwise the non-None entries of `Components` at or below the class, in array
/// order (a subclass counts; another branch does not).
#[test]
fn component_list_filters_components_by_class_in_order() {
    let mut x = fx();
    let actor = x.make("Engine.Actor");
    let (a, light, b) = (
        x.primitive(Some(actor), false, false),
        x.make("Engine.ToyLightComponent"),
        x.primitive(Some(actor), false, false),
    );
    x.list_of(actor, "Components", &[Some(a), None, Some(light), Some(b)]);
    assert!(x.drain_component_list(actor, None).is_empty());
    let items = x.drain_component_list(actor, Some("Engine.PrimitiveComponent"));
    assert_eq!(items, vec![Value::Object(Some(a)), Value::Object(Some(b))]);
    let items = x.drain_component_list(actor, Some("Engine.ActorComponent"));
    assert_eq!(items, vec![Value::Object(Some(a)), Value::Object(Some(light)), Value::Object(Some(b))]);
}

/// AT1: lazy `ComponentList` follows live array mutations (append and removal during `foreach`) and yields pending-kill
/// components via `lazy_including_pending_kill`.
#[test]
fn component_list_handles_live_append_removal_and_pending_kill_during_iteration() {
    let mut x = fx();
    let actor = x.make("Engine.Actor");
    let a = x.primitive(Some(actor), false, false);
    let b = x.primitive(Some(actor), false, false);
    let c = x.primitive(Some(actor), false, false);

    // 1. Append during iteration: appended matching entry is yielded on subsequent steps.
    x.list_of(actor, "Components", &[Some(a)]);
    let r = x.component_list(actor, Some("Engine.PrimitiveComponent"));
    assert!(!r.skip_pending_kill);
    assert!(r.guard.is_none());
    let step = r.step.expect("lazy stepper");
    assert_eq!(step(&x.vm).unwrap(), Some(Value::Object(Some(a))));
    x.list_of(actor, "Components", &[Some(a), Some(b)]);
    assert_eq!(step(&x.vm).unwrap(), Some(Value::Object(Some(b))));
    assert_eq!(step(&x.vm).unwrap(), None);

    // 2. Removal during iteration (trailing removal shrinks array; current-index removal shifts next element).
    x.list_of(actor, "Components", &[Some(a), Some(b), Some(c)]);
    let step = x.component_list(actor, Some("Engine.PrimitiveComponent")).step.expect("lazy stepper");
    assert_eq!(step(&x.vm).unwrap(), Some(Value::Object(Some(a))));
    x.list_of(actor, "Components", &[Some(a), Some(b)]);
    assert_eq!(step(&x.vm).unwrap(), Some(Value::Object(Some(b))));
    assert_eq!(step(&x.vm).unwrap(), None);

    x.list_of(actor, "Components", &[Some(a), Some(b), Some(c)]);
    let step = x.component_list(actor, Some("Engine.PrimitiveComponent")).step.expect("lazy stepper");
    assert_eq!(step(&x.vm).unwrap(), Some(Value::Object(Some(a))));
    x.list_of(actor, "Components", &[Some(b), Some(c)]);
    assert_eq!(step(&x.vm).unwrap(), Some(Value::Object(Some(c))));
    assert_eq!(step(&x.vm).unwrap(), None);

    // 3. Pending-kill component is still yielded (lazy_including_pending_kill).
    x.vm.space.heap.destroy(a).unwrap();
    x.list_of(actor, "Components", &[Some(a)]);
    assert_eq!(x.drain_component_list(actor, Some("Engine.PrimitiveComponent")), vec![Value::Object(Some(a))]);
}

/// 3.4: `MakeNoise` does nothing.
#[test]
fn make_noise_is_nothing() {
    let mut x = fx();
    let actor = x.make("Engine.Actor");
    let noise = x.vm.space.names.intern("Toy");
    let before = x.marks();
    x.vm.call(x.noise, Some(actor), vec![Value::Float(1.0), Value::Name(noise)]).unwrap();
    assert_eq!(x.marks(), before);
}

// ---------------------------------------------------------------------------------------------------------------
// IsUsingVehicle (AT2–AT4)
// ---------------------------------------------------------------------------------------------------------------

/// AT2–AT4: exhaustive 21-subclass `Engine.Vehicle` rule across `Pawn` and `DrivenVehicle`; unloaded `Pawn` is
/// `NotPorted`.
#[test]
fn is_using_vehicle_exhaustive_vehicle_rule_and_not_ported_residency() {
    let mut x = fx();
    let pc = x.make("Engine.Controller");
    assert_eq!(x.vehicle(pc, true).unwrap(), Value::Bool(false), "no pawn");

    // Non-Vehicle Pawn subclasses (including WillowAIPawn, Scout, DeployableTurretActor, script subclass) -> false.
    for cls in [
        "Engine.Pawn",
        "Engine.Scout",
        "WillowGame.WillowPawn",
        "WillowGame.WillowAIPawn",
        "WillowGame.DeployableTurretActor",
        "Test.ToyScriptPawn",
    ] {
        let p = x.make(cls);
        x.set(pc, "Pawn", Value::Object(Some(p)));
        assert_eq!(x.vehicle(pc, false).unwrap(), Value::Bool(false), "{cls} (check=false)");
        assert_eq!(x.vehicle(pc, true).unwrap(), Value::Bool(false), "{cls} (check=true, no DrivenVehicle)");
    }

    // DrivenVehicle check (AT4): Engine.Vehicle subclass -> true when bCheckDrivenVehicle=true, false when false;
    // non-Vehicle object in DrivenVehicle -> false even when bCheckDrivenVehicle=true; no slot load on DrivenVehicle.
    let pawn = x.make("Test.ToyScriptPawn");
    x.set(pc, "Pawn", Value::Object(Some(pawn)));
    let runner = x.make("WillowGame.WillowVehicle_WheeledVehicle");
    x.set(pawn, "DrivenVehicle", Value::Object(Some(runner)));
    assert_eq!(x.vehicle(pc, false).unwrap(), Value::Bool(false), "flag clear ignores DrivenVehicle");
    assert_eq!(x.vehicle(pc, true).unwrap(), Value::Bool(true), "flag set with Vehicle DrivenVehicle -> true");

    let non_veh = x.make("WillowGame.WillowAIPawn");
    x.set(pawn, "DrivenVehicle", Value::Object(Some(non_veh)));
    assert_eq!(x.vehicle(pc, true).unwrap(), Value::Bool(false), "non-Vehicle DrivenVehicle -> false");

    // DrivenVehicle as an unloaded stand-in still resolves via heap class chain without loading.
    let veh_cls = x.vm.space.classes.by_path("WillowGame.WillowVehicle_Turret").unwrap();
    let lazy_veh = x.vm.space.alloc_stand_in(veh_cls, "LazyVeh", Origin::Default { class: veh_cls }).unwrap();
    x.set(pawn, "DrivenVehicle", Value::Object(Some(lazy_veh)));
    assert_eq!(x.vehicle(pc, true).unwrap(), Value::Bool(true), "DrivenVehicle judged by class chain");

    // Pawn itself is an Engine.Vehicle subclass (including script-only WillowVehicle_Turret) -> true (AT3).
    for cls in [
        "Engine.Vehicle",
        "Engine.SVehicle",
        "WillowGame.WillowVehicle",
        "WillowGame.WillowVehicle_WheeledVehicle",
        "WillowGame.WillowVehicle_Turret",
    ] {
        let car = x.make(cls);
        x.set(pc, "Pawn", Value::Object(Some(car)));
        assert_eq!(x.vehicle(pc, false).unwrap(), Value::Bool(true), "{cls} (check=false)");
        assert_eq!(x.vehicle(pc, true).unwrap(), Value::Bool(true), "{cls} (check=true)");
    }

    // Unloaded / slotless Pawn: residency runs BEFORE Vehicle ancestry -> both Vehicle and non-Vehicle stand-ins stop
    // with NotPorted(NOT_LOADED) (AT2).
    let lazy_veh_pawn = x.vm.space.alloc_stand_in(veh_cls, "LazyVehPawn", Origin::Default { class: veh_cls }).unwrap();
    x.set(pc, "Pawn", Value::Object(Some(lazy_veh_pawn)));
    assert_eq!(not_ported(x.vehicle(pc, false).unwrap_err()).0, NOT_LOADED);

    let class = x.vm.space.classes.by_path("WillowGame.WillowPawn").unwrap();
    let lazy = x.vm.space.alloc_stand_in(class, "LazyPawn", Origin::Default { class }).unwrap();
    x.set(pc, "Pawn", Value::Object(Some(lazy)));
    assert_eq!(not_ported(x.vehicle(pc, false).unwrap_err()).0, NOT_LOADED);

    // Undefined class stub on DrivenVehicle -> NotYet(NotRead), never silent false!
    let stub_cls = x.vm.space.classes.declare("Test.UndefinedVehicleStub").unwrap();
    let stub_obj = x.make("Engine.Actor");
    x.set(pc, "Pawn", Value::Object(Some(pawn)));
    x.set(pawn, "DrivenVehicle", Value::Object(Some(stub_obj)));
    x.vm.space.heap.get_mut(stub_obj).unwrap().class = stub_cls;
    assert!(matches!(
        x.vehicle(pc, true),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead && n.what.contains("not defined")
    ));
}

// ---------------------------------------------------------------------------------------------------------------
// SetOwner (AT5–AT6)
// ---------------------------------------------------------------------------------------------------------------

/// 3.7: the owner set, `bNetDirty` set, and the owner-visibility refresh: a primitive with `bOwnerNoSee` or
/// `bOnlyOwnerSee` gets `bNeedsReattach`; a plain one and a non-primitive do not.
#[test]
fn set_owner_refreshes_owner_visibility_and_marks_the_actor_dirty() {
    let mut x = fx();
    let actor = x.make("Engine.Actor");
    let (plain, no_see, only) = (
        x.primitive(Some(actor), false, false),
        x.primitive(Some(actor), false, true),
        x.primitive(Some(actor), true, false),
    );
    let light = x.make("Engine.ToyLightComponent");
    x.list_of(actor, "AllComponents", &[Some(plain), Some(no_see), None, Some(only), Some(light)]);
    let owner = x.make("Engine.Actor");
    x.set_owner(actor, Some(owner)).unwrap();
    assert_eq!(x.get(actor, "Owner"), Value::Object(Some(owner)));
    assert_eq!(x.get(actor, "bNetDirty"), Value::Bool(true));
    let marked: Vec<_> = [plain, no_see, only, light].iter().map(|c| x.get(*c, "bNeedsReattach")).collect();
    assert_eq!(marked, [false, true, true, false].map(Value::Bool));
    // The actor's own bOnlyOwnerSee: every primitive.
    let actor = x.make("Engine.Actor");
    let plain = x.primitive(Some(actor), false, false);
    x.list_of(actor, "AllComponents", &[Some(plain)]);
    x.set(actor, "bOnlyOwnerSee", Value::Bool(true));
    x.set_owner(actor, Some(owner)).unwrap();
    assert_eq!(x.get(plain, "bNeedsReattach"), Value::Bool(true));
}

/// 3.7: an unchanged owner and an ownership loop write nothing (no `bNetDirty`).
#[test]
fn a_set_owner_that_changes_nothing_writes_nothing() {
    let mut x = fx();
    let actor = x.make("Engine.Actor");
    let owner = x.make("Engine.Actor");
    x.set(owner, "Owner", Value::Object(Some(actor)));
    let before = x.marks();
    x.set_owner(actor, None).unwrap();
    x.set_owner(actor, Some(owner)).unwrap();
    assert_eq!(x.marks(), before);
    assert_eq!(x.get(actor, "bNetDirty"), Value::Bool(false));
}

/// 3.7: a `GainedChild` that moves the owner on stops the native after it (no refresh, no `bNetDirty`).
#[test]
fn an_owner_event_that_reowns_stops_the_native() {
    let mut x = fx();
    let actor = x.make("Engine.Actor");
    let no_see = x.primitive(Some(actor), false, true);
    x.list_of(actor, "AllComponents", &[Some(no_see)]);
    let (owner, other) = (x.make("Test.ToyOwner"), x.make("Engine.Actor"));
    x.reown.set(Some(other));
    x.set_owner(actor, Some(owner)).unwrap();
    assert_eq!(x.get(actor, "Owner"), Value::Object(Some(other)));
    assert_eq!(x.get(actor, "bNetDirty"), Value::Bool(false));
    assert_eq!(x.get(no_see, "bNeedsReattach"), Value::Bool(false));
}

/// AT5: `LostChild`/`GainedChild` mutating visibility flags or appending to `AllComponents` is applied live after
/// the event (no `REFRESH_CHANGED` refusal).
#[test]
fn set_owner_applies_live_post_event_visibility_and_all_components_changes() {
    let mut x = fx();
    let actor = x.make("Engine.Actor");
    let plain = x.primitive(Some(actor), false, false);
    let added = x.primitive(Some(actor), true, false);
    x.list_of(actor, "AllComponents", &[Some(plain)]);
    let owner = x.make("Test.ToyOwner");
    x.flip.set(Some(plain));
    x.append.set(Some(added));
    x.set_owner(actor, Some(owner)).unwrap();
    assert_eq!(x.get(actor, "Owner"), Value::Object(Some(owner)));
    assert_eq!(x.get(plain, "bNeedsReattach"), Value::Bool(true), "flipped during GainedChild");
    assert_eq!(x.get(added, "bNeedsReattach"), Value::Bool(true), "appended during GainedChild");
    assert_eq!(x.get(actor, "bNetDirty"), Value::Bool(true));
}

/// Sol r1 High: when `GainedChild` assigns a live ticking `Owner` to a component that started ownerless, `SetOwner`
/// must not reject the pre-event ownerless state before `GainedChild` runs; when `GainedChild` leaves it ownerless,
/// the post-event refusal carries `after_partial_writes`.
#[test]
fn set_owner_defers_component_reattach_until_after_gained_child_callback() {
    let mut x = fx();
    let actor = x.make("Engine.Actor");
    let ownerless = x.primitive(None, false, true);
    x.list_of(actor, "AllComponents", &[Some(ownerless)]);
    let new_owner = x.make("Test.ToyOwner");
    let live_comp_owner = x.make("Engine.Actor");
    x.assign_comp_owner.set(Some((ownerless, live_comp_owner)));
    x.set_owner(actor, Some(new_owner)).unwrap();
    assert_eq!(x.get(actor, "Owner"), Value::Object(Some(new_owner)));
    assert_eq!(x.get(ownerless, "Owner"), Value::Object(Some(live_comp_owner)));
    assert_eq!(x.get(ownerless, "bNeedsReattach"), Value::Bool(true));
    assert_eq!(x.get(actor, "bNetDirty"), Value::Bool(true));

    // If `GainedChild` runs and leaves the component ownerless, post-event refresh refuses with `after_partial_writes`.
    let mut x = fx();
    let actor = x.make("Engine.Actor");
    let ownerless = x.primitive(None, false, true);
    x.list_of(actor, "AllComponents", &[Some(ownerless)]);
    let new_owner = x.make("Test.ToyOwner");
    let (what, marked) = not_ported(x.set_owner(actor, Some(new_owner)).unwrap_err());
    assert!(marked, "Owner was written before GainedChild");
    assert!(what.ends_with(DEFERRED_REATTACH_QUEUE), "{what}");
    assert_eq!(x.get(actor, "Owner"), Value::Object(Some(new_owner)));
}

/// AT6: inline `BeginDeferredReattach` unported boundaries stop with `NotPorted` before any write:
/// ownerless component (`DEFERRED_REATTACH_QUEUE`, never reading `Scene`), live `bStatic` or `bTickIsDisabled`
/// component owner (`REATTACH_OWNER`, bypassed when `bDeleteMe` is set), and unloaded component owner
/// (`REATTACH_OWNER_NOT_LOADED`).
#[test]
fn set_owner_reattach_unported_boundaries_are_not_ported_and_write_free() {
    // 1. Ownerless component -> NotPorted(DEFERRED_REATTACH_QUEUE) with zero writes (no Scene property needed).
    let mut x = fx();
    let actor = x.make("Engine.Actor");
    let ownerless = x.primitive(None, false, true);
    x.list_of(actor, "AllComponents", &[Some(ownerless)]);
    let new_owner = x.make("Engine.Actor");
    let before = x.marks();
    let (what, marked) = not_ported(x.set_owner(actor, Some(new_owner)).unwrap_err());
    assert!(!marked);
    assert_eq!(what, DEFERRED_REATTACH_QUEUE);
    assert_eq!(x.marks(), before);

    // 2. Static or tick-disabled live component owner -> NotPorted(REATTACH_OWNER); bDeleteMe bypasses.
    for flag in ["bStatic", "bTickIsDisabled"] {
        let mut x = fx();
        let actor = x.make("Engine.Actor");
        let comp_owner = x.make("Engine.Actor");
        x.set(comp_owner, flag, Value::Bool(true));
        let c = x.primitive(Some(comp_owner), false, true);
        x.list_of(actor, "AllComponents", &[Some(c)]);
        let new_owner = x.make("Engine.Actor");
        let before = x.marks();
        let (what, marked) = not_ported(x.set_owner(actor, Some(new_owner)).unwrap_err());
        assert!(!marked, "{flag}");
        assert_eq!(what, REATTACH_OWNER, "{flag}");
        assert_eq!(x.marks(), before, "{flag}");
        // With bDeleteMe set, UpdateComponentsInternal is not invoked so SetOwner succeeds.
        x.set(comp_owner, "bDeleteMe", Value::Bool(true));
        x.set_owner(actor, Some(new_owner)).unwrap();
        assert_eq!(x.get(c, "bNeedsReattach"), Value::Bool(true), "{flag} + bDeleteMe");
        assert_eq!(x.get(actor, "bNetDirty"), Value::Bool(true));
    }

    // 3. Unloaded / slotless component owner -> NotPorted(REATTACH_OWNER_NOT_LOADED).
    let mut x = fx();
    let actor = x.make("Engine.Actor");
    let actor_cls = x.vm.space.classes.by_path("Engine.Actor").unwrap();
    let lazy_owner = x.vm.space.alloc_stand_in(actor_cls, "LazyOwner", Origin::Default { class: actor_cls }).unwrap();
    let c = x.primitive(Some(lazy_owner), false, true);
    x.list_of(actor, "AllComponents", &[Some(c)]);
    let new_owner = x.make("Engine.Actor");
    let before = x.marks();
    let (what, marked) = not_ported(x.set_owner(actor, Some(new_owner)).unwrap_err());
    assert!(!marked);
    assert_eq!(what, REATTACH_OWNER_NOT_LOADED);
    assert_eq!(x.marks(), before);

    // 4. Unloaded NewOwner, unloaded link in NewOwner's Owner chain, or unloaded OldOwner -> NotPorted(ACTOR_NOT_LOADED)
    // write-free before set_owner_is_noop / LostChild touches slots.
    let mut x = fx();
    let actor = x.make("Engine.Actor");
    let actor_cls = x.vm.space.classes.by_path("Engine.Actor").unwrap();
    let lazy_new = x.vm.space.alloc_stand_in(actor_cls, "LazyNewOwner", Origin::Default { class: actor_cls }).unwrap();
    let before = x.marks();
    let (what, marked) = not_ported(x.set_owner(actor, Some(lazy_new)).unwrap_err());
    assert!(!marked);
    assert_eq!(what, ACTOR_NOT_LOADED);
    assert_eq!(x.marks(), before);

    let mid = x.make("Engine.Actor");
    x.set(mid, "Owner", Value::Object(Some(lazy_new)));
    let before = x.marks();
    let (what, marked) = not_ported(x.set_owner(actor, Some(mid)).unwrap_err());
    assert!(!marked);
    assert_eq!(what, ACTOR_NOT_LOADED);
    assert_eq!(x.marks(), before);

    x.set(actor, "Owner", Value::Object(Some(lazy_new)));
    let live_new = x.make("Engine.Actor");
    let before = x.marks();
    let (what, marked) = not_ported(x.set_owner(actor, Some(live_new)).unwrap_err());
    assert!(!marked);
    assert_eq!(what, ACTOR_NOT_LOADED);
    assert_eq!(x.marks(), before);
}

/// Reference binds none of the four keys.
#[test]
fn reference_binds_nothing() {
    let x = fx_in(ParityMode::Reference);
    for key in [MAKE_NOISE, IS_USING_VEHICLE, SET_OWNER] {
        assert!(!x.vm.has_native(key), "{key}");
    }
    assert!(x.vm.iterator_for(x.list).is_none(), "{COMPONENT_LIST}");
}

/// Pre-Sol hardening: direct and inherited skipped properties (`DefStore::is_skipped_or_inherited`) refuse with
/// `NotYet { NotRead }` rather than reading default slot values.
#[test]
fn skipped_direct_and_inherited_properties_refuse_not_read() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::{Export, ints, reflect::toy_array_of, script::ScriptToy};

    let dir = std::env::temp_dir().join(format!("ow-world-actor-take-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let eng_pkg = {
        let mut t = ScriptToy::new(&["Object", "Bool", "Array"]);
        let obj = t.class("Object", 0);
        let actor = t.class("Actor", obj);
        t.prop("Object", actor, "Owner", 0, actor);
        t.prop("Bool", actor, "bDeleteMe", 0, 0);
        t.prop("Bool", actor, "bOnlyOwnerSee", 0, 0);
        t.prop("Bool", actor, "bNetDirty", 0, 0);
        toy_array_of(&mut t, actor, "Components", "Object", obj);
        toy_array_of(&mut t, actor, "AllComponents", "Object", obj);
        let ctrl = t.class("Controller", actor);
        t.prop("Object", ctrl, "Pawn", 0, actor);
        t.build()
    };
    let data_pkg = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let ctrl_imp = t.p.add_import("Core", "Class", eng, "Controller");
        let actor_imp = t.p.add_import("Core", "Class", eng, "Actor");

        // Direct skip on Controller.Pawn + child inheriting that skip.
        let mut c_arch_body = ints(&[0]);
        c_arch_body.extend(t.p.tag("Pawn", "ObjectProperty", &[0x01]));
        c_arch_body.extend_from_slice(&t.none);
        let c_arch = t.p.add_export(ctrl_imp, "Ctrl_SkippedPawn", c_arch_body);

        let mut c_child_body = ints(&[0]);
        c_child_body.extend_from_slice(&t.none);
        let mut c_child = Export::new(ctrl_imp, "Ctrl_InheritsSkippedPawn", c_child_body);
        c_child.archetype = c_arch;
        t.p.add_export_with(c_child);

        // Direct skip on Actor.bDeleteMe (SetOwner).
        let mut a_body = ints(&[0]);
        a_body.extend(t.p.tag("bDeleteMe", "IntProperty", &[0x01]));
        a_body.extend_from_slice(&t.none);
        t.p.add_export(actor_imp, "Actor_SkippedDeleteMe", a_body);

        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", eng_pkg.as_slice()), ("GD_ActorTakeSkip.upk", data_pkg.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let actor_c = vm.find_class("Engine.Actor").unwrap();
    let ctrl_c = vm.find_class("Engine.Controller").unwrap();
    let p_check = param(&mut vm, "bCheckDrivenVehicle", PropKind::Bool);
    let r_bool = decl(&mut vm, "ReturnValue", PropKind::Bool);
    let f_veh = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse("Engine.Controller.IsUsingVehicle").unwrap(), IS_USING_VEHICLE)
                .with_owner(ctrl_c)
                .with_params(vec![p_check])
                .with_result(r_bool),
        )
        .unwrap();
    let p_owner = param(&mut vm, "NewOwner", PropKind::Object { class: actor_c });
    let f_set_owner = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse("Engine.Actor.SetOwner").unwrap(), SET_OWNER)
                .with_owner(actor_c)
                .with_params(vec![p_owner]),
        )
        .unwrap();
    register(&mut vm).unwrap();

    let ctrl_direct = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_ActorTakeSkip.Ctrl_SkippedPawn").unwrap())
        .unwrap()
        .unwrap();
    let ctrl_inh = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_ActorTakeSkip.Ctrl_InheritsSkippedPawn").unwrap())
        .unwrap()
        .unwrap();
    let actor_del = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_ActorTakeSkip.Actor_SkippedDeleteMe").unwrap())
        .unwrap()
        .unwrap();

    for (label, ctrl) in [("direct Pawn skip", ctrl_direct), ("inherited Pawn skip", ctrl_inh)] {
        let before = vm.space.heap.committed_writes();
        let err = vm.call(f_veh, Some(ctrl), vec![Value::Bool(true)]).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("skipped")),
            "{label}: expected NotRead, got {err:?}"
        );
        assert_eq!(vm.space.heap.committed_writes(), before);
    }

    let new_owner = vm.space.alloc(actor_c, "NewOwner", None, Origin::Runtime).unwrap();
    let before = vm.space.heap.committed_writes();
    let err = vm
        .call(f_set_owner, Some(actor_del), vec![Value::Object(Some(new_owner))])
        .unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("skipped")),
        "skipped bDeleteMe must refuse NotRead, got {err:?}"
    );
    assert_eq!(vm.space.heap.committed_writes(), before);

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r1 Mediums 3 & 4:
/// - `IsUsingVehicle(false)` does not validate/read a skipped `DrivenVehicle` on a resident non-vehicle pawn
///   (`true` refuses `NotRead`).
/// - `SetOwner` reattach check skips `REATTACH_OWNER` for a static owner marked pending-kill (`destroyed`, `bDeleteMe`
///   clear) and for an exported archetype owner (`RF_ARCHETYPE_OBJECT`) with `bTickIsDisabled` set.
#[test]
fn is_using_vehicle_skipped_driven_vehicle_and_reattach_pending_kill_or_archetype_owner() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::{Export, ints, reflect::toy_array_of, script::ScriptToy};

    // 1. Pending-kill static owner (`bDeleteMe == false`, `heap.destroy` set) does not trigger `REATTACH_OWNER`.
    let mut x = fx();
    let actor = x.make("Engine.Actor");
    let comp_owner = x.make("Engine.Actor");
    x.set(comp_owner, "bStatic", Value::Bool(true));
    assert_eq!(x.get(comp_owner, "bDeleteMe"), Value::Bool(false));
    x.vm.space.heap.destroy(comp_owner).unwrap();
    let comp = x.primitive(Some(comp_owner), false, true);
    x.list_of(actor, "AllComponents", &[Some(comp)]);
    let new_owner = x.make("Engine.Actor");
    x.set_owner(actor, Some(new_owner)).unwrap();
    assert_eq!(x.get(comp, "bNeedsReattach"), Value::Bool(true));
    assert_eq!(x.get(actor, "bNetDirty"), Value::Bool(true));

    // 2. Synthetic package: resident non-vehicle pawn with decode-skipped `DrivenVehicle`, and an exported archetype
    //    component owner (`RF_ARCHETYPE_OBJECT`) with `bTickIsDisabled == true` and `bDeleteMe == false`.
    let dir = std::env::temp_dir().join(format!("ow-world-actor-take-r1-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let eng_pkg = {
        let mut t = ScriptToy::new(&["Object", "Bool", "Array"]);
        let obj = t.class("Object", 0);
        let actor_c = t.class("Actor", obj);
        t.prop("Object", actor_c, "Owner", 0, actor_c);
        t.prop("Bool", actor_c, "bStatic", 0, 0);
        t.prop("Bool", actor_c, "bTickIsDisabled", 0, 0);
        t.prop("Bool", actor_c, "bDeleteMe", 0, 0);
        t.prop("Bool", actor_c, "bOnlyOwnerSee", 0, 0);
        t.prop("Bool", actor_c, "bNetDirty", 0, 0);
        toy_array_of(&mut t, actor_c, "AllComponents", "Object", obj);
        let ctrl_c = t.class("Controller", actor_c);
        t.prop("Object", ctrl_c, "Pawn", 0, actor_c);
        let pawn_c = t.class("Pawn", actor_c);
        t.prop("Object", pawn_c, "DrivenVehicle", 0, actor_c);
        let _veh_c = t.class("Vehicle", pawn_c);
        let comp_c = t.class("ActorComponent", obj);
        t.prop("Object", comp_c, "Owner", 0, actor_c);
        t.prop("Bool", comp_c, "bNeedsReattach", 0, 0);
        let prim_c = t.class("PrimitiveComponent", comp_c);
        t.prop("Bool", prim_c, "bOnlyOwnerSee", 0, 0);
        t.prop("Bool", prim_c, "bOwnerNoSee", 0, 0);
        t.build()
    };
    let data_pkg = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let pawn_imp = t.p.add_import("Core", "Class", eng, "Pawn");
        let actor_imp = t.p.add_import("Core", "Class", eng, "Actor");

        let mut p_body = ints(&[0]);
        p_body.extend(t.p.tag("DrivenVehicle", "IntProperty", &[0x01]));
        p_body.extend_from_slice(&t.none);
        t.p.add_export(pawn_imp, "Pawn_SkippedDriven", p_body);

        let mut a_body = ints(&[0]);
        a_body.extend(t.p.bool_tag("bTickIsDisabled", true));
        a_body.extend_from_slice(&t.none);
        let mut arch = Export::new(actor_imp, "Actor_TickDisabledArch", a_body);
        arch.flags = ow_package::tables::RF_ARCHETYPE_OBJECT;
        t.p.add_export_with(arch);
        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", eng_pkg.as_slice()), ("GD_ActorTakeR1.upk", data_pkg.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let actor_c = vm.find_class("Engine.Actor").unwrap();
    let ctrl_c = vm.find_class("Engine.Controller").unwrap();
    let prim_c = vm.find_class("Engine.PrimitiveComponent").unwrap();
    let p_check = param(&mut vm, "bCheckDrivenVehicle", PropKind::Bool);
    let r_bool = decl(&mut vm, "ReturnValue", PropKind::Bool);
    let f_veh = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse("Engine.Controller.IsUsingVehicle").unwrap(), IS_USING_VEHICLE)
                .with_owner(ctrl_c)
                .with_params(vec![p_check])
                .with_result(r_bool),
        )
        .unwrap();
    let p_owner = param(&mut vm, "NewOwner", PropKind::Object { class: actor_c });
    let f_set_owner = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse("Engine.Actor.SetOwner").unwrap(), SET_OWNER)
                .with_owner(actor_c)
                .with_params(vec![p_owner]),
        )
        .unwrap();
    register(&mut vm).unwrap();

    // Resident non-vehicle pawn with skipped DrivenVehicle: false succeeds, true refuses NotRead write-free.
    let pawn_skip = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_ActorTakeR1.Pawn_SkippedDriven").unwrap())
        .unwrap()
        .unwrap();
    let pc = vm.space.alloc(ctrl_c, "PC", None, Origin::Runtime).unwrap();
    let p_pawn = vm.space.prop(ctrl_c, "Pawn").unwrap();
    vm.space.write(pc, PropAddr::scalar(p_pawn), Value::Object(Some(pawn_skip))).unwrap();
    assert_eq!(vm.call(f_veh, Some(pc), vec![Value::Bool(false)]).unwrap().ret, Value::Bool(false));
    let before = vm.space.heap.committed_writes();
    let err = vm.call(f_veh, Some(pc), vec![Value::Bool(true)]).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("DrivenVehicle")),
        "expected NotRead on skipped DrivenVehicle when flag is true, got {err:?}"
    );
    assert_eq!(vm.space.heap.committed_writes(), before);

    // Exported archetype owner with bTickIsDisabled=true and bDeleteMe=false does not trigger REATTACH_OWNER.
    let arch_owner = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_ActorTakeR1.Actor_TickDisabledArch").unwrap())
        .unwrap()
        .unwrap();
    let actor = vm.space.alloc(actor_c, "Actor", None, Origin::Runtime).unwrap();
    let new_owner = vm.space.alloc(actor_c, "NewOwner", None, Origin::Runtime).unwrap();
    let comp = vm.space.alloc(prim_c, "Comp", None, Origin::Runtime).unwrap();
    let p_comp_owner = vm.space.prop(prim_c, "Owner").unwrap();
    let p_owner_no_see = vm.space.prop(prim_c, "bOwnerNoSee").unwrap();
    let p_needs_reattach = vm.space.prop(prim_c, "bNeedsReattach").unwrap();
    let p_all = vm.space.prop(actor_c, "AllComponents").unwrap();
    let p_dirty = vm.space.prop(actor_c, "bNetDirty").unwrap();
    vm.space.write(comp, PropAddr::scalar(p_comp_owner), Value::Object(Some(arch_owner))).unwrap();
    vm.space.write(comp, PropAddr::scalar(p_owner_no_see), Value::Bool(true)).unwrap();
    vm.space.write(actor, PropAddr::scalar(p_all), Value::array(vec![Value::Object(Some(comp))])).unwrap();

    vm.call(f_set_owner, Some(actor), vec![Value::Object(Some(new_owner))]).unwrap();
    assert_eq!(vm.space.read(comp, PropAddr::scalar(p_needs_reattach)).unwrap(), &Value::Bool(true));
    assert_eq!(vm.space.read(actor, PropAddr::scalar(p_dirty)).unwrap(), &Value::Bool(true));

    let _ = std::fs::remove_dir_all(&dir);
}
