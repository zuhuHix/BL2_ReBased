//! Invented package and values only. The package helpers build script shutdowns; no installed script is copied.
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_balance::types::*;
use ow_core::ParityMode;
use ow_defs::{DefStore, identity::IdentityPolicy};
use ow_object::{heap::ObjectSpace, ids::PropAddr};
use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
use ow_package::testkit::{Export, ints, reflect::property_payload};
use ow_vm::api::{StubPolicy, WorldTimeQuery};
use ow_world::world::{BalanceState, World};

use super::*;
use crate::hit::access::{get, set_required};

const NATIVE: u32 = 0x400 | 0x20000;
const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
static NEXT: AtomicU32 = AtomicU32::new(0);

fn native(
    t: &mut ScriptToy,
    owner: i32,
    name: &str,
    params: &[Param],
    result: Option<(&str, i32)>,
) {
    t.function(
        owner,
        name,
        params,
        result,
        &[],
        &FunctionSpec::new(NATIVE, name),
        |_| None,
    );
}

fn package() -> Vec<u8> {
    let mut t = ScriptToy::new(&["Int", "Byte", "Float", "Bool", "Object", "Class"]);
    let object = t.class("Object", 0);
    let actor = t.class("Actor", object);
    t.prop("Byte", actor, "Role", 0, 0);
    let world = t.class("WorldInfo", actor);
    t.prop("Float", world, "TimeSeconds", 0, 0);
    let pool = t.class("ResourcePool", object);
    for name in [
        "PoolIdleDelayStartTime",
        "OnIdleRegenerationDelay",
        "OnIdleRegenerationDelayBaseValue",
        "CurrentValue",
        "MinValue",
        "MaxValue",
        "ActiveRegenerationRate",
        "OnIdleRegenerationRate",
        "PassiveRegenerationRate",
        "RateRemainder",
    ] {
        t.prop("Float", pool, name, 0, 0);
    }
    for name in ["bHasPoolBeenFullSinceLastBeingDepleted", "bIsAuthoritative"] {
        t.prop("Bool", pool, name, 0, 0);
    }
    t.prop("Byte", pool, "PoolGUID", 0, 0);
    t.prop("Object", pool, "Definition", 0, object);
    t.prop("Object", pool, "AssociatedProvider", 0, object);
    let marker = t.prop("Int", pool, "Marker", 0, 0);
    native(&mut t, pool, "ResetIdleTimer", &[], None);
    native(&mut t, pool, "GetTimeSeconds", &[], Some(("Float", 0)));
    native(
        &mut t,
        pool,
        "HasIdleDelayPassed",
        &[Param::new("Float", "CurrentTime")],
        Some(("Bool", 0)),
    );
    let note = t
        .function(
            object,
            "Note",
            &[],
            None,
            &[],
            &FunctionSpec::new(NATIVE, "Note"),
            |_| None,
        )
        .function;
    // The invented shutdown runs a native observer, then sets Marker. The observer can inject a failure.
    t.function(
        pool,
        "ShutDown",
        &[],
        None,
        &[],
        &FunctionSpec::new(SCRIPT, "ShutDown"),
        |_| {
            let mut a = Asm::new();
            a.stmt().final_function(note, |_| {});
            a.stmt().raw(&[0x0F]).instance(marker).int_const(77);
            a.stmt().return_nothing();
            a.end();
            Some(a)
        },
    );
    // `HealthResourcePool` is an Engine class in the installed packages; the other three recorded pools are
    // WillowGame's (`willow_package`). `AmmoResourcePool` here is an invented decoy: the same name in the wrong package.
    for name in ["HealthResourcePool", "UnrecordedPool", "AmmoResourcePool"] {
        t.class(name, pool);
    }
    // The shield hook's provider (lane IMPL-MAYA9-NATIVES): a controller with a pawn.
    let controller = t.class("Controller", actor);
    t.prop("Object", controller, "Pawn", 0, object);
    let manager = t.class("ResourcePoolManager", actor);
    t.prop("Object", manager, "Owner", 0, object);
    let payload = property_payload(&t.none, 16, 0, &ints(&[pool]));
    let mut slots = Export::new(t.import("ObjectProperty"), "ResourcePools", payload);
    slots.outer = manager;
    t.p.add_export_with(slots);
    native(&mut t, manager, "ShutDown", &[], None);
    t.p.build()
}

/// `WillowGame.upk` (invented): the three recorded pool classes the installed game declares there, and a further
/// shield subclass, each over the Engine package's `ResourcePool`.
fn willow_package() -> Vec<u8> {
    let mut t = ScriptToy::new(&["Int", "Byte", "Bool", "Object", "Array"]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let pool = t.p.add_import("Core", "Class", engine, "ResourcePool");
    // This toy store's Object is Engine's (`package`).
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let actor = t.p.add_import("Core", "Class", engine, "Actor");
    // The shield hook's walk (lane IMPL-MAYA9-NATIVES): a pawn's first equipped item, a shield and its definition.
    let pawn = t.class("WillowPawn", actor);
    ow_package::testkit::reflect::toy_array_of(&mut t, pawn, "EquippedItems", "Object", object);
    let definition = t.class("ShieldDefinition", object);
    t.prop("Byte", definition, "ShieldPrimeMechanism", 0, 0);
    let shield = t.class("WillowShield", object);
    t.prop("Object", shield, "ShieldDef", 0, object);
    t.prop("Bool", shield, "bPrimed", 0, 0);
    native(&mut t, shield, "ShieldPrimedStateChanged", &[], None);
    t.class("AmmoResourcePool", pool);
    t.class("ExperienceResourcePool", pool);
    let shield = t.class("ShieldResourcePool", pool);
    t.class("FurtherPool", shield);
    t.p.build()
}

struct Fx {
    world: World,
    _dir: crate::run::tests::Dir,
}
impl Fx {
    fn new(mode: ParityMode) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "ow-pool-natives-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let (bytes, willow) = (package(), willow_package());
        let defs = DefStore::from_synthetic(
            &dir,
            &[("Engine.upk", &bytes), ("WillowGame.upk", &willow)],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .unwrap();
        let vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::new_empty()),
            mode,
        )
        .with_stub_policy(StubPolicy::refuse_all());
        let snapshot = BalanceSnapshot::new(
            Playthrough::NORMAL,
            OpLevel::NONE,
            PlayerCount::SINGLE,
            ExpLevel::new(1),
            GameStage(1),
            AwesomeLevel::new(0),
            LevelCapUpgrades::ALL,
        )
        .unwrap();
        let world = World::new(vm, BalanceState::new(snapshot), &[&crate::hit::Pack]).unwrap();
        Self {
            world,
            _dir: crate::run::tests::Dir(dir),
        }
    }
    fn vm(&mut self) -> &mut Vm {
        &mut self.world.vm
    }
    fn make(&mut self, class: &str) -> ObjRef {
        // A bare name is an Engine class; a qualified one is taken as it is.
        let path = if class.contains('.') { class.to_string() } else { format!("Engine.{class}") };
        let class = self.vm().find_class(&path).unwrap();
        ow_vm::interp::instantiate_from_defaults(self.vm(), class).unwrap()
    }
    fn set(&mut self, o: ObjRef, name: &str, value: Value) {
        set_required(self.vm(), o, name, value, "test").unwrap();
    }
    fn time(&mut self, value: f32) -> ObjRef {
        let world = self.make("WorldInfo");
        self.set(world, "TimeSeconds", Value::Float(value));
        self.world
            .actors()
            .borrow_mut()
            .place_world_info(world)
            .unwrap();
        world
    }
    fn call(&mut self, path: &str, object: ObjRef, args: Vec<Value>) -> Result<Value, VmError> {
        let f = self.vm().find_function(&format!("Engine.{path}"))?;
        Ok(self.vm().call(f, Some(object), args)?.ret)
    }
    fn value(&mut self, o: ObjRef, name: &str) -> Value {
        get(self.vm(), o, name).unwrap().unwrap()
    }
    fn fill(&mut self, m: ObjRef, slot: u32, pool: ObjRef) {
        let vm = self.vm();
        let class = vm.space.heap.get(m).unwrap().class;
        let prop = vm.space.prop(class, "ResourcePools").unwrap();
        vm.space
            .write(m, PropAddr::element(prop, slot), Value::Object(Some(pool)))
            .unwrap();
    }
    fn snapshot(&mut self, pool: ObjRef) -> Vec<(String, Value)> {
        [
            "CurrentValue",
            "MinValue",
            "MaxValue",
            "ActiveRegenerationRate",
            "OnIdleRegenerationRate",
            "PassiveRegenerationRate",
            "RateRemainder",
            "OnIdleRegenerationDelay",
            "OnIdleRegenerationDelayBaseValue",
            "bHasPoolBeenFullSinceLastBeingDepleted",
            "bIsAuthoritative",
            "Definition",
            "AssociatedProvider",
            "PoolGUID",
        ]
        .into_iter()
        .map(|n| (n.to_string(), self.value(pool, n)))
        .collect()
    }
}

fn run(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn reset_stamps_only_the_timer_for_every_recorded_empty_hook() {
    run(|| {
        let mut x = Fx::new(ParityMode::Off);
        x.time(18.25);
        for class in [
            "ResourcePool",
            "HealthResourcePool",
            "WillowGame.AmmoResourcePool",
            "WillowGame.ExperienceResourcePool",
        ] {
            let pool = x.make(class);
            for (i, name) in [
                "CurrentValue",
                "MaxValue",
                "MinValue",
                "ActiveRegenerationRate",
                "OnIdleRegenerationRate",
                "RateRemainder",
            ]
            .into_iter()
            .enumerate()
            {
                x.set(pool, name, Value::Float(i as f32 + 2.5));
            }
            x.set(
                pool,
                "bHasPoolBeenFullSinceLastBeingDepleted",
                Value::Bool(true),
            );
            x.set(pool, "bIsAuthoritative", Value::Bool(false)); // Reset has no authority gate.
            let before = x.snapshot(pool);
            x.call("ResourcePool.ResetIdleTimer", pool, vec![]).unwrap();
            assert_eq!(x.value(pool, "PoolIdleDelayStartTime"), Value::Float(18.25));
            assert_eq!(x.snapshot(pool), before);
        }
    });
}

#[test]
fn non_shield_subclasses_stamp_and_no_op_without_other_pool_mutations() {
    run(|| {
        let mut x = Fx::new(ParityMode::Off);
        x.time(21.5);
        // NATIVE_RESOURCE_POOL_GAPS.md section 1.1: complete 5-class census; every non-ShieldResourcePool subclass
        // has an empty no-op hook, so ResetIdleTimer stamps PoolIdleDelayStartTime and leaves all other fields intact.
        for class in [
            "UnrecordedPool",
            "WillowGame.FurtherPool",
            "AmmoResourcePool",
        ] {
            let pool = x.make(class);
            let definition = x.make("Object");
            let provider = x.make("Object");
            x.set(pool, "Definition", Value::Object(Some(definition)));
            x.set(pool, "AssociatedProvider", Value::Object(Some(provider)));
            x.set(pool, "CurrentValue", Value::Float(4.5));
            x.set(
                pool,
                "bHasPoolBeenFullSinceLastBeingDepleted",
                Value::Bool(true),
            );
            let before = x.snapshot(pool);
            x.call("ResourcePool.ResetIdleTimer", pool, vec![]).unwrap();
            assert_eq!(x.value(pool, "PoolIdleDelayStartTime"), Value::Float(21.5));
            assert_eq!(x.snapshot(pool), before);
        }
    });
}

#[test]
fn time_reads_the_represented_world_and_unmodelled_world_refuses_before_mutation() {
    run(|| {
        let mut x = Fx::new(ParityMode::Off);
        let pool = x.make("ResourcePool");
        x.set(pool, "PoolIdleDelayStartTime", Value::Float(7.0));
        assert!(matches!(
            x.call("ResourcePool.GetTimeSeconds", pool, vec![]),
            Err(VmError::NotYet(_))
        ));
        assert!(matches!(
            x.call("ResourcePool.ResetIdleTimer", pool, vec![]),
            Err(VmError::NotYet(_))
        ));
        assert_eq!(x.value(pool, "PoolIdleDelayStartTime"), Value::Float(7.0));
        let world = x.time(6.75);
        assert_eq!(
            x.call("ResourcePool.GetTimeSeconds", pool, vec![]).unwrap(),
            Value::Float(6.75)
        );
        x.set(world, "TimeSeconds", Value::Float(9.25));
        assert_eq!(
            x.call("ResourcePool.GetTimeSeconds", pool, vec![]).unwrap(),
            Value::Float(9.25)
        );
        assert_eq!(x.value(pool, "PoolIdleDelayStartTime"), Value::Float(7.0));
        // A standalone VM needs an explicit no-world answer. Missing query/service is unknown, not absent.
        let mut vm = Vm::new(
            ObjectSpace::new(),
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            ParityMode::Off,
        );
        assert!(matches!(vm.world_time_seconds(), Err(VmError::NotYet(_))));
        vm.add_service(WorldTimeQuery(|_| Ok(None))).unwrap();
        assert_eq!(vm.world_time_seconds().unwrap(), 0.0);
        // Use that same explicit absence query for reset and GetTimeSeconds, without substituting a clock value.
        // Install an explicit absent query in x's existing query cell.
        *x.vm().service::<WorldTimeQuery>().unwrap().borrow_mut() = WorldTimeQuery(|_| Ok(None));
        assert_eq!(
            x.call("ResourcePool.GetTimeSeconds", pool, vec![]).unwrap(),
            Value::Float(0.0)
        );
        x.call("ResourcePool.ResetIdleTimer", pool, vec![]).unwrap();
        assert_eq!(x.value(pool, "PoolIdleDelayStartTime"), Value::Float(0.0));
    });
}

#[test]
fn delay_is_strict_f32_current_attribute_and_only_clears_a_passed_stamp() {
    run(|| {
        let mut x = Fx::new(ParityMode::Off); // No WorldInfo needed: caller supplies the time.
        let pool = x.make("ResourcePool");
        x.set(pool, "OnIdleRegenerationDelay", Value::Float(3.0));
        x.set(
            pool,
            "OnIdleRegenerationDelayBaseValue",
            Value::Float(300.0),
        );
        let before = x.snapshot(pool);
        for (stamp, now, passed, after) in [
            (10.0, 12.9, false, 10.0),
            (10.0, f32::from_bits(13.0_f32.to_bits() - 1), false, 10.0),
            (10.0, 13.0, true, 0.0),
            (0.0, -9.0, true, 0.0),
            (-2.0, -9.0, true, 0.0),
            (0.0, 0.0, true, 0.0),
            (f32::NAN, 0.0, true, 0.0),
            (10.0, f32::NAN, true, 0.0),
        ] {
            x.set(pool, "PoolIdleDelayStartTime", Value::Float(stamp));
            assert_eq!(
                x.call(
                    "ResourcePool.HasIdleDelayPassed",
                    pool,
                    vec![Value::Float(now)]
                )
                .unwrap(),
                Value::Bool(passed)
            );
            assert_eq!(x.value(pool, "PoolIdleDelayStartTime"), Value::Float(after));
            assert_eq!(x.snapshot(pool), before);
        }
        // At this magnitude the stored-float sum rounds 2^24 + 1 down to 2^24. A double sum would return false.
        x.set(pool, "PoolIdleDelayStartTime", Value::Float(16_777_216.0));
        x.set(pool, "OnIdleRegenerationDelay", Value::Float(1.0));
        assert_eq!(
            x.call(
                "ResourcePool.HasIdleDelayPassed",
                pool,
                vec![Value::Float(16_777_216.0)]
            )
            .unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            x.call(
                "ResourcePool.HasIdleDelayPassed",
                pool,
                vec![Value::Float(-100.0)]
            )
            .unwrap(),
            Value::Bool(true)
        );
    });
}

#[test]
fn shutdown_observes_authority_slot_order_and_stops_on_the_first_script_error() {
    run(|| {
        for fail in [false, true] {
            let mut x = Fx::new(ParityMode::Off);
            let manager = x.make("ResourcePoolManager");
            let mut pools = Vec::new();
            for i in 0..16 {
                let p = x.make("ResourcePool");
                x.fill(manager, i, p);
                pools.push(p);
            }
            let seen = Rc::new(RefCell::new(Vec::new()));
            let sink = seen.clone();
            let order = pools.clone();
            x.vm()
                .register_native(
                    "Object.Note()",
                    Rc::new(move |c| {
                        let pool = c.this.unwrap();
                        let i = order.iter().position(|p| *p == pool).unwrap();
                        // The slot still holds the pool during its script ShutDown.
                        assert_eq!(
                            ow_world::pools::slot(&c.vm.space, manager, i as u8)?,
                            Some(pool)
                        );
                        sink.borrow_mut().push(pool);
                        if fail && i == 4 {
                            return Err(super::super::access::error("invented shutdown failure"));
                        }
                        Ok(Value::None)
                    }),
                )
                .unwrap();
            for role in [0, 1, 2, 4] {
                x.set(manager, "Role", Value::Byte(role));
                x.call("ResourcePoolManager.ShutDown", manager, vec![])
                    .unwrap();
                assert!(seen.borrow().is_empty());
                assert_eq!(
                    ow_world::pools::pools_of(&x.vm().space, manager)
                        .unwrap()
                        .len(),
                    16
                );
            }
            x.set(manager, "Role", Value::Byte(3));
            let result = x.call("ResourcePoolManager.ShutDown", manager, vec![]);
            if fail {
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("invented shutdown failure")
                );
                assert_eq!(*seen.borrow(), pools[..5]);
                assert_eq!(
                    ow_world::pools::pools_of(&x.vm().space, manager)
                        .unwrap()
                        .iter()
                        .map(|(i, _)| *i)
                        .collect::<Vec<_>>(),
                    (4..16).collect::<Vec<_>>()
                );
                assert_eq!(x.value(pools[4], "Marker"), Value::Int(0));
            } else {
                result.unwrap();
                assert_eq!(*seen.borrow(), pools);
                assert!(
                    ow_world::pools::pools_of(&x.vm().space, manager)
                        .unwrap()
                        .is_empty()
                );
            }
            assert_eq!(x.value(pools[0], "Marker"), Value::Int(77));
        }
    });
}

#[test]
fn reference_keeps_its_stamp_and_existing_unbound_natives() {
    run(|| {
        let mut x = Fx::new(ParityMode::Reference);
        x.time(12.5);
        let pool = x.make("WillowGame.ShieldResourcePool");
        x.call("ResourcePool.ResetIdleTimer", pool, vec![]).unwrap();
        assert_eq!(x.value(pool, "PoolIdleDelayStartTime"), Value::Float(12.5));
        for key in [
            "ResourcePoolManager.ShutDown()",
            "ResourcePool.GetTimeSeconds()",
            "ResourcePool.HasIdleDelayPassed(float)",
        ] {
            assert!(!x.vm().has_native(key), "Reference binding changed: {key}");
        }
    });
}

/// NATIVE_MAYA9_AND_AFTER.md section 3.2, test 7 (lane IMPL-MAYA9-NATIVES): the shield's idle-reset hook.
mod shield_hook_tests {
    use super::*;

    /// A shield pool on a controller whose pawn wears a shield of mechanism `mechanism`, `bPrimed` = `primed`.
    fn shield_pool(x: &mut Fx, mechanism: u8, primed: bool) -> (ObjRef, ObjRef) {
        let pool = x.make("WillowGame.ShieldResourcePool");
        let definition = x.make("Object");
        let controller = x.make("Controller");
        let pawn = x.make("WillowGame.WillowPawn");
        let shield = x.make("WillowGame.WillowShield");
        let def = x.make("WillowGame.ShieldDefinition");
        x.set(pool, "Definition", Value::Object(Some(definition)));
        x.set(pool, "AssociatedProvider", Value::Object(Some(controller)));
        x.set(controller, "Pawn", Value::Object(Some(pawn)));
        x.set(pawn, "EquippedItems", Value::array(vec![Value::Object(Some(shield))]));
        x.set(shield, "ShieldDef", Value::Object(Some(def)));
        x.set(shield, "bPrimed", Value::Bool(primed));
        x.set(def, "ShieldPrimeMechanism", Value::Byte(mechanism));
        (pool, shield)
    }

    fn events(x: &mut Fx) -> Rc<RefCell<u32>> {
        let n = Rc::new(RefCell::new(0u32));
        let seen = n.clone();
        let f = x.vm().find_function("WillowGame.WillowShield.ShieldPrimedStateChanged").unwrap();
        x.vm()
            .register_native_for(f, Rc::new(move |_c: &mut ow_vm::api::NativeCall<'_>| {
                *seen.borrow_mut() += 1;
                Ok(Value::None)
            }))
            .unwrap();
        n
    }

    #[test]
    fn the_table_by_mechanism_with_its_edges_and_a_nan() {
        let nan = f32::NAN;
        // (mechanism, C, Min, Max, F) -> primed.
        let cases = [
            (1, 10.0, 0.0, 10.0, true, true),
            (1, 9.0, 0.0, 10.0, true, false),
            (2, 0.0, 0.0, 10.0, true, true),
            (2, 5.0, 0.0, 10.0, false, true),
            (2, 5.0, 0.0, 10.0, true, false),
            (3, 0.0, 0.0, 10.0, true, true),
            (3, 0.5, 0.0, 10.0, true, false),
            (4, nan, nan, nan, false, true),
            (5, 0.5, 0.0, 10.0, true, true),
            (5, 0.0, 0.0, 10.0, true, false),
            (6, 0.5, 0.0, 10.0, true, true),
            (6, 0.5, 0.0, 10.0, false, false),
            (1, nan, 0.0, 10.0, true, false),
            (3, nan, 0.0, 10.0, true, false),
            (5, nan, 0.0, 10.0, true, false),
            (0, 5.0, 0.0, 10.0, true, false),
            (7, 5.0, 0.0, 10.0, true, false),
        ];
        for (m, c, min, max, f, want) in cases {
            assert_eq!(primed(m, c, min, max, f), want, "{m} {c} {min} {max} {f}");
        }
    }

    #[test]
    fn a_change_writes_bprimed_and_raises_the_event_once() {
        run(|| {
            let mut x = Fx::new(ParityMode::Off);
            x.time(3.0);
            let n = events(&mut x);
            let (pool, shield) = shield_pool(&mut x, 4, false);
            x.call("ResourcePool.ResetIdleTimer", pool, vec![]).unwrap();
            assert_eq!(x.value(shield, "bPrimed"), Value::Bool(true));
            assert_eq!(*n.borrow(), 1);
            assert_eq!(x.value(pool, "PoolIdleDelayStartTime"), Value::Float(3.0), "the stamp");
            // No change: no event.
            x.call("ResourcePool.ResetIdleTimer", pool, vec![]).unwrap();
            assert_eq!(*n.borrow(), 1);
        });
    }

    #[test]
    fn no_definition_or_no_shield_does_nothing_after_the_stamp() {
        run(|| {
            let mut x = Fx::new(ParityMode::Off);
            x.time(4.0);
            let n = events(&mut x);
            let (pool, shield) = shield_pool(&mut x, 4, false);
            x.set(pool, "Definition", Value::Object(None));
            x.call("ResourcePool.ResetIdleTimer", pool, vec![]).unwrap();
            assert_eq!(x.value(shield, "bPrimed"), Value::Bool(false));
            let (pool, shield) = shield_pool(&mut x, 4, false);
            let pawn = {
                let c = get(x.vm(), pool, "AssociatedProvider").unwrap().unwrap();
                let Value::Object(Some(c)) = c else { panic!() };
                let Value::Object(Some(p)) = get(x.vm(), c, "Pawn").unwrap().unwrap() else { panic!() };
                p
            };
            x.set(pawn, "EquippedItems", Value::array(vec![]));
            x.call("ResourcePool.ResetIdleTimer", pool, vec![]).unwrap();
            assert_eq!(x.value(shield, "bPrimed"), Value::Bool(false));
            assert_eq!(x.value(pool, "PoolIdleDelayStartTime"), Value::Float(4.0));
            assert_eq!(*n.borrow(), 0);
        });
    }

    #[test]
    fn a_shield_without_a_definition_is_a_script_error_before_the_stamp() {
        run(|| {
            let mut x = Fx::new(ParityMode::Off);
            x.time(5.0);
            let (pool, shield) = shield_pool(&mut x, 4, false);
            x.set(shield, "ShieldDef", Value::Object(None));
            let before = x.value(pool, "PoolIdleDelayStartTime");
            let err = x.call("ResourcePool.ResetIdleTimer", pool, vec![]).unwrap_err();
            let VmError::Script { message, .. } = &err else { panic!("expected VmError::Script, got {err}") };
            assert!(message.contains(SHIELD_NO_DEFINITION), "{message}");
            assert_eq!(x.value(pool, "PoolIdleDelayStartTime"), before, "no stamp");
        });
    }

    #[test]
    fn shield_set_current_value_updates_primed_state_and_notifies_script() {
        run(|| {
            let mut x = Fx::new(ParityMode::Off);
            x.time(6.0);
            let (pool, shield) = shield_pool(&mut x, 4, false);
            let obj_c = x.vm().find_class("Engine.Object").unwrap();
            let res_prop = ow_object::layout::PropertyDecl::new(
                x.vm().space.names.intern("Resource"),
                ow_object::layout::PropKind::Object { class: obj_c },
            );
            let def_c = x.vm().space.classes.define("Test.PoolDef", Some(obj_c), vec![res_prop]).unwrap();
            let pdef = x.vm().space.alloc(def_c, "PDef", None, ow_object::heap::Origin::Runtime).unwrap();
            x.set(pool, "Definition", Value::Object(Some(pdef)));
            let n = events(&mut x);
            x.set(pool, "bIsAuthoritative", Value::Bool(true));
            x.set(pool, "MinValue", Value::Float(0.0));
            x.set(pool, "MaxValue", Value::Float(100.0));
            x.set(pool, "CurrentValue", Value::Float(50.0));
            // SetCurrentValue to 100.0 (full) -> mechanism 4 (Full) primes the shield and fires ShieldPrimedStateChanged.
            ow_world::pools::set_current(x.vm(), pool, 100.0).unwrap();
            assert_eq!(x.value(pool, "CurrentValue"), Value::Float(100.0));
            assert_eq!(x.value(pool, "PoolIdleDelayStartTime"), Value::Float(6.0));
            assert_eq!(x.value(shield, "bPrimed"), Value::Bool(true));
            assert_eq!(*n.borrow(), 1);
            // Missing ShieldDef refuses via ShieldHookPreflightOff BEFORE writing CurrentValue.
            x.set(shield, "ShieldDef", Value::Object(None));
            let err = ow_world::pools::set_current(x.vm(), pool, 25.0).unwrap_err();
            assert!(matches!(err, VmError::Script { .. }), "{err}");
            assert_eq!(x.value(pool, "CurrentValue"), Value::Float(100.0), "preflight refused before write");
        });
    }

    #[test]
    fn shield_preflight_preserves_early_exits_and_uses_prospective_vs_stored_value() {
        run(|| {
            // 1. Prospective clamped value for SetCurrentValue vs stored value for ResetIdleTimer:
            //    Mechanism 3 (c <= min): CurrentValue = 50, Min = 0, Max = 100, bPrimed = false.
            //    Leave WillowShield.ShieldPrimedStateChanged unbound (class code loaded) so preflight fails ONLY when
            //    bPrimed would change!
            let mut x = Fx::new(ParityMode::Off);
            x.time(8.0);
            let (pool, _shield) = shield_pool(&mut x, 3, false);
            let _ = x.vm().find_function("WillowGame.WillowShield.ShieldPrimedStateChanged").unwrap();
            let obj_c = x.vm().find_class("Engine.Object").unwrap();
            let res_prop = ow_object::layout::PropertyDecl::new(
                x.vm().space.names.intern("Resource"),
                ow_object::layout::PropKind::Object { class: obj_c },
            );
            let def_c = x.vm().space.classes.define("Test.PoolDef2", Some(obj_c), vec![res_prop]).unwrap();
            let pdef = x.vm().space.alloc(def_c, "PDef2", None, ow_object::heap::Origin::Runtime).unwrap();
            x.set(pool, "Definition", Value::Object(Some(pdef)));
            x.set(pool, "bIsAuthoritative", Value::Bool(true));
            x.set(pool, "MinValue", Value::Float(0.0));
            x.set(pool, "MaxValue", Value::Float(100.0));
            x.set(pool, "CurrentValue", Value::Float(50.0));
            let provider = match x.value(pool, "AssociatedProvider") {
                Value::Object(Some(o)) => o,
                other => panic!("expected provider, got {other:?}"),
            };
            let pawn = match x.value(provider, "Pawn") {
                Value::Object(Some(o)) => o,
                other => panic!("expected pawn, got {other:?}"),
            };

            // ResetIdleTimer uses stored CurrentValue (50 > 0) -> bPrimed stays false -> succeeds cleanly.
            x.call("ResourcePool.ResetIdleTimer", pool, vec![]).unwrap();
            assert_eq!(x.value(pool, "PoolIdleDelayStartTime"), Value::Float(8.0));

            // SetCurrentValue(40.0) uses prospective clamped 40.0 (> 0) -> bPrimed stays false -> succeeds cleanly.
            ow_world::pools::set_current(x.vm(), pool, 40.0).unwrap();
            assert_eq!(x.value(pool, "CurrentValue"), Value::Float(40.0));

            // SetCurrentValue(-10.0) clamps to prospective 0.0 (<= 0) -> bPrimed would change false -> true -> preflight
            // detects unbound ShieldPrimedStateChanged and refuses write-free BEFORE writing CurrentValue!
            let writes_before = x.vm().space.heap.committed_writes();
            let err = ow_world::pools::set_current(x.vm(), pool, -10.0).unwrap_err();
            assert!(
                matches!(err, VmError::NotYet(ref n) if n.missing == ow_core::Missing::NotPorted),
                "expected write-free NotPorted preflight on prospective prime change, got {err:?}"
            );
            assert_eq!(x.vm().space.heap.committed_writes(), writes_before);
            assert_eq!(x.value(pool, "CurrentValue"), Value::Float(40.0));

            // 2. Clean no-op early exit when EquippedItems[0] is wrong class (even if slotless stand-in): zero refusal.
            let slotless_other = x
                .vm()
                .space
                .alloc_stand_in(def_c, "WrongItemStandIn", ow_object::heap::Origin::Resource { package: 0, index: 7 })
                .unwrap();
            x.set(pawn, "EquippedItems", Value::array(vec![Value::Object(Some(slotless_other))]));
            ow_world::pools::set_current(x.vm(), pool, 0.0).unwrap();
            assert_eq!(x.value(pool, "CurrentValue"), Value::Float(0.0));
        });
    }

    #[test]
    fn shield_preflight_refuses_uncallable_script_primed_event_write_free() {
        use ow_object::layout::{PropKind, PropertyDecl};
        use ow_vm::api::{FunctionDecl, Vm};
        let mut vm = Vm::new(
            ow_object::heap::ObjectSpace::new(),
            ow_defs::DefStore::new_empty(),
            Rc::new(ow_attr::registry::AttributeSystem::new_empty()),
            ParityMode::Off,
        );
        vm.add_service(ow_world::pools::ResetIdleTimerOff(reset_idle_timer)).unwrap();
        vm.add_service(ow_world::pools::ShieldPostStampHookOff(shield_post_stamp_hook)).unwrap();
        vm.add_service(ow_world::pools::ShieldHookPreflightOff(shield_hook_preflight)).unwrap();

        let obj_c = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
        let o = PropKind::Object { class: obj_c };
        let b = PropKind::Byte { enum_: None };
        let decl = |vm: &mut Vm, name: &str, kind: PropKind| PropertyDecl::new(vm.space.names.intern(name), kind);
        let pdef_props = vec![decl(&mut vm, "bIsIntegerOnly", PropKind::Bool)];
        let pdef_c = vm.space.classes.define("Engine.ResourcePoolDefinition", Some(obj_c), pdef_props).unwrap();
        let sdef_props = vec![decl(&mut vm, "ShieldPrimeMechanism", b.clone())];
        let sdef_c = vm.space.classes.define("WillowGame.ShieldDefinition", Some(obj_c), sdef_props).unwrap();
        let shield_props = vec![
            decl(&mut vm, "ShieldDef", o.clone()),
            decl(&mut vm, "bPrimed", PropKind::Bool),
        ];
        let shield_c = vm.space.classes.define("WillowGame.WillowShield", Some(obj_c), shield_props).unwrap();
        let pawn_props = vec![decl(&mut vm, "EquippedItems", PropKind::Array(Box::new(o.clone())))];
        let pawn_c = vm.space.classes.define("WillowGame.WillowPawn", Some(obj_c), pawn_props).unwrap();
        let ctrl_props = vec![decl(&mut vm, "Pawn", o.clone())];
        let ctrl_c = vm.space.classes.define("Engine.Controller", Some(obj_c), ctrl_props).unwrap();
        let pool_props = vec![
            decl(&mut vm, "bIsAuthoritative", PropKind::Bool),
            decl(&mut vm, "Definition", o.clone()),
            decl(&mut vm, "AssociatedProvider", o.clone()),
            decl(&mut vm, "CurrentValue", PropKind::Float),
            decl(&mut vm, "MinValue", PropKind::Float),
            decl(&mut vm, "MaxValue", PropKind::Float),
            decl(&mut vm, "RateRemainder", PropKind::Float),
            decl(&mut vm, "PoolIdleDelayStartTime", PropKind::Float),
            decl(&mut vm, "bHasPoolBeenFullSinceLastBeingDepleted", PropKind::Bool),
        ];
        let pool_c = vm.space.classes.define("WillowGame.ShieldResourcePool", Some(obj_c), pool_props).unwrap();

        // Declare uncallable script `ShieldPrimedStateChanged` (no bytecode) on `WillowShield`.
        let bad_ev = FunctionDecl::script(
            ow_core::ObjectPath::parse("WillowGame.WillowShield.ShieldPrimedStateChanged").unwrap(),
        )
        .with_owner(shield_c);
        let bad_ev_id = vm.declare_function(bad_ev).unwrap();
        vm.declare_method(shield_c, "ShieldPrimedStateChanged", None, bad_ev_id).unwrap();

        let pdef = vm.instantiate(pdef_c, "PDef").unwrap();
        let sdef = vm.instantiate(sdef_c, "SDef").unwrap();
        let shield = vm.instantiate(shield_c, "Shield").unwrap();
        let pawn = vm.instantiate(pawn_c, "Pawn").unwrap();
        let ctrl = vm.instantiate(ctrl_c, "Ctrl").unwrap();
        let pool = vm.instantiate(pool_c, "SPool").unwrap();
        let set_p = |vm: &mut Vm, obj: ObjRef, name: &str, v: Value| {
            let cls = vm.space.heap.get(obj).unwrap().class;
            let p = vm.space.prop(cls, name).unwrap();
            vm.space.write(obj, ow_object::ids::PropAddr::scalar(p), v).unwrap();
        };
        set_p(&mut vm, sdef, "ShieldPrimeMechanism", Value::Byte(3));
        set_p(&mut vm, shield, "ShieldDef", Value::Object(Some(sdef)));
        set_p(&mut vm, shield, "bPrimed", Value::Bool(false));
        set_p(&mut vm, pawn, "EquippedItems", Value::array(vec![Value::Object(Some(shield))]));
        set_p(&mut vm, ctrl, "Pawn", Value::Object(Some(pawn)));
        set_p(&mut vm, pool, "bIsAuthoritative", Value::Bool(true));
        set_p(&mut vm, pool, "Definition", Value::Object(Some(pdef)));
        set_p(&mut vm, pool, "AssociatedProvider", Value::Object(Some(ctrl)));
        set_p(&mut vm, pool, "MinValue", Value::Float(0.0));
        set_p(&mut vm, pool, "MaxValue", Value::Float(100.0));
        set_p(&mut vm, pool, "CurrentValue", Value::Float(50.0));

        let writes = vm.space.heap.committed_writes();
        let err = ow_world::pools::set_current(&mut vm, pool, 0.0).unwrap_err();
        assert!(
            !matches!(err, VmError::NotYet(ref n) if ow_core::notyet::is_partial_writes(&n.what)),
            "refusal must be write-free (not partial-writes): {err:?}"
        );
        assert_eq!(vm.space.heap.committed_writes(), writes, "zero heap writes on uncallable script event");
        let p_cur = vm.space.prop(pool_c, "CurrentValue").unwrap();
        let p_primed = vm.space.prop(shield_c, "bPrimed").unwrap();
        assert_eq!(vm.space.read(pool, ow_object::ids::PropAddr::scalar(p_cur)).unwrap(), &Value::Float(50.0));
        assert_eq!(vm.space.read(shield, ow_object::ids::PropAddr::scalar(p_primed)).unwrap(), &Value::Bool(false));
    }

    #[test]
    fn fixed_array_properties_rejected_in_shield_stagger_and_perch() {
        use ow_object::layout::{PropKind, PropertyDecl};
        use ow_vm::api::Vm;
        let mut vm = Vm::new(
            ow_object::heap::ObjectSpace::new(),
            ow_defs::DefStore::new_empty(),
            Rc::new(ow_attr::registry::AttributeSystem::new_empty()),
            ParityMode::Off,
        );
        let obj_c = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
        let o = PropKind::Object { class: obj_c };
        let b = PropKind::Byte { enum_: None };
        let decl = |vm: &mut Vm, name: &str, kind: PropKind| PropertyDecl::new(vm.space.names.intern(name), kind);
        let stagger_fields = vec![decl(&mut vm, "bIsStaggered", PropKind::Bool)];
        let stagger_sid = vm
            .space
            .classes
            .define_struct("WillowGame.WillowAIPawn.StaggerStateData", None, stagger_fields)
            .unwrap();
        let wp_c = vm.space.classes.define("WillowGame.WillowPawn", Some(obj_c), vec![]).unwrap();
        let ai_props = vec![
            decl(&mut vm, "StaggerState", PropKind::Struct(stagger_sid)).with_array_dim(2),
            decl(&mut vm, "Role", b.clone()),
            decl(&mut vm, "PerchProjectile", o.clone()),
            decl(&mut vm, "bPerchAttached", PropKind::Bool).with_array_dim(2),
        ];
        let ai_c = vm.space.classes.define("WillowGame.WillowAIPawn", Some(wp_c), ai_props).unwrap();
        let pawn = vm.instantiate(ai_c, "BadArrAI").unwrap();
        let err_stagger = is_staggered(&vm, pawn).unwrap_err();
        assert!(matches!(err_stagger, VmError::Script { .. }), "expected Script on array_dim=2 StaggerState: {err_stagger:?}");
        let err_perch = drop_combat_perch(&mut vm, pawn).unwrap_err();
        assert!(matches!(err_perch, VmError::Script { .. }), "expected Script on array_dim=2 bPerchAttached: {err_perch:?}");

        let pool_props = vec![
            decl(&mut vm, "CurrentValue", PropKind::Float).with_array_dim(2),
            decl(&mut vm, "MinValue", PropKind::Float),
            decl(&mut vm, "MaxValue", PropKind::Float),
            decl(&mut vm, "bHasPoolBeenFullSinceLastBeingDepleted", PropKind::Bool),
        ];
        let pool_c = vm.space.classes.define("WillowGame.ShieldResourcePool", Some(obj_c), pool_props).unwrap();
        let pool = vm.instantiate(pool_c, "BadArrPool").unwrap();
        let err_shield = shield_hook_preflight(&vm, pool, None).unwrap_err();
        assert!(matches!(err_shield, VmError::Script { .. }), "expected Script on array_dim=2 CurrentValue: {err_shield:?}");
    }

    /// Real cooked `WillowGame.upk` declares `WillowPawn.EquippedItems` with `array_dim = 4` (slot 0 = shield);
    /// `shield_plan` reads slot 0 cleanly on `array_dim = 4` and rejects `array_dim = 0`.
    #[test]
    fn equipped_items_fixed_array_dim_4_succeeds_and_dim_0_rejected() {
        use ow_object::layout::{PropKind, PropertyDecl};
        use ow_vm::api::Vm;

        let build = |equipped_dim: i32| {
            let mut vm = Vm::new(
                ow_object::heap::ObjectSpace::new(),
                ow_defs::DefStore::new_empty(),
                Rc::new(ow_attr::registry::AttributeSystem::new_empty()),
                ParityMode::Off,
            );
            let obj_c = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
            let o = PropKind::Object { class: obj_c };
            let decl = |vm: &mut Vm, name: &str, kind: PropKind| PropertyDecl::new(vm.space.names.intern(name), kind);
            let pdef_c = vm.space.classes.define("WillowGame.ResourcePoolDefinition", Some(obj_c), vec![]).unwrap();
            let sdef_props = vec![decl(&mut vm, "ShieldPrimeMechanism", PropKind::Byte { enum_: None })];
            let sdef_c = vm.space.classes.define("WillowGame.ShieldDefinition", Some(obj_c), sdef_props).unwrap();
            let shield_props = vec![
                decl(&mut vm, "ShieldDef", o.clone()),
                decl(&mut vm, "bPrimed", PropKind::Bool),
            ];
            let shield_c = vm.space.classes.define("WillowGame.WillowShield", Some(obj_c), shield_props).unwrap();
            let pawn_props = vec![decl(&mut vm, "EquippedItems", o.clone()).with_array_dim(equipped_dim)];
            let pawn_c = vm.space.classes.define("WillowGame.WillowPawn", Some(obj_c), pawn_props).unwrap();
            let ctrl_props = vec![decl(&mut vm, "Pawn", o.clone())];
            let ctrl_c = vm.space.classes.define("Engine.Controller", Some(obj_c), ctrl_props).unwrap();
            let pool_props = vec![
                decl(&mut vm, "bIsAuthoritative", PropKind::Bool),
                decl(&mut vm, "Definition", o.clone()),
                decl(&mut vm, "AssociatedProvider", o.clone()),
                decl(&mut vm, "CurrentValue", PropKind::Float),
                decl(&mut vm, "MinValue", PropKind::Float),
                decl(&mut vm, "MaxValue", PropKind::Float),
                decl(&mut vm, "bHasPoolBeenFullSinceLastBeingDepleted", PropKind::Bool),
            ];
            let pool_c = vm.space.classes.define("WillowGame.ShieldResourcePool", Some(obj_c), pool_props).unwrap();

            let pdef = vm.instantiate(pdef_c, "PDef").unwrap();
            let sdef = vm.instantiate(sdef_c, "SDef").unwrap();
            let shield = vm.instantiate(shield_c, "Shield").unwrap();
            let pawn = vm.instantiate(pawn_c, "Pawn").unwrap();
            let ctrl = vm.instantiate(ctrl_c, "Ctrl").unwrap();
            let pool = vm.instantiate(pool_c, "SPool").unwrap();
            let set_p = |vm: &mut Vm, obj: ObjRef, name: &str, v: Value| {
                let cls = vm.space.heap.get(obj).unwrap().class;
                let p = vm.space.prop(cls, name).unwrap();
                vm.space.write(obj, ow_object::ids::PropAddr::scalar(p), v).unwrap();
            };
            set_p(&mut vm, sdef, "ShieldPrimeMechanism", Value::Byte(3));
            set_p(&mut vm, shield, "ShieldDef", Value::Object(Some(sdef)));
            set_p(&mut vm, shield, "bPrimed", Value::Bool(false));
            if equipped_dim >= 1 {
                set_p(&mut vm, pawn, "EquippedItems", Value::Object(Some(shield)));
            }
            set_p(&mut vm, ctrl, "Pawn", Value::Object(Some(pawn)));
            set_p(&mut vm, pool, "bIsAuthoritative", Value::Bool(true));
            set_p(&mut vm, pool, "Definition", Value::Object(Some(pdef)));
            set_p(&mut vm, pool, "AssociatedProvider", Value::Object(Some(ctrl)));
            set_p(&mut vm, pool, "MinValue", Value::Float(0.0));
            set_p(&mut vm, pool, "MaxValue", Value::Float(100.0));
            set_p(&mut vm, pool, "CurrentValue", Value::Float(50.0));
            (vm, pool, shield)
        };

        // array_dim = 4 (real cooked WillowGame.upk layout): succeeds on slot 0 and plans bPrimed = true.
        let (mut vm, pool, shield) = build(4);
        assert_eq!(shield_plan(&vm, pool, Some(0.0)).unwrap(), Some((shield, true)));
        // Empty slot 0 on array_dim = 4 -> clean Ok(None) no-op.
        let p_ctrl = vm.space.prop(vm.space.heap.get(pool).unwrap().class, "AssociatedProvider").unwrap();
        let Value::Object(Some(ctrl)) = *vm.space.read(pool, ow_object::ids::PropAddr::scalar(p_ctrl)).unwrap() else {
            panic!();
        };
        let p_pawn = vm.space.prop(vm.space.heap.get(ctrl).unwrap().class, "Pawn").unwrap();
        let Value::Object(Some(pawn)) = *vm.space.read(ctrl, ow_object::ids::PropAddr::scalar(p_pawn)).unwrap() else {
            panic!();
        };
        let p_eq = vm.space.prop(vm.space.heap.get(pawn).unwrap().class, "EquippedItems").unwrap();
        vm.space.write(pawn, ow_object::ids::PropAddr::scalar(p_eq), Value::Object(None)).unwrap();
        assert_eq!(shield_plan(&vm, pool, Some(0.0)).unwrap(), None);

        // array_dim = 0 is rejected at class definition (BadArrayDim), reinforcing shield_read_slot0's >= 1 invariant.
        let mut space = ow_object::heap::ObjectSpace::new();
        let obj_c = space.classes.define("Core.Object", None, vec![]).unwrap();
        let bad_eq = PropertyDecl::new(space.names.intern("EquippedItems"), PropKind::Object { class: obj_c }).with_array_dim(0);
        let err = space.classes.define("WillowGame.WillowPawn", Some(obj_c), vec![bad_eq]).unwrap_err();
        assert!(format!("{err:?}").contains("BadArrayDim"), "{err:?}");
    }
}

/// NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md §3.1 & hub ruling R2: duplicate-resource `CreatePool`
/// (`bReinitializeExistingPool = false`), `NextPoolGUID` invariance, and opt-in 16-slot overflow headless stand-in.
mod r2_overflow_and_duplicate_tests {
    use super::*;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};

    fn overflow_engine() -> Vec<u8> {
        let mut t = ScriptToy::new(&["Int", "Byte", "Float", "Bool", "Object", "Class", "Array", "Struct", "ScriptStruct"]);
        let object = t.class("Object", 0);
        let actor = t.class("Actor", object);
        t.prop("Byte", actor, "Role", 0, 0);
        t.prop("Bool", actor, "bStatic", 0, 0);
        t.prop("Bool", actor, "bNoDelete", 0, 0);
        t.prop("Bool", actor, "bCollideWorld", 0, 0);
        t.prop("Bool", actor, "bCollideWhenPlacing", 0, 0);
        t.prop("Bool", actor, "bCollideActors", 0, 0);
        t.prop("Bool", actor, "bShouldBaseAtStartup", 0, 0);
        t.prop("Float", actor, "CreationTime", 0, 0);
        t.prop("Object", actor, "Owner", 0, actor);
        t.prop("Object", actor, "Instigator", 0, actor);
        t.prop("Object", actor, "WorldInfo", 0, actor);
        t.prop("Object", actor, "Base", 0, actor);
        toy_array_of(&mut t, actor, "Components", "Object", object);
        toy_array_of(&mut t, actor, "AllComponents", "Object", object);
        let vec_ty = toy_struct(&mut t, object, "Vector", None);
        for axis in ["X", "Y", "Z"] {
            t.prop("Float", vec_ty, axis, 0, 0);
        }
        let rot_ty = toy_struct(&mut t, object, "Rotator", None);
        for axis in ["Pitch", "Yaw", "Roll"] {
            t.prop("Int", rot_ty, axis, 0, 0);
        }
        t.prop("Struct", actor, "Location", 0, vec_ty);
        t.prop("Struct", actor, "Rotation", 0, rot_ty);
        let world_info = t.class("WorldInfo", actor);
        t.prop("Byte", world_info, "NetMode", 0, 0);
        t.prop("Float", world_info, "TimeSeconds", 0, 0);
        let res = t.class("ResourceDefinition", object);
        t.prop_tail("Class", res, "DefaultResourcePoolClass", 0, &ints(&[object, object]));
        t.prop("Bool", res, "bIntegerOnlyUpdates", 0, 0);
        let def = t.class("ResourcePoolDefinition", object);
        t.prop("Object", def, "Resource", 0, res);
        let pool = t.class("ResourcePool", object);
        t.prop("Byte", pool, "PoolGUID", 0, 0);
        t.prop("Object", pool, "Definition", 0, def);
        t.prop("Object", pool, "AssociatedProvider", 0, object);
        t.prop("Bool", pool, "bIsAuthoritative", 0, 0);
        t.function(
            pool,
            "InitializeAuthoritative",
            &[Param { type_ref: def, ..Param::new("Object", "InDef") }, Param { type_ref: object, ..Param::new("Object", "InOwner") }],
            None,
            &[],
            &FunctionSpec::new(NATIVE, "InitializeAuthoritative"),
            |_| None,
        );
        // Set Definition inside native hook to keep pool Definition populated for duplicate detection.
        let manager = t.class("ResourcePoolManager", actor);
        t.prop("Byte", manager, "NextPoolGUID", 0, 0);
        let payload = property_payload(&t.none, 16, 0, &ints(&[pool]));
        let mut slots = Export::new(t.import("ObjectProperty"), "ResourcePools", payload);
        slots.outer = manager;
        t.p.add_export_with(slots);
        let pref = toy_struct(&mut t, object, "ResourcePoolReference", None);
        t.prop("Object", pref, "PoolManager", 0, manager);
        t.prop("Byte", pref, "PoolIndexInManager", 0, 0);
        t.prop("Byte", pref, "PoolGUID", 0, 0);
        t.prop("Object", pref, "Data", 0, pool);
        let char_cls = t.class("CharacterClass", object);
        toy_array_of(&mut t, char_cls, "ResourcePools", "Object", def);
        t.prop("Object", char_cls, "AccuracyPoolDefinition", 0, def);
        t.prop("Object", char_cls, "OffHandAccuracyPoolDefinition", 0, def);
        let controller = t.class("Controller", actor);
        t.prop("Object", controller, "ResourcePoolManager", 0, manager);
        t.prop("Struct", controller, "AccuracyPool", 0, pref);
        t.prop("Struct", controller, "OffHandAccuracyPool", 0, pref);
        t.p.build()
    }

    struct OverflowFx {
        world: World,
        _dir: crate::run::tests::Dir,
    }

    impl OverflowFx {
        fn new(mode: ParityMode) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "ow-pool-r2-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let bytes = overflow_engine();
            let defs = DefStore::from_synthetic(&dir, &[("Engine.upk", &bytes)], IdentityPolicy::FirstInScanOrder, mode).unwrap();
            let vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
            let snapshot = BalanceSnapshot::new(
                Playthrough::NORMAL,
                OpLevel::NONE,
                PlayerCount::SINGLE,
                ExpLevel::new(1),
                GameStage(1),
                AwesomeLevel::new(0),
                LevelCapUpgrades::ALL,
            )
            .unwrap();
            let mut world = World::new(vm, BalanceState::new(snapshot), &[&crate::hit::Pack]).unwrap();
            let wi_cls = world.vm.find_class("Engine.WorldInfo").unwrap();
            let wi = ow_vm::interp::instantiate_from_defaults(&mut world.vm, wi_cls).unwrap();
            world.actors().borrow_mut().place_world_info(wi).unwrap();
            let mgr_cdo = world.vm.defs.class_default(&mut world.vm.space, "Engine.ResourcePoolManager").unwrap();
            set_required(&mut world.vm, mgr_cdo, "Role", Value::Byte(ROLE_AUTHORITY), "test").unwrap();
            // Bind InitializeAuthoritative to write Definition onto the pool.
            let f = world.vm.find_function("Engine.ResourcePool.InitializeAuthoritative").unwrap();
            world
                .vm
                .register_native_for(
                    f,
                    Rc::new(|c: &mut ow_vm::api::NativeCall<'_>| {
                        let pool = c.this.unwrap();
                        let def = c.arg(0)?.clone();
                        set_required(c.vm, pool, "Definition", def, "test")?;
                        Ok(Value::None)
                    }),
                )
                .unwrap();
            Self { world, _dir: crate::run::tests::Dir(dir) }
        }

        fn make(&mut self, name: &str) -> ObjRef {
            let c = self.world.vm.find_class(&format!("Engine.{name}")).unwrap();
            ow_vm::interp::instantiate_from_defaults(&mut self.world.vm, c).unwrap()
        }

        fn make_pool_def(&mut self) -> (ObjRef, ObjRef) {
            let pool_cls = self.world.vm.find_class("Engine.ResourcePool").unwrap();
            let res = self.make("ResourceDefinition");
            set_required(&mut self.world.vm, res, "DefaultResourcePoolClass", Value::Class(Some(pool_cls)), "test").unwrap();
            let def = self.make("ResourcePoolDefinition");
            set_required(&mut self.world.vm, def, "Resource", Value::Object(Some(res)), "test").unwrap();
            (def, res)
        }
    }

    #[test]
    fn duplicate_resource_leaves_pool_and_next_guid_untouched_and_writes_invalid_ref() {
        run(|| {
            let mut x = OverflowFx::new(ParityMode::Off);
            let ctrl = x.make("Controller");
            set_required(&mut x.world.vm, ctrl, "Role", Value::Byte(ROLE_AUTHORITY), "test").unwrap();
            let (def1, res1) = x.make_pool_def();
            let def1_dup = x.make("ResourcePoolDefinition");
            set_required(&mut x.world.vm, def1_dup, "Resource", Value::Object(Some(res1)), "test").unwrap();
            let cls = x.make("CharacterClass");
            set_required(&mut x.world.vm, cls, "ResourcePools", Value::array(vec![Value::Object(Some(def1)), Value::Object(Some(def1_dup))]), "test").unwrap();
            set_required(&mut x.world.vm, cls, "AccuracyPoolDefinition", Value::Object(Some(def1_dup)), "test").unwrap();
            apply_class_starting_values(&mut x.world.vm, ctrl, Some(cls)).unwrap();
            let mgr = object(&mut x.world.vm, ctrl, "ResourcePoolManager").unwrap().unwrap();
            let pools = ow_world::pools::pools_of(&x.world.vm.space, mgr).unwrap();
            assert_eq!(pools.len(), 1, "only first pool created");
            assert_eq!(get(&mut x.world.vm, mgr, "NextPoolGUID").unwrap(), Some(Value::Byte(1)), "NextPoolGUID not incremented for duplicates");
            let acc_v = get(&mut x.world.vm, ctrl, "AccuracyPool").unwrap().unwrap();
            assert_eq!(ow_world::pools::read_ref(&x.world.vm.space, &acc_v).unwrap(), ow_world::pools::PoolRef::INVALID);
        });
    }

    #[test]
    fn sixteen_slot_overflow_requires_r2_opt_in_and_returns_invalid_ref_when_enabled() {
        run(|| {
            let mut x = OverflowFx::new(ParityMode::Off);
            let ctrl = x.make("Controller");
            set_required(&mut x.world.vm, ctrl, "Role", Value::Byte(ROLE_AUTHORITY), "test").unwrap();
            let mut defs = Vec::new();
            for _ in 0..17 {
                defs.push(x.make_pool_def().0);
            }
            let cls = x.make("CharacterClass");
            set_required(
                &mut x.world.vm,
                cls,
                "ResourcePools",
                Value::array(defs[..16].iter().map(|&d| Value::Object(Some(d))).collect()),
                "test",
            )
            .unwrap();
            set_required(&mut x.world.vm, cls, "AccuracyPoolDefinition", Value::Object(Some(defs[16])), "test").unwrap();
            // Without R2 opt-in: refuses with NotPorted before any writes.
            let before_writes = x.world.vm.space.heap.committed_writes();
            let err = apply_class_starting_values(&mut x.world.vm, ctrl, Some(cls)).unwrap_err();
            let VmError::NotYet(n) = &err else { panic!("expected NotYet, got {err}") };
            assert_eq!((n.missing, n.record), (ow_core::Missing::NotPorted, RECORD_POOL_PERCH_CLOSURES));
            assert_eq!(x.world.vm.space.heap.committed_writes(), before_writes, "zero writes before refusal");

            // A 17th entry that IS a duplicate of slot 0 does NOT overflow and succeeds even without R2!
            let cls_dup = x.make("CharacterClass");
            set_required(
                &mut x.world.vm,
                cls_dup,
                "ResourcePools",
                Value::array(defs[..16].iter().map(|&d| Value::Object(Some(d))).collect()),
                "test",
            )
            .unwrap();
            set_required(&mut x.world.vm, cls_dup, "AccuracyPoolDefinition", Value::Object(Some(defs[0])), "test").unwrap();
            apply_class_starting_values(&mut x.world.vm, ctrl, Some(cls_dup)).unwrap();
            let mgr = object(&mut x.world.vm, ctrl, "ResourcePoolManager").unwrap().unwrap();
            assert_eq!(ow_world::pools::pools_of(&x.world.vm.space, mgr).unwrap().len(), 16);
            assert_eq!(get(&mut x.world.vm, mgr, "NextPoolGUID").unwrap(), Some(Value::Byte(16)));

            // Enable R2 opt-in: 17th distinct pool logs harness input line, leaves 16 slots & NextPoolGUID untouched,
            // and writes PoolRef::INVALID to AccuracyPool.
            enable_headless_pool_overflow_warning(&mut x.world.vm).unwrap();
            apply_class_starting_values(&mut x.world.vm, ctrl, Some(cls)).unwrap();
            let mgr = object(&mut x.world.vm, ctrl, "ResourcePoolManager").unwrap().unwrap();
            assert_eq!(ow_world::pools::pools_of(&x.world.vm.space, mgr).unwrap().len(), 16);
            assert_eq!(get(&mut x.world.vm, mgr, "NextPoolGUID").unwrap(), Some(Value::Byte(32)), "16 more GUIDs spent, not 17");
            let acc_v = get(&mut x.world.vm, ctrl, "AccuracyPool").unwrap().unwrap();
            assert_eq!(ow_world::pools::read_ref(&x.world.vm.space, &acc_v).unwrap(), ow_world::pools::PoolRef::INVALID);
            assert!(x.world.vm.log.iter().any(|l| l == POOL_OVERFLOW_HEADLESS_LINE));

            // Reference rejects enabling R2.
            let mut ref_fx = OverflowFx::new(ParityMode::Reference);
            assert!(enable_headless_pool_overflow_warning(&mut ref_fx.world.vm).is_err());
        });
    }

    /// Sol r1 Finding 5:
    /// (a) a decode-skipped `ResourcePools` array on the starting-values class refuses write-free `NotRead` BEFORE
    ///     deleting existing pools on an authoritative manager;
    /// (b) non-authoritative or absent/unspawnable managers do NOT eagerly load cold pool definition handles.
    #[test]
    fn sol_r1_finding5_skipped_resource_pools_preserves_pools_and_non_authoritative_skips_cold_loads() {
        run(|| {
            use ow_package::testkit::PackageBuilder;

            let dir = std::env::temp_dir().join(format!(
                "ow-pool-f5-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let engine_bytes = overflow_engine();
            let starting_bytes = {
                let mut p = PackageBuilder::new_empty();
                let engine = p.add_import("Core", "Package", 0, "Engine");
                let char_cls = p.add_import("Core", "Class", engine, "CharacterClass");
                let def_cls = p.add_import("Core", "Class", engine, "ResourcePoolDefinition");
                let none = p.none();

                // Cold pool definition export (remains unloaded unless eagerly touched).
                let mut def_body = ints(&[0]);
                def_body.extend_from_slice(&none);
                let cold_def = p.add_export(def_cls, "ColdPoolDef", def_body);

                // CharacterClass whose ResourcePools tag is malformed (count=1, 1 trailing byte) -> decode-skipped.
                let mut skipped_body = ints(&[0]);
                skipped_body.extend(p.tag("ResourcePools", "ArrayProperty", &[1, 0, 0, 0, 0xFF]));
                skipped_body.extend_from_slice(&none);
                p.add_export(char_cls, "SkippedClass", skipped_body);

                // CharacterClass referencing the cold pool definition in both ResourcePools and AccuracyPoolDefinition.
                let mut cold_body = ints(&[0]);
                cold_body.extend(p.array_tag("ResourcePools", 1, &ints(&[cold_def])));
                cold_body.extend(p.object_tag("AccuracyPoolDefinition", cold_def));
                cold_body.extend_from_slice(&none);
                p.add_export(char_cls, "ColdClass", cold_body);

                p.build()
            };
            let defs = DefStore::from_synthetic(
                &dir,
                &[("Engine.upk", &engine_bytes), ("GD_Starting.upk", &starting_bytes)],
                IdentityPolicy::FirstInScanOrder,
                ParityMode::Off,
            )
            .unwrap();
            let vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
            let snapshot = BalanceSnapshot::new(
                Playthrough::NORMAL,
                OpLevel::NONE,
                PlayerCount::SINGLE,
                ExpLevel::new(1),
                GameStage(1),
                AwesomeLevel::new(0),
                LevelCapUpgrades::ALL,
            )
            .unwrap();
            let mut world = World::new(vm, BalanceState::new(snapshot), &[&crate::hit::Pack]).unwrap();
            let _dir = crate::run::tests::Dir(dir);
            let wi_cls = world.vm.find_class("Engine.WorldInfo").unwrap();
            let wi = ow_vm::interp::instantiate_from_defaults(&mut world.vm, wi_cls).unwrap();
            world.actors().borrow_mut().place_world_info(wi).unwrap();
            let mgr_cdo = world.vm.defs.class_default(&mut world.vm.space, "Engine.ResourcePoolManager").unwrap();
            set_required(&mut world.vm, mgr_cdo, "Role", Value::Byte(ROLE_AUTHORITY), "test").unwrap();

            // (a) Skipped ResourcePools must refuse write-free BEFORE deleting existing pools.
            let ctrl_cls = world.vm.find_class("Engine.Controller").unwrap();
            let mgr_cls = world.vm.find_class("Engine.ResourcePoolManager").unwrap();
            let pool_cls = world.vm.find_class("Engine.ResourcePool").unwrap();
            let ctrl = ow_vm::interp::instantiate_from_defaults(&mut world.vm, ctrl_cls).unwrap();
            let mgr = ow_vm::interp::instantiate_from_defaults(&mut world.vm, mgr_cls).unwrap();
            let existing = ow_vm::interp::instantiate_from_defaults(&mut world.vm, pool_cls).unwrap();
            set_required(&mut world.vm, ctrl, "Role", Value::Byte(ROLE_AUTHORITY), "test").unwrap();
            set_required(&mut world.vm, mgr, "Role", Value::Byte(ROLE_AUTHORITY), "test").unwrap();
            set_required(&mut world.vm, ctrl, "ResourcePoolManager", Value::Object(Some(mgr)), "test").unwrap();
            let rp_mgr_prop = world.vm.space.prop(mgr_cls, "ResourcePools").unwrap();
            world
                .vm
                .space
                .write(mgr, PropAddr::element(rp_mgr_prop, 0), Value::Object(Some(existing)))
                .unwrap();

            let skipped_path = ow_core::ObjectPath::parse("GD_Starting.SkippedClass").unwrap();
            let skipped_cls = world.vm.defs.find(&mut world.vm.space, &skipped_path).unwrap().unwrap();
            let cc_cls = world.vm.space.heap.get(skipped_cls).unwrap().class;
            let rp_cc_prop = world.vm.space.prop(cc_cls, "ResourcePools").unwrap();
            assert!(
                world.vm.defs.is_skipped_or_inherited(&world.vm.space, skipped_cls, rp_cc_prop),
                "fixture must decode-skip ResourcePools"
            );

            let before_writes = world.vm.space.heap.committed_writes();
            let err = apply_class_starting_values(&mut world.vm, ctrl, Some(skipped_cls)).unwrap_err();
            match err {
                VmError::NotYet(n) => {
                    assert_eq!(n.missing, ow_core::Missing::NotRead, "{n:?}");
                    assert!(!ow_core::notyet::is_partial_writes(&n.what), "must be write-free: {n}");
                    assert!(n.what.contains("ResourcePools"), "{n}");
                }
                other => panic!("expected write-free NotRead on skipped ResourcePools, got {other:?}"),
            }
            assert_eq!(world.vm.space.heap.committed_writes(), before_writes, "zero writes on skipped ResourcePools");
            let remaining = ow_world::pools::pools_of(&world.vm.space, mgr).unwrap();
            assert_eq!(remaining, vec![(0, existing)], "existing pool must NOT be deleted");

            // (b) Non-authoritative manager & absent/unspawnable manager must NOT eagerly load ColdPoolDef.
            let cold_path = ow_core::ObjectPath::parse("GD_Starting.ColdClass").unwrap();
            let cold_cls = world.vm.defs.find(&mut world.vm.space, &cold_path).unwrap().unwrap();
            let cold_def = object(&mut world.vm, cold_cls, "AccuracyPoolDefinition").unwrap().unwrap();
            assert!(world.vm.defs.is_unloaded(&world.vm.space, cold_def), "ColdPoolDef starts unloaded");

            let non_auth_ctrl = ow_vm::interp::instantiate_from_defaults(&mut world.vm, ctrl_cls).unwrap();
            let non_auth_mgr = ow_vm::interp::instantiate_from_defaults(&mut world.vm, mgr_cls).unwrap();
            set_required(&mut world.vm, non_auth_ctrl, "Role", Value::Byte(1), "test").unwrap();
            set_required(&mut world.vm, non_auth_mgr, "Role", Value::Byte(1), "test").unwrap();
            set_required(&mut world.vm, non_auth_ctrl, "ResourcePoolManager", Value::Object(Some(non_auth_mgr)), "test")
                .unwrap();

            let loads_before = world.vm.defs.load_transitions() + world.vm.class_code_loads();
            apply_class_starting_values(&mut world.vm, non_auth_ctrl, Some(cold_cls)).unwrap();
            assert_eq!(
                world.vm.defs.load_transitions() + world.vm.class_code_loads(),
                loads_before,
                "non-authoritative manager must not load ColdPoolDef"
            );
            assert!(world.vm.defs.is_unloaded(&world.vm.space, cold_def), "ColdPoolDef stays unloaded");

            // Also test absent/unspawnable manager (controller Role = 1, ResourcePoolManager = None).
            let absent_ctrl = ow_vm::interp::instantiate_from_defaults(&mut world.vm, ctrl_cls).unwrap();
            set_required(&mut world.vm, absent_ctrl, "Role", Value::Byte(1), "test").unwrap();
            let loads_before = world.vm.defs.load_transitions() + world.vm.class_code_loads();
            apply_class_starting_values(&mut world.vm, absent_ctrl, Some(cold_cls)).unwrap();
            assert_eq!(
                world.vm.defs.load_transitions() + world.vm.class_code_loads(),
                loads_before,
                "absent/unspawnable manager must not load ColdPoolDef"
            );
            assert!(world.vm.defs.is_unloaded(&world.vm.space, cold_def), "ColdPoolDef still unloaded");
        });
    }
}
