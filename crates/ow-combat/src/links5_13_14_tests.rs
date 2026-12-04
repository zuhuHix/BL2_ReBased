//! NATIVE_LINKS_5_13_14_TAIL.md section 10, tests 1 to 7, on invented classes (AGENTS.md rule 9: the class and field
//! names are the packages'; every value is invented). AI-assisted (Antigravity / Claude Opus 5.5).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_attr::api::AttrWorld;
use ow_core::{Missing, PackageName};
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::Origin;
use ow_object::ids::StructId;
use ow_object::layout::PropertyDecl;
use ow_package::testkit::reflect::{ClassBodySpec, class_body};
use ow_package::testkit::script::ScriptToy;
use ow_package::testkit::{Export, ints};

use super::*;

struct Fx {
    vm: Vm,
    balance_state: StructId,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn fx_in(mode: ParityMode) -> Fx {
    fx_with(mode, PropKind::Float)
}

/// The fixture with `WillowPlayerController`'s `AttackInjuredMeleeDamageModifier` declared as `melee`.
fn fx_with(mode: ParityMode, melee: PropKind) -> Fx {
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), mode);
    let props = vec![];
    let object = vm.space.classes.define("Core.Object", None, props).unwrap();
    let o = PropKind::Object { class: object };
    let archetype = decl(&mut vm, "ObjectArchetype", o.clone());
    let props = vec![archetype];
    let actor = vm.space.classes.define("Engine.Actor", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "ControllerList", o.clone())];
    vm.space.classes.define("Engine.WorldInfo", Some(actor), props).unwrap();
    let props = vec![
        decl(&mut vm, "NextController", o.clone()),
        decl(&mut vm, "ResourcePoolManager", o.clone()),
        decl(&mut vm, "Pawn", o.clone()),
    ];
    let controller = vm.space.classes.define("Engine.Controller", Some(actor), props).unwrap();
    vm.space.classes.define("WillowGame.WillowMind", Some(controller), vec![]).unwrap();
    let pc = vm.space.classes.define("Engine.PlayerController", Some(controller), vec![]).unwrap();
    let props = vec![
        decl(&mut vm, "AttackInjuredMeleeDamageModifier", melee),
        decl(&mut vm, "TargetMinHealthDamageBoostPercent", PropKind::FloatAttribute),
        decl(&mut vm, "TargetOverMinHealthGunDamageMultiplier", PropKind::FloatAttribute),
    ];
    vm.space.classes.define("WillowGame.WillowPlayerController", Some(pc), props).unwrap();
    vm.space.classes.define("Test.NotAController", Some(actor), vec![]).unwrap();
    // The pools.
    let pools = decl(&mut vm, "ResourcePools", o.clone()).with_array_dim(16);
    vm.space.classes.define("Engine.ResourcePoolManager", Some(actor), vec![pools]).unwrap();
    let props = vec![decl(&mut vm, "ResourcePools", PropKind::Int)];
    vm.space.classes.define("Test.BadManager", Some(actor), props).unwrap();
    let props = vec![decl(&mut vm, "PoolGUID", PropKind::Byte { enum_: None }), decl(&mut vm, "Definition", o.clone())];
    vm.space.classes.define("Engine.ResourcePool", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "Resource", o.clone())];
    vm.space.classes.define("Engine.ResourcePoolDefinition", Some(object), props).unwrap();
    vm.space.classes.define("Engine.ResourceDefinition", Some(object), vec![]).unwrap();
    // The pawns.
    let pawn = vm.space.classes.define("Engine.Pawn", Some(actor), vec![]).unwrap();
    vm.space.classes.define("Engine.Vehicle", Some(pawn), vec![]).unwrap();
    let props = vec![decl(&mut vm, "BalanceDefinition", o.clone()), decl(&mut vm, "Grade", PropKind::Int)];
    let balance_state = vm.space.classes.define_struct("WillowGame.WillowPawn.BalanceState", None, props).unwrap();
    let props = vec![decl(&mut vm, "BalanceDefinitionState", PropKind::Struct(balance_state))];
    let willow_pawn = vm.space.classes.define("WillowGame.WillowPawn", Some(pawn), props).unwrap();
    vm.space.classes.define("WillowGame.WillowAIPawn", Some(willow_pawn), vec![]).unwrap();
    let willow_player_pawn = vm.space.classes.define("WillowGame.WillowPlayerPawn", Some(willow_pawn), vec![]).unwrap();
    let props = vec![decl(&mut vm, "Grade", PropKind::Int), decl(&mut vm, "BalanceDefinition", o.clone())];
    let swapped = vm.space.classes.define_struct("Test.SwappedState", None, props).unwrap();
    let props = vec![decl(&mut vm, "BalanceDefinitionState", PropKind::Struct(swapped))];
    vm.space.classes.define("Test.SwappedPawn", Some(willow_pawn), props).unwrap();
    let props = vec![decl(&mut vm, "BalanceDefinitionState", PropKind::Int)];
    vm.space.classes.define("Test.BadBalancePawn", Some(willow_pawn), props).unwrap();
    let props = vec![decl(&mut vm, "ObjectArchetype", PropKind::Int)];
    vm.space.classes.define("Test.BadPlayerPawn", Some(willow_player_pawn), props).unwrap();
    // The components and the manager.
    let props = vec![decl(&mut vm, "ActiveStatusEffects", PropKind::Array(Box::new(o.clone())))];
    vm.space.classes.define("WillowGame.StatusEffectsComponent", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "ActiveStatusEffects", PropKind::Int)];
    vm.space.classes.define("Test.BadStatus", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "ActiveSkills", PropKind::Array(Box::new(o.clone()))), decl(&mut vm, "bDirty", PropKind::Bool)];
    vm.space.classes.define("WillowGame.SkillEffectManager", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "ActiveSkills", PropKind::Int)];
    vm.space.classes.define("Test.BadSkillManager", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "ActiveSkills", PropKind::Array(Box::new(PropKind::Int)))];
    vm.space.classes.define("Test.BadSkillElemManager", Some(object), props).unwrap();
    Fx { vm, balance_state }
}

fn fx() -> Fx {
    fx_in(ParityMode::Off)
}

impl Fx {
    fn make(&mut self, path: &str) -> ObjRef {
        let c = self.vm.space.classes.by_path(path).unwrap();
        self.vm.space.alloc(c, "Toy", None, Origin::Runtime).unwrap()
    }
    fn named(&mut self, path: &str, name: &str) -> ObjRef {
        let c = self.vm.space.classes.by_path(path).unwrap();
        self.vm.space.alloc(c, name, None, Origin::Runtime).unwrap()
    }
    fn lazy(&mut self, path: &str) -> ObjRef {
        let c = self.vm.space.classes.by_path(path).unwrap();
        self.vm.space.alloc_stand_in(c, "Lazy", Origin::Default { class: c }).unwrap()
    }
    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }
    fn set_at(&mut self, o: ObjRef, name: &str, i: u32, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, PropAddr::element(p, i), v).unwrap();
    }
    fn get(&self, o: ObjRef, name: &str) -> Value {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }
    fn marks(&self) -> (u64, u64, u64, u64) {
        let vm = &self.vm;
        (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads())
    }
    /// A world info whose controller list is `chain`, in order.
    fn world(&mut self, chain: &[ObjRef]) -> ObjRef {
        let info = self.make("Engine.WorldInfo");
        self.set(info, "ControllerList", Value::Object(chain.first().copied()));
        for pair in chain.windows(2) {
            self.set(pair[0], "NextController", Value::Object(Some(pair[1])));
        }
        info
    }
    /// A manager with `pool` (GUID 7, its definition naming `resource`) in slot 2.
    fn manager_with_pool(&mut self, resource: ObjRef) -> (ObjRef, ObjRef) {
        let manager = self.make("Engine.ResourcePoolManager");
        let pool = self.make("Engine.ResourcePool");
        let definition = self.make("Engine.ResourcePoolDefinition");
        self.set(definition, "Resource", Value::Object(Some(resource)));
        self.set(pool, "Definition", Value::Object(Some(definition)));
        self.set(pool, "PoolGUID", Value::Byte(7));
        self.set_at(manager, "ResourcePools", 2, Value::Object(Some(pool)));
        (manager, pool)
    }
}

fn not_read<T: std::fmt::Debug>(r: Result<T, VmError>) -> String {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            n.what.to_string()
        }
        other => panic!("{other:?}"),
    }
}

fn script<T: std::fmt::Debug>(r: Result<T, VmError>) {
    assert!(matches!(r, Err(VmError::Script { .. })), "{r:?}");
}

// --- Test 1: the drop weight's queries ------------------------------------------------------------------------------

#[test]
fn the_world_controller_query_walks_the_controller_list() {
    let mut x = fx();
    let mind = x.make("WillowGame.WillowMind");
    let player = x.make("WillowGame.WillowPlayerController");
    let info = x.world(&[mind, player]);
    let space = &x.vm.space;
    assert_eq!(world_controller(space, Some(&x.vm.defs), info, 0).unwrap(), Some(mind));
    assert_eq!(world_controller(space, Some(&x.vm.defs), info, 1).unwrap(), Some(player));
    assert_eq!(world_controller(space, Some(&x.vm.defs), info, 2).unwrap(), None, "past the end");
    // An empty list: the walk ends at 0, so the resolver counts no pool and answers its NoPoolWeight.
    let empty = x.world(&[]);
    assert_eq!(world_controller(&x.vm.space, Some(&x.vm.defs), empty, 0).unwrap(), None);
    // An unloaded link: NotRead, nothing loaded.
    let lazy = x.lazy("Engine.Controller");
    let cold = x.world(&[mind]);
    x.set(mind, "NextController", Value::Object(Some(lazy)));
    let before = x.marks();
    assert_eq!(not_read(world_controller(&x.vm.space, Some(&x.vm.defs), cold, 1)), LINK_COLD);
    assert_eq!(x.marks(), before);
    // A loop is a data error.
    x.set(mind, "NextController", Value::Object(Some(mind)));
    script(world_controller(&x.vm.space, Some(&x.vm.defs), cold, 5));
}

#[test]
fn only_a_player_controller_with_a_pool_of_the_resource_counts() {
    let mut x = fx();
    let resource = x.make("Engine.ResourceDefinition");
    let (manager, pool) = x.manager_with_pool(resource);
    let slot_of = |m: ObjRef| (m == manager).then_some(2u8);
    // The AI mind is skipped, even holding a manager.
    let mind = x.make("WillowGame.WillowMind");
    x.set(mind, "ResourcePoolManager", Value::Object(Some(manager)));
    assert_eq!(controller_pool(&x.vm.space, Some(&x.vm.defs), slot_of, mind).unwrap(), None);
    // A player controller with no manager is skipped.
    let player = x.make("WillowGame.WillowPlayerController");
    assert_eq!(controller_pool(&x.vm.space, Some(&x.vm.defs), slot_of, player).unwrap(), None);
    // With the pool: it counts; nothing is written (the controller's ResourcePoolManager unchanged).
    x.set(player, "ResourcePoolManager", Value::Object(Some(manager)));
    let before = x.marks();
    assert_eq!(controller_pool(&x.vm.space, Some(&x.vm.defs), slot_of, player).unwrap(), Some(pool));
    assert_eq!(x.marks(), before);
    assert_eq!(x.get(player, "ResourcePoolManager"), Value::Object(Some(manager)));
    // A stale GUID or no map entry: an invalid reference, skipped.
    assert_eq!(controller_pool(&x.vm.space, Some(&x.vm.defs), |_| None, player).unwrap(), None);
    x.set(pool, "PoolGUID", Value::Byte(9));
    let stale = |_m: ObjRef| Some(3u8);
    assert_eq!(controller_pool(&x.vm.space, Some(&x.vm.defs), stale, player).unwrap(), None);
    // No pool and a driven vehicle: the further provider is not read.
    let vehicle = x.make("Engine.Vehicle");
    x.set(player, "Pawn", Value::Object(Some(vehicle)));
    let what = not_read(controller_pool(&x.vm.space, Some(&x.vm.defs), |_| None, player));
    assert_eq!(what, ow_world::pools::VEHICLE_POOL_LOOKUP);
}

#[test]
fn the_controller_pool_query_refuses_unloaded_and_mistyped_data() {
    let mut x = fx();
    let resource = x.make("Engine.ResourceDefinition");
    let player = x.make("WillowGame.WillowPlayerController");
    // A mistyped ResourcePools: a data error, even when the map has no entry for this manager.
    let bad = x.make("Test.BadManager");
    x.set(player, "ResourcePoolManager", Value::Object(Some(bad)));
    script(controller_pool(&x.vm.space, Some(&x.vm.defs), |_| Some(0), player));
    script(controller_pool(&x.vm.space, Some(&x.vm.defs), |_| None, player));
    // An unloaded manager: NotRead, nothing loaded.
    let lazy = x.lazy("Engine.ResourcePoolManager");
    x.set(player, "ResourcePoolManager", Value::Object(Some(lazy)));
    let before = x.marks();
    not_read(controller_pool(&x.vm.space, Some(&x.vm.defs), |_| Some(0), player));
    // An unloaded slot pool and an unloaded pool definition: NotRead.
    let (manager, pool) = x.manager_with_pool(resource);
    x.set(player, "ResourcePoolManager", Value::Object(Some(manager)));
    let cold_pool = x.lazy("Engine.ResourcePool");
    x.set_at(manager, "ResourcePools", 2, Value::Object(Some(cold_pool)));
    not_read(controller_pool(&x.vm.space, Some(&x.vm.defs), |_| Some(2), player));
    x.set_at(manager, "ResourcePools", 2, Value::Object(Some(pool)));
    let cold_definition = x.lazy("Engine.ResourcePoolDefinition");
    x.set(pool, "Definition", Value::Object(Some(cold_definition)));
    not_read(controller_pool(&x.vm.space, Some(&x.vm.defs), |_| Some(2), player));
    // An unloaded controller: NotRead.
    let cold_player = x.lazy("WillowGame.WillowPlayerController");
    not_read(controller_pool(&x.vm.space, Some(&x.vm.defs), |_| Some(2), cold_player));
    let after = x.marks();
    assert_eq!((after.1, after.2, after.3), (before.1, before.2, before.3), "nothing drawn or loaded");
}

#[test]
fn the_installed_handlers_answer_the_attribute_world() {
    let mut x = fx();
    let actor = x.vm.space.classes.by_path("Engine.Actor").unwrap();
    let player = x.make("WillowGame.WillowPlayerController");
    let info = x.world(&[player]);
    let mut actors = Actors::new(actor);
    actors.place_world_info(info).unwrap();
    x.vm.add_service(actors).unwrap();
    ow_world::query::install(&mut x.vm).unwrap();
    // Without the pool map nothing is registered.
    assert_eq!(install_queries(&mut x.vm).unwrap(), 0);
    x.vm.add_service(PoolMaps::new()).unwrap();
    assert_eq!(install_queries(&mut x.vm).unwrap(), 2);
    assert_eq!(install_queries(&mut x.vm).unwrap(), 0, "first-wins: a second install registers nothing");
    assert_eq!(x.vm.engine_query(EngineQuery::WorldController { index: 0 }, player).unwrap(), Some(player));
    assert_eq!(x.vm.engine_query(EngineQuery::WorldController { index: 1 }, player).unwrap(), None);
    let resource = x.make("Engine.ResourceDefinition");
    assert_eq!(x.vm.engine_query(EngineQuery::ControllerPool { resource }, player).unwrap(), None, "no manager");
    // Data errors come back through the attribute system as VmError::Script (both queries).
    let bad = x.make("Test.BadManager");
    x.set(player, "ResourcePoolManager", Value::Object(Some(bad)));
    let e: VmError = x.vm.engine_query(EngineQuery::ControllerPool { resource }, player).unwrap_err().into();
    assert!(matches!(e, VmError::Script { .. }), "{e:?}");
    let odd = x.make("Test.NotAController");
    x.set(info, "ControllerList", Value::Object(Some(odd)));
    let e: VmError = x.vm.engine_query(EngineQuery::WorldController { index: 1 }, player).unwrap_err().into();
    assert!(matches!(e, VmError::Script { .. }), "{e:?}");
}

// --- Test 2: ClearDenStats ------------------------------------------------------------------------------------------

#[test]
fn clear_den_stats_does_nothing_on_an_empty_list() {
    let mut x = fx();
    let component = x.make("WillowGame.StatusEffectsComponent");
    let before = x.marks();
    clear_den_stats(&x.vm, component).unwrap();
    let effect = x.make("Core.Object");
    x.set(component, "ActiveStatusEffects", Value::array(vec![Value::Object(Some(effect))]));
    let set = x.marks();
    assert_eq!(not_read(clear_den_stats(&x.vm, component)), DEN_CLEAR);
    assert_eq!(x.marks(), set, "the refusal writes nothing");
    assert_eq!(before.2, set.2);
    let bad = x.make("Test.BadStatus");
    script(clear_den_stats(&x.vm, bad));
}

// --- Test 3: the instigator factors ---------------------------------------------------------------------------------

#[test]
fn an_ai_instigator_reads_no_injured_or_gun_factor() {
    let mut x = fx();
    let mind = x.make("WillowGame.WillowMind");
    let victim = x.make("Engine.Pawn");
    let before = x.marks();
    let wpc = damage_instigator_wpc(&x.vm, Some(mind)).unwrap();
    assert_eq!(wpc, None);
    assert_eq!(melee_factor(&x.vm, wpc, Some(victim), 10.0, 100.0).unwrap(), 1.0, "10% health, an AI swing");
    assert_eq!(gun_factor(&x.vm, wpc, Some(victim), 90.0, 100.0).unwrap(), 1.0);
    assert_eq!(x.marks(), before, "nothing read that writes, loads or draws");
    assert_eq!(damage_instigator_wpc(&x.vm, None).unwrap(), None);
}

#[test]
fn a_player_instigator_gives_its_factors() {
    let mut x = fx();
    let player = x.make("WillowGame.WillowPlayerController");
    x.set(player, "AttackInjuredMeleeDamageModifier", Value::Float(1.75));
    x.set(player, "TargetMinHealthDamageBoostPercent", Value::Float(0.5));
    x.set(player, "TargetOverMinHealthGunDamageMultiplier", Value::Float(1.25));
    let victim = x.make("Engine.Pawn");
    let wpc = damage_instigator_wpc(&x.vm, Some(player)).unwrap();
    assert_eq!(wpc, Some(player));
    assert_eq!(melee_factor(&x.vm, wpc, Some(victim), 10.0, 100.0).unwrap(), 1.75);
    assert_eq!(melee_factor(&x.vm, wpc, Some(victim), 40.0, 100.0).unwrap(), 1.0, "40%: not injured");
    assert_eq!(gun_factor(&x.vm, wpc, Some(victim), 90.0, 100.0).unwrap(), 1.25);
    assert_eq!(gun_factor(&x.vm, wpc, Some(victim), 40.0, 100.0).unwrap(), 1.0, "below the boost share");
    // An unloaded victim: NotRead.
    let cold = x.lazy("Engine.Pawn");
    not_read(melee_factor(&x.vm, wpc, Some(cold), 10.0, 100.0));
}

#[test]
fn an_unloaded_or_mistyped_player_controller_is_refused() {
    let mut x = fx();
    let cold = x.lazy("WillowGame.WillowPlayerController");
    let cold_mind = x.lazy("WillowGame.WillowMind");
    let before = x.marks();
    not_read(damage_instigator_wpc(&x.vm, Some(cold)));
    // An unloaded AI controller is also NotRead, never loaded.
    not_read(damage_instigator_wpc(&x.vm, Some(cold_mind)));
    assert_eq!(x.marks(), before, "nothing loaded (the class-code load counter included)");
    let mut bad = fx_with(ParityMode::Off, PropKind::Int);
    let player = bad.make("WillowGame.WillowPlayerController");
    script(damage_instigator_wpc(&bad.vm, Some(player)));
}

// --- Test 4: GetBalancedActorTypeIdentifier -------------------------------------------------------------------------

#[test]
fn the_identifier_is_the_balance_definition_s_or_the_archetype_s_name() {
    let mut x = fx();
    let pawn = x.make("WillowGame.WillowAIPawn");
    assert_eq!(balanced_actor_type_identifier(&x.vm, pawn).unwrap(), None, "no balance definition");
    let definition = x.named("Core.Object", "Toy_Balance_Invented");
    let state = Value::structure(x.balance_state, vec![Value::Object(Some(definition)), Value::Int(3)]);
    x.set(pawn, "BalanceDefinitionState", state);
    assert_eq!(balanced_actor_type_identifier(&x.vm, pawn).unwrap().as_deref(), Some("Toy_Balance_Invented"));
    // An unloaded definition whose name decides the answer: NotRead.
    let cold = x.lazy("Engine.ResourcePoolDefinition");
    let state = Value::structure(x.balance_state, vec![Value::Object(Some(cold)), Value::Int(3)]);
    x.set(pawn, "BalanceDefinitionState", state);
    let before = x.marks();
    not_read(balanced_actor_type_identifier(&x.vm, pawn));
    assert_eq!(x.marks(), before);
    // A player pawn (dispatched dynamically by class): its archetype's name; an unloaded archetype is NotRead.
    let player = x.make("WillowGame.WillowPlayerPawn");
    assert_eq!(balanced_actor_type_identifier(&x.vm, player).unwrap(), None);
    let archetype = x.named("WillowGame.WillowPlayerPawn", "Toy_Archetype_Invented");
    x.set(player, "ObjectArchetype", Value::Object(Some(archetype)));
    assert_eq!(balanced_actor_type_identifier(&x.vm, player).unwrap().as_deref(), Some("Toy_Archetype_Invented"));
    let cold_arch = x.lazy("WillowGame.WillowPlayerPawn");
    x.set(player, "ObjectArchetype", Value::Object(Some(cold_arch)));
    let before_arch = x.marks();
    not_read(balanced_actor_type_identifier(&x.vm, player));
    assert_eq!(x.marks(), before_arch);
    // A class outside WillowPawn: NotRead.
    let plain = x.make("Engine.Pawn");
    assert_eq!(not_read(balanced_actor_type_identifier(&x.vm, plain)), IDENTIFIER_OTHER);
    // Mistyped declarations: data errors.
    let bad_bal = x.make("Test.BadBalancePawn");
    script(balanced_actor_type_identifier(&x.vm, bad_bal));
    let bad_player = x.make("Test.BadPlayerPawn");
    script(balanced_actor_type_identifier(&x.vm, bad_player));
    let swapped = x.make("Test.SwappedPawn");
    script(balanced_actor_type_identifier(&x.vm, swapped));
}

// --- Test 4a: NotifySkillEvent and ResolveContext's prefix ----------------------------------------------------------

#[test]
fn notify_skill_event_refuses_before_the_dirty_bit() {
    let mut x = fx();
    let manager = x.make("WillowGame.SkillEffectManager");
    x.set(manager, "bDirty", Value::Bool(true));
    let before = x.marks();
    assert_eq!(not_read(notify_skill_event(&x.vm, manager)), SKILL_EVENT);
    assert_eq!(x.get(manager, "bDirty"), Value::Bool(true), "the dirty bit unchanged");
    assert_eq!(x.marks(), before);
    let bad = x.make("Test.BadSkillManager");
    script(notify_skill_event(&x.vm, bad));
    let bad_elem = x.make("Test.BadSkillElemManager");
    script(notify_skill_event(&x.vm, bad_elem));
}

#[test]
fn resolve_context_s_prefix_follows_the_counters() {
    let mut x = fx();
    let kinds = [Missing::NotRead, Missing::NotPorted];
    for missing in kinds {
        // The walk's refusal arrives prefixed; with no counter moved the binding takes the prefix off, kind kept.
        let before = Counters::read(&x.vm);
        let walked: VmError = NotYet::new("the walk's stop", missing, RECORD).after_partial_writes().into();
        match counted_prefix(&x.vm, before, walked) {
            VmError::NotYet(n) => {
                assert_eq!(n.what, "the walk's stop");
                assert_eq!(n.missing, missing);
            }
            other => panic!("{other:?}"),
        }
        // After a write it carries the prefix once, whether it came prefixed or not.
        let o = x.make("Core.Object");
        let _ = o;
        for e in [
            NotYet::new("the walk's stop", missing, RECORD).after_partial_writes(),
            NotYet::new("the walk's stop", missing, RECORD),
        ] {
            match counted_prefix(&x.vm, before, e.into()) {
                VmError::NotYet(n) => {
                    assert_eq!(n.what, format!("{PARTIAL_WRITES_PREFIX}the walk's stop"));
                    assert_eq!(n.missing, missing);
                }
                other => panic!("{other:?}"),
            }
        }
    }
    // Another error passes as it is.
    let before = Counters::read(&x.vm);
    assert!(matches!(counted_prefix(&x.vm, before, bad("t", "m")), VmError::Script { .. }));
}

// --- Test 5: the interface tables -----------------------------------------------------------------------------------

static NEXT: AtomicU32 = AtomicU32::new(0);
const INTERFACE: u32 = 2 | 0x4000;

/// A class export with a decodable body naming `table`'s interfaces, and its default object.
fn real_class(t: &mut ScriptToy, name: &str, super_ref: i32, within: i32, flags: u32, table: &[i32]) -> i32 {
    let at = t.p.next_export();
    let spec = ClassBodySpec { flags, interfaces: table.iter().map(|&c| (c, 0)).collect(), ..ClassBodySpec::new(super_ref, within, at + 1) };
    let body = class_body(&mut t.p, &spec);
    let mut export = Export::new(0, name, body);
    export.super_ = super_ref;
    assert_eq!(t.p.add_export_with(export), at);
    let mut default = ints(&[0]);
    default.extend_from_slice(&t.none);
    t.p.add_export_with(Export::new(at, &format!("Default__{name}"), default));
    at
}

struct Code {
    vm: Vm,
    dir: PathBuf,
}

impl Drop for Code {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// An invented `WillowGame.upk`: a root `Object`, the interface `IBalancedActor`, and `WillowMind` listing it.
fn code_world() -> Code {
    let dir = std::env::temp_dir().join(format!("ow-combat-l51314-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
    let object = real_class(&mut t, "Object", 0, 1, 2, &[]);
    let iface = real_class(&mut t, "IBalancedActor", object, object, INTERFACE, &[]);
    real_class(&mut t, "WillowMind", object, object, 2, &[iface]);
    let bytes = t.build();
    let defs = DefStore::from_synthetic(&dir, &[("WillowGame.upk", bytes.as_slice())], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    vm.defs.code_mut().1.load(&PackageName::parse("WillowGame").unwrap()).unwrap();
    Code { vm, dir }
}

#[test]
fn the_mind_s_interface_tables_are_resolved_at_set_up() {
    let mut c = code_world();
    let mind_class = c.vm.find_class(MIND_CLASS).unwrap();
    let iface = c.vm.find_class("WillowGame.IBalancedActor").unwrap();
    let mind = c.vm.space.alloc(mind_class, "Mind_0", None, Origin::Runtime).unwrap();
    // Cold: the read-only answer refuses (resolving is a load).
    assert!(not_read(c.vm.plain_interface_read_only(mind, iface)).contains("not resolved at set-up"));
    let n = resolve_mind_tables(&mut c.vm).unwrap();
    assert_eq!(n, 1);
    assert!(c.vm.log.iter().any(|l| l.starts_with(MIND_TABLES_INPUT)), "logged");
    // Resolved: the answer, with nothing loaded at the call.
    let before = (c.vm.space.heap.committed_writes(), c.vm.defs.load_transitions(), c.vm.class_code_loads());
    assert_eq!(c.vm.plain_interface_read_only(mind, iface).unwrap(), Some(mind));
    assert_eq!((c.vm.space.heap.committed_writes(), c.vm.defs.load_transitions(), c.vm.class_code_loads()), before);
    // A world without the class resolves nothing, logged.
    let mut x = fx();
    let class = x.vm.space.classes.by_path(MIND_CLASS).unwrap();
    assert_eq!(x.vm.resolve_interface_tables(class), 0);
    let mut empty = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    assert_eq!(resolve_mind_tables(&mut empty).unwrap(), 0);
    assert!(empty.log.iter().any(|l| l.contains("the class is not loaded")));
}

// --- Test 6: the telemetry call -------------------------------------------------------------------------------------

#[test]
fn the_down_telemetry_call_is_a_logged_no_op_only_with_the_stand_in() {
    let mut x = fx();
    let before = x.marks();
    assert_eq!(not_read(record_character_down(&mut x.vm)), DOWN_TELEMETRY);
    enable_down_telemetry_no_op(&mut x.vm).unwrap();
    assert!(enable_down_telemetry_no_op(&mut x.vm).is_err(), "twice is refused");
    let lines = x.vm.log.len();
    record_character_down(&mut x.vm).unwrap();
    assert_eq!(x.vm.log.len(), lines + 1);
    assert_eq!(x.vm.log.last().map(String::as_str), Some(DOWN_LINE));
    assert_eq!(x.marks(), before, "nothing written");
}

// --- Test 7: Reference unchanged ------------------------------------------------------------------------------------

#[test]
fn reference_binds_and_installs_nothing() {
    let mut x = fx_in(ParityMode::Reference);
    let before = x.vm.log.len();
    register(&mut x.vm).unwrap();
    bind_resolve_context(&mut x.vm).unwrap();
    assert_eq!(install_queries(&mut x.vm).unwrap(), 0);
    assert_eq!(resolve_mind_tables(&mut x.vm).unwrap(), 0);
    assert!(enable_down_telemetry_no_op(&mut x.vm).is_err());
    assert_eq!(x.vm.log.len(), before, "nothing logged");
}
