//! Tests of `WillowPawn.InitializeBehaviorProviders` (NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md section 2.5) on
//! invented data (AGENTS.md rule 9). AI-assisted (Claude Code).
//!
//! The pawn, body class, hit regions, stances and the two definition holders are toy classes declared here (invented
//! fields on the game's class paths where the rule tests a class by name); the provider definitions come from the
//! kernel fixtures' invented packages.

use super::*;

/// The pawn's classes and struct types.
struct Pawns {
    t: Toy,
    pawn: ClassId,
    ai: ClassId,
    ai_class: ClassId,
    ai_def: ClassId,
    world: ClassId,
    body: ClassId,
    region: ClassId,
    other_region: ClassId,
    holder: ClassId,
    instance: StructId,
    entry: StructId,
    component: StructId,
    replicated: StructId,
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

fn pawns(mode: ParityMode, declare: bool, pack: bool) -> Pawns {
    let mut t = toy(mode);
    let bare = t.bare;
    let handle = t.handle;
    let o = PropKind::Object { class: bare };
    let n = |t: &mut Toy, s: &str| t.vm.space.names.intern(s);
    let f = |t: &mut Toy, s: &str, k: PropKind| PropertyDecl::new(n(t, s), k);
    let hit = f(&mut t, "HitRegionDefinition", o.clone());
    let component = t.vm.space.classes.define_struct("WillowGame.ToyComponentData", None, vec![hit]).unwrap();
    let cd = f(&mut t, "ComponentData", PropKind::Struct(component));
    let entry = t.vm.space.classes.define_struct("WillowGame.InstanceDataUnion", None, vec![cd]).unwrap();
    let data = f(&mut t, "Data", PropKind::Array(Box::new(PropKind::Struct(entry))));
    let instance = t.vm.space.classes.define_struct("WillowGame.ToyInstanceDataState", None, vec![data]).unwrap();
    let flag = f(&mut t, "bNeedToApplyThisState", PropKind::Bool);
    let flags_field = f(&mut t, "BehaviorSequenceEnabledFlags", PropKind::Int);
    let susp_field = f(&mut t, "bIsProcessSuspended", PropKind::Bool);
    let replicated = t
        .vm
        .space
        .classes
        .define_struct("WillowGame.ToyReplicatedState", None, vec![flag, flags_field, susp_field])
        .unwrap();
    let role_vals = ["ROLE_None", "ROLE_SimulatedProxy", "ROLE_AutonomousProxy", "ROLE_Authority"]
        .iter()
        .map(|v| n(&mut t, v))
        .collect();
    let role_enum = t.vm.space.classes.define_enum("Engine.Actor.ENetRole", role_vals).unwrap();
    let mode_vals = ["NM_Standalone", "NM_DedicatedServer", "NM_ListenServer", "NM_Client"]
        .iter()
        .map(|v| n(&mut t, v))
        .collect();
    let mode_enum = t.vm.space.classes.define_enum("Engine.WorldInfo.ENetMode", mode_vals).unwrap();
    let net_mode_field = f(&mut t, "NetMode", PropKind::Byte { enum_: Some(mode_enum) });
    let world = t.vm.space.classes.define("Engine.WorldInfo", None, vec![net_mode_field]).unwrap();
    let fields = vec![
        f(&mut t, "ConsumerHandle", PropKind::Struct(handle)),
        f(&mut t, "BodyClass", o.clone()),
        f(&mut t, "InstanceDataState", PropKind::Struct(instance)),
        f(&mut t, "ReplicatedBehaviorConsumerState", PropKind::Struct(replicated)),
        f(&mut t, "Role", PropKind::Byte { enum_: Some(role_enum) }),
        f(&mut t, "Controller", o.clone()),
        f(&mut t, "WorldInfo", o.clone()),
    ];
    let pawn = t.vm.space.classes.define("WillowGame.WillowPawn", None, fields).unwrap();
    let ai_class_field = f(&mut t, "AIClass", o.clone());
    let ai = t.vm.space.classes.define("WillowGame.WillowAIPawn", Some(pawn), vec![ai_class_field]).unwrap();
    let bpd = f(&mut t, "BehaviorProviderDefinition", o.clone());
    let ai_def = t.vm.space.classes.define("GearboxFramework.AIDefinition", None, vec![bpd.clone()]).unwrap();
    let ai_def_field = f(&mut t, "AIDef", o.clone());
    let ai_class = t
        .vm
        .space
        .classes
        .define("WillowGame.AIClassDefinition", None, vec![bpd.clone(), ai_def_field])
        .unwrap();
    let holder = t.vm.space.classes.define("WillowGame.ToyDefinitionHolder", None, vec![bpd.clone()]).unwrap();
    let base = t.vm.space.classes.define("WillowGame.HitRegionDefinition", None, vec![bpd]).unwrap();
    let death = f(&mut t, "OverrideDeathDef", o.clone());
    let region = t.vm.space.classes.define("WillowGame.BodyHitRegionDefinition", Some(base), vec![death]).unwrap();
    let other_region = t.vm.space.classes.define("WillowGame.ToyOtherHitRegion", Some(base), vec![]).unwrap();
    let list = || PropKind::Array(Box::new(PropKind::Object { class: bare }));
    let body_fields = vec![
        f(&mut t, "ScrapedStances", list()),
        f(&mut t, "DefaultHitRegion", o.clone()),
        f(&mut t, "HitRegionList", list()),
        f(&mut t, "DeathDef", o.clone()),
        f(&mut t, "PlayerEventDef", o),
    ];
    let body = t.vm.space.classes.define("WillowGame.ToyBodyClass", None, body_fields).unwrap();
    if declare {
        let decl = FunctionDecl::native(
            ObjectPath::parse(INITIALIZE_BEHAVIOR_PROVIDERS).unwrap(),
            INITIALIZE_BEHAVIOR_PROVIDERS,
        )
        .with_owner(pawn);
        t.vm.declare_function(decl).expect("declared");
        let ai_decl = FunctionDecl::native(
            ObjectPath::parse(AI_INITIALIZE_BEHAVIOR_PROVIDERS).unwrap(),
            AI_INITIALIZE_BEHAVIOR_PROVIDERS,
        )
        .with_owner(ai);
        t.vm.declare_function(ai_decl).expect("declared");
        let rep_decl = FunctionDecl::native(
            ObjectPath::parse(PROCESS_REPLICATED_STATE).unwrap(),
            PROCESS_REPLICATED_STATE,
        )
        .with_params(vec![
            PropertyDecl::new(n(&mut t, "ConsumerHandle"), PropKind::Struct(handle)).with_flags(PropertyDecl::PARAM),
            PropertyDecl::new(n(&mut t, "ReplicatedConsumerState"), PropKind::Struct(replicated))
                .with_flags(PropertyDecl::PARAM),
        ])
        .with_result(PropertyDecl::new(n(&mut t, "ReturnValue"), PropKind::Bool).with_flags(PropertyDecl::RETURN));
        t.vm.declare_function(rep_decl).expect("declared");
    }
    if pack {
        Pack.register(&mut t.vm).unwrap();
    }
    Pawns { t, pawn, ai, ai_class, ai_def, world, body, region, other_region, holder, instance, entry, component, replicated }
}

impl Pawns {
    fn obj(&mut self, class: ClassId, name: &str) -> ObjRef {
        self.t.object(class, name)
    }

    /// Sets `o.name` to `v` with no write counted (set-up only).
    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.t.vm.space.heap.get(o).unwrap().class;
        let p = self.t.vm.space.prop(class, name).unwrap();
        *self.t.vm.space.slot_mut(o, PropAddr::scalar(p)).unwrap() = v;
    }

    fn get(&self, o: ObjRef, name: &str) -> Value {
        let class = self.t.vm.space.heap.get(o).unwrap().class;
        let p = self.t.vm.space.prop(class, name).unwrap();
        self.t.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }

    /// A pawn of `class` with `PID` -1, its body class `body`, no instance data and the flag clear.
    fn pawn_of(&mut self, class: ClassId, body: Option<ObjRef>) -> ObjRef {
        let p = self.obj(class, "Maya");
        let h = self.t.handle(INVALID_PID);
        self.set(p, "ConsumerHandle", h);
        self.set(p, "BodyClass", Value::Object(body));
        self.set_instances(p, &[]);
        self.set_flag(p, false);
        p
    }

    fn pawn(&mut self, body: Option<ObjRef>) -> ObjRef {
        self.pawn_of(self.pawn, body)
    }

    fn set_instances(&mut self, pawn: ObjRef, regions: &[Option<ObjRef>]) {
        let entries = regions
            .iter()
            .map(|r| {
                Value::structure(self.entry, vec![Value::structure(self.component, vec![Value::Object(*r)])])
            })
            .collect();
        let v = Value::structure(self.instance, vec![Value::array(entries)]);
        self.set(pawn, "InstanceDataState", v);
    }

    fn set_flag(&mut self, pawn: ObjRef, on: bool) {
        self.set_replicated(pawn, on, 0, false);
    }

    fn set_replicated(&mut self, pawn: ObjRef, need_apply: bool, flags: i32, suspended: bool) {
        let v = Value::structure(
            self.replicated,
            vec![Value::Bool(need_apply), Value::Int(flags), Value::Bool(suspended)],
        );
        self.set(pawn, "ReplicatedBehaviorConsumerState", v);
    }

    /// An object of `class` whose `BehaviorProviderDefinition` is `definition`.
    fn holding(&mut self, class: ClassId, name: &str, definition: Option<ObjRef>) -> ObjRef {
        let o = self.obj(class, name);
        self.set(o, "BehaviorProviderDefinition", Value::Object(definition));
        o
    }

    fn body_class(&mut self) -> ObjRef {
        let b = self.obj(self.body, "BodyClass_Toy");
        for list in ["ScrapedStances", "HitRegionList"] {
            self.set(b, list, Value::array(vec![]));
        }
        b
    }

    fn list(&mut self, o: ObjRef, name: &str, items: &[Option<ObjRef>]) {
        self.set(o, name, Value::array(items.iter().map(|i| Value::Object(*i)).collect()));
    }

    fn def(&mut self, file: &str, path: &str) -> ObjRef {
        self.t.definition(file, path)
    }

    fn run(&mut self, pawn: ObjRef) -> Result<Value, VmError> {
        self.t.call(INITIALIZE_BEHAVIOR_PROVIDERS, Some(pawn), vec![])
    }

    fn pid(&self, pawn: ObjRef) -> i32 {
        let h = self.get(pawn, "ConsumerHandle");
        self.t.pid_of(&h)
    }

    /// The stock paths of the providers on the pawn's kernel process.
    fn providers(&self, pawn: ObjRef) -> Vec<String> {
        let pid = process_of(&self.t.vm, pawn).unwrap().expect("a kernel process");
        provider_paths(&self.t.vm, pid).unwrap().unwrap()
    }

    fn path(&self, d: ObjRef) -> String {
        stock_path(&self.t.vm, d).unwrap()
    }

    /// Runs the native on `pawn`, expecting a `NotYet` with nothing counted and no process made; answers its text.
    fn refused(&mut self, pawn: ObjRef, missing: Missing) -> String {
        let before = counters(&self.t.vm);
        let text = match self.run(pawn) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, missing, "{n}");
                n.to_string()
            }
            other => panic!("expected NotYet, got {other:?}"),
        };
        assert_eq!(counters(&self.t.vm), before, "{text}: nothing counted");
        assert!(!ow_core::notyet::is_partial_writes(&text), "{text}");
        assert_eq!(self.pid(pawn), INVALID_PID, "{text}: the handle is unchanged");
        assert_eq!(process_of(&self.t.vm, pawn).unwrap(), None, "{text}: no process");
        text
    }
}

/// `NotYet::layer_absent`'s kind, whatever the layer.
fn is_layer_absent(m: &Missing) -> bool {
    matches!(m, Missing::LayerAbsent(_))
}


// 1.
#[test]
fn a_handle_other_than_minus_one_does_nothing() {
    let mut x = pawns(ParityMode::Off, true, true);
    let p = x.pawn(None);
    let h = x.t.handle(5);
    x.set(p, "ConsumerHandle", h);
    let before = counters(&x.t.vm);
    assert_eq!(x.run(p).unwrap(), Value::None);
    assert_eq!(counters(&x.t.vm), before);
    assert_eq!(x.pid(p), 5);
    assert_eq!(process_of(&x.t.vm, p).unwrap(), None);
}

// 2.
#[test]
fn no_kernel_service_is_the_kernel_layer_absent() {
    let mut x = pawns(ParityMode::Off, true, false);
    let f = x.t.vm.find_function(INITIALIZE_BEHAVIOR_PROVIDERS).unwrap();
    x.t.vm.register_native_for(f, Rc::new(super::super::pawn_providers::native)).unwrap();
    let p = x.pawn(None);
    let before = counters(&x.t.vm);
    match x.run(p) {
        Err(VmError::NotYet(n)) => {
            assert!(is_layer_absent(&n.missing) && n.what.contains("the behavior kernel natives"), "{n}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(counters(&x.t.vm), before);
    assert_eq!(x.pid(p), INVALID_PID);
}

// 3.
#[test]
fn no_body_class_registers_a_process_with_no_provider() {
    let mut x = pawns(ParityMode::Off, true, true);
    let p = x.pawn(None);
    assert_eq!(x.run(p).unwrap(), Value::None);
    assert_eq!(x.pid(p), 0, "the lowest free PID");
    assert_eq!(process_of(&x.t.vm, p).unwrap(), Some(0));
    assert_eq!(owner_of(&x.t.vm, 0).unwrap(), Some(Owner::Kernel));
    assert!(x.providers(p).is_empty());
}

// 4.
#[test]
fn a_definition_with_no_sequences_is_not_registered() {
    let mut x = pawns(ParityMode::Off, true, true);
    let empty = x.def("TestCreateEmpty", CREATE_EMPTY);
    let death = x.holding(x.holder, "Death_Toy", Some(empty));
    let b = x.body_class();
    x.set(b, "DeathDef", Value::Object(Some(death)));
    let p = x.pawn(Some(b));
    x.run(p).unwrap();
    assert_eq!(x.pid(p), 0);
    assert!(x.providers(p).is_empty());
}

// 5.
#[test]
fn a_stance_with_one_enabled_sequence_registers_and_runs_pass_one() {
    let mut x = pawns(ParityMode::Off, true, true);
    let ok = x.def("TestPassOk", PASS_OK);
    let stance = x.holding(x.holder, "Stance_Crouch", Some(ok));
    let none = x.holding(x.holder, "Stance_None", None);
    let b = x.body_class();
    x.list(b, "ScrapedStances", &[None, Some(none), Some(stance)]);
    let p = x.pawn(Some(b));
    x.run(p).unwrap();
    assert_eq!(x.providers(p), vec![x.path(ok)]);
    assert_eq!(x.t.seen(), vec!["OnBehaviorSequenceEnabled PO consumer=Maya".to_string()]);
}

// 6, and Maya's shape (section 2.3): the conditioned events definition refuses with nothing written.
#[test]
fn a_conditioned_player_event_definition_with_an_unloaded_condition_is_refused() {
    let mut x = pawns(ParityMode::Off, true, true);
    let cond = x.def("TestCond", CONDITIONAL);
    let ok = x.def("TestPassOk", PASS_OK);
    let empty = x.def("TestCreateEmpty", CREATE_EMPTY);
    let b = x.body_class();
    let mut stances = Vec::new();
    for i in 0..4 {
        stances.push(Some(x.holding(x.holder, &format!("Stance_{i}"), Some(empty))));
    }
    stances.push(Some(x.holding(x.holder, "Stance_Crouch", Some(ok))));
    x.list(b, "ScrapedStances", &stances);
    let death = x.holding(x.holder, "Death_Toy", Some(empty));
    let events = x.holding(x.holder, "PlayerEvents_Toy", Some(cond));
    x.set(b, "DeathDef", Value::Object(Some(death)));
    x.set(b, "PlayerEventDef", Value::Object(Some(events)));
    let default = x.holding(x.region, "HitRegion_Body", Some(empty));
    x.set(b, "DefaultHitRegion", Value::Object(Some(default)));
    let p = x.pawn(Some(b));
    // Pass 2's plan (lane IMPL-BEHAVIOR-KERNEL-PASS2) replaces the pass-2 LayerAbsent: its step 1, the condition a
    // store handle not loaded yet (the preflight loads nothing), is the not-loaded NotRead, before any write.
    let text = x.refused(p, Missing::NotRead);
    assert!(text.contains("a CustomEnableCondition the store has not loaded"), "{text}");
    // Lane IMPL-PASS2-CONDITION-PRELOAD: the refusal names the unloaded condition, its kind unchanged.
    let named = format!("{}: TestCond.ToyConditionalProvider.Condition", crate::kernel::natives::pass2::CONDITION_NOT_LOADED);
    assert!(text.starts_with(&named), "{text}");
    assert!(x.t.seen().is_empty(), "pass 1 never ran");
}

// 7. Repeat registration (DefaultHitRegion also present in HitRegionList) is idempotent (#870 §4.2).
#[test]
fn a_default_hit_region_in_the_list_is_idempotent() {
    let mut x = pawns(ParityMode::Off, true, true);
    let ok = x.def("TestPassOk", PASS_OK);
    let region = x.holding(x.region, "HitRegion_Body", Some(ok));
    let b = x.body_class();
    x.set(b, "DefaultHitRegion", Value::Object(Some(region)));
    x.list(b, "HitRegionList", &[Some(region)]);
    let p = x.pawn(Some(b));
    x.run(p).unwrap();
    assert_eq!(x.providers(p), vec![x.path(ok)], "registered once, second call idempotent");
}

// 8.
#[test]
fn a_default_hit_region_with_an_empty_list_is_not_registered() {
    let mut x = pawns(ParityMode::Off, true, true);
    let ok = x.def("TestPassOk", PASS_OK);
    let region = x.holding(x.region, "HitRegion_Body", Some(ok));
    let b = x.body_class();
    x.set(b, "DefaultHitRegion", Value::Object(Some(region)));
    let p = x.pawn(Some(b));
    x.run(p).unwrap();
    assert!(x.providers(p).is_empty());
    // A default not in a non-empty list is not handed over either.
    let mut y = pawns(ParityMode::Off, true, true);
    let ok = y.def("TestPassOk", PASS_OK);
    let delay = y.def("TestDelay", DELAYED);
    let default = y.holding(y.region, "HitRegion_Body", Some(ok));
    let other = y.holding(y.region, "HitRegion_Head", Some(delay));
    let b = y.body_class();
    y.set(b, "DefaultHitRegion", Value::Object(Some(default)));
    y.list(b, "HitRegionList", &[Some(other)]);
    let p = y.pawn(Some(b));
    y.run(p).unwrap();
    assert_eq!(y.providers(p), vec![y.path(delay)]);
}

// 9.
#[test]
fn a_hit_region_entry_then_its_override_death_definition() {
    let mut x = pawns(ParityMode::Off, true, true);
    let ok = x.def("TestPassOk", PASS_OK);
    let delay = x.def("TestDelay", DELAYED);
    let death = x.holding(x.holder, "Death_Override", Some(delay));
    let region = x.holding(x.region, "HitRegion_Head", Some(ok));
    x.set(region, "OverrideDeathDef", Value::Object(Some(death)));
    let b = x.body_class();
    x.list(b, "HitRegionList", &[None, Some(region)]);
    let p = x.pawn(Some(b));
    x.run(p).unwrap();
    assert_eq!(x.providers(p), vec![x.path(ok), x.path(delay)]);
}

// 10.
#[test]
fn instance_data_hit_regions_register_only_body_hit_regions() {
    let mut x = pawns(ParityMode::Off, true, true);
    let ok = x.def("TestPassOk", PASS_OK);
    let delay = x.def("TestDelay", DELAYED);
    let body_region = x.holding(x.region, "HitRegion_Attachment", Some(ok));
    let other = x.holding(x.other_region, "HitRegion_Other", Some(delay));
    let b = x.body_class();
    let p = x.pawn(Some(b));
    x.set_instances(p, &[None, Some(other), Some(body_region)]);
    x.run(p).unwrap();
    assert_eq!(x.providers(p), vec![x.path(ok)]);
}

// 11. ReplicatedBehaviorConsumerState with bNeedToApplyThisState set is applied and cleared (#870 §4.3).
#[test]
fn the_replicated_state_flag_applies_and_clears() {
    let mut x = pawns(ParityMode::Off, true, true);
    let bpd = x.def("TestBpd", PROVIDER);
    let stance = x.holding(x.holder, "Stance_Rep", Some(bpd));
    let b = x.body_class();
    x.list(b, "ScrapedStances", &[Some(stance)]);
    let p = x.pawn(Some(b));
    // TestBpd has Main (bit 0, on at spawn) and Side (bit 1, off at spawn); apply 0b10 + suspended=true.
    x.set_replicated(p, true, 0b10, true);
    x.run(p).unwrap();
    let pid = x.pid(p);
    assert_eq!(pid, 0);
    assert!(is_process_suspended(&x.t.vm, pid).unwrap());
    let h = x.get(p, "ConsumerHandle");
    let main = x.t.name("Main");
    let side = x.t.name("Side");
    assert_eq!(
        x.t.call(IS_SEQUENCE_ENABLED, None, vec![h.clone(), Value::Object(Some(bpd)), main]).unwrap(),
        Value::Bool(false),
        "bit 0 cleared"
    );
    assert_eq!(
        x.t.call(IS_SEQUENCE_ENABLED, None, vec![h, Value::Object(Some(bpd)), side]).unwrap(),
        Value::Bool(true),
        "bit 1 set"
    );
    let rep = x.get(p, "ReplicatedBehaviorConsumerState");
    assert_eq!(
        crate::provider::field(&x.t.vm.space, &rep, "bNeedToApplyThisState"),
        Some(&Value::Bool(false)),
        "bNeedToApplyThisState cleared after apply"
    );
}

// 12.
#[test]
fn a_stance_the_store_has_not_loaded_is_refused_with_no_load() {
    let mut x = pawns(ParityMode::Off, true, true);
    let cond = x.def("TestCond", CONDITIONAL);
    // The conditional provider names its package's `Condition` export, which stays an unloaded store handle.
    let seqs = x.get(cond, "BehaviorSequences");
    let first = &seqs.elements().expect("sequences")[0];
    let lazy = match crate::provider::field(&x.t.vm.space, first, "CustomEnableCondition") {
        Some(Value::Object(Some(o))) => *o,
        other => panic!("{other:?}"),
    };
    assert!(x.t.vm.defs.is_unloaded(&x.t.vm.space, lazy));
    let b = x.body_class();
    x.list(b, "ScrapedStances", &[Some(lazy)]);
    let p = x.pawn(Some(b));
    let text = x.refused(p, Missing::NotRead);
    assert!(text.contains(PROVIDERS_NOT_LOADED), "{text}");
    assert!(x.t.vm.defs.is_unloaded(&x.t.vm.space, lazy), "still unloaded");
}

// 13.
#[test]
fn the_providers_come_in_the_list_order() {
    let mut x = pawns(ParityMode::Off, true, true);
    let [a, b_, c, d] = [
        x.def("TestPassOk", PASS_OK),
        x.def("TestDelay", DELAYED),
        x.def("TestBpd", PROVIDER),
        x.def("TestCreateB", CREATE_B),
    ];
    let region = x.holding(x.region, "HitRegion_Head", Some(a));
    let stance = x.holding(x.holder, "Stance_Run", Some(b_));
    let death = x.holding(x.holder, "Death_Toy", Some(c));
    let events = x.holding(x.holder, "PlayerEvents_Toy", Some(d));
    let body = x.body_class();
    x.list(body, "HitRegionList", &[Some(region)]);
    x.list(body, "ScrapedStances", &[Some(stance)]);
    x.set(body, "DeathDef", Value::Object(Some(death)));
    x.set(body, "PlayerEventDef", Value::Object(Some(events)));
    let p = x.pawn(Some(body));
    x.run(p).unwrap();
    assert_eq!(x.providers(p), vec![x.path(a), x.path(b_), x.path(c), x.path(d)]);
}

// 14.
#[test]
fn a_later_pass_one_refusal_carries_the_partial_writes_prefix() {
    let mut x = pawns(ParityMode::Off, true, true);
    let ok = x.def("TestPassOk", PASS_OK);
    let refuse = x.def("TestPassRefuse", PASS_REFUSE);
    let stance = x.holding(x.holder, "Stance_Crouch", Some(ok));
    let death = x.holding(x.holder, "Death_Toy", Some(refuse));
    let b = x.body_class();
    x.list(b, "ScrapedStances", &[Some(stance)]);
    x.set(b, "DeathDef", Value::Object(Some(death)));
    let p = x.pawn(Some(b));
    match x.run(p) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert!(ow_core::notyet::is_partial_writes(&n.what), "{n}");
            assert!(n.what.contains("an invented OnCreate behavior"), "{n}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(x.pid(p), 0, "the registration stays");
    assert_eq!(x.providers(p), vec![x.path(ok)], "the refused provider is not kept");
}

// 15. WillowAIPawn with Role == ROLE_Authority && Controller == None is a zero-write no-op (#870 §4.1).
#[test]
fn an_ai_pawn_on_authority_without_controller_is_a_no_op() {
    let mut x = pawns(ParityMode::Off, true, true);
    let p = x.pawn_of(x.ai, None);
    x.set(p, "Role", Value::Byte(3)); // ROLE_Authority
    x.set(p, "Controller", Value::Object(None));
    let before = counters(&x.t.vm);
    assert_eq!(x.run(p).unwrap(), Value::None);
    assert_eq!(counters(&x.t.vm), before, "zero writes");
    assert_eq!(x.pid(p), INVALID_PID, "PID stays -1");
    assert_eq!(process_of(&x.t.vm, p).unwrap(), None);
}

// 16. Preflight catches an unloaded condition even when preceded by idempotent duplicate definitions.
#[test]
fn preflight_seven_takes_the_first_definition_that_refuses() {
    // A conditioned definition first, then a repeat of another: the condition.
    let mut x = pawns(ParityMode::Off, true, true);
    let cond = x.def("TestCond", CONDITIONAL);
    let ok = x.def("TestPassOk", PASS_OK);
    let s1 = x.holding(x.holder, "Stance_A", Some(cond));
    let s2 = x.holding(x.holder, "Stance_B", Some(ok));
    let s3 = x.holding(x.holder, "Stance_C", Some(ok));
    let b = x.body_class();
    x.list(b, "ScrapedStances", &[Some(s1), Some(s2), Some(s3)]);
    let p = x.pawn(Some(b));
    let text = x.refused(p, Missing::NotRead);
    assert!(text.contains("a CustomEnableCondition the store has not loaded"), "{text}");
    // Idempotent duplicate definitions followed by a conditioned definition: the conditioned definition refuses before any write.
    let mut y = pawns(ParityMode::Off, true, true);
    let cond = y.def("TestCond", CONDITIONAL);
    let ok = y.def("TestPassOk", PASS_OK);
    let s1 = y.holding(y.holder, "Stance_A", Some(ok));
    let s2 = y.holding(y.holder, "Stance_B", Some(ok));
    let s3 = y.holding(y.holder, "Stance_C", Some(cond));
    let b = y.body_class();
    y.list(b, "ScrapedStances", &[Some(s1), Some(s2), Some(s3)]);
    let p = y.pawn(Some(b));
    let text = y.refused(p, Missing::NotRead);
    assert!(text.contains("a CustomEnableCondition the store has not loaded"), "{text}");
}

// Preflight 5: a pawn the kernel already holds is RegisterBehaviorConsumer's refusal, before any write.
#[test]
fn a_pawn_the_kernel_already_registered_is_refused() {
    let mut x = pawns(ParityMode::Off, true, true);
    let p = x.pawn(None);
    x.t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(p))]).unwrap();
    let before = counters(&x.t.vm);
    match x.run(p) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("RegisterBehaviorConsumer of a consumer the kernel already registered"), "{n}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(counters(&x.t.vm), before);
}

// Preflight 2: a pawn class missing a declaration is a data error naming the field, before any write.
#[test]
fn a_missing_declaration_is_a_script_error() {
    let mut x = pawns(ParityMode::Off, true, true);
    let handle = x.t.handle;
    let field = PropertyDecl::new(x.t.vm.space.names.intern("ConsumerHandle"), PropKind::Struct(handle));
    let thin = x.t.vm.space.classes.define("WillowGame.ToyThinPawn", Some(x.t.bare), vec![field]).unwrap();
    let p = x.obj(thin, "Thin");
    let h = x.t.handle(INVALID_PID);
    x.set(p, "ConsumerHandle", h);
    let f = x.t.vm.find_function(INITIALIZE_BEHAVIOR_PROVIDERS).unwrap();
    let before = counters(&x.t.vm);
    match x.t.vm.call(f, Some(p), vec![]) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("declares no BodyClass"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(counters(&x.t.vm), before);
}

// Reference binds nothing: the stub policy answers.
#[test]
fn reference_leaves_the_native_unbound() {
    let mut x = pawns(ParityMode::Reference, true, true);
    let p = x.pawn(None);
    assert_eq!(x.run(p).unwrap(), Value::None);
    assert!(x.t.vm.log.iter().any(|l| l.starts_with("UNIMPLEMENTED")), "{:?}", x.t.vm.log);
    assert_eq!(x.pid(p), INVALID_PID);
    assert_eq!(process_of(&x.t.vm, p).unwrap(), None);
}

// ---------------------------------------------------------------------------------------------------------------
// #870 pawn-provider & replicated-state extensions (decision 2026-12-04-48, section 6 oracles 10-11)
// ---------------------------------------------------------------------------------------------------------------

/// #870 §6 oracle 10: `WillowAIPawn` with `Controller != None` registers `BodyClass` providers, then `AIClass`
/// provider, then `AIClass.AIDef` provider in order; calling a second time (even when `PID != -1`) is idempotent,
/// and adding a new `AIClass` provider when `PID != -1` still runs step 3 without repeating the `WillowPawn` part.
#[test]
fn ai_pawn_with_controller_registers_body_then_ai_class_then_ai_def() {
    let mut x = pawns(ParityMode::Off, true, true);
    let [body_prov, ai_prov, aidef_prov, late_prov] = [
        x.def("TestPassOk", PASS_OK),
        x.def("TestDelay", DELAYED),
        x.def("TestBpd", PROVIDER),
        x.def("TestCreateB", CREATE_B),
    ];
    let stance = x.holding(x.holder, "Stance_AI", Some(body_prov));
    let body = x.body_class();
    x.list(body, "ScrapedStances", &[Some(stance)]);

    let aidef = x.holding(x.ai_def, "AIDef_Skag", Some(aidef_prov));
    let aiclass = x.holding(x.ai_class, "AIClass_Skag", Some(ai_prov));
    x.set(aiclass, "AIDef", Value::Object(Some(aidef)));

    let ctrl = x.obj(x.t.bare, "WillowMind_0");
    let p = x.pawn_of(x.ai, Some(body));
    x.set(p, "Role", Value::Byte(3)); // ROLE_Authority
    x.set(p, "Controller", Value::Object(None));
    x.set(p, "AIClass", Value::Object(Some(aiclass)));

    // Gate: Authority && Controller == None -> no-op.
    x.t.call(AI_INITIALIZE_BEHAVIOR_PROVIDERS, Some(p), vec![]).unwrap();
    assert_eq!(x.pid(p), INVALID_PID);
    assert_eq!(process_of(&x.t.vm, p).unwrap(), None);

    // Give it a Controller: registers BodyClass, then AIClass, then AIClass.AIDef in exact order.
    x.set(p, "Controller", Value::Object(Some(ctrl)));
    x.t.call(AI_INITIALIZE_BEHAVIOR_PROVIDERS, Some(p), vec![]).unwrap();
    assert_eq!(x.pid(p), 0);
    assert_eq!(
        x.providers(p),
        vec![x.path(body_prov), x.path(ai_prov), x.path(aidef_prov)]
    );

    // Calling again when PID != -1 is idempotent (no duplicate, no error).
    x.t.call(AI_INITIALIZE_BEHAVIOR_PROVIDERS, Some(p), vec![]).unwrap();
    assert_eq!(
        x.providers(p),
        vec![x.path(body_prov), x.path(ai_prov), x.path(aidef_prov)]
    );

    // Assigning a new AIClass provider when PID != -1 still runs step 3 and registers the new provider.
    let late_aiclass = x.holding(x.ai_class, "AIClass_Late", Some(late_prov));
    x.set(p, "AIClass", Value::Object(Some(late_aiclass)));
    x.t.call(AI_INITIALIZE_BEHAVIOR_PROVIDERS, Some(p), vec![]).unwrap();
    assert_eq!(
        x.providers(p),
        vec![x.path(body_prov), x.path(ai_prov), x.path(aidef_prov), x.path(late_prov)]
    );
}

/// #870 §4.2: repeat `IntializeBehaviorProviderForConsumer` is idempotent and consumes one pending deferred
/// registration entry when present.
#[test]
fn repeat_provider_registration_is_idempotent_and_consumes_deferred() {
    let mut x = pawns(ParityMode::Off, true, true);
    let ok = x.def("TestPassOk", PASS_OK);
    let p = x.pawn(None);
    x.run(p).unwrap();
    let pid = x.pid(p);
    let h = x.get(p, "ConsumerHandle");

    x.t.call(INITIALIZE_PROVIDER, None, vec![h.clone(), Value::Object(Some(ok))]).unwrap();
    assert_eq!(x.providers(p), vec![x.path(ok)]);

    assert!(queue_deferred_registration(&mut x.t.vm, pid, ok).unwrap());
    assert_eq!(deferred_registrations_of(&x.t.vm, pid).unwrap(), vec![ok]);

    // Repeat registration consumes the pending deferred entry without duplicating the provider.
    x.t.call(INITIALIZE_PROVIDER, None, vec![h.clone(), Value::Object(Some(ok))]).unwrap();
    assert_eq!(x.providers(p), vec![x.path(ok)]);
    assert!(deferred_registrations_of(&x.t.vm, pid).unwrap().is_empty());

    // A third call with no pending deferred entry is a silent no-op.
    x.t.call(INITIALIZE_PROVIDER, None, vec![h, Value::Object(Some(ok))]).unwrap();
    assert_eq!(x.providers(p), vec![x.path(ok)]);
}

/// #870 §6 oracle 11: `ProcessReplicatedBehaviorConsumerState` applies deterministic bit indices `0..31`, skips
/// sequences registered after `BeginNondeterministicProviderRegistration` (bit 32), toggles `bIsProcessSuspended`,
/// mirrors updated snapshot fields on non-client worlds, and returns `true` for invalid/dead handles.
#[test]
fn replicated_state_applies_deterministic_bits_and_skips_nondeterministic() {
    let mut x = pawns(ParityMode::Off, true, true);
    let bpd = x.def("TestBpd", PROVIDER); // 2 sequences: Main (on at spawn, bit 0), Side (off at spawn, bit 1)
    let ok = x.def("TestPassOk", PASS_OK); // 1 sequence: PO (on at spawn, registered after BeginNondeterministic -> bit 32)
    let world = x.obj(x.world, "StandaloneWorld");
    x.set(world, "NetMode", Value::Byte(0)); // NM_Standalone
    let p = x.pawn(None);
    x.set(p, "WorldInfo", Value::Object(Some(world)));
    x.run(p).unwrap();
    let pid = x.pid(p);
    let h = x.get(p, "ConsumerHandle");

    // Register deterministic provider (bits 0 and 1), then enter nondeterministic mode and register `ok` (bit 32).
    x.t.call(INITIALIZE_PROVIDER, None, vec![h.clone(), Value::Object(Some(bpd))]).unwrap();
    x.t.call(BEGIN_NONDETERMINISTIC, None, vec![h.clone()]).unwrap();
    x.t.call(INITIALIZE_PROVIDER, None, vec![h.clone(), Value::Object(Some(ok))]).unwrap();

    // Non-client world mirrored initial deterministic mask = 0b01 (Main on, Side off; PO bit 32 excluded).
    let rep_before = x.get(p, "ReplicatedBehaviorConsumerState");
    assert_eq!(
        crate::provider::field(&x.t.vm.space, &rep_before, "BehaviorSequenceEnabledFlags"),
        Some(&Value::Int(0b01))
    );

    // Apply flags = 0b10 (disable bit 0 Main, enable bit 1 Side; leave bit 32 PO enabled) + suspended = true.
    let state = Value::structure(
        x.replicated,
        vec![Value::Bool(true), Value::Int(0b10), Value::Bool(true)],
    );
    let keep = x
        .t
        .call(PROCESS_REPLICATED_STATE, None, vec![h.clone(), state.clone()])
        .unwrap();
    assert_eq!(keep, Value::Bool(false), "applied -> clear bNeedToApplyThisState");

    let main = x.t.name("Main");
    let side = x.t.name("Side");
    let create = x.t.name("Create");
    assert_eq!(
        x.t.call(IS_SEQUENCE_ENABLED, None, vec![h.clone(), Value::Object(Some(bpd)), main]).unwrap(),
        Value::Bool(false),
        "bit 0 disabled"
    );
    assert_eq!(
        x.t.call(IS_SEQUENCE_ENABLED, None, vec![h.clone(), Value::Object(Some(bpd)), side]).unwrap(),
        Value::Bool(true),
        "bit 1 enabled"
    );
    assert_eq!(
        x.t.call(IS_SEQUENCE_ENABLED, None, vec![h.clone(), Value::Object(Some(ok)), create]).unwrap(),
        Value::Bool(true),
        "nondeterministic sequence (bit 32) untouched"
    );
    assert!(is_process_suspended(&x.t.vm, pid).unwrap());

    // Snapshot mirrored updated mask = 0b10 and bIsProcessSuspended = true on non-client world.
    let rep_after = x.get(p, "ReplicatedBehaviorConsumerState");
    assert_eq!(
        crate::provider::field(&x.t.vm.space, &rep_after, "BehaviorSequenceEnabledFlags"),
        Some(&Value::Int(0b10))
    );
    assert_eq!(
        crate::provider::field(&x.t.vm.space, &rep_after, "bIsProcessSuspended"),
        Some(&Value::Bool(true))
    );

    // Invalid PID (-1) or unknown PID returns true (keep bNeedToApplyThisState set).
    let invalid_h = x.t.handle(INVALID_PID);
    assert_eq!(
        x.t.call(PROCESS_REPLICATED_STATE, None, vec![invalid_h, state.clone()]).unwrap(),
        Value::Bool(true)
    );
    let dead_h = x.t.handle(999);
    assert_eq!(
        x.t.call(PROCESS_REPLICATED_STATE, None, vec![dead_h, state]).unwrap(),
        Value::Bool(true)
    );
}

/// Reference mode leaves `WillowAIPawn.InitializeBehaviorProviders` and `ProcessReplicatedBehaviorConsumerState` unbound.
#[test]
fn reference_leaves_ai_init_and_process_replicated_unbound() {
    let mut x = pawns(ParityMode::Reference, true, true);
    let p = x.pawn_of(x.ai, None);
    assert_eq!(
        x.t.call(AI_INITIALIZE_BEHAVIOR_PROVIDERS, Some(p), vec![]).unwrap(),
        Value::None
    );
    assert!(
        x.t.vm.log.iter().any(|l| l.contains("WillowAIPawn.InitializeBehaviorProviders")),
        "{:?}",
        x.t.vm.log
    );
    let h = x.t.handle(INVALID_PID);
    let state = Value::structure(
        x.replicated,
        vec![Value::Bool(true), Value::Int(0), Value::Bool(false)],
    );
    assert_eq!(
        x.t.call(PROCESS_REPLICATED_STATE, None, vec![h, state]).unwrap(),
        Value::Bool(false),
        "Reference stub returns default bool"
    );
    assert!(
        x.t.vm.log.iter().any(|l| l.contains("ProcessReplicatedBehaviorConsumerState")),
        "{:?}",
        x.t.vm.log
    );
}

/// Hardening: a slotless non-`BodyHitRegionDefinition` in `InstanceDataState.Data` is skipped cleanly (class check
/// precedes residency) rather than refused with `NOT_LOADED`.
#[test]
fn slotless_non_body_hit_region_in_instance_data_is_skipped() {
    use ow_object::heap::Origin;
    use ow_object::layout::{PropKind, PropertyDecl};

    let mut x = pawns(ParityMode::Off, true, true);
    let non_body_cls = x
        .t
        .vm
        .space
        .classes
        .define(
            "Test.NonBodyHitRegion",
            Some(x.t.bare),
            vec![PropertyDecl::new(x.t.vm.space.names.intern("Dummy"), PropKind::Int)],
        )
        .unwrap();
    let non_body = x.t.vm.space.alloc(non_body_cls, "OtherRegion", None, Origin::Runtime).unwrap();
    x.t.vm.space.heap.get_mut(non_body).unwrap().slots.clear();

    let body = x.obj(x.body, "EmptyBody");
    let p = x.pawn(Some(body));
    x.set_instances(p, &[Some(non_body)]);

    x.run(p).unwrap();
    assert!(x.providers(p).is_empty());
}

/// Hardening: Off `WillowPawn.InitializeBehaviorProviders` refuses both direct and archetype-inherited loader-skipped
/// `BodyClass` write-free with `NotYet { NotRead }`.
#[test]
fn off_pawn_providers_refuses_direct_and_inherited_skipped_body_class_write_free() {
    use ow_attr::registry::AttributeSystem;
    use ow_core::ObjectPath;
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder, ints};
    use ow_vm::api::{NativePack, Vm};

    let mut core = Declarations::new(&[]);
    let obj_c = core.cls("Object", 0);
    core.default_object(obj_c, "Object");
    let core_upk = core.build();

    let mut wg = Declarations::new(&["Int", "Bool", "Object", "Array", "Struct"]);
    let core_pkg = wg.p.add_import("Core", "Package", 0, "Core");
    let obj_w = wg.p.add_import("Core", "Class", core_pkg, "Object");
    let handle_st = wg.struct_("BehaviorConsumerHandle", None);
    wg.prop("Int", handle_st, "PID", 0);
    let comp_st = wg.struct_("ComponentData", None);
    wg.prop("Object", comp_st, "HitRegionDefinition", obj_w);
    let entry_st = wg.struct_("InstanceEntry", None);
    wg.prop("Struct", entry_st, "ComponentData", comp_st);
    let inst_st = wg.struct_("InstanceDataState", None);
    wg.array_of(inst_st, "Data", "Struct", entry_st);
    let rep_st = wg.struct_("ReplicatedBehaviorConsumerState", None);
    wg.prop("Bool", rep_st, "bNeedToApplyThisState", 0);
    wg.prop("Int", rep_st, "BehaviorSequenceEnabledFlags", 0);
    wg.prop("Bool", rep_st, "bIsProcessSuspended", 0);
    let pawn_exp = wg.cls("WillowPawn", obj_w);
    wg.prop("Struct", pawn_exp, "ConsumerHandle", handle_st);
    wg.prop("Object", pawn_exp, "BodyClass", obj_w);
    wg.prop("Struct", pawn_exp, "InstanceDataState", inst_st);
    wg.prop("Struct", pawn_exp, "ReplicatedBehaviorConsumerState", rep_st);
    wg.default_object(pawn_exp, "WillowPawn");
    let wg_upk = wg.build();

    let mut pb = PackageBuilder::new_empty();
    let wg_pkg = pb.add_import("Core", "Package", 0, "WillowGame");
    let pawn_cls = pb.add_import("Core", "Class", wg_pkg, "WillowPawn");
    let none = pb.none();

    let mut direct_body = ints(&[0]);
    direct_body.extend(pb.tag("BodyClass", "IntProperty", &ints(&[1]))); // type mismatch -> skipped
    direct_body.extend_from_slice(&none);
    let direct_idx = pb.add_export(pawn_cls, "DirectSkippedPawn", direct_body);

    let mut inh_body = ints(&[0]);
    inh_body.extend_from_slice(&none);
    let mut inh_exp = Export::new(pawn_cls, "InheritedSkippedPawn", inh_body);
    inh_exp.archetype = direct_idx;
    pb.add_export_with(inh_exp);
    let skip_upk = pb.build();

    let dir = std::env::temp_dir().join(format!("ow-behavior-pawn-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Core.upk", core_upk.as_slice()),
            ("WillowGame.upk", wg_upk.as_slice()),
            ("SkipPawn.upk", skip_upk.as_slice()),
        ],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("synthetic pawn skip store");
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    vm.declare_function(ow_vm::api::FunctionDecl::native(
        ObjectPath::parse(INITIALIZE_BEHAVIOR_PROVIDERS).unwrap(),
        INITIALIZE_BEHAVIOR_PROVIDERS,
    ))
    .unwrap();
    Pack.register(&mut vm).unwrap();
    let init_fn = vm.find_function(INITIALIZE_BEHAVIOR_PROVIDERS).unwrap();

    let direct_pawn = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("SkipPawn.DirectSkippedPawn").unwrap())
        .unwrap()
        .unwrap();
    let inh_pawn = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("SkipPawn.InheritedSkippedPawn").unwrap())
        .unwrap()
        .unwrap();

    let pawn_class = vm.space.heap.get(direct_pawn).unwrap().class;
    let body_prop = vm.space.prop(pawn_class, "BodyClass").unwrap();
    let handle_prop = vm.space.prop(pawn_class, "ConsumerHandle").unwrap();
    assert!(vm.defs.is_skipped(&vm.space, direct_pawn, body_prop));
    assert!(!vm.defs.is_skipped(&vm.space, inh_pawn, body_prop));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, inh_pawn, body_prop));

    let handle_ty = match vm.space.classes.decl(handle_prop).unwrap().kind {
        ow_object::layout::PropKind::Struct(ty) => ty,
        ref other => panic!("expected struct handle, got {other:?}"),
    };
    let marks = |vm: &Vm| (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads());

    for (label, p) in [("direct-pawn", direct_pawn), ("inherited-pawn", inh_pawn)] {
        vm.space
            .write(p, PropAddr::scalar(handle_prop), Value::structure(handle_ty, vec![Value::Int(INVALID_PID)]))
            .unwrap();
        let before = marks(&vm);
        let err = vm.call(init_fn, Some(p), vec![]).unwrap_err();
        let VmError::NotYet(ny) = err else {
            panic!("{label}: expected NotYet, got {err:?}");
        };
        assert!(matches!(ny.missing, Missing::NotRead), "{label}: expected NotRead, got {ny:?}");
        assert!(ny.what.contains("BodyClass"), "{label}: expected BodyClass in {ny:?}");
        assert_eq!(marks(&vm), before, "{label}: must be write-free");
        let after_h = vm.space.read(p, PropAddr::scalar(handle_prop)).unwrap();
        assert_eq!(handle_pid(&vm, after_h), Some(INVALID_PID), "{label}: ConsumerHandle.PID must stay -1");
    }
    assert!(vm.native_shadows().is_empty(), "zero native shadows");
    let _ = std::fs::remove_dir_all(&dir);
}
