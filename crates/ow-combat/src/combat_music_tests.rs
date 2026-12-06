//! NATIVE_COMBAT_MUSIC_AND_AFTER.md section 8, tests 1 to 5, on invented classes (AGENTS.md rule 9: the class and
//! field names are the packages'; every value is invented). AI-assisted (Claude Code).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::*;

struct Fx {
    vm: Vm,
    play_through: StructId,
    balance_state: StructId,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn fx_in(mode: ParityMode) -> Fx {
    fx_with(mode, true)
}

/// The fixture, with or without the `CombatMusicManager` class.
fn fx_with(mode: ParityMode, manager: bool) -> Fx {
    fx_kind(mode, if manager { Kind::Manager } else { Kind::NoManager })
}

/// The fixture's variants (review of #808).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Manager,
    NoManager,
    /// The manager's `CombatMusicParams` declared as a reference to `Engine.DamageType` (item 2).
    MistypedParams,
    /// `WillowGame.GlobalsDefinition` held by a package but not in the class table (item 4).
    ColdDefinition,
    /// The manager class only declared (its id reserved, no layout), as a property declaration leaves it (r2 item 4).
    ReservedManager,
    /// `OnSpawnCustomizations` declared as an `array<int>` (r2 item 5).
    IntCustomizations,
    /// A store holding a params export the fixture reaches as a cold handle (r2 item 1).
    ColdParams,
}

/// A store whose `ToyMusic` package holds a holder class with one object field `Cold`, a `ToyParams` export of it
/// and a `ToyHolderObject` whose `Cold` names `ToyParams`: loading the holder leaves `Cold` a handle not yet loaded.
fn params_store(mode: ParityMode) -> DefStore {
    use ow_package::testkit::ints;
    use ow_package::testkit::script::ScriptToy;
    let mut t = ScriptToy::new(&["Object"]);
    // No parent (the store holds no Core package); the field names its own class.
    let holder = t.class("ToyMusicHolder", 0);
    t.prop("Object", holder, "Cold", 0, holder);
    let mut empty = ints(&[0]);
    empty.extend_from_slice(&t.none);
    let params = t.p.add_export(holder, "ToyParams", empty);
    let mut h = ints(&[0]);
    h.extend(t.p.object_tag("Cold", params));
    h.extend_from_slice(&t.none);
    t.p.add_export(holder, "ToyHolderObject", h);
    let bytes = t.build();
    let dir = std::env::temp_dir().join(format!("ow-combat-music-params-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    DefStore::from_synthetic(&dir, &[("ToyMusic.upk", bytes.as_slice())], ow_defs::identity::IdentityPolicy::FirstInScanOrder, mode).unwrap()
}

/// A store whose `WillowGame` package holds a `GlobalsDefinition` class the table does not (item 4).
fn cold_store(mode: ParityMode) -> DefStore {
    use ow_package::testkit::script::ScriptToy;
    let mut t = ScriptToy::new(&[]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    t.class("GlobalsDefinition", object);
    let bytes = t.build();
    let dir = std::env::temp_dir().join(format!("ow-combat-music-cold-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    DefStore::from_synthetic(&dir, &[("WillowGame.upk", bytes.as_slice())], ow_defs::identity::IdentityPolicy::FirstInScanOrder, mode).unwrap()
}

fn fx_kind(mode: ParityMode, kind: Kind) -> Fx {
    let manager = !matches!(kind, Kind::NoManager | Kind::ReservedManager);
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let store = match kind {
        Kind::ColdDefinition => cold_store(mode),
        Kind::ColdParams => params_store(mode),
        _ => DefStore::new_empty(),
    };
    let mut vm = Vm::new(space, store, Rc::new(AttributeSystem::new_empty()), mode);
    // ColdParams: the params fields typed with the store's holder class (it has no parent in the store).
    let cold_class = (kind == Kind::ColdParams).then(|| {
        let path = ow_core::ObjectPath::parse("ToyMusic.ToyHolderObject").unwrap();
        let holder = vm.defs.find(&mut vm.space, &path).unwrap().unwrap();
        vm.space.heap.get(holder).unwrap().class
    });
    let props = vec![decl(&mut vm, "bCausedByWorld", PropKind::Bool)];
    let damage = vm.space.classes.define("Engine.DamageType", Some(object), props).unwrap();
    let o = PropKind::Object { class: object };
    let objects = PropKind::Array(Box::new(o.clone()));
    let props = vec![decl(&mut vm, "Instigator", o.clone()), decl(&mut vm, "GRI", o.clone())];
    let actor = vm.space.classes.define("Engine.Actor", Some(object), props).unwrap();
    let wi_props = vec![decl(&mut vm, "TimeSeconds", PropKind::Float)];
    vm.space.classes.define("Engine.WorldInfo", Some(actor), wi_props).unwrap();
    let props = vec![decl(&mut vm, "CurrentPlaythrough", PropKind::Int)];
    vm.space.classes.define("WillowGame.WillowGameReplicationInfo", Some(actor), props).unwrap();
    vm.space.classes.define("Engine.GameReplicationInfo", Some(actor), vec![]).unwrap();
    let customizations = if kind == Kind::IntCustomizations { PropKind::Array(Box::new(PropKind::Int)) } else { objects };
    let props = vec![decl(&mut vm, "OnSpawnCustomizations", customizations), decl(&mut vm, "MeshMaterial", o.clone())];
    let play_through = vm.space.classes.define_struct("WillowGame.AIPawnBalanceDefinition.PlayThroughData", None, props).unwrap();
    let base = vm.space.classes.define("Engine.BaseBalanceDefinition", Some(object), vec![]).unwrap();
    let props = vec![decl(&mut vm, "PlayThroughs", PropKind::Array(Box::new(PropKind::Struct(play_through))))];
    vm.space.classes.define("WillowGame.AIPawnBalanceDefinition", Some(base), props).unwrap();
    let props = vec![decl(&mut vm, "BalanceDefinition", o.clone())];
    let balance_state = vm.space.classes.define_struct("Engine.Pawn.BalanceDefinitionStateData", None, props).unwrap();
    let pri_props = vec![decl(&mut vm, "ExpLevel", PropKind::Int)];
    vm.space.classes.define("WillowGame.WillowPlayerReplicationInfo", Some(actor), pri_props).unwrap();
    let props = vec![
        decl(&mut vm, "Mesh", o.clone()),
        decl(&mut vm, "BalanceDefinitionState", PropKind::Struct(balance_state)),
        decl(&mut vm, "PlayerReplicationInfo", o.clone()),
    ];
    let pawn = vm.space.classes.define("Engine.Pawn", Some(actor), props).unwrap();
    let willow_pawn = vm.space.classes.define("WillowGame.WillowPawn", Some(pawn), vec![]).unwrap();
    let ai_props = vec![decl(&mut vm, "ExpLevel", PropKind::Int)];
    vm.space.classes.define("WillowGame.WillowAIPawn", Some(willow_pawn), ai_props).unwrap();
    vm.space.classes.define("WillowGame.WillowPlayerPawn", Some(willow_pawn), vec![]).unwrap();
    let veh_props = vec![decl(&mut vm, "Driver", o.clone()), decl(&mut vm, "ExpLevel", PropKind::Int)];
    vm.space.classes.define("Engine.Vehicle", Some(pawn), veh_props).unwrap();
    let ctrl_props = vec![decl(&mut vm, "Pawn", o.clone())];
    let controller = vm.space.classes.define("Engine.Controller", Some(actor), ctrl_props).unwrap();
    vm.space.classes.define("WillowGame.WillowMind", Some(controller), vec![]).unwrap();
    let pop_props = vec![decl(&mut vm, "MaxActorCost", PropKind::Int)];
    vm.space.classes.define("GearboxFramework.PopulationMaster", Some(object), pop_props).unwrap();
    // The music manager, its parameters, the game info, the globals and their definition.
    let props = vec![
        decl(&mut vm, "EnemyDamagesPlayerWeight", PropKind::Float),
        decl(&mut vm, "HighestThreatAllowed", PropKind::Float),
        decl(&mut vm, "RequiredThreatValueIfTargeted", PropKind::Float),
        decl(&mut vm, "EnemyThreatMultiplierWhenLevelIsPlus5", PropKind::Float),
        decl(&mut vm, "EnemyThreatMultiplierWhenLevelIsPlus4", PropKind::Float),
        decl(&mut vm, "EnemyThreatMultiplierWhenLevelIsPlus3", PropKind::Float),
        decl(&mut vm, "EnemyThreatMultiplierWhenLevelIsPlus2", PropKind::Float),
        decl(&mut vm, "EnemyThreatMultiplierWhenLevelIsPlus1", PropKind::Float),
        decl(&mut vm, "EnemyThreatMultiplierWhenLevelIsMinus1", PropKind::Float),
        decl(&mut vm, "EnemyThreatMultiplierWhenLevelIsMinus2", PropKind::Float),
        decl(&mut vm, "EnemyThreatMultiplierWhenLevelIsMinus3", PropKind::Float),
        decl(&mut vm, "EnemyThreatMultiplierWhenLevelIsMinus4", PropKind::Float),
        decl(&mut vm, "EnemyThreatMultiplierWhenLevelIsMinus5", PropKind::Float),
    ];
    vm.space.classes.define("WillowGame.CombatMusicParameters", Some(object), props).unwrap();
    let params_kind = match (kind, cold_class) {
        (Kind::MistypedParams, _) => PropKind::Object { class: damage },
        (_, Some(class)) => PropKind::Object { class },
        _ => o.clone(),
    };
    let props = vec![
        decl(&mut vm, "bCombatMusicManagerEnabled", PropKind::Bool),
        decl(&mut vm, "CombatMusicParams", params_kind),
        decl(&mut vm, "CurrentThreatValue", PropKind::Float),
        decl(&mut vm, "TimeOfNewCombatAction", PropKind::Float),
        decl(&mut vm, "LastTimeMusicTimedOut", PropKind::Float),
        decl(&mut vm, "MaxDurationOfThisMoratorium", PropKind::Float),
        decl(&mut vm, "TargetedPlayerStates", PropKind::Array(Box::new(PropKind::Int))),
        decl(&mut vm, "UpdateThreatDelta", PropKind::Float),
    ];
    if manager {
        vm.space.classes.define("WillowGame.CombatMusicManager", Some(object), props).unwrap();
    } else if kind == Kind::ReservedManager {
        vm.space.classes.declare("WillowGame.CombatMusicManager").unwrap();
    }
    let props = vec![decl(&mut vm, "GlobalCombatMusicManager", o.clone())];
    vm.space.classes.define("WillowGame.WillowGameInfo", Some(actor), props).unwrap();
    let gearbox = vm.space.classes.define("GearboxFramework.GearboxGlobalsDefinition", Some(object), vec![]).unwrap();
    let props = vec![decl(&mut vm, "CombatMusicProperties", cold_class.map_or(o.clone(), |class| PropKind::Object { class }))];
    if kind != Kind::ColdDefinition {
        vm.space.classes.define("WillowGame.GlobalsDefinition", Some(gearbox), props).unwrap();
    }
    let props = vec![
        decl(&mut vm, "TheGlobalsDefinition", PropKind::Object { class: gearbox }),
        decl(&mut vm, "ThePopulationMaster", o.clone()),
    ];
    vm.space.classes.define("WillowGame.WillowGlobals", Some(object), props).unwrap();
    Fx { vm, play_through, balance_state }
}

fn fx() -> Fx {
    fx_in(ParityMode::Off)
}

impl Fx {
    fn class(&self, path: &str) -> ClassId {
        self.vm.space.classes.by_path(path).unwrap()
    }
    fn make(&mut self, path: &str) -> ObjRef {
        let c = self.class(path);
        self.vm.space.alloc(c, "Toy", None, Origin::Runtime).unwrap()
    }
    fn lazy(&mut self, path: &str) -> ObjRef {
        let c = self.class(path);
        self.vm.space.alloc_stand_in(c, "Lazy", Origin::Default { class: c }).unwrap()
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
    /// A world with a world info whose `GRI` is a Willow replication info at `playthrough`.
    fn world(&mut self, playthrough: i32) -> ObjRef {
        let actor = self.class("Engine.Actor");
        let info = self.make("Engine.WorldInfo");
        let gri = self.make("WillowGame.WillowGameReplicationInfo");
        self.set(gri, "CurrentPlaythrough", Value::Int(playthrough));
        self.set(info, "GRI", Value::Object(Some(gri)));
        let mut actors = ow_world::actors::Actors::new(actor);
        actors.place_world_info(info).unwrap();
        self.vm.add_service(actors).unwrap();
        gri
    }
    /// A `PlayThroughs` entry with `behaviors` and `material`.
    fn entry(&self, behaviors: Vec<Value>, material: Option<ObjRef>) -> Value {
        Value::structure(self.play_through, vec![Value::array(behaviors), Value::Object(material)])
    }
    fn balance(&mut self, entries: Vec<Value>) -> ObjRef {
        let b = self.make("WillowGame.AIPawnBalanceDefinition");
        self.set(b, "PlayThroughs", Value::array(entries));
        b
    }
}

fn not_read(e: VmError) -> String {
    match e {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            n.what.to_string()
        }
        other => panic!("{other:?}"),
    }
}

/// [`grade_plan`], checked write-free and load-free.
fn plan(x: &Fx, balance: ObjRef, pawn: Option<ObjRef>) -> Result<GradePlan, VmError> {
    let before = x.marks();
    let r = grade_plan(&x.vm, balance, pawn);
    assert_eq!(x.marks(), before, "the plan reads only");
    r
}

fn answer(p: GradePlan) -> (bool, bool) {
    match p {
        GradePlan::Answer { answer, base_error } => (answer, base_error),
        GradePlan::Run { .. } => panic!("a run"),
    }
}

/// Test 1: `ApplyGradeCustomizations`.
#[test]
fn apply_grade_customizations_by_the_balance_s_own_index() {
    let mut x = fx();
    let gri = x.world(0);
    let pawn = x.make("WillowGame.WillowAIPawn");
    let empty = || vec![];
    let (a, b) = (x.entry(empty(), None), x.entry(empty(), None));
    let balance = x.balance(vec![a, b]);
    assert_eq!(answer(plan(&x, balance, Some(pawn)).unwrap()), (true, false), "playthrough 0");
    x.set(gri, "CurrentPlaythrough", Value::Int(5));
    assert_eq!(answer(plan(&x, balance, Some(pawn)).unwrap()), (true, false), "5, clamped to 1");
    x.set(gri, "CurrentPlaythrough", Value::Int(-2));
    assert_eq!(answer(plan(&x, balance, Some(pawn)).unwrap()), (false, false), "a negative playthrough");
    x.set(gri, "CurrentPlaythrough", Value::Int(0));
    let none = x.balance(vec![]);
    assert_eq!(answer(plan(&x, none, Some(pawn)).unwrap()), (false, false), "no PlayThroughs");
    assert_eq!(answer(plan(&x, balance, None).unwrap()), (false, false), "no pawn");
    let thing = x.make("Engine.Actor");
    assert_eq!(answer(plan(&x, balance, Some(thing)).unwrap()), (false, false), "non-Pawn actor: false, no log");
    let base = x.make("Engine.BaseBalanceDefinition");
    assert_eq!(answer(plan(&x, base, Some(pawn)).unwrap()), (false, true), "a base balance: false, logged");
    // A one-behaviour list: the behaviour is run on the pawn with its Instigator.
    let instigator = x.make("Engine.Actor");
    x.set(pawn, "Instigator", Value::Object(Some(instigator)));
    let behavior = x.make("Core.Object");
    let one = x.entry(vec![Value::Object(Some(behavior))], None);
    let runs = x.balance(vec![one]);
    match plan(&x, runs, Some(pawn)).unwrap() {
        GradePlan::Run { pawn: p, instigator: i, behaviors } => {
            assert_eq!((p, i), (pawn, Some(instigator)));
            assert_eq!(behaviors, Value::array(vec![Value::Object(Some(behavior))]));
        }
        GradePlan::Answer { .. } => panic!("expected a run"),
    }
    // A replication info that is not a Willow one: index 0; no world: -1.
    let plain = x.make("Engine.GameReplicationInfo");
    let info = x.vm.service::<ow_world::actors::Actors>().unwrap().borrow().world_info().unwrap();
    x.set(info, "GRI", Value::Object(Some(plain)));
    assert_eq!(playthrough_index(&x.vm).unwrap(), 0);
    assert_eq!(playthrough_index(&fx().vm).unwrap(), -1, "no world");
    // An unloaded balance or pawn: NotRead.
    let lazy = x.lazy("WillowGame.AIPawnBalanceDefinition");
    assert!(not_read(plan(&x, lazy, Some(pawn)).err().unwrap()).contains("has not loaded"));
}

/// Test 2: `UpdatePlayThroughMaterial` (Approved Hub Ruling R1).
#[test]
fn update_play_through_material_s_gates() {
    let mut x = fx();
    x.world(0);
    let pawn = x.make("WillowGame.WillowAIPawn");
    let mesh = x.make("Core.Object");
    let material = x.make("Core.Object");
    let state = |x: &Fx, b: Option<ObjRef>| Value::structure(x.balance_state, vec![Value::Object(b)]);
    let plain = x.entry(vec![], None);
    let balance = x.balance(vec![plain]);
    let before = x.marks();
    update_material(&mut x.vm, pawn).unwrap();
    x.set(pawn, "BalanceDefinitionState", state(&x, Some(balance)));
    update_material(&mut x.vm, pawn).unwrap();
    assert_eq!(x.marks().1, before.1);
    x.set(pawn, "Mesh", Value::Object(Some(mesh)));
    update_material(&mut x.vm, pawn).unwrap();
    let base = x.make("Engine.BaseBalanceDefinition");
    x.set(pawn, "BalanceDefinitionState", state(&x, Some(base)));
    update_material(&mut x.vm, pawn).unwrap();
    let set = x.entry(vec![], Some(material));
    let painted = x.balance(vec![set]);
    x.set(pawn, "BalanceDefinitionState", state(&x, Some(painted)));
    // Without HeadlessPresentation: typed LayerAbsent (not NotRead), zero writes.
    let before = x.marks();
    match update_material(&mut x.vm, pawn).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::LayerAbsent("rendering (skeletal mesh material slots)"), "{n}");
            assert_eq!(n.what, MATERIAL_SLOTS);
        }
        other => panic!("expected LayerAbsent, got {other:?}"),
    }
    assert_eq!(x.marks(), before, "nothing written");
    // Non-AIPawnBalanceDefinition stand-in is never dereferenced (residency-only-on-dereference).
    let lazy_other = x.lazy("Core.Object");
    x.set(pawn, "BalanceDefinitionState", state(&x, Some(lazy_other)));
    update_material(&mut x.vm, pawn).unwrap();
    x.set(pawn, "BalanceDefinitionState", state(&x, Some(painted)));
    // With HeadlessPresentation (Approved Hub Ruling R1): one diagnostic log line, Ok(()).
    crate::bleed_natives::enable_headless_presentation(&mut x.vm).unwrap();
    let logged = x.vm.log.len();
    let before = x.marks();
    update_material(&mut x.vm, pawn).unwrap();
    assert_eq!(x.marks(), before, "headless presentation writes no heap slots");
    assert_eq!(&x.vm.log[logged..], [UPDATE_MATERIAL_HEADLESS_LINE.to_string()]);
    assert!(x.vm.native_shadows().is_empty(), "zero native shadows");
}

/// Test 3: `GetCombatMusicManager`.
#[test]
fn get_combat_music_manager_creates_it_once() {
    let mut x = fx();
    let game = x.make("WillowGame.WillowGameInfo");
    let globals = x.make("WillowGame.WillowGlobals");
    let definition = x.make("WillowGame.GlobalsDefinition");
    let params = x.make("WillowGame.CombatMusicParameters");
    x.set(definition, "CombatMusicProperties", Value::Object(Some(params)));
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(definition)));
    let q = ow_world::query::install(&mut x.vm).unwrap();
    q.borrow_mut().set_globals(globals);
    // The class default, built (invented values: enabled).
    let class = x.class("WillowGame.CombatMusicManager");
    let default = x.vm.space.alloc(class, "Default__CombatMusicManager", None, Origin::Default { class }).unwrap();
    x.set(default, "bCombatMusicManagerEnabled", Value::Bool(true));
    // An unloaded definition: NotRead before the creation.
    let lazy = x.lazy("WillowGame.GlobalsDefinition");
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(lazy)));
    let before = x.marks();
    assert!(matches!(combat_music_manager(&mut x.vm, game), Err(VmError::NotYet(_))));
    assert_eq!(x.marks(), before, "nothing made");
    assert_eq!(x.get(game, "GlobalCombatMusicManager"), Value::Object(None));
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(definition)));
    // None: made from the class defaults, stored, its params from the definition.
    let manager = combat_music_manager(&mut x.vm, game).unwrap();
    assert_eq!(x.get(game, "GlobalCombatMusicManager"), Value::Object(Some(manager)));
    assert_eq!(x.get(manager, "CombatMusicParams"), Value::Object(Some(params)));
    assert_eq!(x.vm.space.heap.get(manager).unwrap().outer, Some(game), "the game info is its outer");
    assert_eq!(x.get(manager, "bCombatMusicManagerEnabled"), Value::Bool(true), "the class default's values");
    assert_ne!(manager, default);
    // Set: the same object, nothing written.
    let before = x.marks();
    assert_eq!(combat_music_manager(&mut x.vm, game).unwrap(), manager);
    assert_eq!(x.marks(), before);
    // No manager class in the table: the typed NotRead, nothing written.
    let mut y = fx_with(ParityMode::Off, false);
    let game = y.make("WillowGame.WillowGameInfo");
    let before = y.marks();
    assert_eq!(not_read(combat_music_manager(&mut y.vm, game).unwrap_err()), MANAGER_CLASS);
    assert_eq!(y.marks(), before);
}

/// Test 4: `PlayerDamagedByEnemy` gates, CDO superclass inheritance, real threat calculation, and opt-in no-op.
#[test]
fn player_damaged_by_enemy_s_gates_and_the_no_op() {
    let mut x = fx();
    x.world(0);
    let info = x.vm.service::<ow_world::actors::Actors>().unwrap().borrow().world_info().unwrap();
    x.set(info, "TimeSeconds", Value::Float(25.0));
    let manager = x.make("WillowGame.CombatMusicManager");
    x.set(manager, "bCombatMusicManagerEnabled", Value::Bool(true));
    let params = x.make("WillowGame.CombatMusicParameters");
    x.set(params, "EnemyDamagesPlayerWeight", Value::Float(15.0));
    x.set(params, "HighestThreatAllowed", Value::Float(100.0));
    let enemy = x.make("Engine.Actor");
    let damage = x.class("Engine.DamageType");
    let default = x.vm.space.alloc(damage, "Default__DamageType", None, Origin::Default { class: damage }).unwrap();
    let before = x.marks();
    assert!(!damage_gates(&x.vm, manager, Some(enemy), None).unwrap(), "no params");
    x.set(manager, "CombatMusicParams", Value::Object(Some(params)));
    assert!(!damage_gates(&x.vm, manager, None, None).unwrap(), "no enemy");
    assert!(damage_gates(&x.vm, manager, Some(enemy), Some(damage)).unwrap(), "past the gates");
    assert_eq!(x.marks().0, before.0 + 1, "one fixture write only");
    x.set(default, "bCausedByWorld", Value::Bool(true));
    assert!(!damage_gates(&x.vm, manager, Some(enemy), Some(damage)).unwrap(), "caused by the world");
    // A synthetic subclass without its own CDO inherits bCausedByWorld from Engine.DamageType's CDO.
    let other = x.vm.space.classes.define("Test.UnbuiltDamage", Some(damage), vec![]).unwrap();
    assert!(!damage_gates(&x.vm, manager, Some(enemy), Some(other)).unwrap(), "inherited bCausedByWorld = true");
    x.set(default, "bCausedByWorld", Value::Bool(false));
    assert!(damage_gates(&x.vm, manager, Some(enemy), Some(other)).unwrap(), "inherited bCausedByWorld = false");
    // A params object that declares no weight: a script error.
    let wrong = x.make("Core.Object");
    x.set(manager, "CombatMusicParams", Value::Object(Some(wrong)));
    assert!(matches!(damage_gates(&x.vm, manager, Some(enemy), None), Err(VmError::Script { .. })));
    // Past the gates: real threat model runs by default (updating CurrentThreatValue, TimeOfNewCombatAction, UpdateThreatDelta).
    x.set(manager, "CombatMusicParams", Value::Object(Some(params)));
    player_damaged_answer(&mut x.vm, manager, Some(enemy), Some(damage)).unwrap();
    assert_eq!(x.get(manager, "CurrentThreatValue"), Value::Float(15.0));
    assert_eq!(x.get(manager, "TimeOfNewCombatAction"), Value::Float(25.0));
    assert_eq!(x.get(manager, "UpdateThreatDelta"), Value::Float(15.0));
    // The opt-in harness no-op setting: Off only, once, logged, writes nothing.
    enable_threat_model_no_op(&mut x.vm).unwrap();
    let (before, logged) = (x.marks(), x.vm.log.len());
    player_damaged_answer(&mut x.vm, manager, Some(enemy), Some(damage)).unwrap();
    assert_eq!(x.marks(), before, "the no-op writes nothing");
    assert_eq!(&x.vm.log[logged..], [THREAT_LINE.to_string()], "one line per call");
    player_damaged_answer(&mut x.vm, manager, None, Some(damage)).unwrap();
    assert_eq!(x.vm.log.len(), logged + 1, "a gated call logs nothing");
    assert!(x.vm.log.iter().any(|l| l == THREAT_INPUT));
    assert!(matches!(enable_threat_model_no_op(&mut x.vm), Err(VmError::Registration { .. })), "twice");
    let mut r = fx_in(ParityMode::Reference);
    assert!(matches!(enable_threat_model_no_op(&mut r.vm), Err(VmError::Registration { .. })), "Off only");
}

/// Full threat model tests: `PopulationMaster.MaxActorCost` clamping, all 11 level-diff multiplier buckets,
/// `AddThreat` moratorium/enabled/clamps/zero-floor/surge accumulator, and lazy package CDO materialization.
#[test]
fn combat_music_calculate_threat_and_add_threat_rules() {
    let mut x = fx();
    x.world(0);
    let info = x.vm.service::<ow_world::actors::Actors>().unwrap().borrow().world_info().unwrap();
    x.set(info, "TimeSeconds", Value::Float(100.0));

    let globals = x.make("WillowGame.WillowGlobals");
    let pop = x.make("GearboxFramework.PopulationMaster");
    x.set(globals, "ThePopulationMaster", Value::Object(Some(pop)));
    let q = ow_world::query::install(&mut x.vm).unwrap();
    q.borrow_mut().set_globals(globals);

    let params = x.make("WillowGame.CombatMusicParameters");
    x.set(params, "EnemyDamagesPlayerWeight", Value::Float(10.0));
    x.set(params, "HighestThreatAllowed", Value::Float(50.0));
    x.set(params, "RequiredThreatValueIfTargeted", Value::Float(12.0));
    let mults = [
        ("EnemyThreatMultiplierWhenLevelIsPlus5", 2.5_f32),
        ("EnemyThreatMultiplierWhenLevelIsPlus4", 2.0),
        ("EnemyThreatMultiplierWhenLevelIsPlus3", 1.75),
        ("EnemyThreatMultiplierWhenLevelIsPlus2", 1.5),
        ("EnemyThreatMultiplierWhenLevelIsPlus1", 1.25),
        ("EnemyThreatMultiplierWhenLevelIsMinus1", 0.9),
        ("EnemyThreatMultiplierWhenLevelIsMinus2", 0.8),
        ("EnemyThreatMultiplierWhenLevelIsMinus3", 0.7),
        ("EnemyThreatMultiplierWhenLevelIsMinus4", 0.6),
        ("EnemyThreatMultiplierWhenLevelIsMinus5", 0.5),
    ];
    for (name, val) in mults {
        x.set(params, name, Value::Float(val));
    }

    // PopulationMaster.MaxActorCost clamping: < 75 -> 0.75, 75..=100 -> raw, > 100 -> 1.0.
    x.set(pop, "MaxActorCost", Value::Int(50));
    let low = calculate_threat(&x.vm, params, None, None, 15.0, "test").unwrap();
    assert!((low - 20.0).abs() < 1e-4, "50 clamps to 0.75 -> 15 / 0.75 = 20, got {low}");
    x.set(pop, "MaxActorCost", Value::Int(80));
    let mid = calculate_threat(&x.vm, params, None, None, 16.0, "test").unwrap();
    assert!((mid - 20.0).abs() < 1e-4, "80 -> 0.80 -> 16 / 0.80 = 20, got {mid}");
    x.set(pop, "MaxActorCost", Value::Int(150));
    let hi = calculate_threat(&x.vm, params, None, None, 15.0, "test").unwrap();
    assert!((hi - 15.0).abs() < 1e-4, "150 clamps to 1.0 -> 15 / 1.0 = 15, got {hi}");

    // Level-difference multipliers across all 11 buckets (<= -5 .. >= +5).
    x.set(pop, "MaxActorCost", Value::Int(100));
    let player = x.make("WillowGame.WillowPlayerPawn");
    let pri = x.make("WillowGame.WillowPlayerReplicationInfo");
    x.set(pri, "ExpLevel", Value::Int(10));
    x.set(player, "PlayerReplicationInfo", Value::Object(Some(pri)));
    let enemy_mind = x.make("WillowGame.WillowMind");
    let enemy_pawn = x.make("WillowGame.WillowAIPawn");
    x.set(enemy_mind, "Pawn", Value::Object(Some(enemy_pawn)));

    for (enemy_lvl, expected_mult) in [
        (3, 0.5_f32),
        (5, 0.5),
        (6, 0.6),
        (7, 0.7),
        (8, 0.8),
        (9, 0.9),
        (10, 1.0),
        (11, 1.25),
        (12, 1.5),
        (13, 1.75),
        (14, 2.0),
        (15, 2.5),
        (20, 2.5),
    ] {
        x.set(enemy_pawn, "ExpLevel", Value::Int(enemy_lvl));
        let got = calculate_threat(&x.vm, params, Some(player), Some(enemy_mind), 10.0, "test").unwrap();
        assert!((got - 10.0 * expected_mult).abs() < 1e-4, "enemy_lvl={enemy_lvl}: got {got}");
    }

    // AddThreat rules:
    let manager = x.make("WillowGame.CombatMusicManager");
    x.set(manager, "CombatMusicParams", Value::Object(Some(params)));
    x.set(manager, "bCombatMusicManagerEnabled", Value::Bool(true));
    x.set(manager, "LastTimeMusicTimedOut", Value::Float(90.0));
    x.set(manager, "MaxDurationOfThisMoratorium", Value::Float(10.0));

    // Exact boundary elapsed == MaxDurationOfThisMoratorium (100 - 90 == 10): strict '>' blocks!
    add_threat(&mut x.vm, manager, params, 20.0, "test").unwrap();
    assert_eq!(x.get(manager, "CurrentThreatValue"), Value::Float(0.0), "moratorium blocks at elapsed == max");
    assert_eq!(x.get(manager, "TimeOfNewCombatAction"), Value::Float(0.0), "zero floor clears action time");
    assert_eq!(x.get(manager, "UpdateThreatDelta"), Value::Float(0.0));

    // Past moratorium (101 - 90 = 11 > 10): first positive threat sets TimeOfNewCombatAction & accumulates surge.
    x.set(info, "TimeSeconds", Value::Float(101.0));
    add_threat(&mut x.vm, manager, params, 20.0, "test").unwrap();
    assert_eq!(x.get(manager, "CurrentThreatValue"), Value::Float(20.0));
    assert_eq!(x.get(manager, "TimeOfNewCombatAction"), Value::Float(101.0));
    assert_eq!(x.get(manager, "UpdateThreatDelta"), Value::Float(20.0));

    // Moratorium also blocks negative deltas when elapsed <= max.
    x.set(manager, "LastTimeMusicTimedOut", Value::Float(95.0));
    x.set(manager, "MaxDurationOfThisMoratorium", Value::Float(10.0));
    add_threat(&mut x.vm, manager, params, -15.0, "test").unwrap();
    assert_eq!(x.get(manager, "CurrentThreatValue"), Value::Float(20.0), "moratorium blocks negative delta");

    // bCombatMusicManagerEnabled = false blocks positive delta only; negative delta still applies!
    x.set(manager, "LastTimeMusicTimedOut", Value::Float(0.0));
    x.set(manager, "bCombatMusicManagerEnabled", Value::Bool(false));
    add_threat(&mut x.vm, manager, params, 10.0, "test").unwrap();
    assert_eq!(x.get(manager, "CurrentThreatValue"), Value::Float(20.0), "disabled blocks positive delta");
    add_threat(&mut x.vm, manager, params, -5.0, "test").unwrap();
    assert_eq!(x.get(manager, "CurrentThreatValue"), Value::Float(15.0), "disabled allows negative delta");
    assert_eq!(x.get(manager, "UpdateThreatDelta"), Value::Float(20.0), "negative delta does not change surge");

    // HighestThreatAllowed upper clamp (50.0) caps net increase in UpdateThreatDelta too.
    x.set(manager, "bCombatMusicManagerEnabled", Value::Bool(true));
    add_threat(&mut x.vm, manager, params, 100.0, "test").unwrap();
    assert_eq!(x.get(manager, "CurrentThreatValue"), Value::Float(50.0));
    assert_eq!(x.get(manager, "UpdateThreatDelta"), Value::Float(55.0), "+35 net increase");

    // RequiredThreatValueIfTargeted lower clamp when TargetedPlayerStates is non-empty.
    x.set(manager, "TargetedPlayerStates", Value::array(vec![Value::Int(1)]));
    add_threat(&mut x.vm, manager, params, -100.0, "test").unwrap();
    assert_eq!(x.get(manager, "CurrentThreatValue"), Value::Float(12.0), "clamped to RequiredThreatValueIfTargeted");
    assert_eq!(x.get(manager, "TimeOfNewCombatAction"), Value::Float(101.0), "still positive, action time kept");

    // Empty TargetedPlayerStates + negative past zero floors to 0 and clears TimeOfNewCombatAction.
    x.set(manager, "TargetedPlayerStates", Value::array(vec![]));
    add_threat(&mut x.vm, manager, params, -20.0, "test").unwrap();
    assert_eq!(x.get(manager, "CurrentThreatValue"), Value::Float(0.0));
    assert_eq!(x.get(manager, "TimeOfNewCombatAction"), Value::Float(0.0));
}

/// The globals, their definition and the params for the lazy creation; answers (game, params).
fn music_world(x: &mut Fx, definition_class: &str) -> (ObjRef, ObjRef) {
    let game = x.make("WillowGame.WillowGameInfo");
    let globals = x.make("WillowGame.WillowGlobals");
    let definition = x.make(definition_class);
    let params = x.make("WillowGame.CombatMusicParameters");
    if let Some(p) = x.vm.space.prop(x.class(definition_class), "CombatMusicProperties") {
        // A field typed with another class (the ColdParams variant) keeps None; its test sets it.
        let _ = x.vm.space.write(definition, PropAddr::scalar(p), Value::Object(Some(params)));
    }
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(definition)));
    let q = ow_world::query::install(&mut x.vm).unwrap();
    q.borrow_mut().set_globals(globals);
    let class = x.class("WillowGame.CombatMusicManager");
    x.vm.space.alloc(class, "Default__CombatMusicManager", None, Origin::Default { class }).unwrap();
    (game, params)
}

/// Review of #808, item 2: a manager whose `CombatMusicParams` does not accept the definition's params is a data
/// error before anything is made, and a retry answers the same, never a half-made manager.
#[test]
fn a_mistyped_params_field_refuses_before_the_manager_is_made() {
    let mut x = fx_kind(ParityMode::Off, Kind::MistypedParams);
    let (game, _) = music_world(&mut x, "WillowGame.GlobalsDefinition");
    for attempt in 0..2 {
        let before = x.marks();
        assert!(matches!(combat_music_manager(&mut x.vm, game), Err(VmError::Script { .. })), "attempt {attempt}");
        assert_eq!(x.marks(), before, "attempt {attempt}: nothing made or written");
        assert_eq!(x.get(game, "GlobalCombatMusicManager"), Value::Object(None));
    }
}

/// Review of #808, item 4: the two definition classes come from the resident class table only. A class a package holds
/// but the table does not is a typed NotRead, and nothing enters the reflection cache.
#[test]
fn a_cold_definition_class_is_not_read_and_loads_nothing() {
    let mut x = fx_kind(ParityMode::Off, Kind::ColdDefinition);
    let (game, _) = music_world(&mut x, "GearboxFramework.GearboxGlobalsDefinition");
    let (before, classes) = (x.marks(), x.vm.defs.code().classes().count());
    let what = not_read(combat_music_manager(&mut x.vm, game).unwrap_err());
    assert!(what.starts_with(GLOBALS_CLASS_COLD) && what.contains("WillowGame.GlobalsDefinition"), "{what}");
    assert_eq!(x.marks(), before, "nothing written or loaded");
    assert_eq!(x.vm.defs.code().classes().count(), classes, "no class entered the reflection cache");
}

/// Review of #808, item 3: the no-params and no-enemy gates answer before the damage default and the weight are read:
/// an unbuilt damage default and a params object with no weight change nothing there.
#[test]
fn the_no_op_gates_answer_before_the_damage_default() {
    let mut x = fx();
    let manager = x.make("WillowGame.CombatMusicManager");
    let enemy = x.make("Engine.Actor");
    let damage = x.class("Engine.DamageType");
    let unbuilt = x.vm.space.classes.define("Test.UnbuiltDamage", Some(damage), vec![]).unwrap();
    assert!(!damage_gates(&x.vm, manager, Some(enemy), Some(unbuilt)).unwrap(), "no params");
    let wrong = x.make("Core.Object");
    x.set(manager, "CombatMusicParams", Value::Object(Some(wrong)));
    assert!(!damage_gates(&x.vm, manager, None, Some(unbuilt)).unwrap(), "no enemy");
    // Caused by the world: answered before the weight, so the params' missing weight does not matter.
    let default = x.vm.space.alloc(damage, "Default__DamageType", None, Origin::Default { class: damage }).unwrap();
    x.set(default, "bCausedByWorld", Value::Bool(true));
    assert!(!damage_gates(&x.vm, manager, Some(enemy), Some(damage)).unwrap(), "caused by the world");
    // Past every gate, the missing weight is a data error.
    x.set(default, "bCausedByWorld", Value::Bool(false));
    assert!(matches!(damage_gates(&x.vm, manager, Some(enemy), Some(damage)), Err(VmError::Script { .. })));
}

/// Review r2 of #808, item 4: a manager class whose id is only reserved (no layout defined) is the manager class's
/// NotRead, not a script error, with nothing written.
#[test]
fn a_reserved_manager_class_is_not_read() {
    let mut x = fx_kind(ParityMode::Off, Kind::ReservedManager);
    let game = x.make("WillowGame.WillowGameInfo");
    let before = x.marks();
    assert_eq!(not_read(combat_music_manager(&mut x.vm, game).unwrap_err()), MANAGER_CLASS);
    assert_eq!(x.marks(), before);
}

/// Review r2 of #808, item 5: `OnSpawnCustomizations` declared as an `array<int>` is a data error, even empty.
#[test]
fn integer_customizations_are_a_data_error() {
    let mut x = fx_kind(ParityMode::Off, Kind::IntCustomizations);
    x.world(0);
    let pawn = x.make("WillowGame.WillowAIPawn");
    let entry = x.entry(vec![Value::Int(7)], None);
    let balance = x.balance(vec![entry]);
    assert!(matches!(plan(&x, balance, Some(pawn)), Err(VmError::Script { .. })));
    let entry = x.entry(vec![], None);
    let balance = x.balance(vec![entry]);
    assert!(matches!(plan(&x, balance, Some(pawn)), Err(VmError::Script { .. })), "empty");
}

/// Review r2 of #808, item 1: with the definition's `CombatMusicProperties` a handle the store has not loaded, the lazy
/// creation is a NotRead with nothing made; [`preload_manager_inputs`] loads it with its logged harness line, and the
/// creation then succeeds. Off only.
#[test]
fn the_manager_inputs_preload_lets_the_creation_succeed() {
    let mut x = fx_kind(ParityMode::Off, Kind::ColdParams);
    let (game, _) = music_world(&mut x, "WillowGame.GlobalsDefinition");
    let cold = {
        let path = ow_core::ObjectPath::parse("ToyMusic.ToyHolderObject").unwrap();
        let holder = x.vm.defs.find(&mut x.vm.space, &path).unwrap().unwrap();
        match x.get(holder, "Cold") {
            Value::Object(Some(o)) => o,
            other => panic!("{other:?}"),
        }
    };
    assert!(x.vm.defs.is_unloaded(&x.vm.space, cold), "the params start unloaded");
    let globals = x.vm.service::<ow_world::query::WorldQuery>().unwrap().borrow().globals().unwrap();
    let definition = match x.get(globals, "TheGlobalsDefinition") {
        Value::Object(Some(d)) => d,
        other => panic!("{other:?}"),
    };
    x.set(definition, "CombatMusicProperties", Value::Object(Some(cold)));
    let before = x.marks();
    assert!(matches!(combat_music_manager(&mut x.vm, game), Err(VmError::NotYet(_))), "cold params");
    assert_eq!(x.marks(), before, "nothing made");
    // Reference: the preload does nothing.
    x.vm.parity = ParityMode::Reference;
    assert_eq!(preload_manager_inputs(&mut x.vm).unwrap(), 0);
    x.vm.parity = ParityMode::Off;
    let logged = x.vm.log.len();
    assert_eq!(preload_manager_inputs(&mut x.vm).unwrap(), 1);
    assert!(x.vm.log[logged..].iter().any(|l| l == &manager_input_line("ToyMusic.ToyParams")), "{:?}", &x.vm.log[logged..]);
    assert!(!x.vm.defs.is_unloaded(&x.vm.space, cold));
    let manager = combat_music_manager(&mut x.vm, game).unwrap();
    assert_eq!(x.get(manager, "CombatMusicParams"), Value::Object(Some(cold)));
    // A second preload loads nothing.
    assert_eq!(preload_manager_inputs(&mut x.vm).unwrap(), 0);
}

/// Package-backed DamageType subclass with an uncached CDO: `PlayerDamagedByEnemy` lazily materializes its CDO
/// (`GetDefaultObject(false)`) and respects `bCausedByWorld = true` without adding threat (section 2.4; UNVERIFIED).
#[test]
fn player_damaged_materializes_lazy_package_damage_type_cdo() {
    use ow_package::testkit::reflect::{ClassBodySpec, class_body};
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, ints};

    let mut t = ScriptToy::with_imports(&["Class", "BoolProperty"]);
    let object = t.class("Object", 0);
    let dmg = t.class("DamageType", object);
    t.prop("Bool", dmg, "bCausedByWorld", 0, 0);
    // Subclass with Default__ToyFallDamage setting bCausedByWorld = true.
    let sub_at = t.p.next_export();
    let body = class_body(&mut t.p, &ClassBodySpec::new(dmg, object, sub_at + 1));
    let mut exp = Export::new(0, "ToyFallDamage", body);
    exp.super_ = dmg;
    assert_eq!(t.p.add_export_with(exp), sub_at);
    let mut def = ints(&[0]);
    def.extend(t.p.bool_tag("bCausedByWorld", true));
    def.extend_from_slice(&t.none);
    t.p.add_export_with(Export::new(sub_at, "Default__ToyFallDamage", def));
    let bytes = t.build();

    let dir = std::env::temp_dir().join(format!("ow-combat-music-cdo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", bytes.as_slice())],
        ow_defs::identity::IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let fall_cls = vm.find_class("Engine.ToyFallDamage").unwrap();
    // Confirm CDO is NOT built yet.
    assert!(built_default(&vm, fall_cls).is_none());

    let obj_cls = vm.find_class("Engine.Object").unwrap();
    let o = PropKind::Object { class: obj_cls };
    let wi_props = vec![decl(&mut vm, "TimeSeconds", PropKind::Float)];
    let wi_cls = vm.space.classes.define("Engine.WorldInfo", Some(obj_cls), wi_props).unwrap();
    let params_props = vec![
        decl(&mut vm, "EnemyDamagesPlayerWeight", PropKind::Float),
        decl(&mut vm, "HighestThreatAllowed", PropKind::Float),
        decl(&mut vm, "RequiredThreatValueIfTargeted", PropKind::Float),
    ];
    let params_cls = vm.space.classes.define("WillowGame.CombatMusicParameters", Some(obj_cls), params_props).unwrap();
    let mgr_props = vec![
        decl(&mut vm, "bCombatMusicManagerEnabled", PropKind::Bool),
        decl(&mut vm, "CombatMusicParams", o.clone()),
        decl(&mut vm, "CurrentThreatValue", PropKind::Float),
        decl(&mut vm, "TimeOfNewCombatAction", PropKind::Float),
        decl(&mut vm, "LastTimeMusicTimedOut", PropKind::Float),
        decl(&mut vm, "MaxDurationOfThisMoratorium", PropKind::Float),
        decl(&mut vm, "TargetedPlayerStates", PropKind::Array(Box::new(PropKind::Int))),
        decl(&mut vm, "UpdateThreatDelta", PropKind::Float),
    ];
    let mgr_cls = vm.space.classes.define("WillowGame.CombatMusicManager", Some(obj_cls), mgr_props).unwrap();
    let wi = vm.space.alloc(wi_cls, "WorldInfo_0", None, Origin::Runtime).unwrap();
    let mut actors = ow_world::actors::Actors::new(obj_cls);
    actors.place_world_info(wi).unwrap();
    vm.add_service(actors).unwrap();
    let params = vm.space.alloc(params_cls, "Params_0", None, Origin::Runtime).unwrap();
    let p_w = vm.space.prop(params_cls, "EnemyDamagesPlayerWeight").unwrap();
    vm.space.write(params, PropAddr::scalar(p_w), Value::Float(20.0)).unwrap();
    let mgr = vm.space.alloc(mgr_cls, "Mgr_0", None, Origin::Runtime).unwrap();
    let p_p = vm.space.prop(mgr_cls, "CombatMusicParams").unwrap();
    let p_e = vm.space.prop(mgr_cls, "bCombatMusicManagerEnabled").unwrap();
    vm.space.write(mgr, PropAddr::scalar(p_p), Value::Object(Some(params))).unwrap();
    vm.space.write(mgr, PropAddr::scalar(p_e), Value::Bool(true)).unwrap();
    let enemy = vm.space.alloc(obj_cls, "Enemy_0", None, Origin::Runtime).unwrap();

    // Read-only damage_gates refuses an unbuilt package CDO; live PlayerDamagedByEnemy materializes it and gates!
    assert_eq!(not_read(damage_gates(&vm, mgr, Some(enemy), Some(fall_cls)).unwrap_err()), DAMAGE_DEFAULT);
    player_damaged_answer(&mut vm, mgr, Some(enemy), Some(fall_cls)).unwrap();
    assert!(built_default(&vm, fall_cls).is_some(), "CDO lazily materialized");
    let p_cur = vm.space.prop(mgr_cls, "CurrentThreatValue").unwrap();
    assert_eq!(vm.space.read(mgr, PropAddr::scalar(p_cur)).unwrap(), &Value::Float(0.0), "world damage added no threat");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn combat_music_manager_rejects_static_array_properties_write_free() {
    let mut x = fx();
    let obj_cls = x.vm.space.classes.by_path("Core.Object").unwrap();
    let mut bad_mgr_field = decl(&mut x.vm, "GlobalCombatMusicManager", PropKind::Object { class: obj_cls });
    bad_mgr_field.array_dim = 2;
    let bad_game_cls = x
        .vm
        .space
        .classes
        .define("Test.StaticMusicGameInfo", Some(obj_cls), vec![bad_mgr_field])
        .unwrap();
    let bad_game = x.vm.space.alloc(bad_game_cls, "BadGame", None, Origin::Runtime).unwrap();
    let before = x.marks();
    match combat_music_manager(&mut x.vm, bad_game) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("array_dim"), "{message}"),
        other => panic!("expected VmError::Script for static-array GlobalCombatMusicManager, got {other:?}"),
    }
    assert_eq!(x.marks(), before, "static-array refusal must be write-free");
}

/// Wave 3 Class E hardening (#878): overflowing `base_weight / scale` in `calculate_threat` refuses immediately with
/// `VmError::Script` and zero writes.
#[test]
fn calculate_threat_rejects_scaled_division_overflow_write_free() {
    let mut x = fx();
    let globals = x.make("WillowGame.WillowGlobals");
    let pop = x.make("GearboxFramework.PopulationMaster");
    x.set(pop, "MaxActorCost", Value::Int(50)); // clamps to 0.75
    x.set(globals, "ThePopulationMaster", Value::Object(Some(pop)));
    let q = ow_world::query::install(&mut x.vm).unwrap();
    q.borrow_mut().set_globals(globals);
    let params = x.make("WillowGame.CombatMusicParameters");

    let before = x.marks();
    match calculate_threat(&x.vm, params, None, None, f32::MAX, "test") {
        Err(VmError::Script { message, .. }) => assert!(message.contains("not finite"), "{message}"),
        other => panic!("expected VmError::Script on scaled threat overflow, got {other:?}"),
    }
    assert_eq!(x.marks(), before, "scaled overflow refusal must be write-free");
}

/// Pre-Sol audit (#878): `calculate_threat` checks class ancestry before residency so unloaded stand-ins that are not
/// dereferenced (non-player/non-vehicle player, non-controller enemy, non-WillowPawn/non-vehicle pawn, non-WillowPawn
/// driver) do not trigger spurious `NotRead`.
#[test]
fn calculate_threat_checks_ancestry_before_residency() {
    let mut x = fx();
    let params = x.make("WillowGame.CombatMusicParameters");
    let lazy_non_player = x.lazy("WillowGame.WillowAIPawn");
    let lazy_non_controller = x.lazy("WillowGame.WillowAIPawn");
    assert_eq!(calculate_threat(&x.vm, params, Some(lazy_non_player), Some(lazy_non_controller), 12.0, "test").unwrap(), 12.0);

    // Resident controller holding a slotless non-WillowPawn/non-Vehicle pawn: pawn is never dereferenced.
    let ctrl = x.make("Engine.Controller");
    let lazy_plain_pawn = x.lazy("Engine.Pawn");
    x.set(ctrl, "Pawn", Value::Object(Some(lazy_plain_pawn)));
    assert_eq!(calculate_threat(&x.vm, params, Some(lazy_non_player), Some(ctrl), 12.0, "test").unwrap(), 12.0);

    // Resident vehicle holding a slotless non-WillowPawn driver: driver is never dereferenced.
    let veh = x.make("Engine.Vehicle");
    x.set(veh, "Driver", Value::Object(Some(lazy_plain_pawn)));
    x.set(ctrl, "Pawn", Value::Object(Some(veh)));
    assert_eq!(calculate_threat(&x.vm, params, Some(lazy_non_player), Some(ctrl), 12.0, "test").unwrap(), 12.0);
}

/// Pre-Sol audit (#878): `caused_by_world_read_only` / `damage_gates` stops walking superclasses once a superclass no
/// longer declares `bCausedByWorld`, instead of erroring when `Core.Object` has a built CDO.
#[test]
fn damage_gates_stops_superclass_cdo_walk_above_damage_type() {
    let mut x = fx();
    let obj_cls = x.class("Core.Object");
    let _obj_cdo = x.vm.space.alloc(obj_cls, "Default__Object", None, Origin::Default { class: obj_cls }).unwrap();
    assert!(built_default(&x.vm, obj_cls).is_some());

    let dmg_cls = x.class("Engine.DamageType");
    let sub_dmg_cls = x.vm.space.classes.define("Test.SyntheticSubDamageType", Some(dmg_cls), vec![]).unwrap();
    assert!(built_default(&x.vm, dmg_cls).is_none());
    assert!(built_default(&x.vm, sub_dmg_cls).is_none());

    let params = x.make("WillowGame.CombatMusicParameters");
    x.set(params, "EnemyDamagesPlayerWeight", Value::Float(10.0));
    let mgr = x.make("WillowGame.CombatMusicManager");
    x.set(mgr, "CombatMusicParams", Value::Object(Some(params)));
    let enemy = x.make("Core.Object");

    assert!(damage_gates(&x.vm, mgr, Some(enemy), Some(sub_dmg_cls)).unwrap());
}

#[test]
fn off_skipped_properties_and_gri_ancestry_before_residency() {
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::Declarations;

    // 1. Unloaded non-WillowGameReplicationInfo GRI checks ancestry before residency and returns 0 (not NotRead).
    let mut x = fx();
    let actor_cls = x.class("Engine.Actor");
    let wi = x.make("Engine.WorldInfo");
    let lazy_plain_gri = x.lazy("Core.Object");
    x.set(wi, "GRI", Value::Object(Some(lazy_plain_gri)));
    let mut actors = ow_world::actors::Actors::new(actor_cls);
    actors.place_world_info(wi).unwrap();
    x.vm.add_service(actors).unwrap();
    assert_eq!(playthrough_index(&x.vm).unwrap(), 0);

    // 2. Direct and inherited skipped-decode tags refuse with typed NotRead across combat_music, opinion, and
    // pawn_interface::read_only, while a clean whole-slot override succeeds.
    let dir = std::env::temp_dir().join(format!("ow-combat-music-skipped-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let pkg = {
        let mut d = Declarations::new(&["Object", "Int"]);
        let object = d.cls("Object", 0);
        let mgr_cls = d.cls("CombatMusicManager", object);
        d.prop("Object", mgr_cls, "CombatMusicParams", object);
        let pawn_cls = d.cls("WillowAIPawn", object);
        d.prop("Object", pawn_cls, "PlayerMaster", object);
        d.prop("Object", pawn_cls, "Allegiance", object);

        // CombatMusicManager CDO with skipped CombatMusicParams + inherited child + clean override child.
        let mut bad_mgr = 0i32.to_le_bytes().to_vec();
        bad_mgr.extend_from_slice(&d.p.tag("CombatMusicParams", "IntProperty", &1i32.to_le_bytes()));
        bad_mgr.extend_from_slice(&d.none);
        let bad_mgr_id = d.p.add_export(mgr_cls, "Default__CombatMusicManager", bad_mgr);

        let mut inh_mgr = 0i32.to_le_bytes().to_vec();
        inh_mgr.extend_from_slice(&d.none);
        let mut inh_mgr_exp = Export::new(mgr_cls, "Mgr_Inherited", inh_mgr);
        inh_mgr_exp.archetype = bad_mgr_id;
        d.p.add_export_with(inh_mgr_exp);

        let mut clean_mgr = 0i32.to_le_bytes().to_vec();
        clean_mgr.extend_from_slice(&d.p.tag("CombatMusicParams", "ObjectProperty", &0i32.to_le_bytes()));
        clean_mgr.extend_from_slice(&d.none);
        let mut clean_mgr_exp = Export::new(mgr_cls, "Mgr_CleanOverride", clean_mgr);
        clean_mgr_exp.archetype = bad_mgr_id;
        d.p.add_export_with(clean_mgr_exp);

        // WillowAIPawn CDO with skipped PlayerMaster and Allegiance + inherited child.
        let mut bad_pawn = 0i32.to_le_bytes().to_vec();
        bad_pawn.extend_from_slice(&d.p.tag("PlayerMaster", "IntProperty", &1i32.to_le_bytes()));
        bad_pawn.extend_from_slice(&d.p.tag("Allegiance", "IntProperty", &1i32.to_le_bytes()));
        bad_pawn.extend_from_slice(&d.none);
        let bad_pawn_id = d.p.add_export(pawn_cls, "Default__WillowAIPawn", bad_pawn);

        let mut inh_pawn = 0i32.to_le_bytes().to_vec();
        inh_pawn.extend_from_slice(&d.none);
        let mut inh_pawn_exp = Export::new(pawn_cls, "Pawn_Inherited", inh_pawn);
        inh_pawn_exp.archetype = bad_pawn_id;
        d.p.add_export_with(inh_pawn_exp);

        d.p.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("WillowGame.upk", pkg.as_slice())],
        ow_defs::identity::IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let mgr_cdo = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("WillowGame.Default__CombatMusicManager").unwrap())
        .unwrap()
        .unwrap();
    let mgr_inh = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("WillowGame.Mgr_Inherited").unwrap())
        .unwrap()
        .unwrap();
    let mgr_clean = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("WillowGame.Mgr_CleanOverride").unwrap())
        .unwrap()
        .unwrap();
    let pawn_inh = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("WillowGame.Pawn_Inherited").unwrap())
        .unwrap()
        .unwrap();

    let err_mgr_cdo = damage_gates(&vm, mgr_cdo, None, None).unwrap_err();
    assert!(matches!(&err_mgr_cdo, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_mgr_cdo:?}");
    let err_mgr_inh = damage_gates(&vm, mgr_inh, None, None).unwrap_err();
    assert!(matches!(&err_mgr_inh, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_mgr_inh:?}");
    assert!(!damage_gates(&vm, mgr_clean, None, None).unwrap());

    let err_pm = crate::pawn_interface::read_only::field(&vm, pawn_inh, "PlayerMaster", "a pawn").unwrap_err();
    assert!(matches!(&err_pm, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_pm:?}");
    let err_op = crate::hit::opinion::generic_opinion(&mut vm, pawn_inh, None).unwrap_err();
    assert!(matches!(&err_op, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_op:?}");

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}
