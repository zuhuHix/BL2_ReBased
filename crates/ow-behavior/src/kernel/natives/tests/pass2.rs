//! Tests of pass 2 of `IntializeBehaviorProviderForConsumer` (NATIVE_BEHAVIOR_KERNEL_PASS2.md section 6, lane
//! IMPL-BEHAVIOR-KERNEL-PASS2) on invented data (AGENTS.md rule 9). AI-assisted (Claude Code).
//!
//! The condition, the world, the replication info, the tracker, the mission and the objective are toy classes declared
//! here on the game's class paths where the rule tests a class by name. The verdict comes from a toy
//! `MissionConditionAnswers` the test sets per condition. The providers are the fixtures' `ToyPass2` (a conditioned
//! sequence `Gated`, off at spawn) and `ToyPass2Spawn` (the same, on at spawn); each logs its enabled and disabled
//! events.

use std::cell::RefCell;

use ow_vm::mission_conditions::{self, MissionConditionAnswers, MissionConditions};

use super::*;
use crate::kernel::natives::pass2::{
    BASE_CONDITION_CLASS, MULTI_CONDITION_CLASS, Record, WAYPOINT, WAYPOINT_LAYER,
    WAYPOINT_STAND_IN_LINE, WAYPOINT_STAND_IN_SETUP, enable_headless_waypoint_stand_in,
};

/// The toy answers: a verdict per condition, and the Complete missions.
#[derive(Default)]
struct Answers {
    verdicts: RefCell<DetMap<ObjRef, bool>>,
    complete: RefCell<Vec<ObjRef>>,
}

impl MissionConditionAnswers for Answers {
    fn verdict(&self, _vm: &Vm, condition: ObjRef) -> Result<bool, VmError> {
        Ok(self
            .verdicts
            .borrow()
            .get(&condition)
            .copied()
            .unwrap_or(false))
    }

    fn mission_complete(&self, _vm: &Vm, mission: ObjRef) -> Result<bool, VmError> {
        Ok(self.complete.borrow().contains(&mission))
    }
}

struct P2 {
    t: Toy,
    base_condition: ClassId,
    condition: ClassId,
    multi_condition: ClassId,
    world: ClassId,
    gri: ClassId,
    plain_gri: ClassId,
    tracker: ClassId,
    mission_data: StructId,
    mission: ClassId,
    int_mission: ClassId,
    objective: ClassId,
    objective_states: StructId,
    consumer: ClassId,
    interactive_consumer: ClassId,
    net_mode: Vec<String>,
    answers: Rc<Answers>,
}

fn p2(service: bool) -> P2 {
    p2_with(service, false)
}

/// [`p2`], the condition class declaring `bInstanced` as an int when `mistyped` (test 8's script error).
fn p2_with(service: bool, mistyped: bool) -> P2 {
    let mut t = toy(ParityMode::Off);
    Pack.register(&mut t.vm).unwrap();
    let bare = t.bare;
    let n = |t: &mut Toy, s: &str| t.vm.space.names.intern(s);
    let f = |t: &mut Toy, s: &str, k: PropKind| PropertyDecl::new(n(t, s), k);
    let o = PropKind::Object { class: bare };
    let net_mode = [
        "NM_Standalone",
        "NM_DedicatedServer",
        "NM_ListenServer",
        "NM_Client",
    ];
    let values = net_mode.iter().map(|v| n(&mut t, v)).collect();
    let mode_enum =
        t.vm.space
            .classes
            .define_enum("Engine.WorldInfo.ENetMode", values)
            .unwrap();
    let values = [
        "ROLE_None",
        "ROLE_SimulatedProxy",
        "ROLE_AutonomousProxy",
        "ROLE_Authority",
    ]
    .iter()
    .map(|v| n(&mut t, v))
    .collect();
    let role_enum =
        t.vm.space
            .classes
            .define_enum("Engine.Actor.ENetRole", values)
            .unwrap();
    let world_fields = vec![
        f(
            &mut t,
            "NetMode",
            PropKind::Byte {
                enum_: Some(mode_enum),
            },
        ),
        f(&mut t, "GRI", o.clone()),
    ];
    let world =
        t.vm.space
            .classes
            .define("Engine.WorldInfo", None, world_fields)
            .unwrap();
    let gri_fields = vec![f(&mut t, "MissionTracker", o.clone())];
    let gri =
        t.vm.space
            .classes
            .define("WillowGame.WillowGameReplicationInfo", None, gri_fields)
            .unwrap();
    let plain_gri =
        t.vm.space
            .classes
            .define("Engine.GameReplicationInfo", None, vec![])
            .unwrap();
    let mission_status_vals = [
        "MS_NotStarted",
        "MS_Active",
        "MS_RequiredObjectivesComplete",
        "MS_ReadyToTurnIn",
        "MS_Complete",
        "MS_Failed",
    ]
    .iter()
    .map(|v| n(&mut t, v))
    .collect();
    let mission_status_enum =
        t.vm.space
            .classes
            .define_enum("WillowGame.MissionTracker.EMissionStatus", mission_status_vals)
            .unwrap();
    let mission_data_fields = vec![
        f(&mut t, "MissionDef", o.clone()),
        f(
            &mut t,
            "Status",
            PropKind::Byte {
                enum_: Some(mission_status_enum),
            },
        ),
        f(
            &mut t,
            "ObjectivesProgress",
            PropKind::Array(Box::new(PropKind::Int)),
        ),
        f(&mut t, "ActiveObjectiveSet", o.clone()),
        f(
            &mut t,
            "SubObjectiveSets",
            PropKind::Array(Box::new(o.clone())),
        ),
    ];
    let mission_data =
        t.vm.space
            .classes
            .define_struct("WillowGame.MissionTracker.MissionData", None, mission_data_fields)
            .unwrap();
    let tracker_fields = vec![
        f(
            &mut t,
            "Role",
            PropKind::Byte {
                enum_: Some(role_enum),
            },
        ),
        f(
            &mut t,
            "MissionList",
            PropKind::Array(Box::new(PropKind::Struct(mission_data))),
        ),
    ];
    let tracker =
        t.vm.space
            .classes
            .define("WillowGame.MissionTracker", None, tracker_fields)
            .unwrap();
    let mission_fields = vec![
        f(&mut t, "bRepeatable", PropKind::Bool),
        f(&mut t, "ObjectiveDefs", PropKind::Array(Box::new(o.clone()))),
    ];
    let mission =
        t.vm.space
            .classes
            .define("WillowGame.MissionDefinition", None, mission_fields)
            .unwrap();
    let int_fields = vec![f(&mut t, "bRepeatable", PropKind::Int)];
    let int_mission =
        t.vm.space
            .classes
            .define("WillowGame.ToyIntMission", None, int_fields)
            .unwrap();
    let objective_fields = vec![f(&mut t, "bRememberItemsWithinObjective", PropKind::Bool)];
    let objective =
        t.vm.space
            .classes
            .define(
                "WillowGame.MissionObjectiveDefinition",
                None,
                objective_fields,
            )
            .unwrap();
    let six: Vec<PropertyDecl> = [
        "bNotStarted",
        "bActive",
        "bReadyToTurnIn",
        "bComplete",
        "bFailed",
        "bAny",
    ]
    .iter()
    .map(|s| f(&mut t, s, PropKind::Bool))
    .collect();
    let mission_states =
        t.vm.space
            .classes
            .define_struct("WillowGame.ToyMissionStates", None, six)
            .unwrap();
    let three: Vec<PropertyDecl> = ["bComplete", "bActive", "bNotStarted"]
        .iter()
        .map(|s| f(&mut t, s, PropKind::Bool))
        .collect();
    let objective_states =
        t.vm.space
            .classes
            .define_struct("WillowGame.ToyObjectiveStates", None, three)
            .unwrap();
    let condition_fields = vec![
        f(&mut t, "LinkedMission", o.clone()),
        f(&mut t, "LinkedObjective", o.clone()),
        f(
            &mut t,
            "bInstanced",
            if mistyped {
                PropKind::Int
            } else {
                PropKind::Bool
            },
        ),
        f(&mut t, "bIsObjectiveSpecific", PropKind::Bool),
        f(&mut t, "bCreateWaypoint", PropKind::Bool),
        f(
            &mut t,
            "MissionStatesToLinkTo",
            PropKind::Struct(mission_states),
        ),
        f(
            &mut t,
            "ObjectiveStatesToLinkTo",
            PropKind::Struct(objective_states),
        ),
        f(
            &mut t,
            "ObjectiveSetRestrictions",
            PropKind::Array(Box::new(o.clone())),
        ),
    ];
    let base_condition =
        t.vm.space
            .classes
            .define(BASE_CONDITION_CLASS, None, vec![])
            .unwrap();
    let multi_op_vals = ["EMCL_OR", "EMCL_AND", "EMCL_MAX"]
        .iter()
        .map(|v| n(&mut t, v))
        .collect();
    let multi_op_enum =
        t.vm.space
            .classes
            .define_enum(
                "GearboxFramework.BehaviorSequenceEnableByMultipleConditions.EMultiConditionOperator",
                multi_op_vals,
            )
            .unwrap();
    let multi_fields = vec![
        f(&mut t, "EnableConditions", PropKind::Array(Box::new(o.clone()))),
        f(
            &mut t,
            "Operator",
            PropKind::Byte {
                enum_: Some(multi_op_enum),
            },
        ),
    ];
    let multi_condition =
        t.vm.space
            .classes
            .define(MULTI_CONDITION_CLASS, Some(base_condition), multi_fields)
            .unwrap();
    let condition =
        t.vm.space
            .classes
            .define(
                "WillowGame.BehaviorSequenceEnableByMission",
                Some(base_condition),
                condition_fields,
            )
            .unwrap();
    let handle = t.handle;
    let consumer_fields = vec![
        f(&mut t, "ConsumerHandle", PropKind::Struct(handle)),
        f(&mut t, "WorldInfo", o.clone()),
    ];
    let consumer =
        t.vm.space
            .classes
            .define("ToyKernel.ToyWorldPawn", None, consumer_fields)
            .unwrap();
    let interactive_fields = vec![
        f(&mut t, "ConsumerHandle", PropKind::Struct(handle)),
        f(&mut t, "WorldInfo", o),
        f(&mut t, "ObjectiveBit", PropKind::Int),
    ];
    let interactive_consumer =
        t.vm.space
            .classes
            .define("WillowGame.WillowInteractiveObject", None, interactive_fields)
            .unwrap();
    let answers = Rc::new(Answers::default());
    if service {
        mission_conditions::install(&mut t.vm, answers.clone()).unwrap();
    }
    P2 {
        t,
        base_condition,
        condition,
        multi_condition,
        world,
        gri,
        plain_gri,
        tracker,
        mission_data,
        mission,
        int_mission,
        objective,
        objective_states,
        consumer,
        interactive_consumer,
        net_mode: net_mode.iter().map(|s| s.to_string()).collect(),
        answers,
    }
}

/// The write counters, the class-code loads and the name table's size.
fn counters(vm: &Vm) -> (u64, u64, u64, u64, usize) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
        vm.space.names.len(),
    )
}

/// What a world looks like for the tracker walk.
#[derive(Clone, Copy)]
enum Tracker {
    /// `GRI` None.
    NoGri,
    /// `GRI` not a `WillowGameReplicationInfo`.
    PlainGri,
    /// `MissionTracker` None.
    NoTracker,
    /// A tracker with `Role` `ROLE_Authority` (true) or `ROLE_SimulatedProxy`.
    Role(bool),
}

impl P2 {
    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.t.vm.space.heap.get(o).unwrap().class;
        let p = self
            .t
            .vm
            .space
            .prop(class, name)
            .unwrap_or_else(|| panic!("no {name}"));
        *self.t.vm.space.slot_mut(o, PropAddr::scalar(p)).unwrap() = v;
    }

    /// A world with net mode `mode` and the tracker shape `tracker`.
    fn world(&mut self, mode: &str, shape: Tracker) -> (ObjRef, Option<ObjRef>) {
        let world = self.t.object(self.world, "World");
        let m = self.net_mode.iter().position(|v| v == mode).unwrap() as u8;
        self.set(world, "NetMode", Value::Byte(m));
        let mut tracker = None;
        match shape {
            Tracker::NoGri => {}
            Tracker::PlainGri => {
                let g = self.t.object(self.plain_gri, "PlainGri");
                self.set(world, "GRI", Value::Object(Some(g)));
            }
            Tracker::NoTracker | Tracker::Role(_) => {
                let g = self.t.object(self.gri, "Gri");
                self.set(world, "GRI", Value::Object(Some(g)));
                if let Tracker::Role(authority) = shape {
                    let tr = self.t.object(self.tracker, "Tracker");
                    self.set(tr, "Role", Value::Byte(if authority { 3 } else { 1 }));
                    self.set(g, "MissionTracker", Value::Object(Some(tr)));
                    tracker = Some(tr);
                }
            }
        }
        (world, tracker)
    }

    /// A consumer in `world`, registered: its handle.
    fn consumer(&mut self, world: ObjRef, name: &str) -> (ObjRef, Value) {
        let c = self.t.object(self.consumer, name);
        self.set(c, "WorldInfo", Value::Object(Some(world)));
        let h = self
            .t
            .call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c))])
            .unwrap();
        (c, h)
    }

    /// A condition on `mission` (none: None), not objective-specific, the other flags clear.
    fn condition(&mut self, mission: Option<ObjRef>) -> ObjRef {
        let c = self.t.object(self.condition, "Condition");
        self.set(c, "LinkedMission", Value::Object(mission));
        c
    }

    fn mission(&mut self) -> ObjRef {
        self.t.object(self.mission, "Mission")
    }

    /// The fixture definition `provider` (from `file`), its first sequence's condition set to `condition`.
    fn definition(&mut self, file: &str, provider: &str, condition: ObjRef) -> ObjRef {
        let d = self.t.definition(file, provider);
        let class = self.t.vm.space.heap.get(d).unwrap().class;
        let p = self.t.vm.space.prop(class, "BehaviorSequences").unwrap();
        let mut list = self
            .t
            .vm
            .space
            .read(d, PropAddr::scalar(p))
            .unwrap()
            .clone();
        let id = self.t.vm.space.names.find("CustomEnableCondition").unwrap();
        {
            let seq = &mut list.array_mut().unwrap()[0];
            let s = seq.struct_mut().unwrap();
            let layout = self.t.vm.space.classes.struct_layout(s.ty).unwrap();
            let (entry, _) = layout.field(id).unwrap();
            s.fields[entry as usize] = Value::Object(Some(condition));
        }
        *self.t.vm.space.slot_mut(d, PropAddr::scalar(p)).unwrap() = list;
        d
    }

    fn register(&mut self, h: &Value, d: ObjRef) -> Result<Value, VmError> {
        self.t.call(
            INITIALIZE_PROVIDER,
            None,
            vec![h.clone(), Value::Object(Some(d))],
        )
    }

    fn enabled(&mut self, h: &Value, d: ObjRef) -> bool {
        let gated = self.t.name("Gated");
        match self
            .t
            .call(
                IS_SEQUENCE_ENABLED,
                None,
                vec![h.clone(), Value::Object(Some(d)), gated],
            )
            .unwrap()
        {
            Value::Bool(b) => b,
            other => panic!("{other:?}"),
        }
    }

    fn links(&self, condition: ObjRef) -> Vec<Record> {
        let k = kernel(&self.t.vm).unwrap();
        let k = borrow(&k).unwrap();
        k.condition_links
            .get(&condition)
            .cloned()
            .unwrap_or_default()
    }

    /// The conditions stored under `mission`, by its stock path (the service's one identity, review of #775, item 4).
    fn stored(&self, mission: ObjRef) -> Vec<ObjRef> {
        let path = crate::kernel::natives::pass2::mission_key(&self.t.vm, mission).unwrap();
        match self.t.vm.service::<MissionConditions>() {
            Some(cell) => cell.borrow().stored_under(&path),
            None => Vec::new(),
        }
    }

    fn path(&self, mission: ObjRef) -> String {
        crate::kernel::natives::pass2::mission_key(&self.t.vm, mission).unwrap()
    }

    fn verdict(&self, condition: ObjRef, v: bool) {
        self.answers.verdicts.borrow_mut().insert(condition, v);
    }

    /// A refusal of the registration, with nothing written (the counters, the links and the store unchanged).
    fn refused(&mut self, h: &Value, d: ObjRef, condition: ObjRef) -> NotYet {
        let before = counters(&self.t.vm);
        let n = match self.register(h, d) {
            Err(VmError::NotYet(n)) => n,
            other => panic!("expected NotYet, got {other:?}"),
        };
        assert_eq!(counters(&self.t.vm), before, "{n}: nothing written");
        assert!(!ow_core::notyet::is_partial_writes(&n.to_string()), "{n}");
        assert!(self.links(condition).is_empty(), "{n}: nothing linked");
        n
    }
}

/// A world with an authority tracker, a consumer and the `ToyPass2` definition on a condition of a fresh mission.
fn standard(x: &mut P2, provider: (&str, &str)) -> (Value, ObjRef, ObjRef, ObjRef) {
    let (world, _) = x.world("NM_Standalone", Tracker::Role(true));
    let (_, h) = x.consumer(world, "Maya");
    let m = x.mission();
    let c = x.condition(Some(m));
    let d = x.definition(provider.0, provider.1, c);
    (h, d, c, m)
}

const OFF: (&str, &str) = ("TestPass2", "ToyPass2");
const ON: (&str, &str) = ("TestPass2Spawn", "ToyPass2Spawn");

// 1.
#[test]
fn a_false_verdict_links_and_stores_and_fires_nothing() {
    let mut x = p2(true);
    let (h, d, c, m) = standard(&mut x, OFF);
    x.register(&h, d).unwrap();
    assert!(!x.enabled(&h, d));
    assert_eq!(x.links(c).len(), 1, "linked once");
    assert_eq!(x.stored(m), vec![c], "stored once under the mission");
    assert!(x.t.seen().is_empty(), "no event");
}

// 2.
#[test]
fn a_true_verdict_enables_after_pass_one() {
    let mut x = p2(true);
    let (h, d, c, _) = standard(&mut x, OFF);
    x.verdict(c, true);
    x.register(&h, d).unwrap();
    assert!(x.enabled(&h, d));
    assert_eq!(
        x.t.seen(),
        vec!["OnBehaviorSequenceEnabled En consumer=Maya"]
    );
}

// 3.
#[test]
fn enabled_on_spawn_then_a_false_verdict_disables_it() {
    let mut x = p2(true);
    let (h, d, _, _) = standard(&mut x, ON);
    x.register(&h, d).unwrap();
    assert!(!x.enabled(&h, d));
    assert_eq!(
        x.t.seen(),
        vec![
            "OnBehaviorSequenceEnabled En consumer=Maya",
            "OnBehaviorSequenceDisabled Dis consumer=Maya"
        ]
    );
}

// 4.
#[test]
fn an_instanced_condition_is_not_linked() {
    let mut x = p2(true);
    let (h, d, c, m) = standard(&mut x, ON);
    x.set(c, "bInstanced", Value::Bool(true));
    x.register(&h, d).unwrap();
    assert!(x.enabled(&h, d), "as pass 1 left it");
    assert!(x.links(c).is_empty());
    assert!(x.stored(m).is_empty());
}

// 5.
#[test]
fn without_a_tracker_the_sequence_is_only_linked() {
    for shape in [Tracker::NoGri, Tracker::PlainGri, Tracker::NoTracker] {
        let mut x = p2(true);
        let (world, _) = x.world("NM_Standalone", shape);
        let (_, h) = x.consumer(world, "Maya");
        let m = x.mission();
        let c = x.condition(Some(m));
        x.verdict(c, false);
        let d = x.definition(ON.0, ON.1, c);
        x.register(&h, d).unwrap();
        assert!(x.enabled(&h, d), "as pass 1 left it");
        assert_eq!(x.links(c).len(), 1, "linked");
        assert!(x.stored(m).is_empty(), "nothing stored");
    }
}

// 6.
#[test]
fn no_authority_or_no_mission_links_without_registering() {
    let mut x = p2(true);
    let (world, _) = x.world("NM_Standalone", Tracker::Role(false));
    let (_, h) = x.consumer(world, "Maya");
    let m = x.mission();
    let c = x.condition(Some(m));
    let d = x.definition(ON.0, ON.1, c);
    x.register(&h, d).unwrap();
    assert!(x.enabled(&h, d), "no verdict applied");
    assert_eq!(x.links(c).len(), 1);
    assert!(x.stored(m).is_empty());

    let mut y = p2(true);
    let (world, _) = y.world("NM_Standalone", Tracker::Role(true));
    let (_, h) = y.consumer(world, "Maya");
    let c = y.condition(None);
    let d = y.definition(ON.0, ON.1, c);
    y.register(&h, d).unwrap();
    assert!(y.enabled(&h, d));
    assert_eq!(y.links(c).len(), 1);
}

// 7.
#[test]
fn a_second_consumer_re_applies_the_verdict_to_the_first() {
    let mut x = p2(true);
    let (world, _) = x.world("NM_Standalone", Tracker::Role(true));
    let (_, h1) = x.consumer(world, "Maya");
    let (_, h2) = x.consumer(world, "Mordecai");
    let m = x.mission();
    let c = x.condition(Some(m));
    let d = x.definition(OFF.0, OFF.1, c);
    x.register(&h1, d).unwrap();
    x.register(&h2, d).unwrap();
    assert_eq!(x.links(c).len(), 2, "both records in the shared list");
    assert!(
        !x.enabled(&h1, d) && !x.enabled(&h2, d),
        "a false verdict changes nothing"
    );
    assert!(x.t.seen().is_empty());
}

// 8.
#[test]
fn the_refusals_come_before_any_write() {
    // An unloaded condition: the fixtures' ToyCondition, a store handle.
    let mut x = p2(true);
    let (world, _) = x.world("NM_Standalone", Tracker::Role(true));
    let (_, h) = x.consumer(world, "Maya");
    let lazy =
        x.t.vm
            .space
            .alloc_stand_in(
                x.condition,
                "LazyCondition",
                ow_object::heap::Origin::Default { class: x.condition },
            )
            .unwrap();
    let d = x.definition(OFF.0, OFF.1, lazy);
    let n = x.refused(&h, d, lazy);
    assert_eq!(
        (n.missing, &*n.what),
        (Missing::NotRead, CONDITION_NOT_LOADED)
    );

    // Another condition class.
    let mut x = p2(true);
    let (world, _) = x.world("NM_Standalone", Tracker::Role(true));
    let (_, h) = x.consumer(world, "Maya");
    let other = x.t.object(x.plain_gri, "OtherCondition");
    let d = x.definition(OFF.0, OFF.1, other);
    let n = x.refused(&h, d, other);
    assert!(
        n.what
            .contains("a CustomEnableCondition of class Engine.GameReplicationInfo"),
        "{n}"
    );

    // An unloaded LinkedObjective and missing service still refuse before any write; a loaded per-instance
    // objective on a non-IMissionObjective consumer is skipped cleanly (#870 §2.4).
    let mut x = p2(true);
    let (h, d, c, _) = standard(&mut x, OFF);
    x.set(c, "bIsObjectiveSpecific", Value::Bool(true));
    let objective = x.t.object(x.objective, "Objective");
    x.set(
        objective,
        "bRememberItemsWithinObjective",
        Value::Bool(true),
    );
    x.set(c, "LinkedObjective", Value::Object(Some(objective)));
    let stand_in =
        x.t.vm
            .space
            .alloc_stand_in(
                x.objective,
                "Lazy",
                ow_object::heap::Origin::Default { class: x.objective },
            )
            .unwrap();
    x.set(c, "LinkedObjective", Value::Object(Some(stand_in)));
    let n = x.refused(&h, d, c);
    assert_eq!(
        (n.missing, &*n.what),
        (Missing::NotRead, OBJECTIVE_NOT_LOADED)
    );
    // Restoring the loaded objective succeeds and skips the non-IMissionObjective consumer cleanly.
    x.set(c, "LinkedObjective", Value::Object(Some(objective)));
    x.register(&h, d).unwrap();
    assert!(!x.enabled(&h, d), "non-IMissionObjective consumer untouched");
    assert_eq!(x.links(c).len(), 1);

    let mut x = p2(false);
    let (h, d, c, _) = standard(&mut x, OFF);
    let n = x.refused(&h, d, c);
    assert!(matches!(n.missing, Missing::LayerAbsent(_)), "{n}");
    assert_eq!(&*n.what, NO_ANSWERS);
}

// 8 (the mistyped declaration).
#[test]
fn a_mistyped_condition_field_is_a_script_error() {
    let mut x = p2_with(true, true);
    let (world, _) = x.world("NM_Standalone", Tracker::Role(true));
    let (_, h) = x.consumer(world, "Maya");
    let c = x.condition(None);
    x.set(c, "bInstanced", Value::Int(0));
    let d = x.definition(OFF.0, OFF.1, c);
    let before = counters(&x.t.vm);
    match x.register(&h, d) {
        Err(VmError::Script { message, .. }) => {
            assert!(message.contains("bInstanced"), "{message}")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(counters(&x.t.vm), before, "nothing written");
}

// 9.
#[test]
fn the_direct_native_skips_an_empty_definition() {
    let mut x = p2(true);
    let (world, _) = x.world("NM_Standalone", Tracker::Role(true));
    let (_, h) = x.consumer(world, "Maya");
    let empty = x.t.definition("TestCreateEmpty", CREATE_EMPTY);
    x.t.vm.defs.ensure_loaded(&mut x.t.vm.space, empty).unwrap();
    x.register(&h, empty).unwrap();
    let pid = x.t.pid_of(&h);
    let k = kernel(&x.t.vm).unwrap();
    assert!(
        borrow(&k)
            .unwrap()
            .processes
            .get(&pid)
            .unwrap()
            .providers
            .is_empty(),
        "nothing registered"
    );
}

// 10.
#[test]
fn a_complete_mission_is_stored_only_when_repeatable() {
    let mut x = p2(true);
    let (h, d, c, m) = standard(&mut x, OFF);
    x.answers.complete.borrow_mut().push(m);
    x.register(&h, d).unwrap();
    assert_eq!(x.links(c).len(), 1, "the verdict applied (linked)");
    assert!(
        x.stored(m).is_empty(),
        "Complete and not repeatable: not stored"
    );

    let mut x = p2(true);
    let (h, d, c, m) = standard(&mut x, OFF);
    x.set(m, "bRepeatable", Value::Bool(true));
    x.answers.complete.borrow_mut().push(m);
    x.register(&h, d).unwrap();
    assert_eq!(x.stored(m), vec![c], "repeatable: stored");

    let mut x = p2(true);
    let (world, _) = x.world("NM_Standalone", Tracker::Role(true));
    let (_, h) = x.consumer(world, "Maya");
    let m = x.t.object(x.int_mission, "IntMission");
    x.answers.complete.borrow_mut().push(m);
    let c = x.condition(Some(m));
    let d = x.definition(OFF.0, OFF.1, c);
    let before = counters(&x.t.vm);
    match x.register(&h, d) {
        Err(VmError::Script { message, .. }) => {
            assert!(message.contains("bRepeatable"), "{message}")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(counters(&x.t.vm), before, "nothing written");
}

/// Review of #784: a Complete `LinkedMission` the store has not loaded is the mission's not-loaded `NotRead`, nothing
/// written or linked (its text names the mission when the store gives it a path; a run-time stand-in has none, so the
/// text here is the constant).
#[test]
fn a_complete_mission_not_loaded_is_not_read() {
    let mut x = p2(true);
    let (world, _) = x.world("NM_Standalone", Tracker::Role(true));
    let (_, h) = x.consumer(world, "Maya");
    let class = x.mission;
    let lazy = x.t.vm.space.alloc_stand_in(class, "LazyMission", ow_object::heap::Origin::Default { class }).unwrap();
    x.answers.complete.borrow_mut().push(lazy);
    let c = x.condition(Some(lazy));
    let d = x.definition(OFF.0, OFF.1, c);
    let n = x.refused(&h, d, c);
    assert_eq!((n.missing, &*n.what), (Missing::NotRead, MISSION_NOT_LOADED));
}

// 11.
#[test]
fn a_client_world_has_no_pass_two() {
    let mut x = p2(true);
    let (world, _) = x.world("NM_Client", Tracker::Role(true));
    let (_, h) = x.consumer(world, "Maya");
    let m = x.mission();
    let c = x.condition(Some(m));
    let d = x.definition(ON.0, ON.1, c);
    x.register(&h, d).unwrap();
    assert!(x.enabled(&h, d), "as pass 1 left it");
    assert!(x.links(c).is_empty());
    assert!(x.stored(m).is_empty());
}

// 12 (the kernel side): a later notification re-evaluates a stored condition through the same verdict; an
// unloaded objective is the typed refusal.
#[test]
fn a_later_notification_re_evaluates_through_the_verdict() {
    let mut x = p2(true);
    let (h, d, c, m) = standard(&mut x, OFF);
    x.register(&h, d).unwrap();
    assert!(!x.enabled(&h, d));
    x.verdict(c, true);
    let mp = x.path(m);
    reevaluate_conditions(&mut x.t.vm, &mp).unwrap();
    assert!(x.enabled(&h, d), "follows the new verdict");
    assert_eq!(
        x.t.seen(),
        vec!["OnBehaviorSequenceEnabled En consumer=Maya"]
    );
    // Another mission's notification reaches nothing (another stock path: the service's identity).
    let other = x.t.object(x.mission, "OtherMission");
    x.verdict(c, false);
    let op = x.path(other);
    reevaluate_conditions(&mut x.t.vm, &op).unwrap();
    assert!(x.enabled(&h, d));
    // The objective made unloaded: the typed NotRead.
    x.set(c, "bIsObjectiveSpecific", Value::Bool(true));
    let stand_in =
        x.t.vm
            .space
            .alloc_stand_in(
                x.objective,
                "Lazy",
                ow_object::heap::Origin::Default { class: x.objective },
            )
            .unwrap();
    x.set(c, "LinkedObjective", Value::Object(Some(stand_in)));
    match reevaluate_conditions(&mut x.t.vm, &mp) {
        Err(VmError::NotYet(n)) => assert_eq!(
            (n.missing, &*n.what),
            (Missing::NotRead, OBJECTIVE_NOT_LOADED)
        ),
        other => panic!("{other:?}"),
    }
}

// 13.
#[test]
fn the_waypoint_test_reads_another_consumer_s_record() {
    let mut x = p2(true);
    let (world, _) = x.world("NM_Standalone", Tracker::Role(true));
    let (_, h1) = x.consumer(world, "Maya");
    let (_, h2) = x.consumer(world, "Mordecai");
    let m = x.mission();
    let objective = x.t.object(x.objective, "WaypointObj");
    let c = x.condition(Some(m));
    x.set(c, "bCreateWaypoint", Value::Bool(true));
    x.set(c, "LinkedObjective", Value::Object(Some(objective)));
    let d_off = x.definition(OFF.0, OFF.1, c);
    x.register(&h1, d_off).unwrap();
    assert!(
        !x.enabled(&h1, d_off),
        "linked and disabled, the verdict unchanged"
    );
    let d_on = x.definition(ON.0, ON.1, c);
    let n = x.refused_after_links(&h2, d_on, c);
    assert_eq!(
        (n.missing, &*n.what),
        (Missing::LayerAbsent(WAYPOINT_LAYER), WAYPOINT)
    );
}

impl P2 {
    /// A refusal with nothing written, the condition's list as it was.
    fn refused_after_links(&mut self, h: &Value, d: ObjRef, condition: ObjRef) -> NotYet {
        let (before, links) = (counters(&self.t.vm), self.links(condition));
        let n = match self.register(h, d) {
            Err(VmError::NotYet(n)) => n,
            other => panic!("expected NotYet, got {other:?}"),
        };
        assert_eq!(counters(&self.t.vm), before, "{n}: nothing written");
        assert_eq!(self.links(condition), links, "{n}: the list unchanged");
        n
    }
}

/// Review of #775, item 3 (the hub's ruling): a refusal from commit step C always carries the partial-writes prefix,
/// since pass 1 has run by then. A true verdict enables the sequence, and its enabled event's first behavior refuses.
/// The rule is called directly, past the native's counter check (which would add the prefix on its own once pass 1's
/// writes moved #518's counters), so only the commit's own marking can put the prefix there (review r2 of #775,
/// item 1).
#[test]
fn a_refusal_from_the_reaction_carries_the_prefix() {
    let mut x = p2(true);
    let (h, d, c, _) = standard(&mut x, ("TestPass2Refuse", "ToyPass2Refuse"));
    x.verdict(c, true);
    let pid = crate::kernel::natives::consumer_pid(&x.t.vm, &h).expect("a kernel handle");
    match crate::kernel::natives::provider_into(&mut x.t.vm, pid, d) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(ow_core::notyet::is_partial_writes(&n.to_string()), "{n}");
            assert!(n.what.contains("an invented OnCreate behavior"), "{n}");
        }
        other => panic!("{other:?}"),
    }
}

/// Review of #775, item 5: a store the service could not take (its cell borrowed) is refused in the plan, before any
/// write, rather than dropped at the commit.
#[test]
fn a_borrowed_service_is_refused_before_any_write() {
    let mut x = p2(true);
    let (h, d, c, _) = standard(&mut x, OFF);
    let cell = x.t.vm.service::<MissionConditions>().unwrap();
    let held = cell.borrow();
    let before = counters(&x.t.vm);
    match x.register(&h, d) {
        Err(VmError::ServiceBorrowed(name)) => assert!(name.ends_with("MissionConditions"), "{name}"),
        other => panic!("{other:?}"),
    }
    drop(held);
    assert_eq!(counters(&x.t.vm), before, "nothing written");
    assert!(x.links(c).is_empty(), "nothing linked");
}

// ---------------------------------------------------------------------------------------------------------------
// #870 pass-2 extensions (decision 2026-12-04-48, section 6 oracles 1-4)
// ---------------------------------------------------------------------------------------------------------------

impl P2 {
    fn multi(&mut self, name: &str, op: u8, children: &[Option<ObjRef>]) -> ObjRef {
        let mc = self.t.object(self.multi_condition, name);
        self.set(
            mc,
            "EnableConditions",
            Value::array(children.iter().map(|c| Value::Object(*c)).collect()),
        );
        self.set(mc, "Operator", Value::Byte(op));
        mc
    }

    fn interactive(&mut self, world: ObjRef, name: &str, bit: i32) -> (ObjRef, Value) {
        let c = self.t.object(self.interactive_consumer, name);
        self.set(c, "WorldInfo", Value::Object(Some(world)));
        self.set(c, "ObjectiveBit", Value::Int(bit));
        let h = self
            .t
            .call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c))])
            .unwrap();
        (c, h)
    }

    fn set_mission_list_entry(
        &mut self,
        tracker: ObjRef,
        mission: ObjRef,
        status: u8,
        progress: &[i32],
    ) {
        let entry = Value::structure(
            self.mission_data,
            vec![
                Value::Object(Some(mission)),
                Value::Byte(status),
                Value::array(progress.iter().copied().map(Value::Int).collect()),
                Value::Object(None),
                Value::array(vec![]),
            ],
        );
        self.set(tracker, "MissionList", Value::array(vec![entry]));
    }
}

/// #870 §2.2: base `BehaviorSequenceCustomEnableCondition` links cleanly without modifying pass-1 state or vetoing.
#[test]
fn base_condition_class_links_and_does_not_alter_sequence() {
    let mut x = p2(true);
    let (world, _) = x.world("NM_Standalone", Tracker::Role(true));
    let (_, h) = x.consumer(world, "Maya");
    let base = x.t.object(x.base_condition, "BaseCond");
    let d = x.definition(ON.0, ON.1, base);
    x.register(&h, d).unwrap();
    assert!(x.enabled(&h, d), "pass 1 enabled bit preserved");
    assert_eq!(x.links(base).len(), 1, "linked on base condition");
}

/// #870 §6 oracle 1 (`EMCL_AND`): true + false keeps disabled (`BeforeEnable` vetoes); flipping second true enables;
/// flipping either false disables.
#[test]
fn multiple_conditions_and_operator_vetoes_until_all_true() {
    let mut x = p2(true);
    let (world, _) = x.world("NM_Standalone", Tracker::Role(true));
    let (_, h) = x.consumer(world, "Maya");
    let m1 = x.t.object(x.mission, "MissionA");
    let m2 = x.t.object(x.mission, "MissionB");
    let c1 = x.condition(Some(m1));
    let c2 = x.condition(Some(m2));
    x.verdict(c1, true);
    x.verdict(c2, false);
    let multi = x.multi("AndCond", 1 /* EMCL_AND */, &[Some(c1), Some(c2)]);
    let d = x.definition(OFF.0, OFF.1, multi);

    x.register(&h, d).unwrap();
    assert!(!x.enabled(&h, d), "EMCL_AND vetoes enable while c2 is false");
    assert!(x.t.seen().is_empty(), "no enable event fired on veto");
    assert!(x.links(multi).is_empty(), "MultipleConditions stores no links of its own");
    assert_eq!(x.links(c1).len(), 1);
    assert_eq!(x.links(c2).len(), 1);

    // Flipping c2 true satisfies EMCL_AND -> enables and fires OnBehaviorSequenceEnabled.
    x.verdict(c2, true);
    let p2_key = x.path(m2);
    reevaluate_conditions(&mut x.t.vm, &p2_key).unwrap();
    assert!(x.enabled(&h, d));
    assert_eq!(x.t.seen(), vec!["OnBehaviorSequenceEnabled En consumer=Maya"]);

    // Flipping c1 false disables immediately and fires OnBehaviorSequenceDisabled.
    x.verdict(c1, false);
    let p1_key = x.path(m1);
    reevaluate_conditions(&mut x.t.vm, &p1_key).unwrap();
    assert!(!x.enabled(&h, d));
    assert_eq!(x.t.seen(), vec!["OnBehaviorSequenceDisabled Dis consumer=Maya"]);
}

/// #870 §6 oracle 1 (`EMCL_OR`): true + false enables; flipping first false while second is true vetoes disable;
/// flipping both false disables.
#[test]
fn multiple_conditions_or_operator_keeps_enabled_while_any_true() {
    let mut x = p2(true);
    let (world, _) = x.world("NM_Standalone", Tracker::Role(true));
    let (_, h) = x.consumer(world, "Maya");
    let m1 = x.t.object(x.mission, "MissionOrA");
    let m2 = x.t.object(x.mission, "MissionOrB");
    let c1 = x.condition(Some(m1));
    let c2 = x.condition(Some(m2));
    x.verdict(c1, true);
    x.verdict(c2, false);
    let multi = x.multi("OrCond", 0 /* EMCL_OR */, &[Some(c1), Some(c2)]);
    let d = x.definition(OFF.0, OFF.1, multi);

    x.register(&h, d).unwrap();
    assert!(x.enabled(&h, d), "EMCL_OR allows enable with c1 true");
    assert_eq!(x.t.seen(), vec!["OnBehaviorSequenceEnabled En consumer=Maya"]);

    // Set c2 true, then flip c1 false: EMCL_OR BeforeDisable sees c2 == true and vetoes disable.
    x.verdict(c2, true);
    x.verdict(c1, false);
    let p1_key = x.path(m1);
    reevaluate_conditions(&mut x.t.vm, &p1_key).unwrap();
    assert!(x.enabled(&h, d), "EMCL_OR vetoes disable while c2 is true");
    assert!(x.t.seen().is_empty());

    // Flipping c2 false as well disables the sequence.
    x.verdict(c2, false);
    let p2_key = x.path(m2);
    reevaluate_conditions(&mut x.t.vm, &p2_key).unwrap();
    assert!(!x.enabled(&h, d));
    assert_eq!(x.t.seen(), vec!["OnBehaviorSequenceDisabled Dis consumer=Maya"]);
}

/// #870 §6 oracle 1 bullet 3: nested `MultipleConditions` unconditionally returns `false` from `Evaluate`,
/// causing an outer `EMCL_AND` to veto enable.
#[test]
fn multiple_conditions_nested_combinator_evaluates_false_and_vetoes_and() {
    let mut x = p2(true);
    let (world, _) = x.world("NM_Standalone", Tracker::Role(true));
    let (_, h) = x.consumer(world, "Maya");
    let m1 = x.t.object(x.mission, "MissionOuter");
    let m2 = x.t.object(x.mission, "MissionInner");
    let c1 = x.condition(Some(m1));
    let c2 = x.condition(Some(m2));
    x.verdict(c1, true);
    x.verdict(c2, true);
    let inner = x.multi("InnerOr", 0 /* EMCL_OR */, &[Some(c2)]);
    let outer = x.multi("OuterAnd", 1 /* EMCL_AND */, &[Some(c1), Some(inner)]);
    let d = x.definition(OFF.0, OFF.1, outer);

    x.register(&h, d).unwrap();
    assert!(
        !x.enabled(&h, d),
        "nested MultipleConditions evaluates false, so outer EMCL_AND vetoes enable"
    );
    assert!(x.t.seen().is_empty());
}

/// #870 §6 oracle 2: per-instance objective (`bRememberItemsWithinObjective`) differentiates two
/// `WillowInteractiveObject` consumers by `ObjectiveBit`, skips non-`IMissionObjective` consumers (and evaluates false
/// for them in `MultipleConditions`), and returns false from `IsObjectiveBitSet` when mission status is `Failed` or
/// `NotStarted`.
#[test]
fn per_instance_objective_tracks_separate_consumers_and_respects_status() {
    let mut x = p2(true);
    let (world, tracker) = x.world("NM_Standalone", Tracker::Role(true));
    let tracker = tracker.unwrap();
    let (_, h1) = x.interactive(world, "Pickup_1", 1);
    let (_, h2) = x.interactive(world, "Pickup_2", 2);
    let (_, h_non_iface) = x.consumer(world, "PlainPawn");

    let m = x.t.object(x.mission, "PerInstanceMission");
    let obj = x.t.object(x.objective, "PerInstanceObj");
    x.set(obj, "bRememberItemsWithinObjective", Value::Bool(true));
    x.set(m, "ObjectiveDefs", Value::array(vec![Value::Object(Some(obj))]));
    // Tracker progress word = 1 (bit 1 set, bit 2 clear), status = MS_Active (1).
    x.set_mission_list_entry(tracker, m, 1, &[1]);

    let c = x.condition(Some(m));
    x.set(c, "bIsObjectiveSpecific", Value::Bool(true));
    x.set(c, "LinkedObjective", Value::Object(Some(obj)));
    // ObjectiveStatesToLinkTo: bComplete=false, bActive=true, bNotStarted=false.
    let states = Value::structure(
        x.objective_states,
        vec![Value::Bool(false), Value::Bool(true), Value::Bool(false)],
    );
    x.set(c, "ObjectiveStatesToLinkTo", states);
    // Shared verdict when bit is NOT set: Active -> true.
    x.verdict(c, true);

    let d = x.definition(OFF.0, OFF.1, c);
    x.register(&h1, d).unwrap();
    x.register(&h2, d).unwrap();
    x.register(&h_non_iface, d).unwrap();

    assert!(!x.enabled(&h1, d), "bit 1 set -> Complete -> disabled");
    assert!(x.enabled(&h2, d), "bit 2 clear -> Active -> enabled");
    assert!(!x.enabled(&h_non_iface, d), "non-IMissionObjective consumer skipped cleanly");

    // Mark both bits set (3) and re-evaluate: consumer 2 becomes Complete (disabled).
    x.set_mission_list_entry(tracker, m, 1, &[3]);
    let mp = x.path(m);
    reevaluate_conditions(&mut x.t.vm, &mp).unwrap();
    assert!(!x.enabled(&h1, d));
    assert!(!x.enabled(&h2, d));

    // Mission status MS_Failed (5) or MS_NotStarted (0): IsObjectiveBitSet returns false -> falls back to Active (true).
    for status in [5u8, 0u8] {
        x.set_mission_list_entry(tracker, m, status, &[3]);
        reevaluate_conditions(&mut x.t.vm, &mp).unwrap();
        assert!(x.enabled(&h1, d), "status {status}: IsObjectiveBitSet must be false");
        assert!(x.enabled(&h2, d), "status {status}: IsObjectiveBitSet must be false");
        // Reset back to active+both-set before next iteration.
        x.set_mission_list_entry(tracker, m, 1, &[3]);
        reevaluate_conditions(&mut x.t.vm, &mp).unwrap();
    }

    // Inside EMCL_AND MultipleConditions, a non-IMissionObjective consumer's Evaluate returns false (vetoing enable).
    let m_other = x.t.object(x.mission, "CompanionMission");
    let c_other = x.condition(Some(m_other));
    x.verdict(c_other, true);
    let multi = x.multi("AndPerInstance", 1 /* EMCL_AND */, &[Some(c), Some(c_other)]);
    let d2 = x.definition("TestPass2Refuse", "ToyPass2Refuse", multi);
    // Reuse a fresh non-IMissionObjective consumer with OFF provider so no refuse behavior runs.
    let _ = d2;
    let (_, h_plain2) = x.consumer(world, "PlainPawn2");
    let d_and = x.definition(OFF.0, OFF.1, multi);
    x.register(&h_plain2, d_and).unwrap();
    assert!(
        !x.enabled(&h_plain2, d_and),
        "non-IMissionObjective Evaluate returns false -> EMCL_AND vetoes enable"
    );
}

/// #870 §6 oracle 3: `bCreateWaypoint` with `LinkedObjective == None` is a no-op; with `LinkedObjective != None`,
/// refuses `LayerAbsent` when stand-in is off, and succeeds with harness logs when Hub Ruling R1 stand-in is on;
/// Reference rejects enabling the stand-in.
#[test]
fn waypoint_condition_under_hub_ruling_r1_and_without_objective() {
    // LinkedObjective == None -> clean no-op even with stand-in disabled.
    let mut x = p2(true);
    let (h, d, c, _) = standard(&mut x, OFF);
    x.set(c, "bCreateWaypoint", Value::Bool(true));
    x.verdict(c, true);
    x.register(&h, d).unwrap();
    assert!(x.enabled(&h, d));

    // LinkedObjective != None, stand-in disabled -> LayerAbsent before any write.
    let mut x = p2(true);
    let (h, d, c, m) = standard(&mut x, OFF);
    let obj = x.t.object(x.objective, "WpObj");
    x.set(c, "bCreateWaypoint", Value::Bool(true));
    x.set(c, "LinkedObjective", Value::Object(Some(obj)));
    x.verdict(c, true);
    let n = x.refused(&h, d, c);
    assert_eq!((n.missing, &*n.what), (Missing::LayerAbsent(WAYPOINT_LAYER), WAYPOINT));

    // Enable Hub Ruling R1 headless presentation stand-in: enable, already-enabled, and disable all succeed & log.
    enable_headless_waypoint_stand_in(&mut x.t.vm).unwrap();
    assert!(x.t.vm.log.iter().any(|l| l == WAYPOINT_STAND_IN_SETUP));
    x.register(&h, d).unwrap();
    assert!(x.enabled(&h, d));
    assert_eq!(x.t.seen(), vec!["OnBehaviorSequenceEnabled En consumer=Maya"]);
    assert!(
        x.t.vm
            .log
            .iter()
            .any(|l| l.starts_with(&format!("{WAYPOINT_STAND_IN_LINE}.BeforeEnable"))),
        "{:?}",
        x.t.vm.log
    );

    // Re-evaluating true while already enabled triggers AlreadyEnabled stand-in log.
    let mp = x.path(m);
    reevaluate_conditions(&mut x.t.vm, &mp).unwrap();
    assert!(
        x.t.vm
            .log
            .iter()
            .any(|l| l.starts_with(&format!("{WAYPOINT_STAND_IN_LINE}.AlreadyEnabled"))),
        "{:?}",
        x.t.vm.log
    );

    // Flipping false triggers BeforeDisable stand-in log and OnBehaviorSequenceDisabled.
    x.verdict(c, false);
    reevaluate_conditions(&mut x.t.vm, &mp).unwrap();
    assert!(!x.enabled(&h, d));
    assert_eq!(x.t.seen(), vec!["OnBehaviorSequenceDisabled Dis consumer=Maya"]);
    assert!(
        x.t.vm
            .log
            .iter()
            .any(|l| l.starts_with(&format!("{WAYPOINT_STAND_IN_LINE}.BeforeDisable"))),
        "{:?}",
        x.t.vm.log
    );

    // ParityMode::Reference refuses enabling HeadlessWaypointStandIn.
    let mut r = toy(ParityMode::Reference);
    assert!(matches!(
        enable_headless_waypoint_stand_in(&mut r.vm),
        Err(VmError::Registration { .. })
    ));
}

/// #870 §2.6: `consumer.WorldInfo == None` falls back to `ow_world::actors::Actors` world-level `WorldInfo`, and
/// links without registering when no `WorldInfo` exists anywhere.
#[test]
fn world_info_none_uses_actors_fallback_or_links_without_tracker() {
    // Case 1: WorldInfo == None everywhere -> link only (no NotRead).
    let mut x = p2(true);
    let c_obj = x.t.object(x.consumer, "NoWorldPawn");
    let h = x
        .t
        .call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c_obj))])
        .unwrap();
    let m = x.mission();
    let cond = x.condition(Some(m));
    x.verdict(cond, false);
    let d = x.definition(ON.0, ON.1, cond);
    x.register(&h, d).unwrap();
    assert!(x.enabled(&h, d), "as pass 1 left it");
    assert_eq!(x.links(cond).len(), 1);
    assert!(x.stored(m).is_empty());

    // Case 2: consumer.WorldInfo == None, but Actors service holds world-level WorldInfo -> applies verdict!
    let mut y = p2(true);
    let (world, _) = y.world("NM_Standalone", Tracker::Role(true));
    let mut actors = ow_world::actors::Actors::new(y.t.bare);
    actors.place_world_info(world).unwrap();
    y.t.vm.add_service(actors).unwrap();
    let c_obj = y.t.object(y.consumer, "FallbackPawn");
    let h = y
        .t
        .call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c_obj))])
        .unwrap();
    let m = y.mission();
    let cond = y.condition(Some(m));
    y.verdict(cond, true);
    let d = y.definition(OFF.0, OFF.1, cond);
    y.register(&h, d).unwrap();
    assert!(y.enabled(&h, d), "resolved world-level WorldInfo from Actors");
    assert_eq!(y.stored(m), vec![cond]);
}

/// #870 §6 oracle 4: re-entrant mission re-evaluation while a provider on the same consumer is lent out / running
/// updates the sequence's enabled bit cleanly without a borrow/`NotRead` failure, and drains onto the provider when
/// `lend` finishes.
#[test]
fn reentrant_running_provider_updates_sequence_without_refusal() {
    let mut x = p2(true);
    let (h, d, c, m) = standard(&mut x, OFF);
    x.verdict(c, false);
    x.register(&h, d).unwrap();
    assert!(!x.enabled(&h, d));

    let pid = x.t.pid_of(&h);
    let d_path = stock_path(&x.t.vm, d).unwrap();
    let mp = x.path(m);
    x.verdict(c, true);

    with_provider(&mut x.t.vm, pid, &d_path, |vm, _p| {
        reevaluate_conditions(vm, &mp)
    })
    .unwrap()
    .expect("registered")
    .unwrap();

    assert!(x.enabled(&h, d), "queued re-entrant update drained on lend exit");
    assert_eq!(x.t.seen(), vec!["OnBehaviorSequenceEnabled En consumer=Maya"]);
}

/// Pre-Sol audit (#874 vs #870): `reevaluate_conditions` with a non-resident `MissionTracker` or non-resident consumer
/// refuses write-free with `NotRead`, and zero native shadows exist.
#[test]
fn pre_sol_reevaluate_unloaded_tracker_and_consumer_refuse_write_free() {
    use ow_object::heap::Origin;

    let mut x = p2(true);
    let (world, tracker) = x.world("NM_Standalone", Tracker::Role(true));
    let tracker = tracker.unwrap();
    let (_, h1) = x.interactive(world, "Pickup_Audit", 1);
    let m = x.t.object(x.mission, "AuditMission");
    let obj = x.t.object(x.objective, "AuditObj");
    x.set(obj, "bRememberItemsWithinObjective", Value::Bool(true));
    x.set(m, "ObjectiveDefs", Value::array(vec![Value::Object(Some(obj))]));
    x.set_mission_list_entry(tracker, m, 1, &[0]);

    let c = x.condition(Some(m));
    x.set(c, "bIsObjectiveSpecific", Value::Bool(true));
    x.set(c, "LinkedObjective", Value::Object(Some(obj)));
    let states = Value::structure(
        x.objective_states,
        vec![Value::Bool(false), Value::Bool(true), Value::Bool(false)],
    );
    x.set(c, "ObjectiveStatesToLinkTo", states);
    x.verdict(c, true);
    let d = x.definition(OFF.0, OFF.1, c);
    x.register(&h1, d).unwrap();

    // Swap GRI.MissionTracker to a slotless stand-in: reevaluate_conditions refuses write-free with NotRead.
    let gri = match x.t.vm.space.read(world, x.t.vm.space.prop(x.world, "GRI").unwrap().into()).unwrap().clone() {
        Value::Object(Some(g)) => g,
        other => panic!("expected GRI, got {other:?}"),
    };
    let short_tracker = x
        .t
        .vm
        .space
        .alloc_stand_in(x.tracker, "ShortTracker", Origin::Default { class: x.tracker })
        .unwrap();
    x.set(gri, "MissionTracker", Value::Object(Some(short_tracker)));
    let mp = x.path(m);
    let before = x.t.marks();
    let err = reevaluate_conditions(&mut x.t.vm, &mp).unwrap_err();
    let VmError::NotYet(ny) = err else { panic!("expected NotYet, got {err:?}") };
    assert_eq!(ny.missing, Missing::NotRead);
    assert_eq!(x.t.marks(), before, "unloaded MissionTracker write-free");

    // Non-resident consumer stand-in passed to resolve_world_info refuses write-free with NotRead.
    let short_consumer = x
        .t
        .vm
        .space
        .alloc_stand_in(x.consumer, "ShortConsumer", Origin::Default { class: x.consumer })
        .unwrap();
    let before = x.t.marks();
    let err = super::super::pass2::resolve_world_info(&x.t.vm, short_consumer).unwrap_err();
    let VmError::NotYet(ny) = err else { panic!("expected NotYet, got {err:?}") };
    assert_eq!(ny.missing, Missing::NotRead);
    assert_eq!(x.t.marks(), before, "unloaded consumer write-free");
    assert!(x.t.vm.native_shadows().is_empty(), "zero native shadows");
}

/// Pre-Sol audit (#874): `preflight_objective_bit` must check `GetObjectiveBit` before `ObjectiveBit` and run
/// `vm.check_call` so an unbound native `GetObjectiveBit` refuses write-free in preflight (not during commit after
/// registering the provider), both when `ObjectiveBit` is also declared and when only `GetObjectiveBit` is declared.
#[test]
fn preflight_objective_bit_checks_get_objective_bit_before_objective_bit_write_free() {
    let mut x = p2(true);
    let (world, tracker) = x.world("NM_Standalone", Tracker::Role(true));
    let tracker = tracker.unwrap();

    let ret_name = x.t.vm.space.names.intern("ReturnValue");
    // Case 1: WillowInteractiveObject declares BOTH ObjectiveBit AND an unbound native GetObjectiveBit.
    let decl_both = FunctionDecl::native(
        ObjectPath::parse("WillowGame.WillowInteractiveObject.GetObjectiveBit").unwrap(),
        "WillowInteractiveObject.GetObjectiveBit()",
    )
    .with_owner(x.interactive_consumer)
    .with_result(PropertyDecl::new(ret_name, PropKind::Int).with_flags(PropertyDecl::RETURN));
    let fn_both = x.t.vm.declare_function(decl_both).unwrap();
    x.t.vm
        .declare_method(x.interactive_consumer, "GetObjectiveBit", None, fn_both)
        .unwrap();
    let (_, h_both) = x.interactive(world, "InteractiveWithUnboundMethod", 1);

    // Case 2: Custom IMissionObjective subclass with NO ObjectiveBit field, only an unbound native GetObjectiveBit.
    let custom_cls = x
        .t
        .vm
        .space
        .classes
        .define("WillowGame.WillowUsableItem", Some(x.consumer), vec![])
        .unwrap();
    let decl_only = FunctionDecl::native(
        ObjectPath::parse("WillowGame.WillowUsableItem.GetObjectiveBit").unwrap(),
        "WillowUsableItem.GetObjectiveBit()",
    )
    .with_owner(custom_cls)
    .with_result(PropertyDecl::new(ret_name, PropKind::Int).with_flags(PropertyDecl::RETURN));
    let fn_only = x.t.vm.declare_function(decl_only).unwrap();
    x.t.vm
        .declare_method(custom_cls, "GetObjectiveBit", None, fn_only)
        .unwrap();
    let c_only = x.t.object(custom_cls, "UsableWithUnboundMethodOnly");
    x.set(c_only, "WorldInfo", Value::Object(Some(world)));
    let h_only = x
        .t
        .call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c_only))])
        .unwrap();

    let m = x.t.object(x.mission, "PreflightMission");
    let obj = x.t.object(x.objective, "PreflightObj");
    x.set(obj, "bRememberItemsWithinObjective", Value::Bool(true));
    x.set(m, "ObjectiveDefs", Value::array(vec![Value::Object(Some(obj))]));
    x.set_mission_list_entry(tracker, m, 1, &[1]);

    let c = x.condition(Some(m));
    x.set(c, "bIsObjectiveSpecific", Value::Bool(true));
    x.set(c, "LinkedObjective", Value::Object(Some(obj)));
    let states = Value::structure(
        x.objective_states,
        vec![Value::Bool(false), Value::Bool(true), Value::Bool(false)],
    );
    x.set(c, "ObjectiveStatesToLinkTo", states);
    x.verdict(c, true);
    let d = x.definition(OFF.0, OFF.1, c);

    for (label, handle, expected_key) in [
        (
            "both ObjectiveBit + GetObjectiveBit",
            &h_both,
            "WillowInteractiveObject.GetObjectiveBit()",
        ),
        (
            "GetObjectiveBit only",
            &h_only,
            "WillowUsableItem.GetObjectiveBit()",
        ),
    ] {
        let before = x.t.marks();
        let err = x.register(handle, d).unwrap_err();
        let VmError::NotYet(ny) = err else {
            panic!("{label}: expected VmError::NotYet from Vm::check_call for unbound GetObjectiveBit, got {err:?}");
        };
        assert_eq!(ny.missing, Missing::NotPorted, "{label}: {ny:?}");
        assert!(ny.what.contains(expected_key), "{label}: {}", ny.what);
        assert!(
            !ny.what.contains("stopped after partial writes"),
            "{label}: must fail write-free in preflight, got: {}",
            ny.what
        );
        assert_eq!(x.t.marks(), before, "{label}: preflight refusal must be write-free");
        assert!(
            provider_paths(&x.t.vm, x.t.pid_of(handle)).unwrap().unwrap().is_empty(),
            "{label}: provider must not be registered when preflight refuses"
        );
    }
    assert!(x.t.vm.native_shadows().is_empty(), "zero native shadows");
}

/// Hardening:
/// 1. Slotless plain (non-`WillowGameReplicationInfo`) `GRI` returns link-only without refusing `WORLD_NOT_LOADED`.
/// 2. `check_waypoint_tree` rejects cyclic `MultipleConditions` hierarchies with `VmError::Script`.
/// 3. `reevaluate_conditions` refusing write-free on the first per-instance record (waypoint `LayerAbsent`) does NOT
///    stamp `after_partial_writes`.
#[test]
fn class_precedes_residency_cyclic_waypoint_rejected_and_first_record_waypoint_is_write_free() {
    use ow_object::heap::Origin;
    use ow_object::layout::{PropKind, PropertyDecl};

    // 1. Slotless plain GRI (not WillowGameReplicationInfo) -> link-only, not WORLD_NOT_LOADED.
    let mut x = p2(true);
    let world = x.t.object(x.world, "PlainGriWorld");
    x.set(world, "NetMode", Value::Byte(0));
    let plain_gri_cls = x
        .t
        .vm
        .space
        .classes
        .define(
            "Test.PlainGriWithSlot",
            Some(x.t.bare),
            vec![PropertyDecl::new(x.t.vm.space.names.intern("Dummy"), PropKind::Int)],
        )
        .unwrap();
    let plain_gri = x.t.vm.space.alloc(plain_gri_cls, "PlainGri", None, Origin::Runtime).unwrap();
    x.t.vm.space.heap.get_mut(plain_gri).unwrap().slots.clear();
    x.set(world, "GRI", Value::Object(Some(plain_gri)));
    let c_obj = x.t.object(x.consumer, "PlainGriConsumer");
    x.set(c_obj, "WorldInfo", Value::Object(Some(world)));
    let h = x.t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c_obj))]).unwrap();
    let m = x.mission();
    let cond = x.condition(Some(m));
    let d = x.definition(ON.0, ON.1, cond);
    x.register(&h, d).unwrap();
    assert_eq!(x.links(cond).len(), 1);
    assert!(x.stored(m).is_empty());

    // 2. Cyclic MultipleConditions rejected by check_waypoint_tree.
    let cyc = x.t.object(x.multi_condition, "CycMulti");
    x.set(cyc, "Operator", Value::Byte(0));
    x.set(cyc, "EnableConditions", Value::array(vec![Value::Object(Some(cyc))]));
    match super::super::pass2::check_waypoint_tree(&x.t.vm, cyc, true, 0) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("cyclic"), "{message}"),
        other => panic!("expected cyclic Script error from check_waypoint_tree, got {other:?}"),
    }

    // 3. First per-instance record refusing waypoint LayerAbsent during reevaluate_conditions is NOT marked partial.
    let mut y = p2(true);
    let (world, tracker) = y.world("NM_Standalone", Tracker::Role(true));
    let tracker = tracker.unwrap();
    let (_, h1) = y.interactive(world, "Pickup_Wp", 1);
    let m = y.t.object(y.mission, "WpMission");
    let obj = y.t.object(y.objective, "WpObj");
    y.set(obj, "bRememberItemsWithinObjective", Value::Bool(true));
    y.set(m, "ObjectiveDefs", Value::array(vec![Value::Object(Some(obj))]));
    y.set_mission_list_entry(tracker, m, 1, &[0]);
    let cond = y.condition(Some(m));
    y.set(cond, "bIsObjectiveSpecific", Value::Bool(true));
    y.set(cond, "LinkedObjective", Value::Object(Some(obj)));
    y.set(cond, "bCreateWaypoint", Value::Bool(true));
    y.set(
        cond,
        "ObjectiveStatesToLinkTo",
        Value::structure(y.objective_states, vec![Value::Bool(true), Value::Bool(false), Value::Bool(false)]),
    );
    y.verdict(cond, false);
    let d = y.definition(OFF.0, OFF.1, cond);
    y.register(&h1, d).unwrap();
    // Now set bit 1 -> per-instance verdict flips false -> true and triggers waypoint LayerAbsent on first record!
    y.set_mission_list_entry(tracker, m, 1, &[1]);
    let before = y.t.marks();
    let mp = super::super::pass2::mission_key(&y.t.vm, m).unwrap();
    let err = reevaluate_conditions(&mut y.t.vm, &mp).unwrap_err();
    let VmError::NotYet(ny) = err else {
        panic!("expected LayerAbsent waypoint refusal, got {err:?}");
    };
    assert!(matches!(ny.missing, Missing::LayerAbsent(_)), "expected LayerAbsent, got {ny:?}");
    assert!(!ny.what.contains("stopped after partial writes"), "write-free refusal must not be stamped partial: {ny:?}");
    assert_eq!(y.t.marks(), before);
}

/// Hardening: Off pass 2 refuses both direct and archetype-inherited loader-skipped properties (`bCreateWaypoint` on
/// `BehaviorSequenceEnableByMission` and `NetMode` on `Engine.WorldInfo`) write-free with `NotYet { NotRead }`.
#[test]
fn off_pass2_refuses_direct_and_inherited_skipped_props_write_free() {
    use ow_attr::registry::AttributeSystem;
    use ow_core::ObjectPath;
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder, ints};
    use ow_vm::api::{NativePack, Vm};

    let mut eng = Declarations::new(&["Byte", "Object"]);
    let core_pkg_e = eng.p.add_import("Core", "Package", 0, "Core");
    let obj_e = eng.p.add_import("Core", "Class", core_pkg_e, "Object");
    let world_exp = eng.cls("WorldInfo", obj_e);
    let net_mode_enum = eng.enum_(world_exp, "ENetMode", &["NM_Standalone", "NM_Client"]);
    eng.prop("Byte", world_exp, "NetMode", net_mode_enum);
    eng.prop("Object", world_exp, "GRI", obj_e);
    eng.default_object(world_exp, "WorldInfo");
    let consumer_exp = eng.cls("ToyConsumer", obj_e);
    eng.prop("Object", consumer_exp, "WorldInfo", world_exp);
    eng.default_object(consumer_exp, "ToyConsumer");
    let eng_upk = eng.build();

    let mut wg = Declarations::new(&["Bool", "Object", "Array", "Struct"]);
    let core_pkg_w = wg.p.add_import("Core", "Package", 0, "Core");
    let obj_w = wg.p.add_import("Core", "Class", core_pkg_w, "Object");
    let ms_struct = wg.struct_("MissionStates", None);
    wg.prop("Bool", ms_struct, "bReady", 0);
    let cond_exp = wg.cls("BehaviorSequenceEnableByMission", obj_w);
    wg.prop("Object", cond_exp, "LinkedMission", obj_w);
    wg.prop("Object", cond_exp, "LinkedObjective", obj_w);
    wg.prop("Bool", cond_exp, "bInstanced", 0);
    wg.prop("Bool", cond_exp, "bIsObjectiveSpecific", 0);
    wg.prop("Bool", cond_exp, "bCreateWaypoint", 0);
    wg.prop("Struct", cond_exp, "MissionStatesToLinkTo", ms_struct);
    wg.prop("Struct", cond_exp, "ObjectiveStatesToLinkTo", ms_struct);
    wg.array_of(cond_exp, "ObjectiveSetRestrictions", "Object", obj_w);
    wg.default_object(cond_exp, "BehaviorSequenceEnableByMission");
    let wg_upk = wg.build();

    let mut pb = PackageBuilder::new_empty();
    let wg_pkg = pb.add_import("Core", "Package", 0, "WillowGame");
    let eng_pkg = pb.add_import("Core", "Package", 0, "Engine");
    let cond_cls = pb.add_import("Core", "Class", wg_pkg, "BehaviorSequenceEnableByMission");
    let world_cls = pb.add_import("Core", "Class", eng_pkg, "WorldInfo");
    let consumer_cls = pb.add_import("Core", "Class", eng_pkg, "ToyConsumer");
    let none = pb.none();

    let mut direct_cond_body = ints(&[0]);
    direct_cond_body.extend(pb.tag("bCreateWaypoint", "IntProperty", &ints(&[1]))); // type mismatch -> skipped
    direct_cond_body.extend_from_slice(&none);
    let direct_cond_idx = pb.add_export(cond_cls, "DirectSkippedCond", direct_cond_body);

    let mut inh_cond_body = ints(&[0]);
    inh_cond_body.extend_from_slice(&none);
    let mut inh_cond_exp = Export::new(cond_cls, "InheritedSkippedCond", inh_cond_body);
    inh_cond_exp.archetype = direct_cond_idx;
    pb.add_export_with(inh_cond_exp);

    let mut good_cond_body = ints(&[0]);
    good_cond_body.extend_from_slice(&none);
    pb.add_export(cond_cls, "GoodCond", good_cond_body);

    let mut direct_world_body = ints(&[0]);
    direct_world_body.extend(pb.tag("NetMode", "IntProperty", &ints(&[0]))); // type mismatch -> skipped
    direct_world_body.extend_from_slice(&none);
    let direct_world_idx = pb.add_export(world_cls, "DirectSkippedWorld", direct_world_body);

    let mut inh_world_body = ints(&[0]);
    inh_world_body.extend_from_slice(&none);
    let mut inh_world_exp = Export::new(world_cls, "InheritedSkippedWorld", inh_world_body);
    inh_world_exp.archetype = direct_world_idx;
    pb.add_export_with(inh_world_exp);

    let mut good_world_body = ints(&[0]);
    good_world_body.extend_from_slice(&none);
    pb.add_export(world_cls, "GoodWorld", good_world_body);

    let mut cons_body = ints(&[0]);
    cons_body.extend_from_slice(&none);
    pb.add_export(consumer_cls, "Consumer", cons_body);
    let skip_upk = pb.build();

    let mut files = install(&[("TestPass2", provider_package(&pass2_spec("ToyPass2", false)))]);
    files.retain(|(name, _)| !name.eq_ignore_ascii_case("WillowGame.upk"));
    files.push(("Engine.upk".to_string(), eng_upk));
    files.push(("WillowGame.upk".to_string(), wg_upk));
    files.push(("SkipPass2.upk".to_string(), skip_upk));
    let borrowed: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();

    let dir = std::env::temp_dir().join(format!("ow-behavior-pass2-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(&dir, &borrowed, IdentityPolicy::FirstInScanOrder, ParityMode::Off)
        .expect("synthetic skip store");
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    Pack.register(&mut vm).unwrap();

    let find = |vm: &mut Vm, p: &str| vm.defs.find(&mut vm.space, &ObjectPath::parse(p).unwrap()).unwrap().unwrap();
    let direct_cond = find(&mut vm, "SkipPass2.DirectSkippedCond");
    let inh_cond = find(&mut vm, "SkipPass2.InheritedSkippedCond");
    let good_cond = find(&mut vm, "SkipPass2.GoodCond");
    let direct_world = find(&mut vm, "SkipPass2.DirectSkippedWorld");
    let inh_world = find(&mut vm, "SkipPass2.InheritedSkippedWorld");
    let good_world = find(&mut vm, "SkipPass2.GoodWorld");
    let consumer = find(&mut vm, "SkipPass2.Consumer");
    let def = find(&mut vm, "TestPass2.ToyPass2");

    let cond_class = vm.space.heap.get(direct_cond).unwrap().class;
    let wp_prop = vm.space.prop(cond_class, "bCreateWaypoint").unwrap();
    assert!(vm.defs.is_skipped(&vm.space, direct_cond, wp_prop));
    assert!(!vm.defs.is_skipped(&vm.space, inh_cond, wp_prop));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, inh_cond, wp_prop));

    let world_class = vm.space.heap.get(direct_world).unwrap().class;
    let nm_prop = vm.space.prop(world_class, "NetMode").unwrap();
    assert!(vm.defs.is_skipped(&vm.space, direct_world, nm_prop));
    assert!(!vm.defs.is_skipped(&vm.space, inh_world, nm_prop));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, inh_world, nm_prop));

    let set_cond = |vm: &mut Vm, def: ObjRef, cond: ObjRef| {
        let cls = vm.space.heap.get(def).unwrap().class;
        let prop = vm.space.prop(cls, "BehaviorSequences").unwrap();
        let mut seqs = match vm.space.read(def, PropAddr::scalar(prop)).unwrap().clone() {
            Value::Array(items) => items.as_ref().clone(),
            other => panic!("expected array, got {other:?}"),
        };
        let slot = {
            let s = seqs[0].as_struct().unwrap();
            let id = vm.space.names.find("CustomEnableCondition").unwrap();
            vm.space.classes.struct_layout(s.ty).unwrap().field(id).unwrap().0 as usize
        };
        seqs[0].struct_mut().unwrap().fields[slot] = Value::Object(Some(cond));
        vm.space.write(def, PropAddr::scalar(prop), Value::array(seqs)).unwrap();
    };
    let set_world = |vm: &mut Vm, cons: ObjRef, w: ObjRef| {
        let cls = vm.space.heap.get(cons).unwrap().class;
        let prop = vm.space.prop(cls, "WorldInfo").unwrap();
        vm.space.write(cons, PropAddr::scalar(prop), Value::Object(Some(w))).unwrap();
    };
    let marks = |vm: &Vm| (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads());

    // Direct & inherited skipped condition properties refuse write-free.
    set_world(&mut vm, consumer, good_world);
    for (label, cond) in [("direct-cond", direct_cond), ("inherited-cond", inh_cond)] {
        set_cond(&mut vm, def, cond);
        let before = marks(&vm);
        let err = super::super::pass2::plan(&vm, consumer, def).unwrap_err();
        let VmError::NotYet(ny) = err else {
            panic!("{label}: expected NotYet, got {err:?}");
        };
        assert!(matches!(ny.missing, Missing::NotRead), "{label}: expected NotRead, got {ny:?}");
        assert!(ny.what.contains("bCreateWaypoint"), "{label}: expected bCreateWaypoint in {ny:?}");
        assert_eq!(marks(&vm), before, "{label}: must be write-free");
    }

    // Direct & inherited skipped WorldInfo.NetMode refuse write-free.
    set_cond(&mut vm, def, good_cond);
    for (label, w) in [("direct-world", direct_world), ("inherited-world", inh_world)] {
        set_world(&mut vm, consumer, w);
        let before = marks(&vm);
        let err = super::super::pass2::plan(&vm, consumer, def).unwrap_err();
        let VmError::NotYet(ny) = err else {
            panic!("{label}: expected NotYet, got {err:?}");
        };
        assert!(matches!(ny.missing, Missing::NotRead), "{label}: expected NotRead, got {ny:?}");
        assert!(ny.what.contains("NetMode"), "{label}: expected NetMode in {ny:?}");
        assert_eq!(marks(&vm), before, "{label}: must be write-free");
    }
    assert!(vm.native_shadows().is_empty(), "zero native shadows");
    let _ = std::fs::remove_dir_all(&dir);
}
