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
fn shield_and_unknown_hooks_refuse_after_the_stamp_without_other_pool_mutations() {
    run(|| {
        let mut x = Fx::new(ParityMode::Off);
        x.time(21.5);
        // The Engine decoy `AmmoResourcePool` refuses: only the installed package's identity is recorded.
        // The shield's hook has its rule now (lane IMPL-MAYA9-NATIVES): `shield_hook_tests`.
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
            let err = x
                .call("ResourcePool.ResetIdleTimer", pool, vec![])
                .unwrap_err();
            // Typed: the note leaves these hooks unread, so the kind is NotRead (review r1 of #482).
            let VmError::NotYet(n) = &err else { panic!("a NotYet: {err}") };
            assert_eq!(n.missing, ow_core::Missing::NotRead, "{err}");
            assert_eq!(n.record, RECORD, "{err}");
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
    fn a_shield_without_a_definition_is_refused_before_the_stamp() {
        run(|| {
            let mut x = Fx::new(ParityMode::Off);
            x.time(5.0);
            let (pool, shield) = shield_pool(&mut x, 4, false);
            x.set(shield, "ShieldDef", Value::Object(None));
            let before = x.value(pool, "PoolIdleDelayStartTime");
            let err = x.call("ResourcePool.ResetIdleTimer", pool, vec![]).unwrap_err();
            let VmError::NotYet(n) = &err else { panic!("{err}") };
            assert_eq!((n.missing.clone(), &*n.what), (ow_core::Missing::NotRead, SHIELD_NO_DEFINITION));
            assert_eq!(x.value(pool, "PoolIdleDelayStartTime"), before, "no stamp");
        });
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
}
