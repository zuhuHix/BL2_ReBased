//! Tests of the scripted run and, through it, of the combat natives' rules, on the invented packages of
//! [`super::fixture`] (AGENTS.md rule 9). The expected values are the rules worked by hand (see `tests/combat_test.py`'s
//! docstring for the same data); the C++ comparison of whole reports is in `ow-cli`'s `cmd/combat` tests.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    Playthrough,
};
use ow_core::ParityMode;
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_vm::api::{NativePack, StubPolicy, Vm};
use ow_world::world::{BalanceState, World};

use super::fixture;
use super::*;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A temporary folder holding the fixture, removed on drop.
pub(crate) struct Dir(pub PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The world a run is on (as `ow-cli`'s `--combat-run` builds it) over the fixture, in `mode`.
pub(crate) fn world(mode: ParityMode) -> (World, Dir) {
    world_with(mode, Vec::new())
}

/// [`world`] with `extra` packages beside the fixture's.
pub(crate) fn world_with(mode: ParityMode, extra: Vec<(&'static str, Vec<u8>)>) -> (World, Dir) {
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-run-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let mut files = fixture::files();
    files.extend(extra);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let defs =
        DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let policy = match mode {
        ParityMode::Off => StubPolicy::refuse_all(),
        ParityMode::Reference => StubPolicy::LogAndZero,
    };
    let attrs = AttributeSystem::standard().unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), mode).with_stub_policy(policy);
    ow_vm::natives_core::register(&mut vm).unwrap();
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
    let pack = crate::hit::Pack;
    let packs: [&dyn NativePack; 1] = [&pack];
    let w = World::new(vm, BalanceState::new(snapshot), &packs).unwrap();
    (w, Dir(dir))
}

/// A run over the fixture in `mode`, `steps` applied; the report as JSON text and whether a step failed.
pub(crate) fn run_steps(mode: ParityMode, steps: &[&str]) -> (String, bool) {
    let (w, _dir) = world(mode);
    let steps: Vec<String> = steps.iter().map(|s| s.to_string()).collect();
    combat_run(w, &steps).unwrap()
}

/// Writes the fixture's packages to the folder `OW_COMBAT_FIXTURE` names (default `local/p2/w6-combat/rust_fixture`
/// under the workspace), for the C++ binary to run on: the C++ side of the `ow-cli` comparison.
#[test]
#[ignore]
fn write_fixture() {
    let dir = std::env::var("OW_COMBAT_FIXTURE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../local/p2/w6-combat/rust_fixture")
        });
    std::fs::create_dir_all(&dir).unwrap();
    for (name, bytes) in fixture::files() {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
}

#[test]
fn a_spawned_pawn_gets_its_health_pool_from_its_class() {
    // This integration path uses the C++ Willow hold stand-in; Off refuses its unread virtuals.

    let (text, failed) = run_steps(
        ParityMode::Reference,
        &["spawn:ToyPawns/Pawn_Toy:4", "sethealth:0:0.5"],
    );
    assert!(!failed, "{text}");
    assert!(text.contains("\"health.Toy.L4\":40.5"), "{text}");
}

/// A run over the fixture in `mode` (nothing applied yet).
pub(crate) fn fresh(mode: ParityMode) -> (Run, Dir) {
    let (w, dir) = world(mode);
    (Run::new(w).unwrap(), dir)
}

/// The definition at `path` in the fixture.
pub(crate) fn def(vm: &mut Vm, path: &str) -> ow_object::ids::ObjRef {
    vm.defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse(path).unwrap())
        .unwrap()
        .unwrap_or_else(|| panic!("no {path}"))
}

/// A new object of class `path` from its class defaults.
pub(crate) fn make(vm: &mut Vm, path: &str) -> ow_object::ids::ObjRef {
    let class = vm.find_class(path).unwrap();
    ow_vm::interp::instantiate_from_defaults(vm, class).unwrap()
}

/// The error texts of a report.
fn errors_of(text: &str) -> &str {
    &text[text.find("\"errors\":").unwrap()..]
}

#[test]
fn the_step_numbers_read_as_the_msvc_library_reads_them() {
    assert_eq!(stoi("4abc").unwrap(), 4);
    assert_eq!(stoi(" -7").unwrap(), -7);
    assert_eq!(error_text(&stoi("x").unwrap_err()), "invalid stoi argument");
    assert_eq!(
        error_text(&stoi("99999999999").unwrap_err()),
        "stoi argument out of range"
    );
    assert_eq!(stoul("3").unwrap(), 3);
    assert_eq!(stoul("-1").unwrap(), usize::try_from(u32::MAX).unwrap());
    assert_eq!(
        error_text(&stoul("").unwrap_err()),
        "invalid stoul argument"
    );
    assert_eq!(stod("29.7").unwrap(), 29.7);
    assert_eq!(stod("-inf").unwrap(), f64::NEG_INFINITY);
    assert_eq!(
        error_text(&stod("abc").unwrap_err()),
        "invalid stod argument"
    );
    assert_eq!(
        error_text(&stod("1e999").unwrap_err()),
        "stod argument out of range"
    );
    assert_eq!(stoll("12x").unwrap(), 12);
}

#[test]
fn the_steps_refuse_with_the_cxx_texts() {
    let (text, failed) = run_steps(
        ParityMode::Off,
        &[
            "spawn:ToyPawns/Nope:4",
            "spawn:nokind:1",
            "spawn:ToyPawns/Pawn_Toy",
            "hit:9:1:x",
            "player:x",
            "sequence:0:a:maybe",
            "tick:1",
            "cash:1",
            "bleed:1",
            "mayahealth:1",
            "nosuchstep",
            "attr:0:Foo:1",
        ],
    );
    assert!(failed);
    let errors = errors_of(&text);
    for e in [
        "spawn:ToyPawns/Nope:4: combat: no such pawn archetype: Nope",
        "spawn:nokind:1: combat-run: unknown pawn kind nokind",
        "spawn:ToyPawns/Pawn_Toy: combat-run: spawn:<kind>:<level>[:<stage>[:<balance path>]]",
        "hit:9:1:x: combat-run: a hit needs a player (the step player:<level> or maya:<level>) first",
        "player:x: invalid stoi argument",
        "sequence:0:a:maybe: combat-run: no pawn 0",
        "tick:1: combat-run: tick needs the mission bridge",
        "cash:1: combat-run: cash needs the mission bridge (the step maya:<level>)",
        "bleed:1: combat-run: bleed needs the mission bridge (the step maya:<level>)",
        "nosuchstep: combat-run: unknown step nosuchstep",
        "attr:0:Foo:1: combat-run: no such player 0",
    ] {
        assert!(errors.contains(e), "{e}: {errors}");
    }
}

#[test]
fn the_loot_steps_answer_in_off_mode_and_a_maya_step_needs_the_bridge() {
    let (text, _) = run_steps(
        ParityMode::Off,
        &[
            "spawn:ToyPawns/Pawn_Toy:4",
            "player:8",
            "seed:3",
            "rollpool:0:Pool_Coins",
            "lootbatch:dummy:1:1:1",
        ],
    );
    // Lane W6-LOOT: seed is a step; this pawn has no item game stage; a loot batch is NotYet in Off mode.
    let errors = errors_of(&text);
    assert!(!errors.contains("seed:3"), "{text}");
    assert!(errors.contains("rollpool:0:Pool_Coins: combat-run: WillowAIPawn has no property GameStageForSpawnedInventory"), "{text}");
    assert!(errors.contains("lootbatch:dummy:1:1:1: lootbatch in Off mode"), "{text}");
    // A maya step run without the bridge (the caller builds it, lane W6-COMBAT-RUN2): the C++ text.
    let steps: Vec<String> = vec!["spawn:ToyPawns/Pawn_Toy:4".into(), "maya:8".into()];
    let (w, _dir) = world(ParityMode::Off);
    let (text, failed) = combat_run(w, &steps).unwrap();
    assert!(failed);
    assert!(errors_of(&text).contains("maya:8: combat-run: maya needs the mission bridge"), "{text}");
}

#[test]
fn a_spawn_with_a_pawn_balance_the_package_lacks_fails_before_the_pawn_is_listed() {
    // As the C++ (lane W6-LOOT): the loot setup comes before the rows and the pawn list.
    let (mut run, _dir) = fresh(ParityMode::Off);
    run.apply("spawn:ToyPawns/Pawn_Toy:4:4:SomeBalance");
    assert!(run.pawns.is_empty());
    assert!(run.failed());
    assert!(run.errors[0].contains("combat-run: ToyPawns has no SomeBalance"), "{:?}", run.errors);
    assert_eq!(run.rows.get("health.Toy.L4"), None);
}

#[test]
fn a_repeated_row_takes_a_suffix_and_repeated_kills_a_letter() {
    // This integration path uses the C++ Willow hold stand-in; Off refuses its unread virtuals.

    let (text, failed) = run_steps(
        ParityMode::Reference,
        &[
            "spawn:ToyPawns/Pawn_Doomed:5",
            "spawn:ToyPawns/Pawn_Doomed:5",
            "player:4",
            "players:1",
            "hit:0:10::Bullet",
            "hit:1:10::Bullet",
        ],
    );
    assert!(!failed, "{text}");
    assert!(text.contains("\"health.Doomed.L5#2\":40.5"), "{text}");
    assert!(
        text.contains("\"kill.Doomed.L5.p4.a\":{\"award\":30}"),
        "{text}"
    );
    assert!(
        text.contains("\"kill.Doomed.L5.p4.b\":{\"award\":30}"),
        "{text}"
    );
    assert!(text.contains("\"hit.Doomed.L5.2.arriving\":10"), "{text}");
}

#[test]
fn the_kill_tag_names_the_kill_row() {
    // This integration path uses the C++ Willow hold stand-in; Off refuses its unread virtuals.

    let (text, _) = run_steps(
        ParityMode::Reference,
        &[
            "spawn:ToyPawns/Pawn_Doomed:5",
            "player:4",
            "killtag:first",
            "hit:0:10::Bullet",
        ],
    );
    assert!(
        text.contains("\"kill.Doomed.L5.p4.first\":{\"award\":30}"),
        "{text}"
    );
}

#[test]
fn a_step_naming_a_pawn_reports_its_state_and_the_others_do_not() {
    // This integration path uses the C++ Willow hold stand-in; Off refuses its unread virtuals.

    let (text, _) = run_steps(
        ParityMode::Reference,
        &["spawn:ToyPawns/Pawn_Toy:4", "base:0", "sethealth:0:5"],
    );
    let base = &text[text.find("\"step\":\"base:0\"").unwrap()
        ..text.find("\"step\":\"sethealth:0:5\"").unwrap()];
    assert!(!base.contains("\"state\""), "{base}");
    let set = &text[text.find("\"step\":\"sethealth:0:5\"").unwrap()..];
    assert!(
        set.contains("\"state\":{\"demigod\":false,\"health\":5,"),
        "{set}"
    );
}

#[test]
fn a_class_with_no_behavior_provider_is_said_and_sequence_refuses() {
    let (text, failed) = run_steps(
        ParityMode::Off,
        &[
            "spawn:ToyPawns/Pawn_Toy:4",
            "player:8",
            "hit:0:10::Bullet",
            "sequence:0:Any:on",
        ],
    );
    assert!(failed);
    assert!(
        text.contains("the pawn's AI class has no behavior provider"),
        "{text}"
    );
    assert!(
        errors_of(&text).contains(
            "sequence:0:Any:on: combat-run: the pawn's AI class has no behavior provider"
        )
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Behavior events raised on providers that are running (reviews r1 and r2 of PR #335)
// ---------------------------------------------------------------------------------------------------------------

// The invented provider packages of the `ow-behavior` tests (the same file; it uses only `ow_package::testkit`).
#[allow(dead_code)]
#[path = "../../../ow-behavior/src/kernel/fixtures/packages.rs"]
mod packages;

/// The pawn, its death definition holder, and the folder of a [`reentry_vm`].
struct Reentry {
    vm: Vm,
    pawn: ow_object::ids::ObjRef,
    death: ow_object::ids::ObjRef,
    /// When set, the toy handler raises without marking where its provider stood (an unmarked handler).
    unmarked: Rc<std::cell::Cell<bool>>,
    /// When set, the toy handler lends its running provider back via [`lent`] (as `run_script_behavior` does).
    lending: Rc<std::cell::Cell<bool>>,
    /// When set alongside `lending`, only `Which::Class` lends; `Which::Death` stays non-lending (mixed lending).
    lending_class_only: Rc<std::cell::Cell<bool>>,
    /// When set, the `Fail` event panics instead of returning `NotYet` (for panic-unwind tests).
    panic_on_fail: Rc<std::cell::Cell<bool>>,
    _dir: Dir,
}

/// A VM over the `ow-behavior` fixture's install, two providers and an invented package `Reentry`: a pawn class with
/// `AIClass` and `MyDeathDef`, and a holder class with `BehaviorProviderDefinition` (the AI class's and the death
/// definition's field).
///
/// - `ToyDeath` (the death definition's): `OnPlayDeathPizazz` -> A, `OnDeathNonGib` -> B, `Custom` -> C, and `E1`
///   to `E4` -> P1 to P4.
/// - `ToyClass` (the AI class's), sequence `Main`: `Custom` -> K, `OnBehaviorSequenceDisabled` -> S, `Ping` -> Q.
///
/// Every behavior is `Behavior_ToySame`, whose test handler raises by the event it runs for: on `OnDeathNonGib` a
/// broadcast of `Custom` (as `BroadcastBehaviorEventFromScript` does); on `E1` the death events `E2` then `E4`; on
/// `E2` the death event `E3`; on `OnBehaviorSequenceDisabled` a broadcast of `Ping`.
fn reentry_vm() -> Reentry {
    reentry_vm_in(ParityMode::Off)
}

/// [`reentry_vm`] in `mode`.
fn reentry_vm_in(mode: ParityMode) -> Reentry {
    use ow_behavior::registry::{Handler, register};
    use packages::{Seq, Spec, beh, ev, install, provider_package};
    let events = |names: &[&'static str]| -> Vec<packages::Ev> {
        (0..names.len())
            .map(|i| ev(names[i], (i as u32, 1)))
            .collect()
    };
    let behaviors = |names: &[&'static str]| -> Vec<packages::Beh> {
        names
            .iter()
            .map(|n| beh(n, "Behavior_ToySame", (0, 0)))
            .collect()
    };
    let links = |n: u32| -> Vec<(u32, i32, f32)> { (0..n).map(|i| (i, -1, 0.0)).collect() };
    let death_events = [
        "OnPlayDeathPizazz",
        "OnDeathNonGib",
        "Custom",
        "E1",
        "E2",
        "E3",
        "E4",
        "Chain",
        "Late",
        "Down",
        "Loop",
        "Fail",
        "ChainFail",
    ];
    // Chain (event 7) runs B1 (behavior 7), whose output link 0 runs B2 (behavior 8): a death sequence B1 -> B2.
    // Late (event 8) runs A1 (behavior 9), whose output link 0 runs A2 (behavior 10), the one that raises.
    // Down (event 9) runs D1 (behavior 11), which broadcasts Custom.
    // Loop (event 10) runs L1 (behavior 12), which raises Loop (runaway re-entry).
    // Fail (event 11) runs X1 (behavior 13), which returns NotYet(NotRead).
    // ChainFail (event 12) runs F1 (behavior 14) -> F2 (behavior 15), where F1 raises Fail then selects link 0.
    let mut death_behaviors = behaviors(&[
        "A", "B", "C", "P1", "P2", "P3", "P4", "B1", "B2", "A1", "A2", "D1", "L1", "X1", "F1", "F2",
    ]);
    death_behaviors[7].links = (8, 1);
    death_behaviors[9].links = (10, 1);
    death_behaviors[14].links = (15, 1);
    let mut death_links = links(8);
    death_links.push((8, 0, 0.0));
    death_links.push((9, -1, 0.0));
    death_links.push((10, 0, 0.0));
    death_links.push((11, -1, 0.0));
    death_links.push((12, -1, 0.0));
    death_links.push((13, -1, 0.0));
    death_links.push((14, -1, 0.0));
    death_links.push((15, 0, 0.0));
    let mut death_event_list = events(&death_events);
    death_event_list[8].links = (9, 1);
    death_event_list[9].links = (11, 1);
    death_event_list[10].links = (12, 1);
    death_event_list[11].links = (13, 1);
    death_event_list[12].links = (14, 1);
    let death = Seq {
        name: "Death",
        enabled_on_spawn: Some(true),
        events: death_event_list,
        behaviors: death_behaviors,
        links: death_links,
        ..Seq::default()
    };
    let class = Seq {
        name: "Main",
        enabled_on_spawn: Some(true),
        // Up (event 3) runs U (behavior 3), which raises Down on the death provider.
        events: events(&["Custom", "OnBehaviorSequenceDisabled", "Ping", "Up"]),
        behaviors: behaviors(&["K", "S", "Q", "U"]),
        links: links(4),
        ..Seq::default()
    };
    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_class = d.cls("ToyDeathPawn", object);
    d.prop("Object", pawn_class, "AIClass", object);
    d.prop("Object", pawn_class, "MyDeathDef", object);
    let holder = d.cls("ToyHolder", object);
    d.prop("Object", holder, "BehaviorProviderDefinition", object);
    let mut files = install(&[
        (
            "ToyDeath",
            provider_package(&Spec::new("ToyDeath", vec![death], vec![])),
        ),
        (
            "ToyClass",
            provider_package(&Spec::new("ToyClass", vec![class], vec![])),
        ),
    ]);
    files.push(("Reentry.upk".into(), d.build()));
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-reentry-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    let defs = DefStore::from_synthetic(
        &dir,
        &refs,
        IdentityPolicy::FirstInScanOrder,
        mode,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        mode,
    );
    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();
    crate::hit::with_state(&vm, |s| {
        s.on_behavior_event = Some(Rc::new(raise_behavior_event))
    })
    .unwrap();
    let pawn = make(&mut vm, "Reentry.ToyDeathPawn");
    let mut holders = Vec::new();
    for provider in ["ToyClass", "ToyDeath"] {
        let bpd = def(&mut vm, provider);
        let h = make(&mut vm, "Reentry.ToyHolder");
        crate::hit::access::set(
            &mut vm,
            h,
            "BehaviorProviderDefinition",
            Value::Object(Some(bpd)),
        )
        .unwrap();
        holders.push(h);
    }
    let (class_holder, death_holder) = (holders[0], holders[1]);
    crate::hit::access::set(&mut vm, pawn, "AIClass", Value::Object(Some(class_holder))).unwrap();
    crate::hit::access::set(
        &mut vm,
        pawn,
        "MyDeathDef",
        Value::Object(Some(death_holder)),
    )
    .unwrap();
    let unmarked = Rc::new(std::cell::Cell::new(false));
    let unmarked_flag = Rc::clone(&unmarked);
    let lending = Rc::new(std::cell::Cell::new(false));
    let lending_flag = Rc::clone(&lending);
    let lending_class_only = Rc::new(std::cell::Cell::new(false));
    let lending_class_only_flag = Rc::clone(&lending_class_only);
    let panic_on_fail = Rc::new(std::cell::Cell::new(false));
    let panic_on_fail_flag = Rc::clone(&panic_on_fail);
    let handler = Handler::run(move |vm: &mut Vm, p: &mut Provider, id: BehaviorId, event: &str| {
        // A script behavior of the run lends its provider via `lent` (`run_script_behavior`); the toy handler uses
        // `marked` by default to keep exercising the deferral tripwire, or `lent` when `lending` is set.
        let len = p.trace.len();
        let at = |which: Which| (!unmarked_flag.get()).then_some((which, len));
        let raise_at = |vm: &mut Vm, p: &mut Provider, at: Option<(Which, usize)>, name: &str, broadcast: bool| -> Result<(), VmError> {
            let hook = crate::hit::with_state(vm, |s| s.on_behavior_event.clone())?.unwrap();
            let raised = BehaviorEvent {
                pawn,
                definition: if broadcast { None } else { Some(death_holder) },
                killer: None,
                name: name.into(),
                broadcast,
                target: BehaviorTarget::Death,
                payload: None,
            };
            match at {
                Some((which, _))
                    if lending_flag.get()
                        && (!lending_class_only_flag.get() || which == Which::Class) =>
                {
                    lent(vm, pawn, which, p, |vm| hook(vm, &raised))
                }
                Some((which, len)) => marked(vm, pawn, which, len, |vm| hook(vm, &raised)),
                None => hook(vm, &raised),
            }
        };
        let death = at(Which::Death);
        match event {
            "OnDeathNonGib" => raise_at(vm, p, death, "Custom", true)?,
            "E1" => {
                raise_at(vm, p, death, "E2", false)?;
                raise_at(vm, p, death, "E4", false)?;
            }
            "E2" => raise_at(vm, p, death, "E3", false)?,
            "OnBehaviorSequenceDisabled" => raise_at(vm, p, at(Which::Class), "Ping", true)?,
            // B1 broadcasts Custom, then selects its output link 0 (to B2).
            "Chain" if id.index == 7 => {
                raise_at(vm, p, death, "Custom", true)?;
                return Ok(vec![0]);
            }
            // A1 selects its output link 0 (to A2); A2, the last behavior, broadcasts Custom.
            "Late" if id.index == 9 => return Ok(vec![0]),
            "Late" if id.index == 10 => raise_at(vm, p, death, "Custom", true)?,
            "Up" => raise_at(vm, p, at(Which::Class), "Down", false)?,
            "Down" => raise_at(vm, p, death, "Custom", true)?,
            "Loop" => raise_at(vm, p, death, "Loop", false)?,
            "Fail" => {
                if panic_on_fail_flag.get() {
                    panic!("boom in flight");
                }
                return Err(BehaviorError::Vm(
                    NotYet::not_read("inner reentrant stop", "test").into(),
                ));
            }
            "ChainFail" if id.index == 14 => {
                raise_at(vm, p, death, "Fail", false)?;
                return Ok(vec![0]);
            }
            _ => {}
        }
        Ok(Vec::new())
    });
    register(&mut vm, "WillowGame.Behavior_ToySame", handler).unwrap();
    Reentry {
        vm,
        pawn,
        death: death_holder,
        unmarked,
        lending,
        lending_class_only,
        panic_on_fail,
        _dir: Dir(dir),
    }
}

/// The `behavior ...` and `provider error: ...` events so far.
fn behavior_lines(vm: &Vm) -> Vec<String> {
    crate::hit::with_state(vm, |s| s.events.clone())
        .unwrap()
        .into_iter()
        .filter(|e| e.starts_with("behavior ") || e.starts_with("provider error"))
        .collect()
}

fn raise_death(r: &mut Reentry, name: &str) {
    let event = BehaviorEvent {
        pawn: r.pawn,
        definition: Some(r.death),
        killer: None,
        name: name.into(),
        broadcast: false,
        target: BehaviorTarget::Death,
        payload: None,
    };
    raise_behavior_event(&mut r.vm, &event).unwrap();
}

/// After a raise: every provider is back, nothing waits, no raise is open.
fn settled(vm: &Vm, providers_made: usize) {
    let service = providers(vm).unwrap();
    let s = service.borrow();
    assert_eq!(
        s.held.len(),
        providers_made,
        "one provider per pawn and kind, no copy"
    );
    assert!(
        s.held.values().all(|h| h.provider.is_some() && h.active == 0),
        "every provider is back and inactive"
    );
    assert!(s.deferred.is_empty());
    assert!(s.marks.borrow().is_empty());
    assert!(s.report_at.is_none());
    assert_eq!(s.depth, 0);
    assert_eq!(s.lent, 0);
}

#[test]
fn a_broadcast_from_a_running_death_provider_runs_on_the_death_provider_then_the_class_one() {
    let mut r = reentry_vm();
    raise_death(&mut r, "OnPlayDeathPizazz");
    raise_death(&mut r, "OnDeathNonGib");
    // The C++ targets [death, class] in that order; the running death provider's share waits for B's event, and the
    // class provider's waits right behind it.
    assert_eq!(
        behavior_lines(&r.vm),
        [
            "behavior OnPlayDeathPizazz -> A",
            "behavior OnDeathNonGib -> B",
            "behavior Custom -> C",
            "behavior Custom -> K",
        ]
    );
    settled(&r.vm, 2);
}

/// The order a death sequence prints when a behavior broadcasts and the sequence goes on after it (item 4 of lane
/// W6-COMBAT-RUN2; the tripwire of review r1 of PR #356, decision 2026-11-16-54). The C++ re-enters the running death
/// provider: B1, then Custom on the death provider (C) and on the class provider (K), then B2, so `B1, C, K, B2`. This
/// port defers Custom until the outermost raise's own event has returned, so `B1, B2, C, K`. The events list differs,
/// so Off answers `NotYet { NotPorted }` (nothing deferred runs, every provider is back) and Reference keeps the port's
/// order with the labelled note.
#[test]
fn a_broadcast_in_the_middle_of_a_death_sequence_is_not_yet_in_off_and_a_note_in_reference() {
    const CXX_ORDER: [&str; 4] = [
        "behavior Chain -> B1",
        "behavior Custom -> C",
        "behavior Custom -> K",
        "behavior Chain -> B2",
    ];
    // Reference: the port's order, the same behaviors, one note naming the event.
    let mut r = reentry_vm_in(ParityMode::Reference);
    raise_death(&mut r, "Chain");
    let got = behavior_lines(&r.vm);
    assert_eq!(
        got,
        [
            "behavior Chain -> B1",
            "behavior Chain -> B2",
            "behavior Custom -> C",
            "behavior Custom -> K",
        ]
    );
    let mut sorted_got = got.clone();
    sorted_got.sort();
    let mut sorted_cxx = CXX_ORDER.map(String::from).to_vec();
    sorted_cxx.sort();
    assert_eq!(sorted_got, sorted_cxx, "the same behaviors run, only the order differs");
    let notes: Vec<&String> = r.vm.log.iter().filter(|l| l.starts_with(ORDER_NOTE)).collect();
    assert_eq!(notes, [&format!("{ORDER_NOTE} (Custom)")]);
    settled(&r.vm, 2);

    // Off: NotYet; the deferred Custom does not run.
    let mut r = reentry_vm_in(ParityMode::Off);
    let event = BehaviorEvent {
        pawn: r.pawn,
        definition: Some(r.death),
        killer: None,
        name: "Chain".into(),
        broadcast: false,
        target: BehaviorTarget::Death,
        payload: None,
    };
    let e = raise_behavior_event(&mut r.vm, &event).unwrap_err();
    assert!(matches!(&e, VmError::NotYet(n) if matches!(n.missing, ow_core::Missing::NotPorted)), "{e:?}");
    assert!(error_text(&e).contains("Custom raised on a running behavior provider"), "{}", error_text(&e));
    // The death provider's own run is listed; the deferred Custom (C, K) never runs.
    assert_eq!(
        behavior_lines(&r.vm),
        ["behavior Chain -> B1", "behavior Chain -> B2"]
    );
    assert!(!r.vm.log.iter().any(|l| l.starts_with(ORDER_NOTE)));
    settled(&r.vm, 1);
}

/// A raise by the last behavior that runs keeps the C++ order (A1, A2, then C and K inside A2 in the C++, after it
/// here): no tripwire in either mode. A handler that marks nothing is judged conservatively (more than one behavior
/// ran): Off refuses it, Reference notes it.
#[test]
fn a_raise_by_the_last_behavior_is_not_tripped_and_an_unmarked_one_is_judged_conservatively() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut r = reentry_vm_in(mode);
        raise_death(&mut r, "Late");
        assert_eq!(
            behavior_lines(&r.vm),
            [
                "behavior Late -> A1",
                "behavior Late -> A2",
                "behavior Custom -> C",
                "behavior Custom -> K",
            ],
            "{mode:?}"
        );
        assert!(!r.vm.log.iter().any(|l| l.starts_with(ORDER_NOTE)), "{mode:?}");
        settled(&r.vm, 2);

        let mut r = reentry_vm_in(mode);
        r.unmarked.set(true);
        let event = BehaviorEvent {
            pawn: r.pawn,
            definition: Some(r.death),
            killer: None,
            name: "Late".into(),
            broadcast: false,
            target: BehaviorTarget::Death,
            payload: None,
        };
        let raised = raise_behavior_event(&mut r.vm, &event);
        match mode {
            ParityMode::Off => assert!(matches!(raised, Err(VmError::NotYet(_))), "{raised:?}"),
            _ => {
                raised.unwrap();
                assert!(r.vm.log.iter().any(|l| l.starts_with(ORDER_NOTE)));
            }
        }
    }
}

/// E1 raises E2 then E4 on its own running provider; E2 raises E3. The behavior lines come out E1, E2, E3, E4, but a
/// second event deferred onto the one held provider means the C++ ran E2 (and listed its lines) before E1's behavior
/// went on to E4 (review r2 of PR #356): the tripwire. The full events list is asserted in both modes.
#[test]
fn events_deferred_by_a_deferred_event_trip_on_the_second_deferral_onto_one_provider() {
    let events = |vm: &Vm| crate::hit::with_state(vm, |s| s.events.clone()).unwrap();
    let mut r = reentry_vm_in(ParityMode::Reference);
    raise_death(&mut r, "E1");
    assert_eq!(
        events(&r.vm),
        [
            "behavior E1 -> P1",
            "behavior E2 -> P2",
            "behavior E3 -> P3",
            "behavior E4 -> P4"
        ]
    );
    let notes: Vec<&String> = r.vm.log.iter().filter(|l| l.starts_with(ORDER_NOTE)).collect();
    assert_eq!(notes, [&format!("{ORDER_NOTE} (E2, E4)")]);
    settled(&r.vm, 1);

    let mut r = reentry_vm_in(ParityMode::Off);
    let event = BehaviorEvent {
        pawn: r.pawn,
        definition: Some(r.death),
        killer: None,
        name: "E1".into(),
        broadcast: false,
        target: BehaviorTarget::Death,
        payload: None,
    };
    let e = raise_behavior_event(&mut r.vm, &event).unwrap_err();
    assert!(matches!(&e, VmError::NotYet(n) if matches!(n.missing, ow_core::Missing::NotPorted)), "{e:?}");
    assert!(
        ow_core::notyet::is_partial_writes(&error_text(&e))
            && error_text(&e).contains("E2, E4 raised on a running behavior provider"),
        "{}",
        error_text(&e)
    );
    assert_eq!(events(&r.vm), ["behavior E1 -> P1"]);
    assert!(!r.vm.log.iter().any(|l| l.starts_with(ORDER_NOTE)));
    settled(&r.vm, 1);
}

/// A behavior of the running class provider raises an event on the death provider, whose behavior broadcasts: the
/// broadcast's class share is deferred onto the class provider, which is held (review r2 of PR #356). Before, that
/// share was never checked; now it is, and the death provider's lines listed after the deferral (before the class
/// provider's own report) trip it.
#[test]
fn a_broadcasts_class_share_onto_the_running_class_provider_is_checked() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut r = reentry_vm_in(mode);
        let pawn = r.pawn;
        let raised = as_raise(&mut r.vm, |vm| {
            fire_or_defer(vm, pawn, Which::Class, None, "Up", &DetMap::new(), -1, FirePayload::None, false).map(|_| ())
        });
        match mode {
            ParityMode::Off => {
                let e = raised.unwrap_err();
                assert!(
                    ow_core::notyet::is_partial_writes(&error_text(&e))
                        && error_text(&e).contains("Custom raised on a running behavior provider"),
                    "{}",
                    error_text(&e)
                );
            }
            _ => {
                raised.unwrap();
                let notes: Vec<&String> = r.vm.log.iter().filter(|l| l.starts_with(ORDER_NOTE)).collect();
                assert_eq!(notes, [&format!("{ORDER_NOTE} (Custom)")]);
                assert_eq!(
                    crate::hit::with_state(&r.vm, |s| s.events.clone()).unwrap(),
                    [
                        "behavior Down -> D1",
                        "behavior Up -> U",
                        "behavior Custom -> C",
                        "behavior Custom -> K"
                    ]
                );
            }
        }
        settled(&r.vm, 2);
    }
}

/// A mark never outlives its behavior: the stack is back to its depth after `marked`, on success and on error (review
/// r2 of PR #356).
#[test]
fn marked_leaves_no_stale_entry() {
    let mut r = reentry_vm();
    let pawn = r.pawn;
    let depth = |vm: &Vm| providers(vm).unwrap().borrow().marks.borrow().len();
    marked(&mut r.vm, pawn, Which::Death, 3, |vm| {
        assert_eq!(depth(vm), 1);
        Ok(())
    })
    .unwrap();
    assert_eq!(depth(&r.vm), 0);
    let failed: Result<(), VmError> = marked(&mut r.vm, pawn, Which::Death, 3, |_| Err(error("boom")));
    assert!(failed.is_err());
    assert_eq!(depth(&r.vm), 0);
}

#[test]
fn the_sequence_step_is_one_raise_so_its_events_reach_the_provider_after_it() {
    let mut r = reentry_vm_in(ParityMode::Reference);
    assert!(set_sequence(&mut r.vm, r.pawn, "Main", false).unwrap());
    // The tripwire's labelled note (Reference): Ping was deferred to the provider the step held.
    assert_eq!(
        r.vm.log
            .iter()
            .filter(|l| l.starts_with(SEQUENCE_DEFERRAL_NOTE))
            .collect::<Vec<_>>(),
        [&format!("{SEQUENCE_DEFERRAL_NOTE} (Ping)")]
    );
    // S (the disabled event) broadcasts Ping: the death provider has no Ping, and the class provider, held by the
    // step, takes it once the step has put it back. No runaway, no error. By then Main is disabled, so Q does not
    // run: the C++ re-enters and runs Q before the bit is cleared (decision 2026-11-15-35, the deferral's cost).
    assert_eq!(
        behavior_lines(&r.vm),
        ["behavior OnBehaviorSequenceDisabled -> S"]
    );
    let service = providers(&r.vm).unwrap();
    let trace = service.borrow().held[&(r.pawn, Which::Class)]
        .provider
        .as_ref()
        .unwrap()
        .trace
        .clone();
    assert_eq!(trace, ["OnBehaviorSequenceDisabled -> S"]);
    drop(service);
    settled(&r.vm, 2);
    assert!(!set_sequence(&mut r.vm, r.pawn, "NoSuchSequence", true).unwrap());
}

#[test]
fn off_mode_refuses_a_sequence_step_whose_events_raise_on_its_own_class_provider() {
    let mut r = reentry_vm_in(ParityMode::Off);
    let e = set_sequence(&mut r.vm, r.pawn, "Main", false).unwrap_err();
    assert!(
        matches!(&e, VmError::NotYet(n) if matches!(n.missing, ow_core::Missing::NotPorted) && ow_core::notyet::is_partial_writes(&n.what)),
        "{e:?}"
    );
    assert!(error_text(&e).contains("raised Ping on the same class provider"), "{}", error_text(&e));
    // Nothing deferred runs after the refusal (Ping is dropped, so nothing lists S: the provider's trace holds it),
    // nothing is left deferred, every provider is back, and no note.
    assert!(behavior_lines(&r.vm).is_empty());
    let service = providers(&r.vm).unwrap();
    let trace = service.borrow().held[&(r.pawn, Which::Class)]
        .provider
        .as_ref()
        .unwrap()
        .trace
        .clone();
    assert_eq!(trace, ["OnBehaviorSequenceDisabled -> S"]);
    drop(service);
    // The broadcast made the death provider too (it has no Ping), as in Reference.
    settled(&r.vm, 2);
    assert!(!r.vm.log.iter().any(|l| l.starts_with(SEQUENCE_DEFERRAL_NOTE)));
    // A step whose events raise nothing on the provider is not refused.
    assert!(!set_sequence(&mut r.vm, r.pawn, "NoSuchSequence", true).unwrap());
}

#[test]
fn a_raise_on_a_provider_held_outside_every_raise_fails_at_once_naming_the_hold() {
    let mut r = reentry_vm();
    // The class provider is held by hand, outside any raise: the take-damage raise defers to it, and its drain finds
    // it still held.
    {
        let service = providers(&r.vm).unwrap();
        service.borrow_mut().held.insert(
            (r.pawn, Which::Class),
            Held {
                provider: None,
                schema: None,
                reported: 0,
                active: 1,
            },
        );
    }
    let event = TakeDamageEvent {
        pawn: r.pawn,
        instigator: None,
        damage_type: None,
        damage: 1.0,
        shield_damage: 0.0,
        source: None,
    };
    let e = raise_take_damage(&mut r.vm, &event).unwrap_err();
    assert_eq!(
        error_text(&e),
        "combat-run: OnTakeDamage was raised on the class provider of a pawn while that provider is held outside the raise"
    );
    let service = providers(&r.vm).unwrap();
    assert!(
        service.borrow().deferred.is_empty(),
        "a failed raise leaves nothing deferred"
    );
    assert_eq!(service.borrow().depth, 0);
}

/// NATIVE_LINKS_5_13_14_TAIL.md section 5 (lane IMPL-MOUNT-DEATH-NOTIFY-REENTRANT): when a running provider's
/// behavior lends it back via [`lent`] (as `run_script_behavior` does), a broadcast raised in the middle of a death
/// sequence (`B1 -> B2`) runs inside the raise in the C++ order (`B1, C, K, B2`) in both `Off` and `Reference`, with
/// no `NotYet` and no `ORDER_NOTE`.
#[test]
fn a_lent_broadcast_in_the_middle_of_a_death_sequence_runs_reentrantly_in_cxx_order() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut r = reentry_vm_in(mode);
        r.lending.set(true);
        raise_death(&mut r, "Chain");
        assert_eq!(
            behavior_lines(&r.vm),
            [
                "behavior Chain -> B1",
                "behavior Custom -> C",
                "behavior Custom -> K",
                "behavior Chain -> B2",
            ],
            "{mode:?}"
        );
        assert!(!r.vm.log.iter().any(|l| l.starts_with(ORDER_NOTE)), "{mode:?}");
        settled(&r.vm, 2);
    }
}

/// Nested multi-event raises (`E1 -> E2 -> E3`, then `E4`), mutual re-entry across Death and Class providers
/// (`Up -> Down -> Custom`), and `set_sequence` firing `OnBehaviorSequenceDisabled` -> `Ping` before clearing the
/// enabled bit: with lending, all three run re-entrantly in C++ order in both modes, with no tripwire or note.
#[test]
fn lent_nested_and_mutual_reentry_and_sequence_step_match_cxx_order() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut r = reentry_vm_in(mode);
        r.lending.set(true);
        raise_death(&mut r, "E1");
        assert_eq!(
            behavior_lines(&r.vm),
            [
                "behavior E1 -> P1",
                "behavior E2 -> P2",
                "behavior E3 -> P3",
                "behavior E4 -> P4",
            ],
            "{mode:?}"
        );
        assert!(!r.vm.log.iter().any(|l| l.starts_with(ORDER_NOTE)), "{mode:?}");
        settled(&r.vm, 1);

        let mut r = reentry_vm_in(mode);
        r.lending.set(true);
        let pawn = r.pawn;
        as_raise(&mut r.vm, |vm| {
            fire_or_defer(vm, pawn, Which::Class, None, "Up", &DetMap::new(), -1, FirePayload::None, false).map(|_| ())
        })
        .unwrap();
        assert_eq!(
            behavior_lines(&r.vm),
            [
                "behavior Down -> D1",
                "behavior Custom -> C",
                "behavior Up -> U",
                "behavior Custom -> K",
            ],
            "{mode:?}"
        );
        assert!(!r.vm.log.iter().any(|l| l.starts_with(ORDER_NOTE)), "{mode:?}");
        settled(&r.vm, 2);

        // `set_sequence`: `OnBehaviorSequenceDisabled` broadcasts `Ping` while `Main` is still enabled, so `Q` runs
        // before the bit is cleared (matching C++), and `Main` is disabled afterwards.
        let mut r = reentry_vm_in(mode);
        r.lending.set(true);
        assert!(set_sequence(&mut r.vm, r.pawn, "Main", false).unwrap());
        assert_eq!(
            behavior_lines(&r.vm),
            ["behavior OnBehaviorSequenceDisabled -> S", "behavior Ping -> Q"],
            "{mode:?}"
        );
        assert!(
            !r.vm.log.iter().any(|l| l.starts_with(SEQUENCE_DEFERRAL_NOTE)),
            "{mode:?}"
        );
        assert!(
            !providers(&r.vm).unwrap().borrow().held[&(r.pawn, Which::Class)]
                .provider
                .as_ref()
                .unwrap()
                .sequence_enabled("Main"),
            "Main is disabled after the step"
        );
        settled(&r.vm, 2);
    }
}

/// Runaway guard ([`REENTRY_LIMIT`]): an event that keeps re-entering its running provider fails cleanly at the limit
/// (no stack overflow), leaves all providers restored and settled, and allows later raises to run normally.
#[test]
fn a_runaway_reentry_stops_at_reentry_limit_and_leaves_providers_settled() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut r = reentry_vm_in(mode);
        r.lending.set(true);
        let event = BehaviorEvent {
            pawn: r.pawn,
            definition: Some(r.death),
            killer: None,
            name: "Loop".into(),
            broadcast: false,
            target: BehaviorTarget::Death,
            payload: None,
        };
        let e = raise_behavior_event(&mut r.vm, &event).unwrap_err();
        assert!(
            error_text(&e).contains(&format!("more than {REENTRY_LIMIT} deep")),
            "{mode:?}: {}",
            error_text(&e)
        );
        settled(&r.vm, 1);
        // Provider still works afterwards (its depth and work stack unwound cleanly).
        raise_death(&mut r, "OnPlayDeathPizazz");
        assert!(
            behavior_lines(&r.vm).iter().any(|l| l == "behavior OnPlayDeathPizazz -> A"),
            "{mode:?}"
        );
        settled(&r.vm, 1);
    }
}

/// A `NotYet` raised inside a re-entrant event propagates cleanly, stops the outer sequence before later behaviors
/// run (`F2` never runs), and leaves the provider settled and usable.
#[test]
fn a_not_yet_inside_a_reentrant_raise_unwinds_cleanly_without_running_later_behaviors() {
    let mut r = reentry_vm_in(ParityMode::Off);
    r.lending.set(true);
    let event = BehaviorEvent {
        pawn: r.pawn,
        definition: Some(r.death),
        killer: None,
        name: "ChainFail".into(),
        broadcast: false,
        target: BehaviorTarget::Death,
        payload: None,
    };
    let e = raise_behavior_event(&mut r.vm, &event).unwrap_err();
    assert!(
        matches!(
            &e,
            VmError::NotYet(n)
                if n.missing == ow_core::Missing::NotRead
                    && ow_core::notyet::is_partial_writes(&n.what)
                    && n.what.ends_with("inner reentrant stop")
        ),
        "{e:?}"
    );
    assert!(
        !behavior_lines(&r.vm).iter().any(|l| l.contains("F2")),
        "F2 must not run after inner NotYet: {:?}",
        behavior_lines(&r.vm)
    );
    settled(&r.vm, 1);
    // Provider still works afterwards.
    raise_death(&mut r, "OnPlayDeathPizazz");
    assert!(behavior_lines(&r.vm).iter().any(|l| l == "behavior OnPlayDeathPizazz -> A"));
    settled(&r.vm, 1);
}

/// End-to-end test of the real `run_script_behavior` path (`lent` + `ow_behavior::kernel::natives::collect`):
/// `OnKilledBy` runs a script behavior (`Behavior_ToyScript`) whose `ApplyBehaviorToContext` selects outer link `0`
/// (to `After`, with decoy link `1` -> `WrongOuter`) **before** broadcasting `MountDeathNotify`, while the inner
/// `MountDeathNotify` script behavior selects distinct link `1` (to `InnerLeaf`, with decoy link `0` -> `WrongInner`)
/// and `MountDeathNotify` also runs on the class provider. Proves `lent` + `collect` nest cleanly, preserve pre-raise
/// outer links, do not leak links across frames, and reproduce the exact C++ order in both `Off` and `Reference`
/// (review r1 of #826, item 4).
#[test]
fn script_behavior_custom_event_reenters_running_provider_and_preserves_output_links() {
    use ow_behavior::registry::{Handler, register};
    use packages::{Seq, Spec, beh, ev, install, provider_package};

    for mode in [ParityMode::Off, ParityMode::Reference] {
        // Death provider:
        //   OnKilledBy -> [0] CustomNotify (Behavior_ToyScript)
        //       --(link 0)--> [1] After (Behavior_ToyLeaf)
        //       --(link 1)--> [4] WrongOuter (Behavior_ToyLeaf)
        //   MountDeathNotify -> [2] InnerNotify (Behavior_ToyScript)
        //       --(link 1)--> [3] InnerLeaf (Behavior_ToyLeaf)
        //       --(link 0)--> [5] WrongInner (Behavior_ToyLeaf)
        let death = Seq {
            name: "Death",
            enabled_on_spawn: Some(true),
            events: vec![ev("OnKilledBy", (0, 1)), ev("MountDeathNotify", (3, 1))],
            behaviors: vec![
                beh("CustomNotify", "Behavior_ToyScript", (1, 2)),
                beh("After", "Behavior_ToyLeaf", (0, 0)),
                beh("InnerNotify", "Behavior_ToyScript", (4, 2)),
                beh("InnerLeaf", "Behavior_ToyLeaf", (0, 0)),
                beh("WrongOuter", "Behavior_ToyLeaf", (0, 0)),
                beh("WrongInner", "Behavior_ToyLeaf", (0, 0)),
            ],
            links: vec![
                (0, -1, 0.0), // 0: OnKilledBy -> CustomNotify
                (1, 0, 0.0),  // 1: CustomNotify link 0 -> After
                (4, 1, 0.0),  // 2: CustomNotify link 1 -> WrongOuter (decoy)
                (2, -1, 0.0), // 3: MountDeathNotify -> InnerNotify
                (3, 1, 0.0),  // 4: InnerNotify link 1 -> InnerLeaf
                (5, 0, 0.0),  // 5: InnerNotify link 0 -> WrongInner (decoy)
            ],
            ..Seq::default()
        };
        let class = Seq {
            name: "Main",
            enabled_on_spawn: Some(true),
            events: vec![ev("MountDeathNotify", (0, 1))],
            behaviors: vec![beh("ClassMount", "Behavior_ToyLeaf", (0, 0))],
            links: vec![(0, -1, 0.0)],
            ..Seq::default()
        };

        // Synthetic WillowGame.upk declaring Behavior_ToyScript with a native ApplyBehaviorToContext (so
        // `run_script_behavior` finds it via `vm.find_method`) and Behavior_ToyLeaf.
        let mut wg = fixture::Toy {
            t: ow_package::testkit::script::ScriptToy::new(&["Object"]),
            root: 0,
        };
        let wg_core = wg.t.p.add_import("Core", "Package", 0, "Core");
        let wg_obj = wg.t.p.add_import("Core", "Class", wg_core, "Object");
        let beh_script = wg.cls("Behavior_ToyScript", wg_obj);
        wg.native(
            beh_script,
            "ApplyBehaviorToContext",
            &[
                fixture::P("Object", "ContextObject", 0, wg_obj),
                fixture::P("Object", "SelfObject", 0, wg_obj),
            ],
            None,
        );
        wg.cls("Behavior_ToyLeaf", wg_obj);

        let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
        let core = d.p.add_import("Core", "Package", 0, "Core");
        let object = d.p.add_import("Core", "Class", core, "Object");
        let pawn_class = d.cls("ToyDeathPawn", object);
        d.prop("Object", pawn_class, "AIClass", object);
        d.prop("Object", pawn_class, "MyDeathDef", object);
        let holder = d.cls("ToyHolder", object);
        d.prop("Object", holder, "BehaviorProviderDefinition", object);

        let mut files = install(&[
            ("ToyDeath", provider_package(&Spec::new("ToyDeath", vec![death], vec![]))),
            ("ToyClass", provider_package(&Spec::new("ToyClass", vec![class], vec![]))),
        ]);
        // Replace WillowGame.upk with our synthetic one holding Behavior_ToyScript + Behavior_ToyLeaf.
        files.retain(|(name, _)| name != "WillowGame.upk");
        files.push(("WillowGame.upk".into(), wg.build()));
        files.push(("MountReentry.upk".into(), d.build()));

        let dir = std::env::temp_dir().join(format!(
            "ow-combat-mount-reentry-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _guard = Dir(dir.clone());
        let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
        let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, mode).unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
        ow_vm::natives_core::register(&mut vm).unwrap();

        // Declare GearboxFramework.BehaviorKernel.ActivateBehaviorOutputLink before registering the kernel pack so
        // `ow_behavior::kernel::natives::Pack` binds the real collector native to it.
        let obj_cls = vm.find_class("Core.Object").unwrap();
        let bk_cls = vm
            .space
            .classes
            .by_path("GearboxFramework.BehaviorKernel")
            .unwrap_or_else(|| vm.space.classes.define("GearboxFramework.BehaviorKernel", Some(obj_cls), vec![]).unwrap());
        let out_decl = ow_vm::api::FunctionDecl::native(
            ow_core::ObjectPath::parse(ow_behavior::kernel::natives::OUTPUT_LINK).unwrap(),
            "BehaviorKernel.ActivateBehaviorOutputLink(object,int)",
        )
        .with_owner(bk_cls)
        .with_params(vec![
            ow_object::layout::PropertyDecl::new(
                vm.space.names.intern("KernelInfo"),
                ow_object::layout::PropKind::Object { class: obj_cls },
            ),
            ow_object::layout::PropertyDecl::new(
                vm.space.names.intern("OutputLinkId"),
                ow_object::layout::PropKind::Int,
            ),
        ]);
        let out_fn = vm.declare_function(out_decl).unwrap();
        ow_behavior::kernel::natives::Pack.register(&mut vm).unwrap();
        crate::hit::Pack.register(&mut vm).unwrap();
        vm.add_service(Providers::default()).unwrap();
        crate::hit::with_state(&vm, |s| s.on_behavior_event = Some(Rc::new(raise_behavior_event))).unwrap();

        let pawn = make(&mut vm, "MountReentry.ToyDeathPawn");
        let mut holders = Vec::new();
        for provider in ["ToyClass", "ToyDeath"] {
            let bpd = def(&mut vm, provider);
            let h = make(&mut vm, "MountReentry.ToyHolder");
            crate::hit::access::set(&mut vm, h, "BehaviorProviderDefinition", Value::Object(Some(bpd))).unwrap();
            holders.push(h);
        }
        let (class_holder, death_holder) = (holders[0], holders[1]);
        crate::hit::access::set(&mut vm, pawn, "AIClass", Value::Object(Some(class_holder))).unwrap();
        crate::hit::access::set(&mut vm, pawn, "MyDeathDef", Value::Object(Some(death_holder))).unwrap();

        // Wire `Behavior_ToyScript` through the exact `run_script_behavior` path `make_provider` uses for
        // `Behavior_CustomEvent` and `Behavior_CompareBool`.
        register(&mut vm, "WillowGame.Behavior_ToyLeaf", Handler::run(|_, _, _, _| Ok(Vec::new()))).unwrap();
        register(
            &mut vm,
            "WillowGame.Behavior_ToyScript",
            Handler::run(move |vm, p, id, _| {
                run_script_behavior(vm, p, id, pawn, Which::Death).map_err(BehaviorError::Vm)
            }),
        )
        .unwrap();

        // Outer selects link 0 BEFORE raising `MountDeathNotify`; inner selects distinct link 1.
        let apply_fn = vm.find_function("WillowGame.Behavior_ToyScript.ApplyBehaviorToContext").unwrap();
        let called_outer = Rc::new(std::cell::Cell::new(false));
        let flag = Rc::clone(&called_outer);
        vm.register_native_for(
            apply_fn,
            Rc::new(move |c| {
                let is_outer = !flag.replace(true);
                if is_outer {
                    c.vm.call(out_fn, None, vec![Value::Object(None), Value::Int(0)])?;
                    let hook = crate::hit::with_state(c.vm, |s| s.on_behavior_event.clone())?.unwrap();
                    let ev = BehaviorEvent {
                        pawn,
                        definition: None,
                        killer: None,
                        name: "MountDeathNotify".into(),
                        broadcast: true,
                        target: BehaviorTarget::Death,
                        payload: None,
                    };
                    hook(c.vm, &ev)?;
                } else {
                    c.vm.call(out_fn, None, vec![Value::Object(None), Value::Int(1)])?;
                }
                Ok(Value::None)
            }),
        )
        .unwrap();

        let event = BehaviorEvent {
            pawn,
            definition: Some(death_holder),
            killer: None,
            name: "OnKilledBy".into(),
            broadcast: false,
            target: BehaviorTarget::Death,
            payload: None,
        };
        raise_behavior_event(&mut vm, &event).unwrap();
        assert_eq!(
            behavior_lines(&vm),
            [
                "behavior OnKilledBy -> CustomNotify",
                "behavior MountDeathNotify -> InnerNotify",
                "behavior MountDeathNotify -> InnerLeaf",
                "behavior MountDeathNotify -> ClassMount",
                "behavior OnKilledBy -> After",
            ],
            "{mode:?}"
        );
        assert!(!vm.log.iter().any(|l| l.starts_with(ORDER_NOTE)), "{mode:?}");
        settled(&vm, 2);
    }
}

/// Review r1 of #826, item 1 (mixed lending): a lending Class handler enters a non-lending Death handler whose final
/// action broadcasts `Custom`. Even though Class is currently lent (`provider.is_some()`), its `active` count is > 0,
/// so `held_mark` marks the queued Class share as `Mark::Held` and Class's `with_provider` reaches `order_tripwire`
/// (`NotYet { NotPorted }` in `Off`, `ORDER_NOTE` in `Reference`).
#[test]
fn a_lending_class_handler_entering_a_non_lending_death_handler_still_trips_order_tripwire() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut r = reentry_vm_in(mode);
        r.lending.set(true);
        r.lending_class_only.set(true);
        let pawn = r.pawn;
        let raised = as_raise(&mut r.vm, |vm| {
            fire_or_defer(vm, pawn, Which::Class, None, "Up", &DetMap::new(), -1, FirePayload::None, false).map(|_| ())
        });
        match mode {
            ParityMode::Off => {
                let e = raised.unwrap_err();
                assert!(
                    matches!(&e, VmError::NotYet(n) if matches!(n.missing, ow_core::Missing::NotPorted)),
                    "{e:?}"
                );
                assert!(
                    ow_core::notyet::is_partial_writes(&error_text(&e))
                        && error_text(&e).contains("Custom raised on a running behavior provider"),
                    "{}",
                    error_text(&e)
                );
            }
            ParityMode::Reference => {
                raised.unwrap();
                assert!(
                    r.vm.log.iter().any(|l| l == &format!("{ORDER_NOTE} (Custom)")),
                    "{:?}",
                    r.vm.log
                );
            }
        }
        settled(&r.vm, 2);
    }
}

/// Merge interaction (#826 inner `as_raise` truncation x #893 `partial_commit_stop` latch): when an inner `as_raise`
/// (`depth > 1`) defers a `latch_partial_commit = true` event and then fails, truncating `s.deferred` back to
/// `deferred_len` must still latch `CombatState::partial_commit_stop` and mark an Off `NotYet` as `after_partial_writes`,
/// while leaving `ParityMode::Reference` unchanged.
#[test]
fn inner_failed_as_raise_dropping_committed_deferred_event_latches_partial_commit_stop() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut r = reentry_vm_in(mode);
        let pawn = r.pawn;
        let outer = as_raise(&mut r.vm, |vm| {
            // Outer queues a non-committed deferred item first so inner truncation leaves index 0 intact.
            defer(vm, (pawn, Which::Class, "Outer".into(), DetMap::new(), false, Mark::NotHeld, -1, DeferredPayload::None, false))?;
            let inner = as_raise(vm, |vm| {
                defer(
                    vm,
                    (pawn, Which::Death, "OnDeathGib".into(), DetMap::new(), false, Mark::NotHeld, -1, DeferredPayload::None, true),
                )?;
                Err(NotYet::not_ported("inner raise failure", "test").into())
            });
            let err = inner.unwrap_err();
            if mode == ParityMode::Off {
                assert!(
                    matches!(&err, VmError::NotYet(n) if ow_core::notyet::is_partial_writes(&n.what)),
                    "inner Off error must be marked after_partial_writes: {err:?}"
                );
            } else {
                assert!(
                    matches!(&err, VmError::NotYet(n) if !ow_core::notyet::is_partial_writes(&n.what)),
                    "Reference must stay unmarked: {err:?}"
                );
            }
            // Swallow inner error in outer raise to verify the latch was already recorded on inner truncation!
            let service = providers(vm)?;
            assert_eq!(borrow(&service)?.deferred.len(), 1, "outer deferred item must survive inner truncation");
            borrow(&service)?.deferred.clear();
            Ok(())
        });
        outer.unwrap();
        let latched = with_state(&r.vm, |s| s.partial_commit_stop.clone()).unwrap();
        if mode == ParityMode::Off {
            assert!(
                matches!(latched, Some(VmError::NotYet(ref n)) if ow_core::notyet::is_partial_writes(&n.what)),
                "Off must latch partial_commit_stop when inner as_raise drops a committed deferred item: {latched:?}"
            );
        } else {
            assert!(latched.is_none(), "Reference must never latch partial_commit_stop: {latched:?}");
        }
    }
}

/// PR #826 merge review (panic-unwind cleanup):
/// (a) A caught panic inside `as_raise` while a committed deferred event (`d.8 == true`) is queued in `s.deferred`
///     (both at `depth == 1` and `depth > 1`) latches `CombatState::partial_commit_stop` in `Off`, preserves any
///     earlier latched error (first error wins), leaves `Reference` unlatched, and propagates the original panic.
/// (b) A caught panic inside the committed deferred event itself while in flight in `drain` (after `s.deferred.remove(0)`
///     emptied the queue) latches `CombatState::partial_commit_stop` in `Off`, preserves any earlier latched error,
///     leaves `Reference` unlatched, and propagates the original panic.
#[test]
fn panic_unwind_with_queued_or_in_flight_committed_deferred_event_latches_partial_commit_stop() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        // (a1) Outer panic (`depth == 1`) while a committed event is queued in `s.deferred`.
        {
            let mut r = reentry_vm_in(mode);
            let pawn = r.pawn;
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = as_raise(&mut r.vm, |vm| {
                    defer(
                        vm,
                        (pawn, Which::Death, "OnDeathGib".into(), DetMap::new(), false, Mark::NotHeld, -1, DeferredPayload::None, true),
                    )?;
                    panic!("boom queued outer");
                });
            }));
            let payload = caught.expect_err("original panic must propagate");
            assert_eq!(payload.downcast_ref::<&str>(), Some(&"boom queued outer"));
            let service = providers(&r.vm).unwrap();
            assert_eq!(service.borrow().depth, 0);
            assert!(service.borrow().deferred.is_empty());
            let latched = with_state(&r.vm, |s| s.partial_commit_stop.clone()).unwrap();
            if mode == ParityMode::Off {
                assert!(latched.is_some(), "Off must latch partial_commit_stop on outer panic unwind");
            } else {
                assert!(latched.is_none(), "Reference must never latch on panic unwind: {latched:?}");
            }
        }

        // (a2) Inner panic (`depth == 2`) truncating a committed event, AND first-error-wins when already latched.
        {
            let mut r = reentry_vm_in(mode);
            let pawn = r.pawn;
            let earlier = VmError::Script {
                function: "earlier".into(),
                message: "first error wins".into(),
            };
            if mode == ParityMode::Off {
                with_state(&r.vm, |s| s.partial_commit_stop = Some(earlier.clone())).unwrap();
            }
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = as_raise(&mut r.vm, |vm| {
                    defer(
                        vm,
                        (pawn, Which::Class, "Outer".into(), DetMap::new(), false, Mark::NotHeld, -1, DeferredPayload::None, false),
                    )?;
                    let _ = as_raise(vm, |vm| {
                        defer(
                            vm,
                            (pawn, Which::Death, "OnDeathGib".into(), DetMap::new(), false, Mark::NotHeld, -1, DeferredPayload::None, true),
                        )?;
                        panic!("boom queued inner");
                    });
                    Ok(())
                });
            }));
            let payload = caught.expect_err("inner panic must propagate");
            assert_eq!(payload.downcast_ref::<&str>(), Some(&"boom queued inner"));
            let latched = with_state(&r.vm, |s| s.partial_commit_stop.clone()).unwrap();
            if mode == ParityMode::Off {
                assert_eq!(latched, Some(earlier), "earlier partial_commit_stop must win over unwind latch");
            } else {
                assert!(latched.is_none(), "Reference must never latch: {latched:?}");
            }
        }

        // (b) Panic inside the committed deferred event while in flight in `drain` (after `s.deferred.remove(0)`).
        {
            let mut r = reentry_vm_in(mode);
            r.panic_on_fail.set(true);
            let pawn = r.pawn;
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = as_raise(&mut r.vm, |vm| {
                    defer(
                        vm,
                        (pawn, Which::Death, "Fail".into(), DetMap::new(), false, Mark::NotHeld, -1, DeferredPayload::None, true),
                    )?;
                    Ok(())
                });
            }));
            let payload = caught.expect_err("in-flight drain panic must propagate");
            assert_eq!(payload.downcast_ref::<&str>(), Some(&"boom in flight"));
            let service = providers(&r.vm).unwrap();
            assert_eq!(service.borrow().depth, 0);
            assert!(service.borrow().deferred.is_empty());
            let latched = with_state(&r.vm, |s| s.partial_commit_stop.clone()).unwrap();
            if mode == ParityMode::Off {
                assert!(
                    matches!(latched, Some(VmError::Script { ref message, .. }) if message.contains("committed deferred behavior event delivery")),
                    "Off must latch partial_commit_stop on in-flight drain panic: {latched:?}"
                );
            } else {
                assert!(latched.is_none(), "Reference must never latch on in-flight drain panic: {latched:?}");
            }
        }
    }
}

/// Review r1 of #826, item 2: a panic caught across nested re-entry (`as_raise` -> `with_provider` -> `Provider::call`
/// -> `lent` -> `collect` -> nested `as_raise` -> nested `with_provider` -> nested `Provider::call` -> nested
/// `collect`) restores the real provider into `Providers.held`, clears active/lent/depth/marks/deferred/collector
/// frames, and leaves the provider usable for later raises.
#[test]
fn a_caught_panic_during_nested_reentry_restores_provider_and_collector_frames() {
    use ow_behavior::registry::{Handler, register};
    use packages::{Seq, Spec, beh, ev, install, provider_package};

    let death = Seq {
        name: "Death",
        enabled_on_spawn: Some(true),
        events: vec![ev("OnKilledBy", (0, 1)), ev("MountDeathNotify", (2, 1))],
        behaviors: vec![
            beh("CustomNotify", "Behavior_ToyScript", (1, 1)),
            beh("After", "Behavior_ToyLeaf", (0, 0)),
            beh("InnerNotify", "Behavior_ToyScript", (3, 1)),
            beh("InnerLeaf", "Behavior_ToyLeaf", (0, 0)),
        ],
        links: vec![
            (0, -1, 0.0),
            (1, 0, 0.0),
            (2, -1, 0.0),
            (3, 1, 0.0),
        ],
        ..Seq::default()
    };
    let class = Seq {
        name: "Main",
        enabled_on_spawn: Some(true),
        events: vec![ev("MountDeathNotify", (0, 1))],
        behaviors: vec![beh("ClassMount", "Behavior_ToyLeaf", (0, 0))],
        links: vec![(0, -1, 0.0)],
        ..Seq::default()
    };

    let mut wg = fixture::Toy {
        t: ow_package::testkit::script::ScriptToy::new(&["Object"]),
        root: 0,
    };
    let wg_core = wg.t.p.add_import("Core", "Package", 0, "Core");
    let wg_obj = wg.t.p.add_import("Core", "Class", wg_core, "Object");
    let beh_script = wg.cls("Behavior_ToyScript", wg_obj);
    wg.native(
        beh_script,
        "ApplyBehaviorToContext",
        &[
            fixture::P("Object", "ContextObject", 0, wg_obj),
            fixture::P("Object", "SelfObject", 0, wg_obj),
        ],
        None,
    );
    wg.cls("Behavior_ToyLeaf", wg_obj);

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_class = d.cls("ToyDeathPawn", object);
    d.prop("Object", pawn_class, "AIClass", object);
    d.prop("Object", pawn_class, "MyDeathDef", object);
    let holder = d.cls("ToyHolder", object);
    d.prop("Object", holder, "BehaviorProviderDefinition", object);

    let mut files = install(&[
        ("ToyDeath", provider_package(&Spec::new("ToyDeath", vec![death], vec![]))),
        ("ToyClass", provider_package(&Spec::new("ToyClass", vec![class], vec![]))),
    ]);
    files.retain(|(name, _)| name != "WillowGame.upk");
    files.push(("WillowGame.upk".into(), wg.build()));
    files.push(("PanicReentry.upk".into(), d.build()));

    let dir = std::env::temp_dir().join(format!(
        "ow-combat-panic-reentry-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let _guard = Dir(dir.clone());
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    ow_vm::natives_core::register(&mut vm).unwrap();

    let obj_cls = vm.find_class("Core.Object").unwrap();
    let bk_cls = vm
        .space
        .classes
        .by_path("GearboxFramework.BehaviorKernel")
        .unwrap_or_else(|| vm.space.classes.define("GearboxFramework.BehaviorKernel", Some(obj_cls), vec![]).unwrap());
    let out_decl = ow_vm::api::FunctionDecl::native(
        ow_core::ObjectPath::parse(ow_behavior::kernel::natives::OUTPUT_LINK).unwrap(),
        "BehaviorKernel.ActivateBehaviorOutputLink(object,int)",
    )
    .with_owner(bk_cls)
    .with_params(vec![
        ow_object::layout::PropertyDecl::new(
            vm.space.names.intern("KernelInfo"),
            ow_object::layout::PropKind::Object { class: obj_cls },
        ),
        ow_object::layout::PropertyDecl::new(
            vm.space.names.intern("OutputLinkId"),
            ow_object::layout::PropKind::Int,
        ),
    ]);
    let out_fn = vm.declare_function(out_decl).unwrap();
    ow_behavior::kernel::natives::Pack.register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();
    crate::hit::with_state(&vm, |s| s.on_behavior_event = Some(Rc::new(raise_behavior_event))).unwrap();

    let pawn = make(&mut vm, "PanicReentry.ToyDeathPawn");
    let mut holders = Vec::new();
    for provider in ["ToyClass", "ToyDeath"] {
        let bpd = def(&mut vm, provider);
        let h = make(&mut vm, "PanicReentry.ToyHolder");
        crate::hit::access::set(&mut vm, h, "BehaviorProviderDefinition", Value::Object(Some(bpd))).unwrap();
        holders.push(h);
    }
    let (class_holder, death_holder) = (holders[0], holders[1]);
    crate::hit::access::set(&mut vm, pawn, "AIClass", Value::Object(Some(class_holder))).unwrap();
    crate::hit::access::set(&mut vm, pawn, "MyDeathDef", Value::Object(Some(death_holder))).unwrap();

    register(&mut vm, "WillowGame.Behavior_ToyLeaf", Handler::run(|_, _, _, _| Ok(Vec::new()))).unwrap();
    register(
        &mut vm,
        "WillowGame.Behavior_ToyScript",
        Handler::run(move |vm, p, id, _| {
            run_script_behavior(vm, p, id, pawn, Which::Death).map_err(BehaviorError::Vm)
        }),
    )
    .unwrap();

    let should_panic = Rc::new(std::cell::Cell::new(true));
    let panic_flag = Rc::clone(&should_panic);
    let depth_counter = Rc::new(std::cell::Cell::new(0u32));
    let depth_flag = Rc::clone(&depth_counter);
    let apply_fn = vm.find_function("WillowGame.Behavior_ToyScript.ApplyBehaviorToContext").unwrap();
    vm.register_native_for(
        apply_fn,
        Rc::new(move |c| {
            let n = depth_flag.get();
            depth_flag.set(n + 1);
            if n % 2 == 0 {
                c.vm.call(out_fn, None, vec![Value::Object(None), Value::Int(0)])?;
                let hook = crate::hit::with_state(c.vm, |s| s.on_behavior_event.clone())?.unwrap();
                let ev = BehaviorEvent {
                    pawn,
                    definition: None,
                    killer: None,
                    name: "MountDeathNotify".into(),
                    broadcast: true,
                    target: BehaviorTarget::Death,
                    payload: None,
                };
                hook(c.vm, &ev)?;
            } else {
                c.vm.call(out_fn, None, vec![Value::Object(None), Value::Int(1)])?;
                if panic_flag.get() {
                    panic!("simulated panic inside nested re-entry");
                }
            }
            Ok(Value::None)
        }),
    )
    .unwrap();

    let event = BehaviorEvent {
        pawn,
        definition: Some(death_holder),
        killer: None,
        name: "OnKilledBy".into(),
        broadcast: false,
        target: BehaviorTarget::Death,
        payload: None,
    };
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = raise_behavior_event(&mut vm, &event);
    }));
    assert!(caught.is_err(), "inner panic must propagate to catch_unwind");
    // Real death provider is back (not vacant, not None) and all bookkeeping is settled.
    settled(&vm, 1);
    {
        let service = providers(&vm).unwrap();
        let s = service.borrow();
        let p = s.held[&(pawn, Which::Death)].provider.as_ref().unwrap();
        assert_eq!(p.data().sequences.len(), 1, "real provider restored, not vacant");
    }

    // Subsequent raise works cleanly with intact collector frames and kernel state.
    should_panic.set(false);
    crate::hit::with_state(&vm, |s| s.events.clear()).unwrap();
    raise_behavior_event(&mut vm, &event).unwrap();
    assert!(
        behavior_lines(&vm).ends_with(&[
            "behavior OnKilledBy -> CustomNotify".to_string(),
            "behavior MountDeathNotify -> InnerNotify".to_string(),
            "behavior MountDeathNotify -> InnerLeaf".to_string(),
            "behavior MountDeathNotify -> ClassMount".to_string(),
            "behavior OnKilledBy -> After".to_string(),
        ]),
        "{:?}",
        behavior_lines(&vm)
    );
    settled(&vm, 2);
}

/// Review r1 (item 3) and r2 (MED 1) of #826: `set_sequence` in `Off` marks any `NotYet` escaping after a committed
/// provider mutation (including a consumed event trigger count on a failed disable), sequence bit, or callback write
/// with `after_partial_writes` (preserving committed state and original `Missing` kind), and causes `Run::apply` to
/// latch its sticky stop so a retry cannot skip a `MaxTriggerCount = 1` event.
#[test]
fn set_sequence_marks_not_yet_after_committed_bit_or_callback_write_and_stops_run() {
    use ow_behavior::registry::{Handler, register};
    use packages::{Seq, Spec, beh, ev, install, provider_package};

    let mut main_disable = ev("OnBehaviorSequenceDisabled", (0, 1));
    main_disable.max = Some(1);
    let main_seq = Seq {
        name: "Main",
        enabled_on_spawn: Some(true),
        events: vec![main_disable],
        behaviors: vec![beh("Dis", "Behavior_ToySame", (0, 0))],
        links: vec![(0, -1, 0.0)],
        ..Seq::default()
    };
    let aux_seq = Seq {
        name: "Aux",
        enabled_on_spawn: Some(false),
        events: vec![ev("OnBehaviorSequenceEnabled", (0, 1))],
        behaviors: vec![beh("En", "Behavior_ToySame", (0, 0))],
        links: vec![(0, -1, 0.0)],
        ..Seq::default()
    };
    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object", "Int"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_class = d.cls("ToySeqPawn", object);
    d.prop("Object", pawn_class, "AIClass", object);
    d.prop("Int", pawn_class, "Marker", 0);
    let holder = d.cls("ToySeqHolder", object);
    d.prop("Object", holder, "BehaviorProviderDefinition", object);

    let mut files = install(&[(
        "ToySeqClass",
        provider_package(&Spec::new("ToySeqClass", vec![main_seq, aux_seq], vec![])),
    )]);
    files.push(("SeqTest.upk".into(), d.build()));
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-seq-partial-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let _guard = Dir(dir.clone());
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();

    let pawn = make(&mut vm, "SeqTest.ToySeqPawn");
    let bpd = def(&mut vm, "ToySeqClass");
    let class_holder = make(&mut vm, "SeqTest.ToySeqHolder");
    crate::hit::access::set(&mut vm, class_holder, "BehaviorProviderDefinition", Value::Object(Some(bpd))).unwrap();
    crate::hit::access::set(&mut vm, pawn, "AIClass", Value::Object(Some(class_holder))).unwrap();

    let write_before_fail = Rc::new(std::cell::Cell::new(false));
    let wf = Rc::clone(&write_before_fail);
    register(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(move |vm, _, _, event| {
            if event == "OnBehaviorSequenceDisabled" && wf.get() {
                crate::hit::access::set(vm, pawn, "Marker", Value::Int(7)).map_err(BehaviorError::Vm)?;
            }
            Err(BehaviorError::Vm(NotYet::not_read("seq callback stop", "test").into()))
        }),
    )
    .unwrap();

    // Warm up provider creation with a no-op sequence name so `Main` starts enabled and `Aux` disabled.
    assert!(!set_sequence(&mut vm, pawn, "NoSuch", true).unwrap());

    // 1. Failed disable that consumed an event trigger count (no bit flipped, no heap write): MUST be marked
    // partial writes because provider state mutated (trigger_count 0 -> 1 on a MaxTriggerCount=1 event).
    let after_trigger = set_sequence(&mut vm, pawn, "Main", false).unwrap_err();
    assert!(
        matches!(&after_trigger, VmError::NotYet(n) if matches!(n.missing, ow_core::Missing::NotRead) && ow_core::notyet::is_partial_writes(&n.what)),
        "{after_trigger:?}"
    );
    {
        let service = providers(&vm).unwrap();
        let s = service.borrow();
        let p = s.held[&(pawn, Which::Class)].provider.as_ref().unwrap();
        assert!(p.sequence_enabled("Main"), "Main remains enabled after failed disable");
        assert_eq!(p.event_trigger_count("OnBehaviorSequenceDisabled"), 1);
    }

    // 2. Callback heap write before NotYet on disable (fresh provider where MaxTriggerCount is not yet spent):
    // marked partial writes, heap write preserved, Main still enabled.
    {
        let seq_data = {
            let service = providers(&vm).unwrap();
            service.borrow().held[&(pawn, Which::Class)]
                .provider
                .as_ref()
                .unwrap()
                .data()
                .clone()
        };
        let service = providers(&vm).unwrap();
        service.borrow_mut().held.get_mut(&(pawn, Which::Class)).unwrap().provider =
            Some(Box::new(Provider::from_data(seq_data)));
    }
    write_before_fail.set(true);
    let after_write = set_sequence(&mut vm, pawn, "Main", false).unwrap_err();
    assert!(
        matches!(&after_write, VmError::NotYet(n) if matches!(n.missing, ow_core::Missing::NotRead) && ow_core::notyet::is_partial_writes(&n.what)),
        "{after_write:?}"
    );
    assert_eq!(crate::hit::access::get(&mut vm, pawn, "Marker").unwrap(), Some(Value::Int(7)));

    // 3. Committed sequence bit on enable (Aux flipped true before OnEnabled refuses): marked partial writes, bit kept.
    write_before_fail.set(false);
    let after_bit = set_sequence(&mut vm, pawn, "Aux", true).unwrap_err();
    assert!(
        matches!(&after_bit, VmError::NotYet(n) if matches!(n.missing, ow_core::Missing::NotRead) && ow_core::notyet::is_partial_writes(&n.what)),
        "{after_bit:?}"
    );
    assert!(providers(&vm).unwrap().borrow().held[&(pawn, Which::Class)].provider.as_ref().unwrap().sequence_enabled("Aux"));
    settled(&vm, 1);

    // 4. End-to-end Run::apply latches sticky_stop on a failed disable that consumed a MaxTriggerCount=1 event, so a
    // retry cannot skip the disabled event and clear `Main`.
    let seq_data = {
        let service = providers(&vm).unwrap();
        let s = service.borrow();
        s.held[&(pawn, Which::Class)].provider.as_ref().unwrap().data().clone()
    };
    {
        let (mut run, _run_dir) = fresh(ParityMode::Off);
        run.apply("spawn:ToyPawns/Pawn_Armored:4");
        let spawned = run.pawns[0].enemy.pawn;
        let mut run_provider = Provider::from_data(seq_data.clone());
        run_provider.handle(
            "WillowGame.Behavior_ToySame",
            Handler::run(|_, _, _, _| Err(BehaviorError::Vm(NotYet::not_read("disable stop", "test").into()))),
        );
        providers(&run.world().vm).unwrap().borrow_mut().held.insert(
            (spawned, Which::Class),
            Held {
                schema: Some(Rc::new(run_provider.payload_schema())),
                provider: Some(Box::new(run_provider)),
                reported: 0,
                active: 0,
            },
        );
        run.apply("sequence:0:Main:off");
        match run.sticky_stop() {
            Some(VmError::NotYet(n)) => {
                assert_eq!(n.missing, ow_core::Missing::NotRead);
                assert!(ow_core::notyet::is_partial_writes(&n.what), "{n}");
            }
            other => panic!("expected sticky NotYet(NotRead) after failed disable, got {other:?}"),
        }
        // Retry must be blocked by sticky_stop rather than skipping the exhausted MaxTriggerCount=1 event.
        run.apply("sequence:0:Main:off");
        assert!(
            run.results.last().unwrap().contains("stopped after partial writes"),
            "retry blocked by sticky stop: {:?}",
            run.results.last().unwrap()
        );
        assert!(
            providers(&run.world().vm).unwrap().borrow().held[&(spawned, Which::Class)]
                .provider
                .as_ref()
                .unwrap()
                .sequence_enabled("Main"),
            "Main stays enabled because sticky_stop blocked the retry"
        );
    }

    // 5. End-to-end Run::apply also latches sticky_stop on a set_sequence NotYet after a committed enable bit.
    let (mut run, _run_dir) = fresh(ParityMode::Off);
    run.apply("spawn:ToyPawns/Pawn_Armored:4");
    let spawned = run.pawns[0].enemy.pawn;
    let mut run_provider = Provider::from_data(seq_data);
    run_provider.handle(
        "WillowGame.Behavior_ToySame",
        Handler::run(|_, _, _, _| Err(BehaviorError::Vm(NotYet::not_read("run seq stop", "test").into()))),
    );
    {
        let service = providers(&run.world().vm).unwrap();
        service.borrow_mut().held.insert(
            (spawned, Which::Class),
            Held {
                schema: Some(Rc::new(run_provider.payload_schema())),
                provider: Some(Box::new(run_provider)),
                reported: 0,
                active: 0,
            },
        );
    }
    run.apply("sequence:0:Aux:on");
    match run.sticky_stop() {
        Some(VmError::NotYet(n)) => {
            assert_eq!(n.missing, ow_core::Missing::NotRead);
            assert!(ow_core::notyet::is_partial_writes(&n.what), "{n}");
        }
        other => panic!("expected sticky NotYet(NotRead) after partial writes, got {other:?}"),
    }
    assert!(
        providers(&run.world().vm).unwrap().borrow().held[&(spawned, Which::Class)]
            .provider
            .as_ref()
            .unwrap()
            .sequence_enabled("Aux"),
        "committed sequence bit preserved"
    );
    let results_before = run.results.len();
    run.apply("tick:0.1");
    assert_eq!(run.results.len(), results_before + 1);
    assert!(
        run.results.last().unwrap().contains("stopped after partial writes"),
        "later step blocked by sticky stop: {:?}",
        run.results.last().unwrap()
    );
}

/// Review r2 of #826 (MED 2): if an outer handler catches a panic from a nested `as_raise` (`depth > 1`),
/// `RaiseGuard::drop` truncates `s.deferred` back to its entry length — preserving events deferred by the outer raise
/// while dropping events queued by the aborted nested raise.
#[test]
fn a_caught_nested_panic_preserves_outer_deferred_events_and_drops_inner_ones() {
    use ow_behavior::registry::{Handler, register};
    use packages::{Seq, Spec, beh, ev, install, provider_package};

    for mode in [ParityMode::Off, ParityMode::Reference] {
        let death_seq = Seq {
            name: "Main",
            enabled_on_spawn: Some(true),
            events: vec![
                ev("Outer", (0, 1)),
                ev("OuterDeferred", (1, 1)),
                ev("InnerAborted", (2, 1)),
            ],
            behaviors: vec![
                beh("OuterHandler", "Behavior_ToySame", (0, 0)),
                beh("OuterRan", "Behavior_ToySame", (0, 0)),
                beh("InnerShouldNotRun", "Behavior_ToySame", (0, 0)),
            ],
            links: vec![(0, -1, 0.0), (1, -1, 0.0), (2, -1, 0.0)],
            ..Seq::default()
        };
        let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
        let core = d.p.add_import("Core", "Package", 0, "Core");
        let object = d.p.add_import("Core", "Class", core, "Object");
        let pawn_class = d.cls("ToyNestedPawn", object);
        d.prop("Object", pawn_class, "MyDeathDef", object);
        let holder = d.cls("ToyNestedHolder", object);
        d.prop("Object", holder, "BehaviorProviderDefinition", object);

        let mut files = install(&[(
            "ToyNestedDeath",
            provider_package(&Spec::new("ToyNestedDeath", vec![death_seq], vec![])),
        )]);
        files.push(("NestedPanic.upk".into(), d.build()));
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-nested-panic-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _guard = Dir(dir.clone());
        let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
        let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, mode).unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
        ow_vm::natives_core::register(&mut vm).unwrap();
        crate::hit::Pack.register(&mut vm).unwrap();
        vm.add_service(Providers::default()).unwrap();

        let pawn = make(&mut vm, "NestedPanic.ToyNestedPawn");
        let bpd = def(&mut vm, "ToyNestedDeath");
        let death_holder = make(&mut vm, "NestedPanic.ToyNestedHolder");
        crate::hit::access::set(&mut vm, death_holder, "BehaviorProviderDefinition", Value::Object(Some(bpd)))
            .unwrap();
        crate::hit::access::set(&mut vm, pawn, "MyDeathDef", Value::Object(Some(death_holder))).unwrap();

        register(
            &mut vm,
            "WillowGame.Behavior_ToySame",
            Handler::run(move |vm, _, _, event| {
                if event != "Outer" {
                    return Ok(Vec::new());
                }
                // 1. Outer handler defers `OuterDeferred` on the running death provider.
                let outer_ev = BehaviorEvent {
                    pawn,
                    definition: Some(death_holder),
                    killer: None,
                    name: "OuterDeferred".into(),
                    broadcast: false,
                    target: BehaviorTarget::Death,
                    payload: None,
                };
                raise_behavior_event(vm, &outer_ev).map_err(BehaviorError::Vm)?;

                // 2. Nested `as_raise` queues `InnerAborted` on the same running provider and panics; outer catches it.
                let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _ = as_raise(vm, |vm| {
                        let inner_ev = BehaviorEvent {
                            pawn,
                            definition: Some(death_holder),
                            killer: None,
                            name: "InnerAborted".into(),
                            broadcast: false,
                            target: BehaviorTarget::Death,
                            payload: None,
                        };
                        raise_behavior_event(vm, &inner_ev)?;
                        panic!("simulated panic in nested raise");
                    });
                }));
                assert!(caught.is_err(), "nested raise panic must unwind to catch_unwind");
                Ok(Vec::new())
            }),
        )
        .unwrap();

        let top = BehaviorEvent {
            pawn,
            definition: Some(death_holder),
            killer: None,
            name: "Outer".into(),
            broadcast: false,
            target: BehaviorTarget::Death,
            payload: None,
        };
        raise_behavior_event(&mut vm, &top).unwrap();
        let lines = behavior_lines(&vm);
        assert_eq!(
            lines,
            [
                "behavior Outer -> OuterHandler",
                "behavior OuterDeferred -> OuterRan",
            ],
            "{mode:?}: outer deferred event must run while aborted nested deferred event must be dropped: {lines:?}"
        );
        settled(&vm, 1);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// AdjustDamage's stages left out, through a real hit (review r2 of PR #335)
// ---------------------------------------------------------------------------------------------------------------

/// A hit with no instigator on a bare copy of `archetype` (no mind, so the source stages read nothing the toy classes
/// lack), with `prepare` applied to the copy first.
fn bare_hit(
    mode: ParityMode,
    archetype: &str,
    damage_type: Option<&str>,
    prepare: impl FnOnce(&mut Run, ow_object::ids::ObjRef),
) -> Result<crate::hit::HitReport, VmError> {
    let (mut run, _dir) = fresh(mode);
    run.apply("spawn:ToyPawns/Pawn_Armored:4");
    run.apply("pool:0:Pool_Ammo");
    let victim = crate::hit::instantiate_copy(&mut run.world().vm, "ToyPawns", archetype)
        .unwrap()
        .unwrap();
    prepare(&mut run, victim);
    let vm = &mut run.world().vm;
    let t = damage_type.map(|p| def(vm, p));
    crate::hit::hit_with_type(vm, victim, None, 100.0, t, None)
}

#[test]
fn a_damage_surface_no_region_names_is_not_yet_in_off_mode_and_flesh_in_reference_mode() {
    // The default region of BodyClass_Toy names no surface.
    match bare_hit(
        ParityMode::Off,
        "Pawn_Bodied",
        Some("DamageType_Toy"),
        |_, _| {},
    ) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, ow_core::Missing::NotRead);
            assert!(
                n.to_string()
                    .contains("the damage surface of a hit whose region names none"),
                "{n}"
            );
        }
        other => panic!("{other:?}"),
    }
    let r = bare_hit(
        ParityMode::Reference,
        "Pawn_Bodied",
        Some("DamageType_Toy"),
        |_, _| {},
    )
    .unwrap();
    assert!(
        r.events
            .iter()
            .any(|e| e == "AdjustDamage surface=1 modifier=0.5"),
        "{:?}",
        r.events
    );
    assert_eq!(r.applied, 50.0, "100 x 1.0 (the region) x 0.5 (flesh)");
    // Without a damage type the surface selects nothing: Off goes on.
    let r = bare_hit(ParityMode::Off, "Pawn_Bodied", None, |_, _| {});
    assert!(
        matches!(&r, Err(VmError::NotYet(n)) if n.to_string().contains("PlayerAvertDeathChance")),
        "{r:?}"
    );
}

#[test]
fn a_victim_with_a_shield_pool_is_not_yet_in_off_mode_and_noted_in_reference_mode() {
    let shield = |run: &mut Run, victim| {
        let reference = run.pawns[0].pools[0].clone();
        crate::hit::access::set(&mut run.world().vm, victim, "ShieldArmor", reference).unwrap();
    };
    match bare_hit(ParityMode::Off, "Pawn_Armored", None, shield) {
        Err(VmError::NotYet(n)) => {
            // Stage 10's OnShieldDepleted now runs; this toy world has no GlobalSkillManager, so preflight refuses
            // lazy GlobalSkillManager creation before any write.
            assert_eq!(n.missing, ow_core::Missing::NotRead);
            assert!(n.to_string().contains(crate::shield_depleted::LAZY_SKILL_MANAGER), "{n}");
        }
        other => panic!("{other:?}"),
    }
    // A shield large enough not to deplete (DamageTypeDef = None): stage 10 succeeds (RecentDamage untouched), and
    // Pawn_Armored then reaches stage 14's averted-death refusal before committing the shield pool.
    let big = |run: &mut Run, victim| {
        shield(run, victim);
        let vm = &mut run.world().vm;
        let reference = crate::hit::access::get(vm, victim, "ShieldArmor").unwrap().unwrap();
        let r = ow_world::pools::read_ref(&vm.space, &reference).unwrap();
        let pool = ow_world::pools::resolve(&vm.space, r).unwrap().1.unwrap();
        crate::hit::access::set(vm, pool, "CurrentValue", Value::Float(1000.0)).unwrap();
        crate::hit::access::set(vm, pool, "MaxValue", Value::Float(1000.0)).unwrap();
    };
    match bare_hit(ParityMode::Off, "Pawn_Armored", None, big) {
        Err(VmError::NotYet(n)) => assert!(n.to_string().contains("PlayerAvertDeathChance"), "{n}"),
        other => panic!("{other:?}"),
    }
    let r = bare_hit(ParityMode::Reference, "Pawn_Armored", None, shield).unwrap();
    assert!(
        r.events.iter().any(|e| e == "note: AdjustDamage shield stage for a victim with a shield pool is not implemented"),
        "{:?}",
        r.events
    );
    assert_eq!(
        r.applied, 80.0,
        "the shield is not modelled: 100 / (1 + 0.25) reaches health"
    );
    // An invalid reference is no shield: Off reaches the next refusal, averted death.
    let r = bare_hit(ParityMode::Off, "Pawn_Armored", None, |_, _| {});
    assert!(
        matches!(&r, Err(VmError::NotYet(n)) if n.to_string().contains("PlayerAvertDeathChance")),
        "{r:?}"
    );
}

/// Review r1 of #822, items 3, 6 and 9: end-to-end `WillowDamagePipeline.AdjustDamage` in Off mode.
///
/// - Summary schema preflight (item 3): a missing or mistyped stage field on `DamageEventSummary` is `VmError::Script`
///   with zero writes before `reset_summary` or any stage mutates anything.
/// - Stage 15 gate (item 6): an unpossessed `WillowPlayerPawn` (`Controller == None`) with an active timer hit by an
///   `Engine.AIController` is protected, whereas a plain `Engine.Controller` instigator does not trigger stage 15.
/// - Stage-15 refusal atomicity (item 9): when stage 15 refuses (`TIMER_START`), both the shield pool and the
///   hit-region damage tracker (`HitRegionDamageList`) stay unchanged.
/// - Hit-region cap end-to-end (item 9): a 60-point hit on a region capped at 0.5 of 100 max health removes 50 health,
///   records `HitRegionCapReduction = 10.0` and `FinalDamage = 50.0`, and writes the capped tracker entry.
#[test]
fn adjust_damage_end_to_end_schema_stage15_and_hit_region_cap() {
    use ow_object::heap::Origin;
    use ow_object::ids::PropAddr;
    use ow_object::layout::{PropKind, PropertyDecl};

    let (mut w, _dir) = world(ParityMode::Off);
    let vm = &mut w.vm;
    let decl = |vm: &mut Vm, name: &str, kind: PropKind| PropertyDecl::new(vm.space.names.intern(name), kind);
    let set = |vm: &mut Vm, o: ow_object::ids::ObjRef, name: &str, v: Value| {
        let class = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(class, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    let get = |vm: &Vm, o: ow_object::ids::ObjRef, name: &str| -> Value {
        let class = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(class, name).unwrap();
        vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    };
    let alloc = |vm: &mut Vm, path: &str| {
        let c = vm.space.classes.by_path(path).unwrap();
        vm.space.alloc(c, "Toy", None, Origin::Runtime).unwrap()
    };

    // Load the fixture classes we subclass.
    let actor = vm.find_class("Engine.Actor").unwrap();
    let object = vm
        .space
        .classes
        .by_path("Core.Object")
        .unwrap_or_else(|| vm.space.classes.define("Core.Object", None, vec![]).unwrap());
    let controller = vm.find_class("Engine.Controller").unwrap();
    let willow_pawn = vm.find_class("WillowGame.WillowPawn").unwrap();
    let hit_region_base = vm.find_class("WillowGame.HitRegionDefinition").unwrap();
    let pipeline_class = vm.find_class("WillowGame.WillowDamagePipeline").unwrap();
    let globals_def_class = vm.find_class("WillowGame.GlobalsDefinition").unwrap();
    let damage_type_base = vm.find_class("WillowGame.DamageTypeDefinition").unwrap();
    let armored_class = vm.find_class("WillowGame.WillowArmoredPawn").unwrap();
    let pool_ref_ty = match &vm
        .space
        .prop(armored_class, "ShieldArmor")
        .and_then(|p| vm.space.classes.decl(p))
        .unwrap()
        .kind
    {
        PropKind::Struct(s) => *s,
        other => panic!("unexpected ShieldArmor kind: {other:?}"),
    };
    let init_data_ty = match &vm
        .space
        .prop(damage_type_base, "FleshDamageModifier")
        .and_then(|p| vm.space.classes.decl(p))
        .unwrap()
        .kind
    {
        PropKind::Struct(s) => *s,
        other => panic!("unexpected FleshDamageModifier kind: {other:?}"),
    };

    let o = PropKind::Object { class: object };
    let objects = PropKind::Array(Box::new(o.clone()));
    let floats = PropKind::Array(Box::new(PropKind::Float));

    // Engine.AIController for stage 15's instigator check.
    vm.space.classes.define("Engine.AIController", Some(controller), vec![]).unwrap();

    // Globals holder & definition with protection-timer fields.
    let props = vec![
        decl(vm, "ProtectionTimerThreshold", PropKind::Float),
        decl(vm, "ProtectionTimerMaintainedMaxHealthPct", PropKind::Float),
        decl(vm, "ProtectionTimerDurationInSeconds", PropKind::Float),
    ];
    let g_def_class = vm.space.classes.define("Test.ProtectionGlobalsDef", Some(globals_def_class), props).unwrap();
    let props = vec![decl(vm, "TheGlobalsDefinition", PropKind::Object { class: g_def_class })];
    vm.space.classes.define("Test.WillowGlobals", Some(object), props).unwrap();
    let g_holder = alloc(vm, "Test.WillowGlobals");
    let g_def = alloc(vm, "Test.ProtectionGlobalsDef");
    set(vm, g_def, "ProtectionTimerThreshold", Value::Float(0.5));
    set(vm, g_def, "ProtectionTimerMaintainedMaxHealthPct", Value::Float(0.2));
    set(vm, g_def, "ProtectionTimerDurationInSeconds", Value::Float(2.0));
    set(vm, g_holder, "TheGlobalsDefinition", Value::Object(Some(g_def)));
    vm.service::<ow_world::query::WorldQuery>().unwrap().borrow_mut().set_globals(g_holder);

    // Hit-region tracker helper & tracked region subclass.
    let props = vec![
        decl(vm, "BodyHitRegion", PropKind::Object { class: hit_region_base }),
        decl(vm, "Damage", PropKind::Float),
        decl(vm, "RecentDamage", PropKind::Float),
        decl(vm, "bHasGored", PropKind::Bool),
        decl(vm, "LastPctHealthForRunDamageTriggeredBehaviors", floats.clone()),
        decl(vm, "LastPctHealthForRunHealingTriggeredBehaviors", floats),
    ];
    let record_ty = vm.space.classes.define_struct("Test.HitRegionDamage", None, props).unwrap();
    let props = vec![decl(vm, "HitRegionDamageList", PropKind::Array(Box::new(PropKind::Struct(record_ty))))];
    let helper_class = vm.space.classes.define("Test.HitRegionHelper", Some(object), props).unwrap();
    let props = vec![
        decl(vm, "bOnlyTriggeredOnOwnerDeath", PropKind::Bool),
        decl(vm, "PercentOfHealthTrigger", PropKind::Float),
        decl(vm, "bDamageThreshold", PropKind::Bool),
        decl(vm, "bRepeatableEvent", PropKind::Bool),
        decl(vm, "DamageTriggers", PropKind::Array(Box::new(PropKind::Int))),
    ];
    let reaction_ty = vm.space.classes.define_struct("Test.DamageReactionData", None, props).unwrap();
    let reactions = PropKind::Array(Box::new(PropKind::Struct(reaction_ty)));
    let props = vec![
        decl(vm, "bScaleHealthWithAttribute", PropKind::Bool),
        decl(vm, "bUseIndependentHealth", PropKind::Bool),
        decl(vm, "bShowDamageNumbers", PropKind::Bool),
        decl(vm, "OwnerHealthPercent", PropKind::Float),
        decl(vm, "PercentOfMaxHealthLimit", PropKind::Float),
        decl(vm, "AllowedDamageTypes", objects.clone()),
        decl(vm, "DamageTriggeredReactions", reactions.clone()),
        decl(vm, "HealingTriggeredReactions", reactions),
        decl(vm, "RegionDeathBehaviors", objects.clone()),
        decl(vm, "BehaviorProviderDefinition", o.clone()),
    ];
    vm.space.classes.define("Test.TrackedRegion", Some(hit_region_base), props).unwrap();

    // Damage type with ShieldDamageModifier (constant 0.0 for the zero-factor stage-10 test).
    let props = vec![decl(vm, "ShieldDamageModifier", PropKind::Struct(init_data_ty))];
    vm.space.classes.define("Test.ZeroShieldDamageType", Some(damage_type_base), props).unwrap();

    // A WillowPawn subclass carrying all stage 10/13/15 properties, plus a WillowPlayerPawn subclass under WillowPawn
    // (the real game's hierarchy) for stage 15 + stage 13 together.
    let pawn_props = |vm: &mut Vm| {
        vec![
            decl(vm, "ShieldArmor", PropKind::Struct(pool_ref_ty)),
            decl(vm, "ShieldVar", PropKind::Int),
            decl(vm, "IntrinsicArmor", PropKind::Float),
            decl(vm, "PlayerAvertDeathChance", PropKind::Float),
            decl(vm, "MyHitRegionHelper", PropKind::Object { class: helper_class }),
            decl(vm, "HitRegionHealthScaleAttribute", PropKind::Float),
            decl(vm, "GeneratedEvents", objects.clone()),
            decl(vm, "bIsProtectionTimerActive", PropKind::Bool),
            decl(vm, "MinimumHealthMaintainedByProtectionTimer", PropKind::Float),
        ]
    };
    let props = pawn_props(vm);
    let capped_pawn_class = vm.space.classes.define("Test.CappedPawn", Some(willow_pawn), props).unwrap();
    let props = pawn_props(vm);
    let fixture_player = vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
    let iprot = vm.space.classes.define("WillowGame.IProtectionTimer", Some(fixture_player), vec![]).unwrap();
    vm.space.classes.define("Test.ProtectedPlayerPawn", Some(iprot), props).unwrap();
    // Also define a WillowPlayerPawn subclass that inherits WillowPawn (for stage 13 + 15 together on one victim):
    // `is_a` matches by class path, so we use `Test.PlayerUnderWillow` -> wait: `is_a` checks
    // `WillowGame.WillowPlayerPawn`, so put `BodyClass` on `Test.ProtectedPlayerPawn`? `WillowPlayerPawn` in the
    // fixture inherits `Engine.Pawn` (not `WillowPawn`), so for the stage-15 + tracker test we check stage-13 + stage-15
    // separately AND shield + stage-15 together on `Test.ProtectedPlayerPawn` (shield pool + timer refusal).
    let _ = (capped_pawn_class, actor);

    let adjust = vm.find_function("WillowGame.WillowDamagePipeline.AdjustDamage").unwrap();
    let get_health = vm.find_method(willow_pawn, "GetHealth", None).unwrap().unwrap();
    let set_health = vm.find_method(willow_pawn, "SetHealth", None).unwrap().unwrap();

    let call_adjust = |vm: &mut Vm, pipeline: ow_object::ids::ObjRef, victim: ow_object::ids::ObjRef, instigator: Option<ow_object::ids::ObjRef>, dmg: f32| {
        vm.call(
            adjust,
            Some(pipeline),
            vec![
                Value::Float(dmg),
                Value::Float(0.0),
                Value::Object(Some(victim)),
                Value::Object(instigator),
                Value::Float(0.0),
                Value::Class(None),
                Value::Float(0.0),
                Value::Float(0.0),
            ],
        )
    };

    // 1. Finding 3 (r1) & 4 (r2): missing/mistyped or static-array stage field on DamageEventSummary fails before any write.
    let mut bad_fields = Vec::new();
    for list in ["DamageTakenSkillEventsTriggered", "DamageDealtSkillEventsTriggered"] {
        let mut d = decl(vm, list, PropKind::Byte { enum_: None });
        d.array_dim = 8;
        bad_fields.push(d);
    }
    bad_fields.push(decl(vm, "ShieldReduction", PropKind::Float));
    bad_fields.push(decl(vm, "DamageDealtToShields", PropKind::Float));
    bad_fields.push(decl(vm, "HitRegionCapReduction", PropKind::Int)); // mistyped!
    bad_fields.push(decl(vm, "ProtectionTimerReduction", PropKind::Float));
    let bad_summary_ty = vm.space.classes.define_struct("Test.DamageEventSummary", None, bad_fields).unwrap();
    let props = vec![decl(vm, "DamageSummary", PropKind::Struct(bad_summary_ty))];
    vm.space.classes.define("Test.BadPipeline", Some(object), props).unwrap();
    let bad_pipe = alloc(vm, "Test.BadPipeline");
    let victim_plain = alloc(vm, "Test.CappedPawn");
    let before = vm.space.heap.committed_writes();
    let err = call_adjust(vm, bad_pipe, victim_plain, None, 10.0).unwrap_err();
    assert!(matches!(err, VmError::Script { ref message, .. } if message.contains("HitRegionCapReduction")), "{err:?}");
    assert_eq!(vm.space.heap.committed_writes(), before, "schema refusal writes nothing");

    // Static float array (`array_dim = 2`) for a stage field is also refused before any write.
    let mut arr_fields = Vec::new();
    for list in ["DamageTakenSkillEventsTriggered", "DamageDealtSkillEventsTriggered"] {
        let mut d = decl(vm, list, PropKind::Byte { enum_: None });
        d.array_dim = 8;
        arr_fields.push(d);
    }
    let mut arr_shield = decl(vm, "ShieldReduction", PropKind::Float);
    arr_shield.array_dim = 2;
    arr_fields.push(arr_shield);
    arr_fields.push(decl(vm, "DamageDealtToShields", PropKind::Float));
    arr_fields.push(decl(vm, "HitRegionCapReduction", PropKind::Float));
    arr_fields.push(decl(vm, "ProtectionTimerReduction", PropKind::Float));
    let arr_summary_ty = vm.space.classes.define_struct("Test.ArrayField.DamageEventSummary", None, arr_fields).unwrap();
    let props = vec![decl(vm, "DamageSummary", PropKind::Struct(arr_summary_ty))];
    vm.space.classes.define("Test.ArrayStagePipeline", Some(object), props).unwrap();
    let arr_pipe = alloc(vm, "Test.ArrayStagePipeline");
    let before = vm.space.heap.committed_writes();
    let err = call_adjust(vm, arr_pipe, victim_plain, None, 10.0).unwrap_err();
    assert!(matches!(err, VmError::Script { ref message, .. } if message.contains("ShieldReduction")), "{err:?}");
    assert_eq!(vm.space.heap.committed_writes(), before, "array stage field refusal writes nothing");

    // 2. Finding 9b (r1) & 6 (r2): drive a 60-point hit on a region capped at 0.5 of 100 max health through
    // `TakeDamage` (`hit_with_type` -> `TakeDamage` -> `Pipeline.AdjustDamage` -> `SetHealth`), verifying health drops
    // by 50 and `HitRegionCapReduction = 10.0`.
    let td_params = vec![
        decl(vm, "Damage", PropKind::Float),
        decl(vm, "InstigatedBy", PropKind::Object { class: actor }),
        decl(vm, "HitLocation", PropKind::Float),
        decl(vm, "Momentum", PropKind::Float),
        decl(vm, "DamageType", PropKind::Class { meta: object }),
        decl(vm, "HitInfo", PropKind::Float),
        decl(vm, "DamageCauser", PropKind::Object { class: actor }),
        decl(vm, "Pipeline", PropKind::Object { class: pipeline_class }),
    ];
    let td_decl = ow_vm::api::FunctionDecl::native(
        ow_core::ObjectPath::parse("Test.CappedPawn.TakeDamage").unwrap(),
        "CappedPawn.TakeDamage(float,object,float,float,class,float,object,object)",
    )
    .with_owner(capped_pawn_class)
    .with_params(td_params);
    let td_id = vm.declare_function(td_decl).unwrap();
    vm.declare_method(capped_pawn_class, "TakeDamage", None, td_id).unwrap();
    let last_summary: Rc<std::cell::RefCell<Option<Value>>> = Rc::new(std::cell::RefCell::new(None));
    let last_summary_sink = Rc::clone(&last_summary);
    vm.register_native_for(
        td_id,
        Rc::new(move |c| {
            let me = c.this.unwrap();
            let dmg = c.arg(0)?.clone();
            let inst = c.arg(1)?.clone();
            let dmg_type = c.arg(4)?.clone();
            let pipe = match c.arg(7)? {
                Value::Object(Some(p)) => *p,
                other => panic!("expected pipeline, got {other:?}"),
            };
            let summary = c
                .vm
                .call(
                    adjust,
                    Some(pipe),
                    vec![
                        dmg,
                        Value::Float(0.0),
                        Value::Object(Some(me)),
                        inst,
                        Value::Float(0.0),
                        dmg_type,
                        Value::Float(0.0),
                        Value::Float(0.0),
                    ],
                )?
                .ret;
            let final_dmg = match crate::hit::access::field(c.vm, &summary, "FinalDamage").unwrap() {
                Value::Float(f) => f,
                other => panic!("{other:?}"),
            };
            let hp = match c.vm.call(get_health, Some(me), Vec::new())?.ret {
                Value::Float(f) => f,
                other => panic!("{other:?}"),
            };
            c.vm.call(set_health, Some(me), vec![Value::Float(hp - final_dmg)])?;
            *last_summary_sink.borrow_mut() = Some(summary);
            Ok(Value::None)
        }),
    )
    .unwrap();

    let pipeline = vm.space.alloc(pipeline_class, "Pipe", None, Origin::Runtime).unwrap();
    let victim = alloc(vm, "Test.CappedPawn");
    set(vm, victim, "HealthVar", Value::Float(100.0));
    set(vm, victim, "HealthMaxVar", Value::Float(100.0));
    let helper = alloc(vm, "Test.HitRegionHelper");
    set(vm, victim, "MyHitRegionHelper", Value::Object(Some(helper)));
    let region = alloc(vm, "Test.TrackedRegion");
    set(vm, region, "bTrackDamage", Value::Bool(true));
    set(vm, region, "PercentOfMaxHealthLimit", Value::Float(0.5));
    let response_ty = match &vm
        .space
        .prop(hit_region_base, "DefaultImpactResponse")
        .and_then(|p| vm.space.classes.decl(p))
        .unwrap()
        .kind
    {
        PropKind::Struct(s) => *s,
        other => panic!("unexpected DefaultImpactResponse kind: {other:?}"),
    };
    let mut response = vm.space.classes.default_value(&PropKind::Struct(response_ty)).unwrap();
    crate::hit::access::set_field(vm, &mut response, "DamageModifierPercent", Value::Float(1.0));
    set(vm, region, "DefaultImpactResponse", response);
    let body_class = vm.find_class("WillowGame.BodyClassDefinition").unwrap();
    let body = vm.space.alloc(body_class, "Body", None, Origin::Runtime).unwrap();
    set(vm, body, "DefaultHitRegion", Value::Object(Some(region)));
    set(vm, victim, "BodyClass", Value::Object(Some(body)));

    let report = crate::hit::hit_with_type(vm, victim, None, 60.0, None, None).unwrap();
    assert_eq!(report.health_before, 100.0);
    assert_eq!(report.health_after, 50.0, "a 60-point hit capped at 50 removes 50 health through TakeDamage");
    assert_eq!(report.applied, 50.0);
    let summary = last_summary.borrow().clone().unwrap();
    assert_eq!(crate::hit::access::field(vm, &summary, "FinalDamage"), Some(Value::Float(50.0)));
    assert_eq!(crate::hit::access::field(vm, &summary, "HitRegionCapReduction"), Some(Value::Float(10.0)));
    let Value::Array(list) = get(vm, helper, "HitRegionDamageList") else { panic!() };
    assert_eq!(list.len(), 1);
    assert_eq!(crate::hit::access::field(vm, &list[0], "Damage"), Some(Value::Float(50.0)));
    assert_eq!(crate::hit::access::field(vm, &list[0], "RecentDamage"), Some(Value::Float(50.0)));
    assert_eq!(crate::hit::access::field(vm, &list[0], "bHasGored"), Some(Value::Bool(true)));

    // 3. Finding 6 & 9a: unpossessed WillowPlayerPawn + AIController instigator + shield pool.
    let player = alloc(vm, "Test.ProtectedPlayerPawn");
    // Unpossessed: Controller stays None.
    set(vm, player, "HealthVar", Value::Float(50.0));
    set(vm, player, "HealthMaxVar", Value::Float(200.0));
    set(vm, player, "bIsProtectionTimerActive", Value::Bool(true));
    set(vm, player, "MinimumHealthMaintainedByProtectionTimer", Value::Float(20.0));
    let ai = alloc(vm, "Engine.AIController");
    let plain_ctrl = alloc(vm, "Engine.Controller");
    // Review r1 of #837 (NATIVE_STAGE15_ARM_AND_TECH_DEATH.md section 2.1): stage 15 checks !bIsPlayer and
    // !(Pawn is Engine.Vehicle), so a controller with bIsPlayer == true bypasses stage 15.
    // GlobalAIDamageScale is 0.5 in Startup.upk, so 120 arriving becomes 60 and stays 60.
    set(vm, plain_ctrl, "bIsPlayer", Value::Bool(true));
    let sum_plain = call_adjust(vm, pipeline, player, Some(plain_ctrl), 120.0).unwrap().ret;
    assert_eq!(crate::hit::access::field(vm, &sum_plain, "FinalDamage"), Some(Value::Float(60.0)));
    assert_eq!(crate::hit::access::field(vm, &sum_plain, "ProtectionTimerReduction"), Some(Value::Float(0.0)));
    // AIController DOES trigger stage 15 even though player.Controller == None.
    // 120 arriving becomes 60 before stage 15, then clamped to 30 (floor 20 on health 50).
    let sum_ai = call_adjust(vm, pipeline, player, Some(ai), 120.0).unwrap().ret;
    assert_eq!(crate::hit::access::field(vm, &sum_ai, "FinalDamage"), Some(Value::Float(30.0)));
    assert_eq!(crate::hit::access::field(vm, &sum_ai, "ProtectionTimerReduction"), Some(Value::Float(30.0)));

    // Stage-15 refusal (TIMER_START) with a resident shield pool (zero-factor damage type so stage 10 plans and
    // proceeds to stage 15): the shield pool stays completely unchanged.
    let manager_class = vm.find_class("Engine.ResourcePoolManager").unwrap();
    let pool_class = vm.find_class("Engine.ResourcePool").unwrap();
    let manager = vm.space.alloc(manager_class, "Mgr", None, Origin::Runtime).unwrap();
    let shield_pool = vm.space.alloc(pool_class, "Shield", None, Origin::Runtime).unwrap();
    set(vm, shield_pool, "PoolGUID", Value::Byte(5));
    set(vm, shield_pool, "CurrentValue", Value::Float(100.0));
    set(vm, shield_pool, "MaxValue", Value::Float(100.0));
    set(vm, shield_pool, "PoolIdleDelayStartTime", Value::Float(1.25));
    set(vm, shield_pool, "bIsAuthoritative", Value::Bool(true));
    let slots_prop = vm.space.prop(manager_class, "ResourcePools").unwrap();
    vm.space.write(manager, PropAddr::element(slots_prop, 0), Value::Object(Some(shield_pool))).unwrap();
    let r = ow_world::pools::PoolRef::new(Some(manager), 0, 5, None);
    let r_val = ow_world::pools::ref_value(&vm.space, pool_ref_ty, r).unwrap();
    set(vm, player, "ShieldArmor", r_val);
    let dt = alloc(vm, "Test.ZeroShieldDamageType");
    let mut zero_init = vm.space.classes.default_value(&PropKind::Struct(init_data_ty)).unwrap();
    crate::hit::access::set_field(vm, &mut zero_init, "BaseValueConstant", Value::Float(0.0));
    crate::hit::access::set_field(vm, &mut zero_init, "BaseValueScaleConstant", Value::Float(1.0));
    set(vm, dt, "ShieldDamageModifier", zero_init);
    let mut one_init = vm.space.classes.default_value(&PropKind::Struct(init_data_ty)).unwrap();
    crate::hit::access::set_field(vm, &mut one_init, "BaseValueConstant", Value::Float(1.0));
    crate::hit::access::set_field(vm, &mut one_init, "BaseValueScaleConstant", Value::Float(1.0));
    set(vm, dt, "FleshDamageModifier", one_init);
    set(vm, pipeline, "DamageTypeDef", Value::Object(Some(dt)));
    // Stage 11 needs a damage surface when a damage type is set: a non-tracking flesh region on player.
    let flesh_region = vm.space.alloc(hit_region_base, "FleshRegion", None, Origin::Runtime).unwrap();
    set(vm, flesh_region, "DefaultDamageSurfaceType", Value::Byte(1));
    let mut resp = vm.space.classes.default_value(&PropKind::Struct(response_ty)).unwrap();
    crate::hit::access::set_field(vm, &mut resp, "DamageModifierPercent", Value::Float(1.0));
    set(vm, flesh_region, "DefaultImpactResponse", resp);
    let player_body = vm.space.alloc(body_class, "PlayerBody", None, Origin::Runtime).unwrap();
    set(vm, player_body, "DefaultHitRegion", Value::Object(Some(flesh_region)));
    // Declare BodyClass on ProtectedPlayerPawn? It's already on WillowPawn; for fixture's WillowPlayerPawn (under
    // Engine.Pawn), pass no BodyClass in part 3 and test without DamageTypeDef, OR use vm2 (part 4) where
    // WillowPlayerPawn inherits WillowPawn and has both BodyClass (tracked flesh region) and ShieldArmor!
    let _ = player_body;
    set(vm, pipeline, "DamageTypeDef", Value::Object(None));
    // With DamageTypeDef = None, shield absorbs 10.0 (20.0 * 0.5 AI scale, factor 1.0, carry 0.0, RecentDamage skipped)
    // and commits severity 0.1; a depleting hit (250.0 -> 125.0 >= 90.0) now runs OnShieldDepleted (#840), draining the
    // pool to 0.0 and carrying 35.0 to health (below stage 15's threshold -> FinalDamage 35.0).
    set(vm, player, "HealthVar", Value::Float(40.0));
    set(vm, player, "bIsProtectionTimerActive", Value::Bool(false));
    let sum_sh = call_adjust(vm, pipeline, player, Some(ai), 20.0).unwrap().ret;
    assert_eq!(crate::hit::access::field(vm, &sum_sh, "DamageDealtToShields"), Some(Value::Float(10.0)));
    assert_eq!(crate::hit::access::field(vm, &sum_sh, "DamageSeverityPercent"), Some(Value::Float(0.1)));
    assert_eq!(crate::hit::access::field(vm, &sum_sh, "FinalDamage"), Some(Value::Float(0.0)));
    assert_eq!(get(vm, shield_pool, "CurrentValue"), Value::Float(90.0));
    set(vm, shield_pool, "PoolIdleDelayStartTime", Value::Float(1.25));
    let sum_dep = call_adjust(vm, pipeline, player, Some(ai), 250.0).unwrap().ret;
    assert_eq!(crate::hit::access::field(vm, &sum_dep, "DamageDealtToShields"), Some(Value::Float(90.0)));
    assert_eq!(crate::hit::access::field(vm, &sum_dep, "DamageSeverityPercent"), Some(Value::Float(0.9)));
    assert_eq!(crate::hit::access::field(vm, &sum_dep, "FinalDamage"), Some(Value::Float(35.0)));
    assert_eq!(get(vm, shield_pool, "CurrentValue"), Value::Float(0.0), "depleting hit drains shield pool to 0");

    // 4. Stage-15 refusal (TIMER_START) with BOTH a tracked hit region AND a shield pool on a WillowPlayerPawn
    // inheriting WillowPawn: neither the shield pool nor `HitRegionDamageList` mutates.
    // Re-registering `WillowGame.WillowPlayerPawn` under `WillowPawn` in a fresh VM matches the real hierarchy.
    let mut vm2 = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    vm2.add_service(crate::hit::CombatState::default()).unwrap();
    let obj2 = vm2.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o2 = PropKind::Object { class: obj2 };
    let objs2 = PropKind::Array(Box::new(o2.clone()));
    let flts2 = PropKind::Array(Box::new(PropKind::Float));
    let byte2 = PropKind::Byte { enum_: None };
    let p = vec![decl(&mut vm2, "GeneratedEvents", objs2.clone())];
    let act2 = vm2.space.classes.define("Engine.Actor", Some(obj2), p).unwrap();
    let ctrl2_props = vec![decl(&mut vm2, "bIsPlayer", PropKind::Bool), decl(&mut vm2, "Pawn", o2.clone())];
    let ctrl2 = vm2.space.classes.define("Engine.Controller", Some(act2), ctrl2_props).unwrap();
    let ai2_cls = vm2.space.classes.define("Engine.AIController", Some(ctrl2), vec![]).unwrap();
    let ref_props = vec![
        decl(&mut vm2, "PoolManager", o2.clone()),
        decl(&mut vm2, "PoolIndexInManager", byte2.clone()),
        decl(&mut vm2, "PoolGUID", byte2.clone()),
        decl(&mut vm2, "Data", o2.clone()),
    ];
    let ref2_ty = vm2.space.classes.define_struct("Engine.Actor.ResourcePoolReference", None, ref_props).unwrap();
    let mut slots2 = decl(&mut vm2, "ResourcePools", o2.clone());
    slots2.array_dim = 16;
    let mgr2_cls = vm2.space.classes.define("Engine.ResourcePoolManager", Some(obj2), vec![slots2]).unwrap();
    let mut pool_props = vec![decl(&mut vm2, "PoolGUID", byte2.clone()), decl(&mut vm2, "bIsAuthoritative", PropKind::Bool)];
    for f in ["CurrentValue", "MaxValue", "MinValue", "PoolIdleDelayStartTime", "RateRemainder"] {
        pool_props.push(decl(&mut vm2, f, PropKind::Float));
    }
    pool_props.push(decl(&mut vm2, "Definition", o2.clone()));
    let pool2_cls = vm2.space.classes.define("Engine.ResourcePool", Some(obj2), pool_props).unwrap();
    let rec2_props = vec![
        decl(&mut vm2, "BodyHitRegion", o2.clone()),
        decl(&mut vm2, "Damage", PropKind::Float),
        decl(&mut vm2, "RecentDamage", PropKind::Float),
        decl(&mut vm2, "bHasGored", PropKind::Bool),
        decl(&mut vm2, "LastPctHealthForRunDamageTriggeredBehaviors", flts2.clone()),
        decl(&mut vm2, "LastPctHealthForRunHealingTriggeredBehaviors", flts2),
    ];
    let rec2_ty = vm2.space.classes.define_struct("WillowGame.HitRegionHelper.HitRegionDamage", None, rec2_props).unwrap();
    let p = vec![decl(&mut vm2, "HitRegionDamageList", PropKind::Array(Box::new(PropKind::Struct(rec2_ty))))];
    let helper2_cls = vm2.space.classes.define("WillowGame.HitRegionHelper", Some(obj2), p).unwrap();
    let react2_props = vec![
        decl(&mut vm2, "bOnlyTriggeredOnOwnerDeath", PropKind::Bool),
        decl(&mut vm2, "PercentOfHealthTrigger", PropKind::Float),
        decl(&mut vm2, "bDamageThreshold", PropKind::Bool),
        decl(&mut vm2, "bRepeatableEvent", PropKind::Bool),
        decl(&mut vm2, "DamageTriggers", PropKind::Array(Box::new(PropKind::Int))),
    ];
    let react2_ty = vm2.space.classes.define_struct("WillowGame.DamageReactionData", None, react2_props).unwrap();
    let reacts2 = PropKind::Array(Box::new(PropKind::Struct(react2_ty)));
    let reg2_props = vec![
        decl(&mut vm2, "bTrackDamage", PropKind::Bool),
        decl(&mut vm2, "DefaultDamageSurfaceType", byte2.clone()),
        decl(&mut vm2, "bScaleHealthWithAttribute", PropKind::Bool),
        decl(&mut vm2, "bUseIndependentHealth", PropKind::Bool),
        decl(&mut vm2, "bShowDamageNumbers", PropKind::Bool),
        decl(&mut vm2, "OwnerHealthPercent", PropKind::Float),
        decl(&mut vm2, "PercentOfMaxHealthLimit", PropKind::Float),
        decl(&mut vm2, "AllowedDamageTypes", objs2.clone()),
        decl(&mut vm2, "DamageTriggeredReactions", reacts2.clone()),
        decl(&mut vm2, "HealingTriggeredReactions", reacts2),
        decl(&mut vm2, "RegionDeathBehaviors", objs2),
        decl(&mut vm2, "BehaviorProviderDefinition", o2.clone()),
    ];
    let reg2_cls = vm2.space.classes.define("WillowGame.BodyHitRegionDefinition", Some(obj2), reg2_props).unwrap();
    let p = vec![decl(&mut vm2, "DefaultHitRegion", o2.clone())];
    let body2_cls = vm2.space.classes.define("WillowGame.BodyClassDefinition", Some(obj2), p).unwrap();
    let p = vec![
        decl(&mut vm2, "Controller", o2.clone()),
        decl(&mut vm2, "HealthVar", PropKind::Float),
        decl(&mut vm2, "HealthMaxVar", PropKind::Float),
    ];
    let pawn2 = vm2.space.classes.define("Engine.Pawn", Some(act2), p).unwrap();
    let p = vec![
        decl(&mut vm2, "BodyClass", o2.clone()),
        decl(&mut vm2, "ShieldArmor", PropKind::Struct(ref2_ty)),
        decl(&mut vm2, "ShieldVar", PropKind::Int),
        decl(&mut vm2, "IntrinsicArmor", PropKind::Float),
        decl(&mut vm2, "PlayerAvertDeathChance", PropKind::Float),
        decl(&mut vm2, "MyHitRegionHelper", o2.clone()),
        decl(&mut vm2, "HitRegionHealthScaleAttribute", PropKind::Float),
    ];
    let wpawn2 = vm2.space.classes.define("WillowGame.WillowPawn", Some(pawn2), p).unwrap();
    let iprot2 = vm2.space.classes.define("WillowGame.IProtectionTimer", Some(wpawn2), vec![]).unwrap();
    let p = vec![
        decl(&mut vm2, "bIsProtectionTimerActive", PropKind::Bool),
        decl(&mut vm2, "MinimumHealthMaintainedByProtectionTimer", PropKind::Float),
    ];
    let wplayer2 = vm2.space.classes.define("WillowGame.WillowPlayerPawn", Some(iprot2), p).unwrap();
    let mut gdef2_props = Vec::new();
    for f in ["ProtectionTimerThreshold", "ProtectionTimerMaintainedMaxHealthPct", "ProtectionTimerDurationInSeconds"] {
        gdef2_props.push(decl(&mut vm2, f, PropKind::Float));
    }
    let init2_props = vec![
        decl(&mut vm2, "BaseValueConstant", PropKind::Float),
        decl(&mut vm2, "BaseValueAttribute", o2.clone()),
        decl(&mut vm2, "InitializationDefinition", o2.clone()),
        decl(&mut vm2, "BaseValueScaleConstant", PropKind::Float),
    ];
    let init2_ty = vm2.space.classes.define_struct("GearboxFramework.AttributeInitializationData", None, init2_props).unwrap();
    gdef2_props.push(decl(&mut vm2, "GlobalAIDamageScale", PropKind::Struct(init2_ty)));
    let gdef2_cls = vm2.space.classes.define("WillowGame.GlobalsDefinition", Some(obj2), gdef2_props).unwrap();
    let p = vec![decl(&mut vm2, "TheGlobalsDefinition", o2.clone())];
    let ghold2_cls = vm2.space.classes.define("WillowGame.WillowGlobals", Some(obj2), p).unwrap();
    let p = vec![
        decl(&mut vm2, "FleshDamageModifier", PropKind::Struct(init2_ty)),
        decl(&mut vm2, "CharacterDamageTypeModifierAttribute", o2.clone()),
    ];
    let dt2_base = vm2.space.classes.define("Engine.DamageTypeDefinition", Some(obj2), p).unwrap();
    let p = vec![
        decl(&mut vm2, "ShieldDamageModifier", PropKind::Struct(init2_ty)),
        decl(&mut vm2, "DamageType", byte2.clone()),
    ];
    let dt2_cls = vm2.space.classes.define("WillowGame.WillowDamageTypeDefinition", Some(dt2_base), p).unwrap();
    let mut sum2_props = Vec::new();
    for list in ["DamageTakenSkillEventsTriggered", "DamageDealtSkillEventsTriggered"] {
        let mut d = decl(&mut vm2, list, byte2.clone());
        d.array_dim = 8;
        sum2_props.push(d);
    }
    for f in [
        "InitialDamage",
        "PreviousHealth",
        "ShieldReduction",
        "DamageDealtToShields",
        "HitRegionCapReduction",
        "ProtectionTimerReduction",
        "FinalDamage",
    ] {
        sum2_props.push(decl(&mut vm2, f, PropKind::Float));
    }
    let sum2_ty = vm2.space.classes.define_struct("WillowGame.DamageEventSummary", None, sum2_props).unwrap();
    let p = vec![
        decl(&mut vm2, "DamageTypeDef", o2.clone()),
        decl(&mut vm2, "ImpactDefinition", o2.clone()),
        decl(&mut vm2, "DamageSummary", PropKind::Struct(sum2_ty)),
        decl(&mut vm2, "ResistDamageReductionThreshold", PropKind::Float),
    ];
    let pipe2_cls = vm2.space.classes.define("WillowGame.WillowDamagePipeline", Some(obj2), p).unwrap();

    // Register GetHealth, GetMaxHealth, and AdjustDamage on vm2.
    let gh2_decl = ow_vm::api::FunctionDecl::native(
        ow_core::ObjectPath::parse("Engine.Pawn.GetHealth").unwrap(),
        "Pawn.GetHealth()",
    )
    .with_owner(pawn2)
    .with_result(decl(&mut vm2, "ReturnValue", PropKind::Float));
    let gh2 = vm2.declare_function(gh2_decl).unwrap();
    vm2.declare_method(pawn2, "GetHealth", None, gh2).unwrap();
    vm2.register_native_for(
        gh2,
        Rc::new(|c| {
            let me = c.this.unwrap();
            let class = c.vm.space.heap.get(me)?.class;
            let p = c.vm.space.prop(class, "HealthVar").unwrap();
            Ok(c.vm.space.read(me, PropAddr::scalar(p))?.clone())
        }),
    )
    .unwrap();
    let gmh2_decl = ow_vm::api::FunctionDecl::native(
        ow_core::ObjectPath::parse("Engine.Pawn.GetMaxHealth").unwrap(),
        "Pawn.GetMaxHealth()",
    )
    .with_owner(pawn2)
    .with_result(decl(&mut vm2, "ReturnValue", PropKind::Float));
    let gmh2 = vm2.declare_function(gmh2_decl).unwrap();
    vm2.declare_method(pawn2, "GetMaxHealth", None, gmh2).unwrap();
    vm2.register_native_for(
        gmh2,
        Rc::new(|c| {
            let me = c.this.unwrap();
            let class = c.vm.space.heap.get(me)?.class;
            let p = c.vm.space.prop(class, "HealthMaxVar").unwrap();
            Ok(c.vm.space.read(me, PropAddr::scalar(p))?.clone())
        }),
    )
    .unwrap();
    let adj2_params = vec![
        decl(&mut vm2, "IncomingDamage", PropKind::Float),
        decl(&mut vm2, "DamageSeverityPercent", PropKind::Float),
        decl(&mut vm2, "DamagedActor", PropKind::Object { class: obj2 }),
        decl(&mut vm2, "DamageInstigator", PropKind::Object { class: obj2 }),
        decl(&mut vm2, "HitLocation", PropKind::Float),
        decl(&mut vm2, "DamageSource", PropKind::Class { meta: obj2 }),
        decl(&mut vm2, "HitMomentum", PropKind::Float),
        decl(&mut vm2, "HitInfo", PropKind::Float),
    ];
    let adj2_decl = ow_vm::api::FunctionDecl::native(
        ow_core::ObjectPath::parse("WillowGame.WillowDamagePipeline.AdjustDamage").unwrap(),
        "WillowDamagePipeline.AdjustDamage(float,float,object,object,float,class,float,float)",
    )
    .with_owner(pipe2_cls)
    .with_params(adj2_params)
    .with_result(decl(&mut vm2, "ReturnValue", PropKind::Struct(sum2_ty)));
    let adj2 = vm2.declare_function(adj2_decl).unwrap();
    vm2.register_native_for(adj2, Rc::new(crate::damage::adjust_damage)).unwrap();

    let gdef2 = vm2.space.alloc(gdef2_cls, "GDef", None, Origin::Runtime).unwrap();
    set(&mut vm2, gdef2, "ProtectionTimerThreshold", Value::Float(0.5));
    set(&mut vm2, gdef2, "ProtectionTimerMaintainedMaxHealthPct", Value::Float(0.2));
    // Non-positive duration keeps stage 15's start preflight refusing (`NON_POSITIVE_DURATION`) so this test still
    // checks atomicity of stages 10 + 13 against a stage-15 refusal.
    set(&mut vm2, gdef2, "ProtectionTimerDurationInSeconds", Value::Float(0.0));
    let one_init2 = Value::structure(init2_ty, vec![Value::Float(1.0), Value::Object(None), Value::Object(None), Value::Float(1.0)]);
    set(&mut vm2, gdef2, "GlobalAIDamageScale", one_init2);
    let ghold2 = vm2.space.alloc(ghold2_cls, "GHold", None, Origin::Runtime).unwrap();
    set(&mut vm2, ghold2, "TheGlobalsDefinition", Value::Object(Some(gdef2)));
    ow_world::query::install(&mut vm2).unwrap().borrow_mut().set_globals(ghold2);
    let _ = crate::hit::with_state(&vm2, |s| s.globals = Some(gdef2));

    let p2 = vm2.space.alloc(wplayer2, "Player", None, Origin::Runtime).unwrap();
    // Pre-hit health 60 >= cutoff 50 (0.5 * 100) and post-hit 60 - 30 = 30 < 50 so stage 15 attempts to arm.
    set(&mut vm2, p2, "HealthVar", Value::Float(60.0));
    set(&mut vm2, p2, "HealthMaxVar", Value::Float(100.0));
    let helper2 = vm2.space.alloc(helper2_cls, "Helper", None, Origin::Runtime).unwrap();
    set(&mut vm2, p2, "MyHitRegionHelper", Value::Object(Some(helper2)));
    let reg2 = vm2.space.alloc(reg2_cls, "Region", None, Origin::Runtime).unwrap();
    set(&mut vm2, reg2, "bTrackDamage", Value::Bool(true));
    set(&mut vm2, reg2, "DefaultDamageSurfaceType", Value::Byte(1));
    set(&mut vm2, reg2, "PercentOfMaxHealthLimit", Value::Float(0.5));
    let body2 = vm2.space.alloc(body2_cls, "Body", None, Origin::Runtime).unwrap();
    set(&mut vm2, body2, "DefaultHitRegion", Value::Object(Some(reg2)));
    set(&mut vm2, p2, "BodyClass", Value::Object(Some(body2)));
    let mgr2 = vm2.space.alloc(mgr2_cls, "Mgr", None, Origin::Runtime).unwrap();
    let pool2 = vm2.space.alloc(pool2_cls, "Shield", None, Origin::Runtime).unwrap();
    set(&mut vm2, pool2, "PoolGUID", Value::Byte(2));
    // Review r2 of #837 (finding 4): keep a non-empty shield pool (80.0) so stage 10 builds a real ShieldPlan
    // (zero-factor -> carry 0.0, leaving pool2 at 80.0) alongside stage 13's tracker plan while stage 15 refuses
    // (missing GlobalsDefinition) without mutating either pool2 or HitRegionDamageList.
    set(&mut vm2, pool2, "CurrentValue", Value::Float(80.0));
    set(&mut vm2, pool2, "MaxValue", Value::Float(80.0));
    set(&mut vm2, pool2, "PoolIdleDelayStartTime", Value::Float(3.5));
    set(&mut vm2, pool2, "bIsAuthoritative", Value::Bool(true));
    let slots2_p = vm2.space.prop(mgr2_cls, "ResourcePools").unwrap();
    vm2.space.write(mgr2, PropAddr::element(slots2_p, 0), Value::Object(Some(pool2))).unwrap();
    let r2 = ow_world::pools::ref_value(&vm2.space, ref2_ty, ow_world::pools::PoolRef::new(Some(mgr2), 0, 2, None)).unwrap();
    set(&mut vm2, p2, "ShieldArmor", r2);
    let dt2 = vm2.space.alloc(dt2_cls, "DT", None, Origin::Runtime).unwrap();
    let one_init2_dt = Value::structure(init2_ty, vec![Value::Float(1.0), Value::Object(None), Value::Object(None), Value::Float(1.0)]);
    set(&mut vm2, dt2, "FleshDamageModifier", one_init2_dt);
    let zero_init2 = Value::structure(init2_ty, vec![Value::Float(0.0), Value::Object(None), Value::Object(None), Value::Float(1.0)]);
    set(&mut vm2, dt2, "ShieldDamageModifier", zero_init2);
    let pipe2 = vm2.space.alloc(pipe2_cls, "Pipe", None, Origin::Runtime).unwrap();
    set(&mut vm2, pipe2, "DamageTypeDef", Value::Object(Some(dt2)));
    let ai2 = vm2.space.alloc(ai2_cls, "AI", None, Origin::Runtime).unwrap();

    set(&mut vm2, ghold2, "TheGlobalsDefinition", Value::Object(None));
    let err_cold = vm2
        .call(
            adj2,
            Some(pipe2),
            vec![
                Value::Float(30.0),
                Value::Float(0.0),
                Value::Object(Some(p2)),
                Value::Object(Some(ai2)),
                Value::Float(0.0),
                Value::Class(None),
                Value::Float(0.0),
                Value::Float(0.0),
            ],
        )
        .unwrap_err();
    assert!(
        matches!(
            &err_cold,
            VmError::NotYet(n)
                if n.missing == ow_core::Missing::NotRead
                    && n.what.contains(crate::links34_tail::DEFINITION_COLD)
        ),
        "{err_cold:?}"
    );
    assert_eq!(get(&vm2, pool2, "CurrentValue"), Value::Float(80.0), "shield pool unchanged on stage-15 refusal");
    assert_eq!(get(&vm2, pool2, "PoolIdleDelayStartTime"), Value::Float(3.5), "shield pool idle time unchanged");
    let Value::Array(list2) = get(&vm2, helper2, "HitRegionDamageList") else { panic!() };
    assert!(list2.is_empty(), "hit-region tracker unchanged on stage-15 refusal: {list2:?}");

    // Also verify stage-15 arming refusal (`VmError::Script` when `bStatic` is undeclared on the toy pawn) with
    // damage reaching stage 13 + 15 leaves the hit-region tracker unchanged, then restore the non-empty shield pool
    // (80.0) for the remaining checks.
    set(&mut vm2, ghold2, "TheGlobalsDefinition", Value::Object(Some(gdef2)));
    set(&mut vm2, pool2, "CurrentValue", Value::Float(0.0));
    let err2 = vm2
        .call(
            adj2,
            Some(pipe2),
            vec![
                Value::Float(30.0),
                Value::Float(0.0),
                Value::Object(Some(p2)),
                Value::Object(Some(ai2)),
                Value::Float(0.0),
                Value::Class(None),
                Value::Float(0.0),
                Value::Float(0.0),
            ],
        )
        .unwrap_err();
    assert!(matches!(&err2, VmError::Script { .. }), "{err2:?}");
    let Value::Array(list2) = get(&vm2, helper2, "HitRegionDamageList") else { panic!() };
    assert!(list2.is_empty(), "hit-region tracker unchanged on stage-15 preflight refusal: {list2:?}");
    set(&mut vm2, pool2, "CurrentValue", Value::Float(80.0));

    // Review r2 of #822, item 2 + review r1 of #837, item 2: a mistyped `FinalDamage` (`Int` instead of `Float`)
    // now fails `check_stage_fields` (`VmError::Script`) BEFORE `reset_summary` or `commit_cap` writes anything.
    let mut bad_fd_props = Vec::new();
    for list in ["DamageTakenSkillEventsTriggered", "DamageDealtSkillEventsTriggered"] {
        let mut d = decl(&mut vm2, list, byte2.clone());
        d.array_dim = 8;
        bad_fd_props.push(d);
    }
    for f in ["ShieldReduction", "DamageDealtToShields", "HitRegionCapReduction", "ProtectionTimerReduction"] {
        bad_fd_props.push(decl(&mut vm2, f, PropKind::Float));
    }
    bad_fd_props.push(decl(&mut vm2, "FinalDamage", PropKind::Int));
    let bad_fd_ty = vm2.space.classes.define_struct("WillowGame.BadFinal.DamageEventSummary", None, bad_fd_props).unwrap();
    let p = vec![
        decl(&mut vm2, "DamageTypeDef", o2.clone()),
        decl(&mut vm2, "ImpactDefinition", o2),
        decl(&mut vm2, "DamageSummary", PropKind::Struct(bad_fd_ty)),
        decl(&mut vm2, "ResistDamageReductionThreshold", PropKind::Float),
    ];
    let bad_fd_pipe_cls = vm2.space.classes.define("WillowGame.BadFinalPipeline", Some(obj2), p).unwrap();
    let bad_fd_pipe = vm2.space.alloc(bad_fd_pipe_cls, "BadFdPipe", None, Origin::Runtime).unwrap();
    set(&mut vm2, bad_fd_pipe, "DamageTypeDef", Value::Object(Some(dt2)));
    set(&mut vm2, p2, "bIsProtectionTimerActive", Value::Bool(true));
    let err_fd = vm2
        .call(
            adj2,
            Some(bad_fd_pipe),
            vec![
                Value::Float(30.0),
                Value::Float(0.0),
                Value::Object(Some(p2)),
                Value::Object(Some(ai2)),
                Value::Float(0.0),
                Value::Class(None),
                Value::Float(0.0),
                Value::Float(0.0),
            ],
        )
        .unwrap_err();
    assert!(matches!(err_fd, VmError::Script { ref message, .. } if message.contains("FinalDamage")), "{err_fd:?}");
    let Value::Array(list2) = get(&vm2, helper2, "HitRegionDamageList") else { panic!() };
    assert!(list2.is_empty(), "tracker unchanged when DamageSummary FinalDamage check_stage_fields fails");

    // Review r2 of #822, item 6: with ONLY `bIsProtectionTimerActive = true` on the valid pipeline, the exact same
    // supported shield/cap plan succeeds and commits `HitRegionDamageList` (while the zero-factor shield leaves
    // `pool2` untouched).
    vm2.call(
        adj2,
        Some(pipe2),
        vec![
            Value::Float(30.0),
            Value::Float(0.0),
            Value::Object(Some(p2)),
            Value::Object(Some(ai2)),
            Value::Float(0.0),
            Value::Class(None),
            Value::Float(0.0),
            Value::Float(0.0),
        ],
    )
    .unwrap();
    let Value::Array(list2) = get(&vm2, helper2, "HitRegionDamageList") else { panic!() };
    assert_eq!(list2.len(), 1, "the cap plan commits once stage 15 succeeds");
    assert_eq!(get(&vm2, pool2, "CurrentValue"), Value::Float(80.0));
    assert_eq!(get(&vm2, pool2, "PoolIdleDelayStartTime"), Value::Float(3.5));
}

/// The game's `EffectiveNumPlayers` after `steps` on a fresh run (review r1 of PR #348, decision 2026-11-16-49).
fn effective_players(mode: ParityMode, steps: &[&str]) -> Value {
    let (mut run, _dir) = fresh(mode);
    for step in steps {
        run.apply(step);
    }
    assert!(!run.failed(), "{:?}", run.errors());
    let vm = &mut run.world().vm;
    let world = with_state(vm, |s| s.world).unwrap().unwrap();
    let game = object(vm, world, "Game").unwrap().unwrap();
    get(vm, game, "EffectiveNumPlayers").unwrap().unwrap()
}

/// Scenario setup for one local player: the run's first `player:` step sets the game's count from its default 0 to 1
/// (the C++'s fixed `NumberOfPlayers` of 1); a second player leaves it, a later `players:<n>` wins, and a run with no
/// player keeps the default. Both parity modes.
#[test]
fn the_first_player_makes_the_games_player_count_one() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        assert_eq!(effective_players(mode, &[]), Value::Int(0), "{mode:?}");
        assert_eq!(
            effective_players(mode, &["player:4"]),
            Value::Int(1),
            "{mode:?}"
        );
        assert_eq!(
            effective_players(mode, &["player:4", "player:7"]),
            Value::Int(1),
            "{mode:?}"
        );
        assert_eq!(
            effective_players(mode, &["player:4", "players:3"]),
            Value::Int(3),
            "{mode:?}"
        );
        // A count set before the first player is kept.
        assert_eq!(
            effective_players(mode, &["players:2", "player:4"]),
            Value::Int(2),
            "{mode:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The mission bridge's player (lane W6-COMBAT-RUN2, decision 2026-11-16-54), through a fake bridge over the toy
// classes: a controller, its replication info listed in the game's PRIArray, a player pawn; ExpEarn adds to the
// fake's pool, as the real bridge's native does.
// ---------------------------------------------------------------------------------------------------------------

/// A [`PlayerBridge`] over invented objects.
struct FakeBridge {
    controller: ObjRef,
    pawn: ObjRef,
    class: Option<ObjRef>,
    level: std::cell::Cell<i32>,
    pool: Rc<std::cell::Cell<f32>>,
    set: std::cell::RefCell<Vec<(i32, i64)>>,
    /// What the class select answers (None: it succeeds), and how often it ran.
    select_stop: std::cell::RefCell<Option<VmError>>,
    selects: std::cell::Cell<u32>,
}

impl PlayerBridge for FakeBridge {
    fn player_controller(&self) -> ObjRef {
        self.controller
    }
    fn player_pawn(&self, _vm: &mut Vm) -> Result<ObjRef, VmError> {
        Ok(self.pawn)
    }
    fn set_player_experience(&self, vm: &mut Vm, level: i32, experience: i64) -> Result<(), VmError> {
        let info = object(vm, self.controller, "PlayerReplicationInfo")?.unwrap();
        set(vm, info, "ExpLevel", Value::Int(level))?;
        self.level.set(level);
        // As the bridge: the C++ float(int64_t).
        self.pool.set(experience as f32);
        self.set.borrow_mut().push((level, experience));
        Ok(())
    }
    fn update_experience_pool(&self, _vm: &mut Vm) -> Result<(), VmError> {
        Ok(())
    }
    fn take_gains(&self) -> Vec<BridgeGain> {
        vec![BridgeGain::new("experience", 7, 0.0, 0.0)]
    }
    fn player_level(&self, _vm: &Vm) -> Result<i32, VmError> {
        Ok(self.level.get())
    }
    fn experience_pool(&self) -> f32 {
        self.pool.get()
    }
    fn errors(&self) -> Vec<String> {
        Vec::new()
    }
    fn player_class(&self, _vm: &mut Vm) -> Result<Option<ObjRef>, VmError> {
        Ok(self.class)
    }
    fn select_player_class(&self, _vm: &mut Vm) -> Result<(), VmError> {
        self.selects.set(self.selects.get() + 1);
        match self.select_stop.borrow().clone() {
            Some(stop) => Err(stop),
            None => Ok(()),
        }
    }
}

/// A bridged run over the fixture in `mode`. With `class`, the player's class names the toy `Pool_Health` definition
/// as its health pool (it has no `BaseMaxValue`: the C++ seed's error path).
fn bridged(mode: ParityMode, class: bool) -> (Run, Rc<FakeBridge>, Dir) {
    bridged_with(mode, class, "WillowGame.WillowPlayerPawn")
}

/// [`bridged`] with the player's pawn of class `pawn_class` (the `ToyInjured` package is in the set).
fn bridged_with(mode: ParityMode, class: bool, pawn_class: &str) -> (Run, Rc<FakeBridge>, Dir) {
    let (mut w, dir) = world_with(mode, vec![("ToyInjured.upk", fixture::toy_injured())]);
    let vm = &mut w.vm;
    let roles = ow_behavior::provider::enum_names(vm, "Engine", "Actor.ENetRole").unwrap();
    let authority = u8::try_from(roles.iter().position(|r| r == "ROLE_Authority").unwrap()).unwrap();
    let info = make(vm, "Engine.WorldInfo");
    set(vm, info, "Role", Value::Byte(authority)).unwrap();
    let gri = make(vm, "WillowGame.WillowGameReplicationInfo");
    set(vm, info, "GRI", Value::Object(Some(gri))).unwrap();
    let controller = make(vm, "WillowGame.WillowPlayerController");
    let pri = make(vm, "WillowGame.WillowPlayerReplicationInfo");
    set(vm, controller, "PlayerReplicationInfo", Value::Object(Some(pri))).unwrap();
    set(vm, controller, "Role", Value::Byte(authority)).unwrap();
    set(vm, pri, "Owner", Value::Object(Some(controller))).unwrap();
    set(vm, gri, "PRIArray", Value::array(vec![Value::Object(Some(pri))])).unwrap();
    let pawn = make(vm, pawn_class);
    set(vm, pawn, "Controller", Value::Object(Some(controller))).unwrap();
    // The server's pawn, as the game's is when its class defaults are applied (the Off route's pool natives need it).
    set(vm, pawn, "Role", Value::Byte(authority)).unwrap();
    let pool = Rc::new(std::cell::Cell::new(0.0f32));
    let earned = Rc::clone(&pool);
    vm.override_script(
        "WillowGame.WillowPlayerController.ExpEarn",
        Rc::new(move |c: &mut ow_vm::api::NativeCall<'_>| {
            let amount = crate::hit::access::integer(c.arg(0)?);
            earned.set(earned.get() + amount as f32);
            Ok(Value::None)
        }),
    )
    .unwrap();
    let class = if class {
        let definition = def(vm, "ToyPawns.Pool_Health");
        let c = make(vm, "WillowGame.AIClassDefinition");
        set(vm, c, "HealthPoolDefinition", Value::Object(Some(definition))).unwrap();
        Some(c)
    } else {
        None
    };
    w.actors().borrow_mut().place_world_info(info).unwrap();
    let fake = Rc::new(FakeBridge {
        controller,
        pawn,
        class,
        level: std::cell::Cell::new(0),
        pool,
        set: std::cell::RefCell::new(Vec::new()),
        select_stop: std::cell::RefCell::new(None),
        selects: std::cell::Cell::new(0),
    });
    let bridge: Rc<dyn PlayerBridge> = fake.clone();
    (Run::with_bridge(w, Some(bridge)).unwrap(), fake, dir)
}

/// The report without its timing fields (`milliseconds`, `elapsed_ms`).
fn untimed(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("\"milliseconds\":").or_else(|| rest.find("\"elapsed_ms\":")) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let end = tail.find([',', '}']).unwrap_or(tail.len());
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

#[test]
fn the_bridge_steps_without_the_bridge_answer_the_cxx_texts() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (text, failed) = run_steps(mode, &["tick:1", "cash:1", "mayahealth:1", "bleed:1"]);
        assert!(failed);
        for e in [
            "tick:1: combat-run: tick needs the mission bridge",
            "cash:1: combat-run: cash needs the mission bridge (the step maya:<level>)",
            "mayahealth:1: combat-run: mayahealth needs the mission bridge (the step maya:<level>)",
            "bleed:1: combat-run: bleed needs the mission bridge (the step maya:<level>)",
        ] {
            assert!(errors_of(&text).contains(e), "{mode:?}: {e}: {text}");
        }
        let (mut run, _dir) = fresh(mode);
        run.apply("maya:8");
        assert_eq!(
            run.errors(),
            ["maya:8: combat-run: maya needs the mission bridge (it is built when a maya step is among the steps)"]
        );
    }
}

#[test]
fn maya_builds_the_cxx_stand_in_pool_in_reference_and_the_game_s_pool_in_off() {
    // Reference: the C++ stand-in pool (manager on the controller, the class's definition, the pawn's reference to
    // slot 0); the toy definition has no BaseMaxValue, so the seed is the C++ script error, and the step goes on.
    let (mut run, fake, _dir) = bridged(ParityMode::Reference, true);
    run.apply("maya:4:short3");
    assert_eq!(*fake.set.borrow(), [(4, 0), (4, -3)], "short3 is 3 short of a next level of 0");
    assert_eq!(
        run.errors(),
        [
            "maya:4:short3: mission script: mission script bridge: the health pool definition has no BaseMaxValue",
            "maya:4:short3: mission script: mission script bridge: the health pool definition has no BaseMaxValue",
        ]
    );
    let vm = &mut run.world().vm;
    let manager = object(vm, fake.controller, "ResourcePoolManager").unwrap().expect("a manager");
    let reference = get(vm, fake.pawn, "HealthPool").unwrap().unwrap();
    assert_eq!(field(vm, &reference, "PoolManager").as_ref().and_then(object_of), Some(manager));
    let pool = field(vm, &reference, "Data").as_ref().and_then(object_of).expect("a pool");
    assert_eq!(object(vm, pool, "AssociatedProvider").unwrap(), Some(fake.controller));
    // The run's player count follows the bridge's player (decision 2026-11-16-49's setup, extended).
    let world = with_state(vm, |s| s.world).unwrap().unwrap();
    let game = object(vm, world, "Game").unwrap().unwrap();
    assert_eq!(get(vm, game, "EffectiveNumPlayers").unwrap(), Some(Value::Int(1)));

    // Off (decision 2026-11-16-82): the game's route. The controller's ApplyCharacterClassDefaults runs, the pawn's
    // SetHealthResourcePoolDefinition makes the manager and the pool through CreatePool, and the pool's own script
    // sets its values (the toy's InitializeAuthoritative: the definition's StartingValue as maximum and current).
    // No stand-in seed, so no BaseMaxValue error.
    let (mut run, fake, _dir) = bridged(ParityMode::Off, true);
    run.apply("maya:4");
    assert_eq!(*fake.set.borrow(), [(4, 0)]);
    assert_eq!(run.errors(), Vec::<String>::new());
    let vm = &mut run.world().vm;
    let manager = object(vm, fake.controller, "ResourcePoolManager").unwrap().expect("a manager");
    let pool = ow_world::pools::health_pool(&vm.space, fake.pawn).unwrap().expect("the pawn's health pool");
    let slots = ow_world::pools::pools_of(&vm.space, manager).unwrap();
    assert_eq!(slots, [(0, pool)], "the pool is the manager's only one");
    assert_eq!(object(vm, pool, "AssociatedProvider").unwrap(), Some(fake.controller));
    let max = ow_world::pools::get_max_health(&vm.space, fake.pawn).unwrap();
    assert_eq!(get(vm, fake.pawn, "HealthMaxVar").unwrap(), Some(Value::Float(max)));
    assert_eq!(ow_world::pools::get_health(&vm.space, fake.pawn).unwrap(), max);
}

#[test]
fn a_bridged_kill_credits_what_the_bridge_pool_gained() {
    // This integration path uses the C++ Willow hold stand-in; Off refuses its unread virtuals.

    for mode in [ParityMode::Reference] {
        let (mut run, fake, _dir) = bridged(mode, false);
        for step in ["spawn:ToyPawns/Pawn_Doomed:5", "maya:4", "players:1", "hit:0:10::Bullet"] {
            run.apply(step);
        }
        // Reference: a player class without a health pool builds none, quietly (the C++ ensureHealthPool). Off: the
        // stand-in pool is NotYet, and the kill goes on.
        let pool_errors: Vec<&String> = run.errors().iter().filter(|e| !e.starts_with("maya:4:")).collect();
        assert!(pool_errors.is_empty(), "{mode:?}: {:?}", run.errors());
        let gained = player::credit(0.0, fake.pool.get()).unwrap();
        assert!(gained > 0, "{mode:?}: the kill credited the bridge's pool");
        let report = run.report(0.0);
        let at = report
            .find("\"kill.Doomed.L5.p4\":{\"award\":")
            .unwrap_or_else(|| panic!("{mode:?}: {report}"));
        let row = &report[at..at + report[at..].find('}').unwrap()];
        assert!(row.ends_with(&format!(",\"credit\":{gained}")), "{mode:?}: {row}");
    }
}

#[test]
fn cash_and_bleed_frames_on_the_bridge() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut run, fake, _dir) = bridged(mode, false);
        run.apply("cash:250");
        let vm = &mut run.world().vm;
        let info = object(vm, fake.controller, "PlayerReplicationInfo").unwrap().unwrap();
        assert_eq!(crate::down::currency_on_hand(vm, info, 0).unwrap(), 250);
        // One second in frames of 0.25 s: four frames, the time a float sum; no injury (the pawn is in no state).
        run.apply("bleed:1:0.25");
        run.apply("bleed:1:0");
        run.apply("bleed:1:2:3");
        let report = run.report(0.0);
        assert!(report.contains("{\"step\":\"bleed:1:0.25\",\"result\":{\"time\":1,\"down\":{\"state\":\"\",\"injury\":0"), "{mode:?}: {report}");
        assert_eq!(
            run.errors(),
            [
                "bleed:1:0: combat-run: bleed: the frame time must be positive",
                "bleed:1:2:3: combat-run: bleed:<seconds>[:<dt>]",
            ],
            "{mode:?}"
        );
    }
    assert_eq!(player::frames(50.0, 1.0 / 60.0).unwrap(), 3000);
    assert_eq!(player::frames(0.5, 1.0).unwrap(), 1, "lround: half away from zero");
    assert!(player::frames(1.0, 1e-300).is_err());
    assert_eq!(player::credit(28116.0, 28151.0).unwrap(), 35);
    assert!(player::credit(0.0, f32::INFINITY).is_err());
}

#[test]
fn tick_lists_the_bridge_gains_and_the_player() {
    let (mut run, _fake, _dir) = bridged(ParityMode::Off, false);
    run.apply("tick:2");
    let report = run.report(0.0);
    assert!(
        report.contains("{\"step\":\"tick:2\",\"result\":{\"gains\":[{\"kind\":\"experience\",\"amount\":7,\"health\":0,\"maximum\":0}],\"player\":{\"level\":0,\"experience\":0,\"next_level_at\":0,"),
        "{report}"
    );
}

#[test]
fn a_bridged_run_replays_to_the_same_report_in_both_modes() {
    let steps = [
        "spawn:ToyPawns/Pawn_Doomed:5",
        "maya:4",
        "players:1",
        "cash:120",
        "hit:0:10::Bullet",
        "bleed:0.5",
        "tick:1",
    ];
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let reports: Vec<String> = (0..2)
            .map(|_| {
                let (mut run, _fake, _dir) = bridged(mode, true);
                for s in steps {
                    run.apply(s);
                }
                untimed(&run.report(0.0))
            })
            .collect();
        assert_eq!(reports[0], reports[1], "{mode:?}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Review r1 of PR #356: the bridge guard's empty reports, the injured path of the bleed step, mayahealth.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_bridged_hit_or_swing_that_fails_keeps_its_rows_with_zeros_as_the_cxx_guard() {
    // This integration path uses the C++ Willow hold stand-in; Off refuses its unread virtuals.

    for mode in [ParityMode::Reference] {
        let (mut run, _fake, _dir) = bridged(mode, false);
        for step in [
            "spawn:ToyPawns/Pawn_Toy:4",
            "hit:0:10:No.Such.DamageType:Bullet",
            "hit:0:10::Bullet",
        ] {
            run.apply(step);
        }
        let failed: Vec<&String> = run.errors().iter().filter(|e| e.starts_with("hit:")).collect();
        assert_eq!(failed.len(), 1, "{mode:?}: {:?}", run.errors());
        assert!(
            failed[0].starts_with("hit:0:10:No.Such.DamageType:Bullet: mission script: "),
            "{mode:?}: {failed:?}"
        );
        // The failed hit is counted and its rows are 0, so the next hit is number 2.
        for k in ["arriving", "applied", "health_after"] {
            assert_eq!(run.rows.get(&format!("hit.Toy.L4.1.{k}")), Some(&0.0), "{mode:?} {k}");
            assert!(run.rows.contains_key(&format!("hit.Toy.L4.2.{k}")), "{mode:?} {k}");
        }
        let report = run.report(0.0);
        assert!(
            report.contains("{\"step\":\"hit:0:10:No.Such.DamageType:Bullet\",\"result\":{\"health_before\":0,"),
            "{mode:?}: {report}"
        );
    }
    // A swing at a player pawn that has no TakeDamage (a controller object stands in for it): the arrival row is
    // written as 0, no ratio row, the step's error is the guard's.
    for mode in [ParityMode::Reference] {
        let (mut run, _fake, _dir) =
            bridged_with(mode, false, "WillowGame.WillowPlayerReplicationInfo");
        run.apply("spawn:ToyPawns/Pawn_Toy:4");
        run.apply("swing:0:Melee_Toy");
        // The guard's error; then the step's player report fails too (the stand-in has no GetHealth), outside the
        // guard, as the C++ `playerJson` would.
        assert_eq!(
            run.errors(),
            [
                "swing:0:Melee_Toy: combat-run: WillowPlayerReplicationInfo has no function GetHealth",
                "swing:0:Melee_Toy: mission script: combat hit: the victim's class has no TakeDamage / GetHealth",
            ],
            "{mode:?}"
        );
        assert_eq!(run.rows.get("arrival.Toy.L4"), Some(&0.0), "{mode:?}");
        assert!(!run.rows.contains_key("ratio.Toy.L4"), "{mode:?}");
    }
}

/// The toy injured state (invented: a 1 s bleed-out, a camera that ends at its third view request, a fee of 100),
/// through overrides of the toy pawn's script functions, as `ExpEarn` is overridden. Frames of 0.25 s keep every time
/// exact.
fn injured(mode: ParityMode) -> (Run, Rc<FakeBridge>, Dir, Rc<std::cell::RefCell<Vec<(String, f64)>>>) {
    let (mut run, fake, dir) = bridged_with(mode, false, "ToyInjured.ToyInjuredPawn");
    let calls: Rc<std::cell::RefCell<Vec<(String, f64)>>> = Rc::default();
    let vm = &mut run.world().vm;
    let now = |vm: &mut Vm| -> f64 {
        let world = with_state(vm, |s| s.world).unwrap().unwrap();
        number(&get(vm, world, "TimeSeconds").unwrap().unwrap())
    };
    let override_with = |vm: &mut Vm,
                         name: &'static str,
                         body: Rc<dyn Fn(&mut Vm, ObjRef, f32) -> Result<(), VmError>>| {
        let calls = Rc::clone(&calls);
        vm.override_script(
            &format!("ToyInjured.ToyInjuredPawn.{name}"),
            Rc::new(move |c: &mut ow_vm::api::NativeCall<'_>| {
                let me = c.this.unwrap();
                let dt = if c.arg_count() > 0 { number(c.arg(0)?) as f32 } else { 0.0 };
                let t = now(c.vm);
                if name != "Tick" && name != "CalcInjuredDeadCamera" {
                    calls.borrow_mut().push((name.to_string(), t));
                }
                body(c.vm, me, dt)?;
                Ok(Value::None)
            }),
        )
        .unwrap();
    };
    let num = |vm: &mut Vm, o: ObjRef, n: &str| number(&get(vm, o, n).unwrap().unwrap());
    override_with(
        vm,
        "SwitchToSidearm",
        Rc::new(|vm, me, _| {
            set(vm, me, "InjuredState", Value::Byte(2))?;
            set(vm, me, "flInjuredTargetedTime", Value::Float(0.0))?;
            Ok(())
        }),
    );
    override_with(
        vm,
        "Tick",
        Rc::new(move |vm, me, dt| {
            if num(vm, me, "InjuredState") == 2.0 {
                let fl = num(vm, me, "flInjuredTargetedTime") as f32 + dt;
                set(vm, me, "flInjuredTargetedTime", Value::Float(fl))?;
                if f64::from(fl) >= num(vm, me, "TotalBleedoutTime") && num(vm, me, "InjuredDeadState") == 0.0 {
                    set(vm, me, "InjuredDeadState", Value::Byte(1))?;
                }
            }
            Ok(())
        }),
    );
    override_with(
        vm,
        "InjuredDeathAnimDone",
        Rc::new(|vm, me, _| {
            set(vm, me, "InjuredDeadState", Value::Byte(4))?;
            set(vm, me, "bInjuredDeadCameraActive", Value::Bool(true))?;
            Ok(())
        }),
    );
    let views = Rc::new(std::cell::Cell::new(0));
    override_with(
        vm,
        "CalcInjuredDeadCamera",
        Rc::new(move |vm, me, _| {
            views.set(views.get() + 1);
            if views.get() == 3 {
                set(vm, me, "bInjuredDeadCameraActive", Value::Bool(false))?;
                vm.space.heap.get_mut(me)?.state = None;
            }
            Ok(())
        }),
    );
    let controller = fake.controller;
    override_with(
        vm,
        "ShowRespawnDialog",
        Rc::new(move |vm, _, _| {
            let info = object(vm, controller, "PlayerReplicationInfo")?.unwrap();
            let cash = crate::down::currency_on_hand(vm, info, 0)?;
            crate::down::set_currency_on_hand(vm, info, 0, cash - 100)
        }),
    );
    let pawn = fake.pawn;
    set(vm, pawn, "TotalBleedoutTime", Value::Float(1.0)).unwrap();
    set(vm, pawn, "NumSuccessiveInjuries", Value::Float(1.0)).unwrap();
    (run, fake, dir, calls)
}

#[test]
fn the_bleed_step_plays_the_injured_state_at_the_cxx_delays() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut run, fake, _dir, calls) = injured(mode);
        run.apply("cash:500");
        let injured = run.world().vm.space.names.intern("Injured");
        run.world().vm.space.heap.get_mut(fake.pawn).unwrap().state = Some(injured);
        run.apply("bleed:20:0.25");
        assert!(run.errors().is_empty(), "{mode:?}: {:?}", run.errors());
        // Down at 0.25 (the first frame); SwitchToSidearm at the first frame 2.28 s later, the bleed-out 1 s of the
        // script's timer after it, the ragdoll 0.84 s later (the next frame), the camera's end at its third view,
        // the respawn dialog 11.8 s after the respawn (the next frame).
        assert_eq!(
            *calls.borrow(),
            [
                ("SwitchToSidearm".to_string(), 2.75),
                ("InjuredDeathAnimDone".to_string(), 4.5),
                ("ShowRespawnDialog".to_string(), 17.0),
            ],
            "{mode:?}"
        );
        for (row, value) in [
            ("down.total.1", 1.0),
            ("down.successive.1", 1.0),
            ("down.bleed_over.1", 0.0),
            ("down.bleed_wall.1", 0.75),
            ("down.camera.1", 1.5),
            ("down.respawn_health.1", 0.0),
        ] {
            assert_eq!(run.rows.get(row), Some(&value), "{mode:?} {row}");
        }
        assert!(!run.rows.contains_key("down.second_wind_health.1"), "{mode:?}");
        let report = run.report(0.0);
        assert!(report.contains("\"down.fee.1\":{\"cash\":500,\"fee\":100}"), "{mode:?}: {report}");
        assert!(
            report.contains("\"result\":{\"time\":20,\"down\":{\"state\":\"\",\"injury\":1,"),
            "{mode:?}: {report}"
        );
    }
}

#[test]
fn mayahealth_seeds_the_stand_in_pool_in_reference_and_sets_the_game_s_pool_in_off() {
    let (mut run, _fake, _dir) = bridged(ParityMode::Reference, true);
    run.apply("maya:4");
    run.apply("mayahealth:0.5");
    let errors: Vec<&String> = run.errors().iter().filter(|e| e.starts_with("mayahealth")).collect();
    assert_eq!(
        errors,
        ["mayahealth:0.5: mission script: mission script bridge: the health pool definition has no BaseMaxValue"]
    );
    // Off (decision 2026-11-16-82): mayahealth makes the pool by the game's route, then sets the share of the
    // maximum through Pawn.SetHealth.
    let (mut run, fake, _dir) = bridged(ParityMode::Off, true);
    run.apply("maya:4");
    run.apply("mayahealth:0.5");
    assert_eq!(run.errors(), Vec::<String>::new());
    let vm = &mut run.world().vm;
    let max = ow_world::pools::get_max_health(&vm.space, fake.pawn).unwrap();
    assert!(max > 0.0, "{max}");
    assert_eq!(ow_world::pools::get_health(&vm.space, fake.pawn).unwrap(), max * 0.5);
}

#[test]
fn the_maya_step_counts_the_player_before_the_pool_and_relinks_the_pawn_on_each_fetch() {
    let (mut run, fake, _dir) = bridged(ParityMode::Reference, true);
    run.apply("maya:4");
    // The pawn's reference is cleared by hand; the next fetch of the pawn (a step's player JSON) links it again.
    let vm = &mut run.world().vm;
    let manager = object(vm, fake.controller, "ResourcePoolManager").unwrap().unwrap();
    let mut reference = get(vm, fake.pawn, "HealthPool").unwrap().unwrap();
    assert!(crate::hit::access::set_field(vm, &mut reference, "PoolManager", Value::Object(None)));
    set(vm, fake.pawn, "HealthPool", reference).unwrap();
    run.apply("tick:0");
    let vm = &mut run.world().vm;
    let reference = get(vm, fake.pawn, "HealthPool").unwrap().unwrap();
    assert_eq!(field(vm, &reference, "PoolManager").as_ref().and_then(object_of), Some(manager));
    // Off (decision 2026-11-16-82): the pawn's reference is the one the game's route stored (the controller's
    // manager), not relinked by hand; the count is set all the same.
    let (mut run, fake, _dir) = bridged(ParityMode::Off, true);
    run.apply("maya:4");
    let vm = &mut run.world().vm;
    let manager = object(vm, fake.controller, "ResourcePoolManager").unwrap();
    let reference = get(vm, fake.pawn, "HealthPool").unwrap().unwrap();
    assert!(manager.is_some());
    assert_eq!(field(vm, &reference, "PoolManager").as_ref().and_then(object_of), manager);
    let world = with_state(vm, |s| s.world).unwrap().unwrap();
    let game = object(vm, world, "Game").unwrap().unwrap();
    assert_eq!(get(vm, game, "EffectiveNumPlayers").unwrap(), Some(Value::Int(1)));
}

#[test]
fn the_health_pool_build_swallows_a_data_error_and_clears_as_the_cxx_catch() {
    // A pool definition whose resource names a class without the pool's fields: the build fails on a missing
    // property, which the C++ catch turns into "no pool"; nothing is kept, and the step is not an error.
    let (mut run, fake, _dir) = bridged(ParityMode::Reference, true);
    let vm = &mut run.world().vm;
    let definition = object(vm, fake.class.unwrap(), "HealthPoolDefinition").unwrap().unwrap();
    let resource = object(vm, definition, "Resource").unwrap().unwrap();
    let bare = vm.find_class("Engine.ResourcePoolManager").unwrap();
    let resource_copy = crate::hit::copy_of(vm, resource).unwrap();
    set(vm, resource_copy, "DefaultResourcePoolClass", Value::Class(Some(bare))).unwrap();
    let definition_copy = crate::hit::copy_of(vm, definition).unwrap();
    set(vm, definition_copy, "Resource", Value::Object(Some(resource_copy))).unwrap();
    set(vm, fake.class.unwrap(), "HealthPoolDefinition", Value::Object(Some(definition_copy))).unwrap();
    run.apply("maya:4");
    assert!(run.errors().is_empty(), "{:?}", run.errors());
    let vm = &mut run.world().vm;
    assert_eq!(object(vm, fake.controller, "ResourcePoolManager").unwrap(), None);
    assert!(run.health.pool_is_none());
}

// ---------------------------------------------------------------------------------------------------------------
// The AI mind's class route in Off (NATIVE_COMBAT_GROUNDWORK.md 1.10, 1.11; decision 2026-11-19-26)
// ---------------------------------------------------------------------------------------------------------------

/// The definitions of the manager's pools in slot order.
fn pool_definitions(vm: &mut Vm, controller: ow_object::ids::ObjRef) -> Vec<(u8, String)> {
    let manager = crate::hit::access::object(vm, controller, "ResourcePoolManager").unwrap();
    let Some(manager) = manager else { return Vec::new() };
    let pools = ow_world::pools::pools_of(&vm.space, manager).unwrap();
    pools
        .into_iter()
        .map(|(i, pool)| {
            // A pool a terminal refusal left in its slot may have no definition yet (review r1 of #444).
            let Some(def) = crate::hit::access::object(vm, pool, "Definition").unwrap() else {
                return (i, "-".to_string());
            };
            let name = vm.space.heap.get(def).unwrap().name;
            (i, vm.space.names.text(name).into_owned())
        })
        .collect()
}

/// Off: the adopt runs the mind's `InitializeCharacterClass`, whose toy route makes the health pool through
/// `ApplyCharacterClassStartingValues` (no pools listed: only the delete) then `ApplyCharacterClassDefaults`.
#[test]
fn an_off_spawn_goes_through_the_minds_class_route() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let enemy = crate::hit::spawn_enemy(vm, "ToyPawns", "Pawn_Toy", 4, 4).unwrap();
    assert_eq!(crate::hit::access::object(vm, enemy.mind, "MyWillowPawn").unwrap(), Some(enemy.pawn));
    assert_eq!(pool_definitions(vm, enemy.mind), [(0, "Pool_Health".to_string())]);
    assert_eq!(ow_world::pools::get_health(&vm.space, enemy.pawn).unwrap(), 40.5, "the pool's invented start");
    assert!(crate::hit::archetype_of(vm, enemy.pawn).unwrap().is_some(), "Off records the archetype");
    assert!(ow_world::spawn_balance::pending(vm, enemy.pawn).unwrap().is_some(), "Off records the pick");
}

/// Review of #792, item 6: a Reference spawn records no archetype and makes no balance pick.
#[test]
fn a_reference_spawn_records_no_archetype_and_no_pick() {
    let (mut run, _dir) = fresh(ParityMode::Reference);
    let vm = &mut run.world().vm;
    let enemy = crate::hit::spawn_enemy(vm, "ToyPawns", "Pawn_Toy", 4, 4).unwrap();
    assert_eq!(crate::hit::archetype_of(vm, enemy.pawn).unwrap(), None);
    assert_eq!(ow_world::spawn_balance::pending(vm, enemy.pawn).unwrap(), None);
}

/// The `Controller` base of `ApplyCharacterClassStartingValues`, Off: every pool deleted, then the class's
/// `ResourcePools` in array order from the lowest slot; no class deletes only; a duplicate resource skips recreation
/// (`bReinitializeExistingPool = false`, `NATIVE_RESOURCE_POOL_GAPS.md` section 2.3) and keeps the first slot; a
/// non-authoritative controller with no manager spawns no manager and leaves pools unchanged (section 2.4). Reference
/// leaves it unbound.
#[test]
fn the_class_starting_values_delete_then_create_in_class_order() {
    use crate::hit::pools::apply_class_starting_values;
    let (w, _dir) = world_with(ParityMode::Off, vec![("ToyStarting.upk", fixture::toy_starting())]);
    let mut run = Run::new(w).unwrap();
    let vm = &mut run.world().vm;
    let enemy = crate::hit::spawn_enemy(vm, "ToyPawns", "Pawn_Toy", 4, 4).unwrap();
    let two = crate::hit::stock_object(vm, "ToyStarting.Class_Two").unwrap();
    let twice = crate::hit::stock_object(vm, "ToyStarting.Class_Twice").unwrap();
    apply_class_starting_values(vm, enemy.mind, Some(two)).unwrap();
    assert_eq!(pool_definitions(vm, enemy.mind), [(0, "Pool_Health".to_string()), (1, "Pool_Ammo".to_string())]);
    // Duplicate resource in Class_Twice: CreatePool(bReinitializeExistingPool = false) keeps the first slot without
    // reinitializing or creating a second pool (NATIVE_RESOURCE_POOL_GAPS.md §2.3 / NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md §3.1).
    apply_class_starting_values(vm, enemy.mind, Some(twice)).unwrap();
    assert_eq!(pool_definitions(vm, enemy.mind), [(0, "Pool_Health".to_string())], "duplicate skipped");
    // An accuracy pool on a controller lacking AccuracyPool: structural VmError::Script before any delete.
    let accuracy = crate::hit::stock_object(vm, "ToyStarting.Class_Accuracy").unwrap();
    let refused = apply_class_starting_values(vm, enemy.mind, Some(accuracy)).unwrap_err();
    assert!(matches!(&refused, VmError::Script { message, .. } if message.contains("AccuracyPool")), "{refused}");
    assert_eq!(pool_definitions(vm, enemy.mind), [(0, "Pool_Health".to_string())], "nothing deleted");
    // Restore two pools for the bad-argument check below.
    apply_class_starting_values(vm, enemy.mind, Some(two)).unwrap();
    assert_eq!(pool_definitions(vm, enemy.mind).len(), 2);
    // A class argument that is not an object reference is an error, never "no class" (which deletes every pool).
    let f = vm.find_function("Engine.Controller.ApplyCharacterClassStartingValues").unwrap();
    let wrong = vm.call(f, Some(enemy.mind), vec![Value::Int(3)]);
    assert!(format!("{wrong:?}").contains("not an object reference"), "{wrong:?}");
    assert_eq!(pool_definitions(vm, enemy.mind).len(), 2, "nothing deleted");
    apply_class_starting_values(vm, enemy.mind, None).unwrap();
    assert!(pool_definitions(vm, enemy.mind).is_empty(), "no class: only the delete");
    let player = make(vm, "WillowGame.WillowPlayerController");
    // Not the authority and with no manager: CreatePool returns PoolRef::INVALID without spawning a manager
    // (NATIVE_RESOURCE_POOL_GAPS.md section 2.4 / NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md §3.1).
    apply_class_starting_values(vm, player, Some(two)).unwrap();
    assert!(pool_definitions(vm, player).is_empty());
    assert_eq!(crate::hit::access::object(vm, player, "ResourcePoolManager").unwrap(), None);
    let (w, _dir) = world(ParityMode::Reference);
    assert!(!w.vm.has_native("Controller.ApplyCharacterClassStartingValues(object)"));
}

/// Review of #431 (decision 2026-11-19-46): in Off, a class switch that stops part-way is sticky. `maya:8 maya:8`
/// gives the same stop on both steps; the second step does not select again, and neither step reaches the experience
/// or the health setup, so nothing builds on a half-switched player. Steps of other kinds stop the same way.
#[test]
fn a_class_switch_that_stops_stops_every_later_step_in_off() {
    let (mut run, fake, _dir) = bridged(ParityMode::Off, true);
    *fake.select_stop.borrow_mut() = Some(VmError::NotYet(ow_core::NotYet::not_read("an invented stop", "a record")));
    // An enemy spawned before the stop, so a later pawn-indexed step would take a state snapshot.
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    let spawned = run.enemy(0).is_some();
    let errors_before = run.errors().len();
    for step in ["maya:8", "maya:8", "players:1"] {
        run.apply(step);
    }
    let errors = run.errors()[errors_before..].to_vec();
    assert_eq!(errors.len(), 3, "{errors:?}");
    for (e, step) in errors.iter().zip(["maya:8", "maya:8", "players:1"]) {
        assert!(e.starts_with(&format!("{step}: ")) && e.contains("an invented stop"), "{e}");
    }
    assert_eq!(fake.selects.get(), 1, "the second maya step does not select again");
    // A pawn-indexed step after the stop takes no state snapshot (its getters are script).
    // The step's state snapshot would call the pawn's getters (natives and script); after the stop none run.
    assert!(spawned, "the enemy spawned before the stop");
    run.world().vm.census = Some(ow_vm::api::CallCensus::default());
    run.apply("sethealth:0:1");
    let census = run.world().vm.census.take().unwrap();
    assert!(census.native_calls.is_empty() && census.script_calls.is_empty(), "{census:?}");
    assert!(fake.set.borrow().is_empty(), "no experience was set");
    // Reference never selects, so nothing is sticky there.
    let (mut run, fake, _dir) = bridged(ParityMode::Reference, true);
    *fake.select_stop.borrow_mut() = Some(VmError::NotYet(ow_core::NotYet::not_read("an invented stop", "a record")));
    run.apply("maya:8");
    assert_eq!(fake.selects.get(), 0);
}

/// A `ToyPlayerStarting` world (decision 2026-11-19-57): its player controller, with `OnPlayerClassChange` bound to a
/// native that keeps, per call, how many pools the manager held then.
fn player_starting(mode: ParityMode) -> (Run, Dir, ow_object::ids::ObjRef, Rc<std::cell::RefCell<Vec<usize>>>) {
    let (run, dir, player, calls, _switches) = player_starting_hooked(mode);
    (run, dir, player, calls)
}

fn set_role(vm: &mut Vm, controller: ow_object::ids::ObjRef, authority: bool) {
    let role = if authority { crate::hit::with_state(vm, |s| s.authority).unwrap() } else { 0 };
    crate::hit::access::set_required(vm, controller, "Role", Value::Byte(role), "test").unwrap();
}

fn set_player_class(vm: &mut Vm, controller: ow_object::ids::ObjRef, class: Option<&str>) {
    let class = class.map(|c| crate::hit::stock_object(vm, c).unwrap());
    crate::hit::access::set_required(vm, controller, "PlayerClass", Value::Object(class), "test").unwrap();
}

/// The slot a pool reference field names, and the field's whole value.
fn reference(vm: &mut Vm, controller: ow_object::ids::ObjRef, field: &str) -> (u8, Value) {
    let v = crate::hit::access::get(vm, controller, field).unwrap().unwrap();
    (ow_world::pools::read_ref(&vm.space, &v).unwrap().index, v)
}

fn names(list: &[(u8, &str)]) -> Vec<(u8, String)> {
    list.iter().map(|(i, n)| (*i, (*n).to_string())).collect()
}

/// The player controller's override (NATIVE_CLASS_STARTING_VALUES.md section 2; decision 2026-11-19-57), Off, on the
/// authority with a `PlayerClass`: the base's pools from the argument (its `ResourcePools` in order, then accuracy),
/// then experience, skill cooldown and melee cooldown from `PlayerClass`, each reference stored; `OnPlayerClassChange`
/// runs once, after the last pool. The same through the `Controller` base's function (a native virtual).
#[test]
fn the_player_override_on_the_authority_makes_the_player_pools_then_runs_the_event() {
    let (mut run, _dir, player, calls) = player_starting(ParityMode::Off);
    let vm = &mut run.world().vm;
    set_role(vm, player, true);
    set_player_class(vm, player, Some("ToyPlayerStarting.Class_Player"));
    let class = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_Player").unwrap();
    let off_hand_before = reference(vm, player, "OffHandAccuracyPool").1;
    let own = vm.space.heap.get(player).unwrap().class;
    let state = vm.space.heap.get(player).unwrap().state;
    let f = vm.find_method(own, "ApplyCharacterClassStartingValues", state).unwrap().unwrap();
    assert_eq!(f, vm.find_function(crate::hit::pools::PLAYER_STARTING_VALUES).unwrap(), "the override");
    let base = vm.find_function("Engine.Controller.ApplyCharacterClassStartingValues").unwrap();
    let expected = names(&[
        (0, "Pool_Health"),
        (1, "Pool_Ammo"),
        (2, "Pool_Accuracy"),
        (3, "Pool_Exp"),
        (4, "Pool_Cooldown"),
        (5, "Pool_Melee"),
    ]);
    for (round, function) in [f, base].into_iter().enumerate() {
        vm.call(function, Some(player), vec![Value::Object(Some(class))]).unwrap();
        assert_eq!(pool_definitions(vm, player), expected, "round {round}");
        for (field, slot) in
            [("AccuracyPool", 2), ("ExpPool", 3), ("SkillCooldownPool", 4), ("MeleeSkillCooldownPool", 5)]
        {
            assert_eq!(reference(vm, player, field).0, slot, "round {round}: {field}");
        }
        assert_eq!(reference(vm, player, "OffHandAccuracyPool").1, off_hand_before, "unset definition: left as it was");
        assert_eq!(*calls.borrow(), vec![6; round + 1], "the event once per call, after every pool");
    }
}

/// Off: a controller that is not the authority gets only the base. The player pools are not made, their references
/// keep what they held, and the event does not run. On the authority with no `PlayerClass`, the base and then the
/// event, with the references left. The override reads `PlayerClass`, the base the argument (open question 1).
#[test]
fn the_player_override_gates_the_pools_on_authority_and_player_class_and_the_event_on_authority() {
    let (mut run, _dir, player, calls) = player_starting(ParityMode::Off);
    let vm = &mut run.world().vm;
    let class = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_Player").unwrap();
    let only = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_ExpOnly").unwrap();
    let apply = crate::hit::pools::apply_class_starting_values;
    set_role(vm, player, true);
    set_player_class(vm, player, Some("ToyPlayerStarting.Class_Player"));
    apply(vm, player, Some(class)).unwrap();
    let held: Vec<Value> = ["ExpPool", "SkillCooldownPool", "MeleeSkillCooldownPool"]
        .iter()
        .map(|f| reference(vm, player, f).1)
        .collect();
    // Not the authority: the base only.
    set_role(vm, player, false);
    apply(vm, player, Some(only)).unwrap();
    assert_eq!(pool_definitions(vm, player), names(&[(0, "Pool_Health")]));
    for (f, before) in ["ExpPool", "SkillCooldownPool", "MeleeSkillCooldownPool"].iter().zip(&held) {
        assert_eq!(&reference(vm, player, f).1, before, "{f} left as it was");
    }
    assert_eq!(*calls.borrow(), [6], "no event off the authority");
    // The authority without a PlayerClass: the base, then the event.
    set_role(vm, player, true);
    set_player_class(vm, player, None);
    apply(vm, player, Some(class)).unwrap();
    assert_eq!(pool_definitions(vm, player), names(&[(0, "Pool_Health"), (1, "Pool_Ammo"), (2, "Pool_Accuracy")]));
    for (f, before) in ["ExpPool", "SkillCooldownPool", "MeleeSkillCooldownPool"].iter().zip(&held) {
        assert_eq!(&reference(vm, player, f).1, before, "{f} left as it was");
    }
    assert_eq!(*calls.borrow(), [6, 3]);
    // PlayerClass differs from the argument: the base reads the argument, the override the field.
    set_player_class(vm, player, Some("ToyPlayerStarting.Class_ExpOnly"));
    apply(vm, player, Some(class)).unwrap();
    assert_eq!(
        pool_definitions(vm, player),
        names(&[(0, "Pool_Health"), (1, "Pool_Ammo"), (2, "Pool_Accuracy"), (3, "Pool_Exp")])
    );
    assert_eq!(reference(vm, player, "ExpPool").0, 3);
    assert_eq!(reference(vm, player, "SkillCooldownPool").1, held[1], "unset definition: left as it was");
    assert_eq!(*calls.borrow(), [6, 3, 4]);
    // No class on the authority: the delete, nothing made, then the event.
    apply(vm, player, None).unwrap();
    assert_eq!(pool_definitions(vm, player), names(&[(0, "Pool_Exp")]), "the override's pool from PlayerClass");
    assert_eq!(*calls.borrow(), [6, 3, 4, 1]);
}

/// Off: one resource twice across the base and the override (`NATIVE_RESOURCE_POOL_GAPS.md` section 2.3) creates the
/// first slot, stores `PoolRef::INVALID` into `ExpPool`, leaves the existing pool intact, and fires
/// `OnPlayerClassChange`. Off the authority the override's pools are not made and no event fires. A player controller
/// without `PlayerClass` (the plain fixture class) is still an error on the authority before anything changes.
/// Reference binds neither native.
#[test]
fn the_player_override_handles_duplicate_resource_and_refuses_missing_player_class() {
    let (mut run, _dir, player, calls) = player_starting(ParityMode::Off);
    let vm = &mut run.world().vm;
    let class = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_Player").unwrap();
    let dup = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_DupExp").unwrap();
    let apply = crate::hit::pools::apply_class_starting_values;
    set_role(vm, player, true);
    set_player_class(vm, player, Some("ToyPlayerStarting.Class_Player"));
    apply(vm, player, Some(class)).unwrap();
    set_player_class(vm, player, Some("ToyPlayerStarting.Class_DupExp"));
    // Duplicate resource across base ResourcePools and override ExperiencePoolDefinition (`bReinitializeExistingPool = false`,
    // NATIVE_RESOURCE_POOL_GAPS.md §2.3 / NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md §3.1): keeps first pool intact,
    // writes invalid ResourcePoolReference into ExpPool, and runs OnPlayerClassChange.
    apply(vm, player, Some(dup)).unwrap();
    assert_eq!(pool_definitions(vm, player), names(&[(0, "Pool_Health")]));
    let exp_ref = reference(vm, player, "ExpPool").1;
    assert_eq!(
        ow_world::pools::read_ref(&vm.space, &exp_ref).unwrap(),
        ow_world::pools::PoolRef::INVALID
    );
    assert_eq!(*calls.borrow(), [6, 1], "event ran after duplicate skip");
    set_role(vm, player, false);
    apply(vm, player, Some(dup)).unwrap();
    assert_eq!(pool_definitions(vm, player), names(&[(0, "Pool_Health")]));
    assert_eq!(*calls.borrow(), [6, 1], "no event off the authority");
    // The plain WillowPlayerController of the fixture declares no PlayerClass.
    let plain = make(vm, "WillowGame.WillowPlayerController");
    set_role(vm, plain, true);
    let two = crate::hit::stock_object(vm, "ToyStarting.Class_Two").unwrap();
    let e = apply(vm, plain, Some(two)).unwrap_err();
    assert!(e.to_string().contains("PlayerClass"), "{e}");
    assert!(pool_definitions(vm, plain).is_empty(), "nothing made");
    let (w, _dir) = world(ParityMode::Reference);
    assert!(!w.vm.has_native("WillowPlayerController.ApplyCharacterClassStartingValues(object)"));
    assert!(!w.vm.has_native("Controller.ApplyCharacterClassStartingValues(object)"));
}

/// What the bound `ToyHookPool.InitializeAuthoritative` does (review r1 of #444).
#[derive(Clone, Copy)]
enum Hook {
    /// Sets the pool's `Definition`, as the stock script does.
    Plain,
    /// Refuses with an invented `NotYet { NotRead }`.
    Refuse,
    /// Sets `Definition`, then sets the owner's `PlayerClass` to this class (a callback during the base).
    SetPlayerClass(ow_object::ids::ObjRef),
    /// Sets `Definition`, then takes the authority away from the owner's manager (review r2 of #444).
    DropManagerAuthority,
}

/// The switches [`player_starting_hooked`] binds: whether `OnPlayerClassChange` refuses, and what the hook pool does.
struct Switches {
    event_refuses: Rc<std::cell::Cell<bool>>,
    hook: Rc<std::cell::Cell<Hook>>,
}

/// [`player_starting`] with the switches.
fn player_starting_hooked(
    mode: ParityMode,
) -> (Run, Dir, ow_object::ids::ObjRef, Rc<std::cell::RefCell<Vec<usize>>>, Switches) {
    let (w, dir) = world_with(
        mode,
        vec![("ToyStarting.upk", fixture::toy_starting()), ("ToyPlayerStarting.upk", fixture::toy_player_starting())],
    );
    let mut run = Run::new(w).unwrap();
    let vm = &mut run.world().vm;
    let player = make(vm, "ToyPlayerStarting.ToyPlayerController");
    let calls = Rc::new(std::cell::RefCell::new(Vec::new()));
    let switches = Switches { event_refuses: Rc::default(), hook: Rc::new(std::cell::Cell::new(Hook::Plain)) };
    let (seen, refuses) = (calls.clone(), switches.event_refuses.clone());
    let f = vm.find_function("ToyPlayerStarting.ToyPlayerController.OnPlayerClassChange").unwrap();
    let key = vm.function(f).unwrap().native_key.clone().unwrap();
    vm.register_native(
        &key,
        Rc::new(move |c: &mut ow_vm::api::NativeCall<'_>| {
            let me = c.this.unwrap();
            let n = pool_definitions(c.vm, me).len();
            seen.borrow_mut().push(n);
            if refuses.get() {
                return Err(ow_core::NotYet::not_read("an invented event refusal", "a record").into());
            }
            Ok(Value::None)
        }),
    )
    .unwrap();
    let hook = switches.hook.clone();
    let f = vm.find_function("ToyPlayerStarting.ToyHookPool.InitializeAuthoritative").unwrap();
    let key = vm.function(f).unwrap().native_key.clone().unwrap();
    vm.register_native(
        &key,
        Rc::new(move |c: &mut ow_vm::api::NativeCall<'_>| {
            let pool = c.this.unwrap();
            let def = c.arg(0)?.clone();
            let owner = match c.arg(1)? {
                Value::Object(o) => *o,
                _ => None,
            };
            match hook.get() {
                Hook::Refuse => return Err(ow_core::NotYet::not_read("an invented pool refusal", "a record").into()),
                Hook::Plain => {}
                Hook::SetPlayerClass(class) => {
                    let owner = owner.expect("the controller");
                    crate::hit::access::set_required(c.vm, owner, "PlayerClass", Value::Object(Some(class)), "test")?;
                }
                Hook::DropManagerAuthority => {
                    let owner = owner.expect("the controller");
                    let manager = crate::hit::access::object(c.vm, owner, "ResourcePoolManager")?.expect("a manager");
                    crate::hit::access::set_required(c.vm, manager, "Role", Value::Byte(0), "test")?;
                }
            }
            crate::hit::access::set_required(c.vm, pool, "Definition", def, "test")?;
            Ok(Value::None)
        }),
    )
    .unwrap();
    (run, dir, player, calls, switches)
}

fn is_not_yet(e: &VmError, missing: ow_core::Missing) -> bool {
    matches!(e, VmError::NotYet(n) if n.missing == missing)
}

/// Review r1 of #444, item 1: when the event will run, an `InitPlayerSkillTree` that its script calls and nothing binds
/// is `NotYet { NotPorted }` before anything is deleted. The controller is `ToySkillController`, whose script event calls
/// the unbound native; its populated manager keeps its pool.
#[test]
fn an_unbound_skill_tree_native_the_event_calls_is_not_yet_before_any_delete() {
    let (mut run, _dir, _player, _calls, _s) = player_starting_hooked(ParityMode::Off);
    let vm = &mut run.world().vm;
    let skill = make(vm, "ToyPlayerStarting.ToySkillController");
    set_role(vm, skill, true);
    let health = crate::hit::stock_object(vm, "ToyPawns.Pool_Health").unwrap();
    let made = ow_world::pools::create_pool(vm, None, Some(skill), Some(health), false).unwrap();
    crate::hit::access::set_required(vm, skill, "ResourcePoolManager", Value::Object(made.manager), "test").unwrap();
    let before = pool_definitions(vm, skill);
    assert_eq!(before.len(), 1);
    set_player_class(vm, skill, Some("ToyPlayerStarting.Class_ExpOnly"));
    let class = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_ExpOnly").unwrap();
    let e = crate::hit::pools::apply_class_starting_values(vm, skill, Some(class)).unwrap_err();
    assert!(is_not_yet(&e, ow_core::Missing::NotPorted), "{e}");
    assert!(e.to_string().contains("InitPlayerSkillTree") && !e.to_string().contains("partial writes"), "{e}");
    assert_eq!(pool_definitions(vm, skill), before, "nothing deleted");
}

/// Item 2: a refusal in a later pool's `InitializeAuthoritative`, after the old pools are deleted and the first new
/// pool is made, is terminal: "stopped after partial writes", its kind kept, nothing put back, no event. A refusal in the
/// event after every pool is made is terminal in the same way.
#[test]
fn a_refusal_after_the_first_delete_is_terminal() {
    let (mut run, _dir, player, calls, s) = player_starting_hooked(ParityMode::Off);
    let vm = &mut run.world().vm;
    set_role(vm, player, true);
    set_player_class(vm, player, None);
    let class = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_Player").unwrap();
    crate::hit::pools::apply_class_starting_values(vm, player, Some(class)).unwrap();
    assert_eq!(pool_definitions(vm, player).len(), 3);
    s.hook.set(Hook::Refuse);
    let hooked = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_Hook").unwrap();
    let e = crate::hit::pools::apply_class_starting_values(vm, player, Some(hooked)).unwrap_err();
    assert!(is_not_yet(&e, ow_core::Missing::NotRead), "{e}");
    assert!(e.to_string().starts_with("stopped after partial writes: ") && e.to_string().contains("invented pool"), "{e}");
    let left = pool_definitions(vm, player);
    assert_eq!(left.first(), Some(&(0, "Pool_Health".to_string())), "the old pools are gone, the first new one stays");
    assert!(!left.iter().any(|(_, n)| n == "Pool_Ammo" || n == "Pool_Accuracy"), "{left:?}");
    assert_eq!(*calls.borrow(), [3], "no event after the refusal");
    // The event refuses after every pool is made.
    s.hook.set(Hook::Plain);
    s.event_refuses.set(true);
    let e = crate::hit::pools::apply_class_starting_values(vm, player, Some(class)).unwrap_err();
    assert!(is_not_yet(&e, ow_core::Missing::NotRead), "{e}");
    assert!(e.to_string().starts_with("stopped after partial writes: ") && e.to_string().contains("invented event"), "{e}");
    assert_eq!(pool_definitions(vm, player).len(), 3, "the pools stay made");
}

/// Settled open question 3 (`NATIVE_RESOURCE_POOL_GAPS.md` §2.4 / `NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md` §3.1):
/// making pools on a non-authoritative manager while the player controller IS authoritative deletes nothing, creates
/// nothing, writes `PoolRef::INVALID` into set named fields (`AccuracyPool`), leaves unset fields untouched, and still
/// runs `OnPlayerClassChange`.
#[test]
fn pools_to_make_on_a_non_authoritative_manager_store_invalid_refs_and_run_event_on_authoritative_controller() {
    let (mut run, _dir, player, calls, _s) = player_starting_hooked(ParityMode::Off);
    let vm = &mut run.world().vm;
    set_role(vm, player, true);
    set_player_class(vm, player, None);
    let class = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_Player").unwrap();
    crate::hit::pools::apply_class_starting_values(vm, player, Some(class)).unwrap();
    let (pools, off_hand_before) = (pool_definitions(vm, player), reference(vm, player, "OffHandAccuracyPool").1);
    let manager = crate::hit::access::object(vm, player, "ResourcePoolManager").unwrap().unwrap();
    set_role(vm, manager, false);
    crate::hit::pools::apply_class_starting_values(vm, player, Some(class)).unwrap();
    assert_eq!(pool_definitions(vm, player), pools, "existing pools untouched");
    let acc_ref = reference(vm, player, "AccuracyPool").1;
    assert_eq!(
        ow_world::pools::read_ref(&vm.space, &acc_ref).unwrap(),
        ow_world::pools::PoolRef::INVALID,
        "set definition receives invalid reference"
    );
    assert_eq!(reference(vm, player, "OffHandAccuracyPool").1, off_hand_before, "unset definition untouched");
    assert_eq!(*calls.borrow(), [3, 3], "event ran on authoritative controller");
}

/// Item 4: the override is decided from the controller after the base. A callback in the base's second pool sets
/// `PlayerClass` from `Class_Player` to `Class_ExpOnly`: the override makes only the experience pool.
#[test]
fn the_override_reads_player_class_after_the_base() {
    let (mut run, _dir, player, calls, s) = player_starting_hooked(ParityMode::Off);
    let vm = &mut run.world().vm;
    set_role(vm, player, true);
    set_player_class(vm, player, Some("ToyPlayerStarting.Class_Player"));
    let only = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_ExpOnly").unwrap();
    s.hook.set(Hook::SetPlayerClass(only));
    let hooked = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_Hook").unwrap();
    crate::hit::pools::apply_class_starting_values(vm, player, Some(hooked)).unwrap();
    assert_eq!(pool_definitions(vm, player), names(&[(0, "Pool_Health"), (1, "Pool_Hook"), (2, "Pool_Exp")]));
    assert_eq!(reference(vm, player, "ExpPool").0, 2);
    assert_eq!(*calls.borrow(), [3]);
}

/// Item 5: malformed inputs refuse before anything is deleted, against a populated manager. A reference field that
/// is not a pool reference struct; a class whose `ResourcePools` holds ints; an accuracy definition field that is an
/// int; a class that does not declare `OffHandAccuracyPoolDefinition`.
#[test]
fn malformed_inputs_refuse_before_any_delete() {
    let (mut run, _dir, player, _calls, _s) = player_starting_hooked(ParityMode::Off);
    let vm = &mut run.world().vm;
    set_role(vm, player, true);
    set_player_class(vm, player, None);
    let class = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_Player").unwrap();
    crate::hit::pools::apply_class_starting_values(vm, player, Some(class)).unwrap();
    let pools = pool_definitions(vm, player);
    let int_list = make(vm, "ToyPlayerStarting.ToyIntListClass");
    crate::hit::access::set_required(vm, int_list, "ResourcePools", Value::Array(Rc::new(vec![Value::Int(1)])), "test")
        .unwrap();
    let int_acc = make(vm, "ToyPlayerStarting.ToyIntAccClass");
    let no_off_hand = make(vm, "ToyPlayerStarting.ToyNoOffHandClass");
    for (bad, text) in [(int_list, "array of objects"), (int_acc, "not an object"), (no_off_hand, "OffHandAccuracyPoolDefinition")] {
        let e = crate::hit::pools::apply_class_starting_values(vm, player, Some(bad)).unwrap_err();
        assert!(e.to_string().contains(text) && !e.to_string().contains("partial writes"), "{e}");
        assert_eq!(pool_definitions(vm, player), pools, "nothing deleted");
    }
    // A controller whose AccuracyPool is not a pool reference struct.
    let bad_ref = make(vm, "ToyPlayerStarting.ToyRefController");
    set_role(vm, bad_ref, true);
    let health = crate::hit::stock_object(vm, "ToyPawns.Pool_Health").unwrap();
    let made = ow_world::pools::create_pool(vm, None, Some(bad_ref), Some(health), false).unwrap();
    crate::hit::access::set_required(vm, bad_ref, "ResourcePoolManager", Value::Object(made.manager), "test").unwrap();
    let before = pool_definitions(vm, bad_ref);
    let e = crate::hit::pools::apply_class_starting_values(vm, bad_ref, Some(class)).unwrap_err();
    assert!(e.to_string().contains("pool reference struct"), "{e}");
    assert_eq!(pool_definitions(vm, bad_ref), before, "nothing deleted");
}

/// Item 6: a distinct off-hand definition comes after accuracy and before experience, and its reference is stored in
/// `OffHandAccuracyPool`. A later no-class call deletes every pool and keeps both accuracy references as they were.
#[test]
fn the_off_hand_pool_comes_after_accuracy_and_a_no_class_call_keeps_both_references() {
    let (mut run, _dir, player, _calls, _s) = player_starting_hooked(ParityMode::Off);
    let vm = &mut run.world().vm;
    set_role(vm, player, true);
    set_player_class(vm, player, Some("ToyPlayerStarting.Class_OffHand"));
    let class = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_OffHand").unwrap();
    crate::hit::pools::apply_class_starting_values(vm, player, Some(class)).unwrap();
    assert_eq!(
        pool_definitions(vm, player),
        names(&[(0, "Pool_Health"), (1, "Pool_Accuracy"), (2, "Pool_OffHand"), (3, "Pool_Exp")])
    );
    assert_eq!(reference(vm, player, "AccuracyPool").0, 1);
    assert_eq!(reference(vm, player, "OffHandAccuracyPool").0, 2);
    assert_eq!(reference(vm, player, "ExpPool").0, 3);
    let held = (reference(vm, player, "AccuracyPool").1, reference(vm, player, "OffHandAccuracyPool").1);
    set_player_class(vm, player, None);
    crate::hit::pools::apply_class_starting_values(vm, player, None).unwrap();
    assert!(pool_definitions(vm, player).is_empty());
    assert_eq!((reference(vm, player, "AccuracyPool").1, reference(vm, player, "OffHandAccuracyPool").1), held);
}

/// A controller of `class` on the authority with one live `Pool_Health`, made through `CreatePool` directly.
fn populated(vm: &mut Vm, class: &str) -> ow_object::ids::ObjRef {
    let c = make(vm, class);
    set_role(vm, c, true);
    let health = crate::hit::stock_object(vm, "ToyPawns.Pool_Health").unwrap();
    let made = ow_world::pools::create_pool(vm, None, Some(c), Some(health), false).unwrap();
    crate::hit::access::set_required(vm, c, "ResourcePoolManager", Value::Object(made.manager), "test").unwrap();
    c
}

/// Review r2 of #444, item 1: before anything is deleted, a planned pool class whose `InitializeAuthoritative` is a
/// native nothing binds, and an existing pool whose `ShutDown` is one, are `NotYet { NotPorted }`; the manager keeps
/// its pools.
#[test]
fn unbound_pool_callbacks_are_not_yet_before_any_delete() {
    let (mut run, _dir, player, _calls, _s) = player_starting_hooked(ParityMode::Off);
    let vm = &mut run.world().vm;
    set_role(vm, player, true);
    set_player_class(vm, player, None);
    let two = crate::hit::stock_object(vm, "ToyStarting.Class_Two").unwrap();
    crate::hit::pools::apply_class_starting_values(vm, player, Some(two)).unwrap();
    let before = pool_definitions(vm, player);
    let unbound = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_Unbound").unwrap();
    let e = crate::hit::pools::apply_class_starting_values(vm, player, Some(unbound)).unwrap_err();
    assert!(is_not_yet(&e, ow_core::Missing::NotPorted), "{e}");
    assert!(e.to_string().contains("InitializeAuthoritative") && !e.to_string().contains("partial writes"), "{e}");
    assert_eq!(pool_definitions(vm, player), before, "nothing deleted");
    // An existing pool whose ShutDown is unbound.
    let shut = crate::hit::stock_object(vm, "ToyPlayerStarting.Pool_Shut").unwrap();
    let manager = crate::hit::access::object(vm, player, "ResourcePoolManager").unwrap();
    ow_world::pools::create_pool(vm, manager, Some(player), Some(shut), false).unwrap();
    let before = pool_definitions(vm, player);
    let e = crate::hit::pools::apply_class_starting_values(vm, player, Some(two)).unwrap_err();
    assert!(is_not_yet(&e, ow_core::Missing::NotPorted), "{e}");
    assert!(e.to_string().contains("ShutDown"), "{e}");
    assert_eq!(pool_definitions(vm, player), before, "nothing deleted");
}

/// Item 3: the event is resolved on the controller's own class. The stock event (`ToySkillController` has no override)
/// is refused up front for its unbound `InitPlayerSkillTree`; an override (`ToyOverrideController`, whose own script
/// makes the same call) is taken as it is, and the refusal inside it is terminal after the pools are made.
#[test]
fn the_event_preflight_follows_the_declaration_that_will_run() {
    let (mut run, _dir, _player, _calls, _s) = player_starting_hooked(ParityMode::Off);
    let vm = &mut run.world().vm;
    let class = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_ExpOnly").unwrap();
    let skill = populated(vm, "ToyPlayerStarting.ToySkillController");
    set_player_class(vm, skill, Some("ToyPlayerStarting.Class_ExpOnly"));
    let e = crate::hit::pools::apply_class_starting_values(vm, skill, Some(class)).unwrap_err();
    assert!(is_not_yet(&e, ow_core::Missing::NotPorted), "{e}");
    assert!(e.to_string().contains("stock OnPlayerClassChange") && !e.to_string().contains("partial writes"), "{e}");
    assert_eq!(pool_definitions(vm, skill).len(), 1, "nothing deleted");
    let over = populated(vm, "ToyPlayerStarting.ToyOverrideController");
    set_player_class(vm, over, Some("ToyPlayerStarting.Class_ExpOnly"));
    let e = crate::hit::pools::apply_class_starting_values(vm, over, Some(class)).unwrap_err();
    assert!(e.to_string().contains("InitPlayerSkillTree"), "{e}");
    if let VmError::NotYet(n) = &e {
        assert!(n.what.starts_with("stopped after partial writes: "), "{n}");
    }
    assert_eq!(pool_definitions(vm, over), names(&[(0, "Pool_Health"), (1, "Pool_Exp")]), "the pools were made first");
}

/// Decision 2026-11-19-95 (NATIVE_LOGIN_STATUS.md section 7 at a2d70e4): the online subsystem's refusal is the runtime
/// check, not a preflight. The stand-in here is a bound `InitPlayerSkillTree` (-88 binds the real one) that asks the
/// login path's `GameEngine.GetOnlineSubsystem` answer, as the stock event's later `IsInvalidName` would. On a world
/// with no engine object it refuses after the pools are made: terminal, "stopped after partial writes", its
/// `LayerAbsent` kind and record kept, and the pools left in place.
#[test]
fn the_login_path_refusal_is_terminal_after_the_writes() {
    let (mut run, _dir, _player, _calls, _s) = player_starting_hooked(ParityMode::Off);
    let vm = &mut run.world().vm;
    let f = vm.find_function("WillowGame.WillowPlayerController.InitPlayerSkillTree").unwrap();
    let key = vm.function(f).unwrap().native_key.clone().unwrap();
    vm.register_native(
        &key,
        Rc::new(|c: &mut ow_vm::api::NativeCall<'_>| Ok(Value::Object(ow_world::world::online::subsystem(c.vm)?))),
    )
    .unwrap();
    let class = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_ExpOnly").unwrap();
    let skill = populated(vm, "ToyPlayerStarting.ToySkillController");
    set_player_class(vm, skill, Some("ToyPlayerStarting.Class_ExpOnly"));
    match crate::hit::pools::apply_class_starting_values(vm, skill, Some(class)).unwrap_err() {
        VmError::NotYet(n) => {
            assert!(matches!(n.missing, ow_core::Missing::LayerAbsent { .. }), "{n:?}");
            assert_eq!(n.record, ow_world::world::online::RECORD);
            assert!(n.what.starts_with("stopped after partial writes: GameEngine.GetOnlineSubsystem"), "{}", n.what);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(pool_definitions(vm, skill), names(&[(0, "Pool_Health"), (1, "Pool_Exp")]), "the writes stay");
}

/// Settled open question 3 (`NATIVE_RESOURCE_POOL_GAPS.md` §2.4 / `NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md` §3.1):
/// a callback in the base takes the manager's authority away; the override's `CreatePool` returns `PoolRef::INVALID`,
/// stores it in `ExpPool` without creating a pool, keeps the base's pools, and runs `OnPlayerClassChange`.
#[test]
fn a_manager_that_loses_authority_during_the_base_stores_invalid_override_ref_and_fires_event() {
    let (mut run, _dir, player, calls, s) = player_starting_hooked(ParityMode::Off);
    let vm = &mut run.world().vm;
    set_role(vm, player, true);
    set_player_class(vm, player, Some("ToyPlayerStarting.Class_ExpOnly"));
    s.hook.set(Hook::DropManagerAuthority);
    let hooked = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_Hook").unwrap();
    crate::hit::pools::apply_class_starting_values(vm, player, Some(hooked)).unwrap();
    assert_eq!(pool_definitions(vm, player), names(&[(0, "Pool_Health"), (1, "Pool_Hook")]), "no experience pool");
    let exp_ref = reference(vm, player, "ExpPool").1;
    assert_eq!(
        ow_world::pools::read_ref(&vm.space, &exp_ref).unwrap(),
        ow_world::pools::PoolRef::INVALID
    );
    assert_eq!(*calls.borrow(), [2], "event ran on authoritative controller");
}

/// Item 5: before anything is deleted, a `ResourcePools` declared with another element kind is refused even when the
/// array is empty, and a reference struct whose `PoolManager` or `Data` cannot hold the manager or the pool class is
/// refused.
#[test]
fn declared_kinds_and_reference_classes_are_checked_before_any_delete() {
    let (mut run, _dir, player, _calls, _s) = player_starting_hooked(ParityMode::Off);
    let vm = &mut run.world().vm;
    set_role(vm, player, true);
    set_player_class(vm, player, None);
    let two = crate::hit::stock_object(vm, "ToyStarting.Class_Two").unwrap();
    crate::hit::pools::apply_class_starting_values(vm, player, Some(two)).unwrap();
    let before = pool_definitions(vm, player);
    let empty_ints = make(vm, "ToyPlayerStarting.ToyIntListClass");
    let e = crate::hit::pools::apply_class_starting_values(vm, player, Some(empty_ints)).unwrap_err();
    assert!(e.to_string().contains("array of objects"), "{e}");
    assert_eq!(pool_definitions(vm, player), before, "nothing deleted");
    let narrow = populated(vm, "ToyPlayerStarting.ToyNarrowController");
    let before = pool_definitions(vm, narrow);
    let class = crate::hit::stock_object(vm, "ToyPlayerStarting.Class_Player").unwrap();
    let e = crate::hit::pools::apply_class_starting_values(vm, narrow, Some(class)).unwrap_err();
    assert!(e.to_string().contains("AccuracyPool.PoolManager cannot hold"), "{e}");
    assert_eq!(pool_definitions(vm, narrow), before, "nothing deleted");
}

/// `SetDefaultPhysics` and `GetExpLevel` in Off (NATIVE_MIND_ROUTE.md sections 1 and 2; decision 2026-11-19-32).
/// `SetDefaultPhysics` changes nothing for a pawn with no `SMComponent` or a dead one; past its gates it is `NotYet`
/// (the collision queries are not named). `GetExpLevel` is an AI pawn's own `ExpLevel` and `NotYet` on any other pawn.
/// Not covered here: the spawn-move gate (the fixture has no `SpecialMove_Spawned` class).
#[test]
fn the_route_natives_answer_what_the_note_settles() {
    use crate::hit::pools::{get_exp_level, set_default_physics};
    let (w, _dir) = world_with(ParityMode::Off, vec![("ToyRoute.upk", fixture::toy_route())]);
    let mut run = Run::new(w).unwrap();
    let vm = &mut run.world().vm;
    let enemy = crate::hit::spawn_enemy(vm, "ToyPawns", "Pawn_Toy", 4, 4).unwrap();
    set_default_physics(vm, enemy.pawn).unwrap();
    assert_eq!(get_exp_level(vm, enemy.pawn).unwrap(), Value::Int(4));
    let pawn = make(vm, "ToyRoute.ToyRoutePawn");
    let component = make(vm, "ToyRoute.ToySMComponent");
    set(vm, pawn, "SMComponent", Value::Object(Some(component))).unwrap();
    // Missing archetype is an exact no-op (NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md §3.1).
    set_default_physics(vm, pawn).unwrap();
    // With an archetype recorded, going past the gates reaches default_physics (which reads `Physics`),
    // while `bIsDead` still exits early before touching `past_the_gates`.
    let arch = make(vm, "ToyRoute.ToyRoutePawn");
    crate::hit::with_state(vm, |s| s.archetypes.insert(pawn, arch)).unwrap();
    let past_gates = set_default_physics(vm, pawn).unwrap_err();
    assert!(matches!(&past_gates, VmError::Script { .. }), "{past_gates}");
    set(vm, pawn, "bIsDead", Value::Bool(true)).unwrap();
    set_default_physics(vm, pawn).unwrap();
    let player = make(vm, "WillowGame.WillowPlayerPawn");
    // NATIVE_RESOURCE_POOL_GAPS.md section 4.1: WillowPlayerPawn with no PlayerReplicationInfo or DrivenVehicle -> 0.
    assert_eq!(get_exp_level(vm, player).unwrap(), Value::Int(0));
    let pri = make(vm, "WillowGame.WillowPlayerReplicationInfo");
    set(vm, pri, "ExpLevel", Value::Int(27)).unwrap();
    set(vm, player, "PlayerReplicationInfo", Value::Object(Some(pri))).unwrap();
    assert_eq!(get_exp_level(vm, player).unwrap(), Value::Int(27));
    // Reference binds neither (`hit::pools::register` returns before any Off rule); the fixture does not declare the
    // two natives, so the Off bodies are called directly here.
}

/// `NATIVE_RESOURCE_POOL_GAPS.md` section 4.1: complete 5-class `GetExpLevel` census (`WillowPlayerPawn` reading
/// `PlayerReplicationInfo.ExpLevel` with `DrivenVehicle.PlayerReplicationInfo.ExpLevel` fallback and `0` default;
/// `WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor` reading `ExpLevel`; bare abstract `WillowPawn`
/// returning `VmError::Script`).
#[test]
fn get_exp_level_covers_player_pawn_pri_vehicle_and_ai_descendants() {
    use ow_object::heap::Origin;
    use ow_object::layout::{PropKind, PropertyDecl};

    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let decl = |vm: &mut Vm, name: &str, kind: PropKind| PropertyDecl::new(vm.space.names.intern(name), kind);
    let obj = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: obj };
    let pri_props = vec![decl(&mut vm, "ExpLevel", PropKind::Int)];
    let pri_cls = vm.space.classes.define("WillowGame.WillowPlayerReplicationInfo", Some(obj), pri_props).unwrap();
    let pawn_props = vec![
        decl(&mut vm, "PlayerReplicationInfo", o.clone()),
        decl(&mut vm, "DrivenVehicle", o.clone()),
    ];
    let pawn_cls = vm.space.classes.define("Engine.Pawn", Some(obj), pawn_props).unwrap();
    let wp_cls = vm.space.classes.define("WillowGame.WillowPawn", Some(pawn_cls), vec![]).unwrap();
    let wpp_cls = vm.space.classes.define("WillowGame.WillowPlayerPawn", Some(wp_cls), vec![]).unwrap();
    let ai_props = vec![decl(&mut vm, "ExpLevel", PropKind::Int)];
    let ai_cls = vm.space.classes.define("WillowGame.WillowAIPawn", Some(wp_cls), ai_props).unwrap();
    let crane_cls = vm.space.classes.define("WillowGame.WillowAICranePawn", Some(ai_cls), vec![]).unwrap();
    let turret_cls = vm.space.classes.define("WillowGame.DeployableTurretActor", Some(ai_cls), vec![]).unwrap();
    let veh_cls = vm.space.classes.define("WillowGame.WillowVehicle", Some(pawn_cls), vec![]).unwrap();

    let alloc = |vm: &mut Vm, c| vm.space.alloc(c, "TestObj", None, Origin::Runtime).unwrap();
    let player = alloc(&mut vm, wpp_cls);
    assert_eq!(crate::hit::pools::get_exp_level(&mut vm, player).unwrap(), Value::Int(0), "neither PRI nor vehicle");

    // DrivenVehicle.PlayerReplicationInfo.ExpLevel fallback when Pawn.PlayerReplicationInfo == None.
    let veh = alloc(&mut vm, veh_cls);
    let veh_pri = alloc(&mut vm, pri_cls);
    set(&mut vm, veh_pri, "ExpLevel", Value::Int(42)).unwrap();
    set(&mut vm, veh, "PlayerReplicationInfo", Value::Object(Some(veh_pri))).unwrap();
    set(&mut vm, player, "DrivenVehicle", Value::Object(Some(veh))).unwrap();
    assert_eq!(crate::hit::pools::get_exp_level(&mut vm, player).unwrap(), Value::Int(42), "DrivenVehicle PRI fallback");

    // Direct PlayerReplicationInfo takes precedence over DrivenVehicle.
    let own_pri = alloc(&mut vm, pri_cls);
    set(&mut vm, own_pri, "ExpLevel", Value::Int(19)).unwrap();
    set(&mut vm, player, "PlayerReplicationInfo", Value::Object(Some(own_pri))).unwrap();
    assert_eq!(crate::hit::pools::get_exp_level(&mut vm, player).unwrap(), Value::Int(19), "direct PRI wins");

    // AI pawn descendants all read ExpLevel directly.
    for (cls, lvl) in [(ai_cls, 11), (crane_cls, 22), (turret_cls, 33)] {
        let p = alloc(&mut vm, cls);
        set(&mut vm, p, "ExpLevel", Value::Int(lvl)).unwrap();
        assert_eq!(crate::hit::pools::get_exp_level(&mut vm, p).unwrap(), Value::Int(lvl));
    }

    // Bare abstract WillowPawn returns VmError::Script.
    let bare = alloc(&mut vm, wp_cls);
    assert!(matches!(crate::hit::pools::get_exp_level(&mut vm, bare), Err(VmError::Script { .. })));
}

/// The spawn-move gate of `SetDefaultPhysics` (review r1 of #418): a pawn whose special move is a
/// `WillowGame.SpecialMove_Spawned` keeps its physics (nothing changes); one in another move is past the gates
/// (`NotYet`).
#[test]
fn a_pawn_in_its_spawn_move_keeps_its_physics() {
    use crate::hit::pools::set_default_physics;
    let (w, _dir) = world_with(ParityMode::Off, vec![("ToyRoute.upk", fixture::toy_route())]);
    let mut run = Run::new(w).unwrap();
    let vm = &mut run.world().vm;
    assert!(vm.find_class("WillowGame.SpecialMove_Spawned").is_ok(), "the toy class is under WillowGame");
    let with_move = |vm: &mut Vm, class: &str| {
        let pawn = make(vm, "ToyRoute.ToyRoutePawn");
        let component = make(vm, "ToyRoute.ToySMComponent");
        set(vm, pawn, "SMComponent", Value::Object(Some(component))).unwrap();
        let special = make(vm, class);
        let mut data = crate::hit::access::get(vm, component, "CurrentSMData").unwrap().unwrap();
        let ty = data.as_struct().unwrap().ty;
        let id = vm.space.names.find("SMD").unwrap();
        let at = vm.space.classes.struct_layout(ty).unwrap().field(id).unwrap().0;
        data.struct_mut().unwrap().fields[at as usize] = Value::Object(Some(special));
        set(vm, component, "CurrentSMData", data).unwrap();
        pawn
    };
    let spawning = with_move(vm, "WillowGame.SpecialMove_Spawned");
    let arch_s = make(vm, "ToyRoute.ToyRoutePawn");
    crate::hit::with_state(vm, |s| s.archetypes.insert(spawning, arch_s)).unwrap();
    set_default_physics(vm, spawning).unwrap();
    let other = with_move(vm, "ToyRoute.ToyOtherMove");
    let arch_o = make(vm, "ToyRoute.ToyRoutePawn");
    crate::hit::with_state(vm, |s| s.archetypes.insert(other, arch_o)).unwrap();
    let past_gates = set_default_physics(vm, other).unwrap_err();
    assert!(matches!(&past_gates, VmError::Script { .. }), "{past_gates}");
}

/// NATIVE_LINKS_13_14.md section 8, test 2 (lane IMPL-LINKS-13-14, the hub's rulings on #796): the Off AI adopt sets
/// the mind's `CharacterClass` to the pawn's `AIClass`, logged, before `InitializeCharacterClass`; Reference does not.
/// (The class-level writes it enables are tested in `ow-world`'s `pools/tests.rs`, mod `class_part`.)
#[test]
fn the_ai_adopt_gives_the_mind_its_character_class_in_off_only() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let enemy = crate::hit::spawn_enemy(vm, "ToyPawns", "Pawn_Toy", 4, 4).unwrap();
    let class = object(vm, enemy.pawn, "AIClass").unwrap();
    assert!(class.is_some());
    assert_eq!(object(vm, enemy.mind, "CharacterClass").unwrap(), class);
    let line = crate::hit::adopt_class_line(vm, class.unwrap());
    assert_eq!(vm.log.iter().filter(|l| **l == line).count(), 1, "{:?}", vm.log);
    let (mut run, _dir) = fresh(ParityMode::Reference);
    let vm = &mut run.world().vm;
    let enemy = crate::hit::spawn_enemy(vm, "ToyPawns", "Pawn_Toy", 4, 4).unwrap();
    assert_eq!(object(vm, enemy.mind, "CharacterClass").unwrap(), None);
    assert!(!vm.log.iter().any(|l| l.contains("the AI adopt sets the mind's CharacterClass")));
}

/// The value and the base of the pawn's stack attribute `name` (review of #803, item 1).
fn modifier(vm: &mut Vm, pawn: ow_object::ids::ObjRef, name: &str) -> (f64, f64) {
    let value = crate::hit::access::get(vm, pawn, name).unwrap().expect(name);
    let base = crate::hit::access::get(vm, pawn, &format!("{name}BaseValue")).unwrap().expect(name);
    (crate::hit::access::number(&value), crate::hit::access::number(&base))
}

/// Review of #803, item 1: the adopt's `CharacterClass` write has its effect. The toy route's
/// `ApplyCharacterClassDefaults` is cut to its health step and does not recalculate, so the class-level part the game's
/// recalculation runs is called on its own (`levelup::run_class_part`) on the mind the Off spawn made: it applies and
/// writes the AI pawn's modifiers from the toy class's 1 x 1 data (value and base 1, the toy default being 0). Without
/// the write the mind has no `CharacterClass` and the part does not apply; Reference makes no write.
#[test]
fn the_ai_adopt_s_character_class_drives_the_class_level_part_in_off() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let enemy = crate::hit::spawn_enemy(vm, "ToyPawns", "Pawn_Toy", 4, 4).unwrap();
    assert_eq!(modifier(vm, enemy.pawn, "NormalImpactDamageModifier"), (0.0, 0.0), "the toy default");
    assert!(ow_world::levelup::run_class_part(vm, enemy.mind).unwrap(), "the part applies");
    for name in ["NormalImpactDamageModifier", "AmpStatusEffectDamageModifier"] {
        assert_eq!(modifier(vm, enemy.pawn, name), (1.0, 1.0), "{name}");
    }
    let encumbrance = crate::hit::access::get(vm, enemy.pawn, "EncumbranceResistance").unwrap().unwrap();
    assert_eq!(crate::hit::access::number(&encumbrance), 1.0);
    // The same spawn with the mind's class cleared: the part does not apply and writes nothing.
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let enemy = crate::hit::spawn_enemy(vm, "ToyPawns", "Pawn_Toy", 4, 4).unwrap();
    set(vm, enemy.mind, "CharacterClass", Value::Object(None)).unwrap();
    assert!(!ow_world::levelup::run_class_part(vm, enemy.mind).unwrap());
    assert_eq!(modifier(vm, enemy.pawn, "NormalImpactDamageModifier"), (0.0, 0.0));
    let (mut run, _dir) = fresh(ParityMode::Reference);
    let vm = &mut run.world().vm;
    let enemy = crate::hit::spawn_enemy(vm, "ToyPawns", "Pawn_Toy", 4, 4).unwrap();
    assert_eq!(object(vm, enemy.mind, "CharacterClass").unwrap(), None, "Reference: no class for the part");
    assert!(matches!(ow_world::levelup::run_class_part(vm, enemy.mind), Err(VmError::Registration { .. })));
    assert_eq!(modifier(vm, enemy.pawn, "NormalImpactDamageModifier"), (0.0, 0.0), "Reference: not written");
}

/// Review of #803, item 1: the player side's class-level part has its input only with the deferred setting. With
/// `PlayerPawnDuringSetUp` on, the Off player set-up leaves the controller's `Pawn` set, so the class-level part (called
/// on its own, as above) writes Maya's toy modifiers from the class's 1 x 1 data; off (the default), it does not apply
/// and they stay 0.
#[test]
fn the_player_s_class_level_part_runs_only_with_the_deferred_setting() {
    for on in [true, false] {
        let (mut run, fake, _dir) = bridged(ParityMode::Off, true);
        let vm = &mut run.world().vm;
        // The toy player controller's class, as the game's has its character class when the set-up runs.
        set(vm, fake.controller, "CharacterClass", Value::Object(fake.class)).unwrap();
        if on {
            crate::run::player::enable_player_pawn_during_set_up(vm).unwrap();
        }
        run.apply("maya:4");
        assert_eq!(run.errors(), Vec::<String>::new(), "on: {on}");
        let vm = &mut run.world().vm;
        assert_eq!(ow_world::levelup::run_class_part(vm, fake.controller).unwrap(), on, "applies: {on}");
        let want = if on { 1.0 } else { 0.0 };
        for name in ["NormalImpactDamageModifier", "IncendiaryStatusEffectDamageModifier"] {
            assert_eq!(modifier(vm, fake.pawn, name), (want, want), "{name}, on: {on}");
        }
    }
}

/// The deferred player side (the hub's ruling on IMPL-LINKS-13-14): off by default, the Off player set-up leaves the
/// controller's `Pawn` as it was and logs nothing.
#[test]
fn the_player_set_up_pawn_is_off_by_default() {
    let (mut run, fake, _dir) = bridged(ParityMode::Off, true);
    run.apply("maya:4");
    assert_eq!(run.errors(), Vec::<String>::new());
    let vm = &mut run.world().vm;
    assert!(vm.service::<crate::run::player::PlayerPawnDuringSetUp>().is_none(), "off by default");
    assert_eq!(object(vm, fake.controller, "Pawn").unwrap(), None);
    let line = crate::run::player::player_pawn_line(vm, fake.pawn);
    assert!(!vm.log.contains(&line));
    let (mut run, _fake, _dir) = bridged(ParityMode::Reference, true);
    assert!(matches!(
        crate::run::player::enable_player_pawn_during_set_up(&mut run.world().vm),
        Err(VmError::Registration { .. })
    ));
}

/// Section 8, test 2, with the deferred setting turned on: the Off player set-up runs `ApplyCharacterClassDefaults`
/// with the controller's `Pawn` set to the player's pawn, logged once; the `Pawn` stays set afterwards. Reference: no
/// `Pawn` change.
#[test]
fn the_player_set_up_sets_the_controller_s_pawn_and_keeps_it() {
    let (mut run, fake, _dir) = bridged(ParityMode::Off, true);
    crate::run::player::enable_player_pawn_during_set_up(&mut run.world().vm).unwrap();
    assert_eq!(run.world().vm.log.iter().filter(|l| **l == crate::run::PLAYER_PAWN_SETUP).count(), 1, "the set-up line");
    run.apply("maya:4");
    run.apply("mayahealth:0.5");
    assert_eq!(run.errors(), Vec::<String>::new());
    let vm = &mut run.world().vm;
    assert_eq!(object(vm, fake.controller, "Pawn").unwrap(), Some(fake.pawn), "the Pawn stays set");
    let line = crate::run::player::player_pawn_line(vm, fake.pawn);
    assert_eq!(vm.log.iter().filter(|l| **l == line).count(), 1, "logged once: {:?}", vm.log);
    let (mut run, fake, _dir) = bridged(ParityMode::Reference, true);
    // Review of #803, item 3: the setting added directly (not through the Off-only enable) writes no Pawn in Reference.
    // Reference takes the C++ route and never reaches the Off set-up, so this holds with or without the set-up's own
    // Off check, which is defence in depth.
    run.world().vm.add_service(crate::run::player::PlayerPawnDuringSetUp).unwrap();
    run.apply("maya:4");
    let vm = &mut run.world().vm;
    assert_eq!(object(vm, fake.controller, "Pawn").unwrap(), None, "Reference: unchanged");
    let line = crate::run::player::player_pawn_line(vm, fake.pawn);
    assert!(!vm.log.contains(&line), "Reference: not logged");
}

/// Review r1 (#836): `Run::maya` registers Maya's bridge pawn in `TargetableList` in `Off` (idempotently, logged once)
/// so `WillowGameInfo.ResetAI` sees Maya when spawned via `maya:`, and leaves `Reference` untouched.
#[test]
fn maya_registers_bridge_pawn_in_targetable_list_in_off_only() {
    let (mut run, fake, _dir) = bridged(ParityMode::Off, true);
    run.apply("maya:4");
    run.apply("maya:4");
    assert_eq!(run.errors(), Vec::<String>::new());
    let vm = &run.world().vm;
    let list = vm
        .service::<crate::reset_ai::TargetableList>()
        .expect("TargetableList installed in Off");
    assert_eq!(list.borrow().entries(), &[Some(fake.pawn)]);
    let line = crate::reset_ai::targetable_register_line(vm, fake.pawn);
    assert_eq!(vm.log.iter().filter(|l| **l == line).count(), 1, "logged once across repeated maya:");

    let (mut run_ref, fake_ref, _dir_ref) = bridged(ParityMode::Reference, true);
    run_ref.apply("maya:4");
    let vm_ref = &run_ref.world().vm;
    assert!(vm_ref.service::<crate::reset_ai::TargetableList>().is_none(), "Reference installs no TargetableList");
    let line_ref = crate::reset_ai::targetable_register_line(vm_ref, fake_ref.pawn);
    assert!(!vm_ref.log.contains(&line_ref), "Reference logs nothing");
}

/// Review r1 (#825): the Off driver's `tick` and `bleed` steps run `Timers::update_pass` for the bridge pawn when
/// `TimeSeconds` advances, so an armed protection timer actually expires through the combat driver. Reference unchanged.
#[test]
fn the_combat_driver_tick_and_bleed_expire_an_armed_protection_timer() {
    use ow_object::heap::Origin;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_vm::api::FunctionDecl;

    fn arm_bridge_run(mode: ParityMode) -> (Run, ObjRef, Dir) {
        let (mut w, dir) = world_with(mode, vec![("ToyInjured.upk", fixture::toy_injured())]);
        let (info, controller, pawn, globals) = {
            let vm = &mut w.vm;
            let player_base = vm.find_class("ToyInjured.ToyInjuredPawn").unwrap();
            let p_decl = |vm: &mut Vm, name: &str, kind: PropKind| PropertyDecl::new(vm.space.names.intern(name), kind);
            let prot_props = vec![
                p_decl(vm, "bIsProtectionTimerActive", PropKind::Bool),
                p_decl(vm, "MinimumHealthMaintainedByProtectionTimer", PropKind::Float),
                p_decl(vm, "bStatic", PropKind::Bool),
                p_decl(vm, "HealthVar", PropKind::Float),
                p_decl(vm, "HealthMaxVar", PropKind::Float),
            ];
            let prot_cls = vm.space.classes.define("Test.ProtPlayerPawn", Some(player_base), prot_props).unwrap();
            let elapsed = FunctionDecl::native(
                ow_core::ObjectPath::parse("WillowGame.WillowPlayerPawn.ProtectionTimerElapsed").unwrap(),
                "WillowPlayerPawn.ProtectionTimerElapsed()",
            )
            .with_owner(prot_cls);
            let elapsed_id = vm.declare_function(elapsed).unwrap();
            vm.declare_method(prot_cls, crate::protection_timer::TIMER_CALLBACK, None, elapsed_id).unwrap();
            crate::protection_timer::register(vm).unwrap();
            let gdef_props = vec![
                p_decl(vm, "ProtectionTimerDurationInSeconds", PropKind::Float),
                p_decl(vm, "ProtectionTimerMaintainedMaxHealthPct", PropKind::Float),
            ];
            let gdef_cls = vm.space.classes.define("Test.ProtGlobalsDef", None, gdef_props).unwrap();
            let g_props = vec![p_decl(vm, "TheGlobalsDefinition", PropKind::Object { class: gdef_cls })];
            let g_cls = vm.space.classes.define("Test.ProtGlobals", None, g_props).unwrap();

            let info = make(vm, "Engine.WorldInfo");
            let controller = make(vm, "WillowGame.WillowPlayerController");
            let pri = make(vm, "WillowGame.WillowPlayerReplicationInfo");
            set(vm, controller, "PlayerReplicationInfo", Value::Object(Some(pri))).unwrap();
            set(vm, pri, "Owner", Value::Object(Some(controller))).unwrap();
            let pawn = vm.space.alloc(prot_cls, "ProtPawn", None, Origin::Runtime).unwrap();
            set(vm, pawn, "Controller", Value::Object(Some(controller))).unwrap();
            set(vm, pawn, "HealthVar", Value::Float(100.0)).unwrap();
            set(vm, pawn, "HealthMaxVar", Value::Float(200.0)).unwrap();
            let gdef = vm.space.alloc(gdef_cls, "GDef", None, Origin::Runtime).unwrap();
            set(vm, gdef, "ProtectionTimerDurationInSeconds", Value::Float(2.0)).unwrap();
            set(vm, gdef, "ProtectionTimerMaintainedMaxHealthPct", Value::Float(0.25)).unwrap();
            let globals = vm.space.alloc(g_cls, "Globals", None, Origin::Runtime).unwrap();
            set(vm, globals, "TheGlobalsDefinition", Value::Object(Some(gdef))).unwrap();
            (info, controller, pawn, globals)
        };
        w.actors().borrow_mut().place_world_info(info).unwrap();
        w.query().borrow_mut().set_globals(globals);
        let fake = Rc::new(FakeBridge {
            controller,
            pawn,
            class: None,
            level: std::cell::Cell::new(1),
            pool: Rc::new(std::cell::Cell::new(0.0f32)),
            set: std::cell::RefCell::new(Vec::new()),
            select_stop: std::cell::RefCell::new(None),
            selects: std::cell::Cell::new(0),
        });
        let bridge: Rc<dyn PlayerBridge> = fake;
        (Run::with_bridge(w, Some(bridge)).unwrap(), pawn, dir)
    }

    // Off: `tick` and `bleed` both expire the armed protection timer once TimeSeconds passes its 2.0s duration.
    let (mut run, pawn, _dir) = arm_bridge_run(ParityMode::Off);
    crate::protection_timer::enable_protection_timer(&mut run.world().vm, pawn).unwrap();
    let floor = crate::protection_timer::minimum_health_maintained(&run.world().vm, pawn).unwrap();
    assert!(crate::protection_timer::is_protection_timer_active(&run.world().vm, pawn).unwrap());
    run.apply("tick:1.0");
    assert_eq!(run.errors(), Vec::<String>::new());
    assert!(crate::protection_timer::is_protection_timer_active(&run.world().vm, pawn).unwrap(), "not due yet");
    run.apply("tick:1.1");
    assert_eq!(run.errors(), Vec::<String>::new());
    assert!(!crate::protection_timer::is_protection_timer_active(&run.world().vm, pawn).unwrap(), "expired by tick");
    assert_eq!(crate::protection_timer::minimum_health_maintained(&run.world().vm, pawn).unwrap(), floor);

    // Re-arm and expire through `bleed`.
    crate::protection_timer::enable_protection_timer(&mut run.world().vm, pawn).unwrap();
    assert!(crate::protection_timer::is_protection_timer_active(&run.world().vm, pawn).unwrap());
    run.apply("bleed:1.0:0.5");
    assert_eq!(run.errors(), Vec::<String>::new());
    assert!(crate::protection_timer::is_protection_timer_active(&run.world().vm, pawn).unwrap(), "not due yet");
    run.apply("bleed:1.5:0.5");
    assert_eq!(run.errors(), Vec::<String>::new());
    assert!(!crate::protection_timer::is_protection_timer_active(&run.world().vm, pawn).unwrap(), "expired by bleed");

    // Reference: `tick` and `bleed` leave actor timers untouched.
    let (mut run_ref, pawn_ref, _dir_ref) = arm_bridge_run(ParityMode::Reference);
    let cb = run_ref.world().vm.space.names.intern(crate::protection_timer::TIMER_CALLBACK);
    ow_world::timers::timers_of(&run_ref.world().vm).unwrap().borrow_mut().set(pawn_ref, 2.0, false, cb, pawn_ref);
    set(&mut run_ref.world().vm, pawn_ref, "bIsProtectionTimerActive", Value::Bool(true)).unwrap();
    run_ref.apply("tick:3.0");
    run_ref.apply("bleed:3.0:0.5");
    assert!(crate::protection_timer::is_protection_timer_active(&run_ref.world().vm, pawn_ref).unwrap());
}

/// Review r2 (#825), finding 1: Reference `tick` does not call `bridge_pawn` before `update_experience_pool`.
#[test]
fn reference_tick_does_not_fetch_bridge_pawn_before_experience_update() {
    struct OrderBridge {
        inner: Rc<FakeBridge>,
        order: Rc<std::cell::RefCell<Vec<&'static str>>>,
    }
    impl PlayerBridge for OrderBridge {
        fn player_controller(&self) -> ObjRef { self.inner.player_controller() }
        fn player_pawn(&self, vm: &mut Vm) -> Result<ObjRef, VmError> {
            self.order.borrow_mut().push("player_pawn");
            self.inner.player_pawn(vm)
        }
        fn set_player_experience(&self, vm: &mut Vm, l: i32, e: i64) -> Result<(), VmError> {
            self.inner.set_player_experience(vm, l, e)
        }
        fn update_experience_pool(&self, vm: &mut Vm) -> Result<(), VmError> {
            self.order.borrow_mut().push("update_experience_pool");
            self.inner.update_experience_pool(vm)
        }
        fn take_gains(&self) -> Vec<BridgeGain> { self.inner.take_gains() }
        fn player_level(&self, vm: &Vm) -> Result<i32, VmError> { self.inner.player_level(vm) }
        fn experience_pool(&self) -> f32 { self.inner.experience_pool() }
        fn errors(&self) -> Vec<String> { self.inner.errors() }
        fn player_class(&self, vm: &mut Vm) -> Result<Option<ObjRef>, VmError> { self.inner.player_class(vm) }
        fn select_player_class(&self, vm: &mut Vm) -> Result<(), VmError> { self.inner.select_player_class(vm) }
    }
    let (run_base, fake, _dir) = bridged(ParityMode::Reference, false);
    let order = Rc::new(std::cell::RefCell::new(Vec::new()));
    let ob: Rc<dyn PlayerBridge> = Rc::new(OrderBridge { inner: fake, order: order.clone() });
    let mut run = Run::with_bridge(run_base.world, Some(ob)).unwrap();
    run.apply("tick:1.0");
    assert!(run.errors().is_empty(), "{:?}", run.errors());
    assert_eq!(order.borrow().first().copied(), Some("update_experience_pool"), "{:?}", *order.borrow());
}

/// Review r2 (#825), finding 2: `bleed` runs the injured-state `Tick` before a due timer callback.
#[test]
fn bleed_runs_injured_tick_before_due_bridge_timer() {
    use ow_object::heap::Origin;
    use ow_vm::api::FunctionDecl;

    let (mut w, _dir) = world_with(ParityMode::Off, vec![("ToyInjured.upk", fixture::toy_injured())]);
    let order = Rc::new(std::cell::RefCell::new(Vec::<&'static str>::new()));
    let (info, controller, pawn) = {
        let vm = &mut w.vm;
        let base = vm.find_class("ToyInjured.ToyInjuredPawn").unwrap();
        let sub = vm.space.classes.define("Test.AutoRevivePawn", Some(base), vec![]).unwrap();
        let f = FunctionDecl::native(
            ow_core::ObjectPath::parse("Test.AutoRevivePawn.CheckShouldBeAutoRevived").unwrap(),
            "Test.AutoRevivePawn.CheckShouldBeAutoRevived",
        )
        .with_owner(sub);
        let fid = vm.declare_function(f).unwrap();
        vm.declare_method(sub, "CheckShouldBeAutoRevived", None, fid).unwrap();
        let info = make(vm, "Engine.WorldInfo");
        let controller = make(vm, "WillowGame.WillowPlayerController");
        let pri = make(vm, "WillowGame.WillowPlayerReplicationInfo");
        set(vm, controller, "PlayerReplicationInfo", Value::Object(Some(pri))).unwrap();
        set(vm, pri, "Owner", Value::Object(Some(controller))).unwrap();
        let pawn = vm.space.alloc(sub, "AutoPawn", None, Origin::Runtime).unwrap();
        set(vm, pawn, "Controller", Value::Object(Some(controller))).unwrap();
        set(vm, pawn, "TotalBleedoutTime", Value::Float(1.0)).unwrap();
        set(vm, pawn, "NumSuccessiveInjuries", Value::Float(1.0)).unwrap();
        let o1 = order.clone();
        vm.override_script(
            "ToyInjured.ToyInjuredPawn.Tick",
            Rc::new(move |_| {
                o1.borrow_mut().push("Tick");
                Ok(Value::None)
            }),
        )
        .unwrap();
        let o2 = order.clone();
        vm.register_native_for(
            fid,
            Rc::new(move |c| {
                o2.borrow_mut().push("CheckShouldBeAutoRevived");
                c.vm.space.heap.get_mut(pawn)?.state = None;
                Ok(Value::None)
            }),
        )
        .unwrap();
        let injured_state = vm.space.names.intern("Injured");
        vm.space.heap.get_mut(pawn).unwrap().state = Some(injured_state);
        let cb = vm.space.names.intern("CheckShouldBeAutoRevived");
        ow_world::timers::timers_of(vm).unwrap().borrow_mut().set(pawn, 0.1, false, cb, pawn);
        (info, controller, pawn)
    };
    w.actors().borrow_mut().place_world_info(info).unwrap();
    let fake = Rc::new(FakeBridge {
        controller,
        pawn,
        class: None,
        level: std::cell::Cell::new(1),
        pool: Rc::new(std::cell::Cell::new(0.0f32)),
        set: std::cell::RefCell::new(Vec::new()),
        select_stop: std::cell::RefCell::new(None),
        selects: std::cell::Cell::new(0),
    });
    let mut run = Run::with_bridge(w, Some(fake)).unwrap();
    run.apply("bleed:0.25:0.25");
    assert!(run.errors().is_empty(), "{:?}", run.errors());
    assert_eq!(*order.borrow(), vec!["Tick", "CheckShouldBeAutoRevived"]);
    assert!(run.rows.contains_key("down.second_wind_health.1"));
}

/// Review r2 (#825), finding 3: when script arms `ShowRespawnDialog` as a pawn timer in Off, it charges once and
/// captures one accurate `Fee` row whether the timer is shorter or longer than the 11.8 s fallback.
#[test]
fn bleed_charges_respawn_fee_once_when_script_arms_show_respawn_dialog_timer() {
    for delay in [2.0f32, 14.0f32] {
        let (mut run, fake, _dir) = bridged_with(ParityMode::Off, false, "ToyInjured.ToyInjuredPawn");
        let pawn = fake.pawn;
        let controller = fake.controller;
        let respawn_calls = Rc::new(std::cell::Cell::new(0u32));
        {
            let vm = &mut run.world().vm;
            let num = |vm: &mut Vm, o: ObjRef, n: &str| number(&get(vm, o, n).unwrap().unwrap());
            vm.override_script(
                "ToyInjured.ToyInjuredPawn.SwitchToSidearm",
                Rc::new(move |c| {
                    set(c.vm, pawn, "InjuredState", Value::Byte(2))?;
                    set(c.vm, pawn, "flInjuredTargetedTime", Value::Float(0.0))?;
                    Ok(Value::None)
                }),
            )
            .unwrap();
            vm.override_script(
                "ToyInjured.ToyInjuredPawn.Tick",
                Rc::new(move |c| {
                    let dt = number(c.arg(0)?) as f32;
                    if num(c.vm, pawn, "InjuredState") == 2.0 {
                        let fl = num(c.vm, pawn, "flInjuredTargetedTime") as f32 + dt;
                        set(c.vm, pawn, "flInjuredTargetedTime", Value::Float(fl))?;
                        if f64::from(fl) >= num(c.vm, pawn, "TotalBleedoutTime")
                            && num(c.vm, pawn, "InjuredDeadState") == 0.0
                        {
                            set(c.vm, pawn, "InjuredDeadState", Value::Byte(1))?;
                        }
                    }
                    Ok(Value::None)
                }),
            )
            .unwrap();
            vm.override_script(
                "ToyInjured.ToyInjuredPawn.InjuredDeathAnimDone",
                Rc::new(move |c| {
                    set(c.vm, pawn, "InjuredDeadState", Value::Byte(4))?;
                    set(c.vm, pawn, "bInjuredDeadCameraActive", Value::Bool(true))?;
                    Ok(Value::None)
                }),
            )
            .unwrap();
            let views = Rc::new(std::cell::Cell::new(0));
            vm.override_script(
                "ToyInjured.ToyInjuredPawn.CalcInjuredDeadCamera",
                Rc::new(move |c| {
                    views.set(views.get() + 1);
                    if views.get() == 3 {
                        set(c.vm, pawn, "bInjuredDeadCameraActive", Value::Bool(false))?;
                        c.vm.space.heap.get_mut(pawn)?.state = None;
                        let cb = c.vm.space.names.intern("ShowRespawnDialog");
                        ow_world::timers::timers_of(c.vm)?.borrow_mut().set(pawn, delay, false, cb, pawn);
                    }
                    Ok(Value::None)
                }),
            )
            .unwrap();
            let calls = respawn_calls.clone();
            vm.override_script(
                "ToyInjured.ToyInjuredPawn.ShowRespawnDialog",
                Rc::new(move |c| {
                    calls.set(calls.get() + 1);
                    let info = object(c.vm, controller, "PlayerReplicationInfo")?.unwrap();
                    let cash = crate::down::currency_on_hand(c.vm, info, 0)?;
                    crate::down::set_currency_on_hand(c.vm, info, 0, cash - 100)?;
                    Ok(Value::None)
                }),
            )
            .unwrap();
            set(vm, pawn, "TotalBleedoutTime", Value::Float(1.0)).unwrap();
            set(vm, pawn, "NumSuccessiveInjuries", Value::Float(1.0)).unwrap();
        }
        run.apply("cash:500");
        let injured_state = run.world().vm.space.names.intern("Injured");
        run.world().vm.space.heap.get_mut(pawn).unwrap().state = Some(injured_state);
        run.apply("bleed:25:0.25");
        assert!(run.errors().is_empty(), "delay={delay}: {:?}", run.errors());
        assert_eq!(respawn_calls.get(), 1, "delay={delay}: ShowRespawnDialog must run exactly once");
        let info = object(&mut run.world().vm, controller, "PlayerReplicationInfo").unwrap().unwrap();
        assert_eq!(crate::down::currency_on_hand(&mut run.world().vm, info, 0).unwrap(), 400, "delay={delay}");
        assert_eq!(run.fee_rows.len(), 1, "delay={delay}: {:?}", run.fee_rows);
        assert_eq!(run.fee_rows[0].injury, "1");
        assert_eq!(run.fee_rows[0].cash, 500);
        assert_eq!(run.fee_rows[0].charged, 100);
    }
}

/// Sol r2 (#986): `respawn_dialog_timer` shares `ow_world::timers::off_firings` with `update_pass`:
/// - a negative-rate one-shot `ShowRespawnDialog` timer fires once, records one `Fee` row, and clears `respawn_at` so
///   the 11.8 s fallback does not fire again;
/// - an overflowing positive-rate looping timer (`trunc_i32(Count / Rate) <= 0`, 0 callbacks) records no `Fee` row
///   and leaves `respawn_at` uncleared.
#[test]
fn respawn_dialog_timer_handles_negative_oneshot_and_overflowing_loop_in_off() {
    let setup = |rate: f32, looping: bool| {
        let (mut run, fake, dir) = bridged_with(ParityMode::Off, false, "ToyInjured.ToyInjuredPawn");
        let pawn = fake.pawn;
        let controller = fake.controller;
        let respawn_calls = Rc::new(std::cell::Cell::new(0u32));
        {
            let vm = &mut run.world().vm;
            let num = |vm: &mut Vm, o: ObjRef, n: &str| number(&get(vm, o, n).unwrap().unwrap());
            vm.override_script(
                "ToyInjured.ToyInjuredPawn.SwitchToSidearm",
                Rc::new(move |c| {
                    set(c.vm, pawn, "InjuredState", Value::Byte(2))?;
                    set(c.vm, pawn, "flInjuredTargetedTime", Value::Float(0.0))?;
                    Ok(Value::None)
                }),
            )
            .unwrap();
            vm.override_script(
                "ToyInjured.ToyInjuredPawn.Tick",
                Rc::new(move |c| {
                    let dt = number(c.arg(0)?) as f32;
                    if num(c.vm, pawn, "InjuredState") == 2.0 {
                        let fl = num(c.vm, pawn, "flInjuredTargetedTime") as f32 + dt;
                        set(c.vm, pawn, "flInjuredTargetedTime", Value::Float(fl))?;
                        if f64::from(fl) >= num(c.vm, pawn, "TotalBleedoutTime")
                            && num(c.vm, pawn, "InjuredDeadState") == 0.0
                        {
                            set(c.vm, pawn, "InjuredDeadState", Value::Byte(1))?;
                        }
                    }
                    Ok(Value::None)
                }),
            )
            .unwrap();
            vm.override_script(
                "ToyInjured.ToyInjuredPawn.InjuredDeathAnimDone",
                Rc::new(move |c| {
                    set(c.vm, pawn, "InjuredDeadState", Value::Byte(4))?;
                    set(c.vm, pawn, "bInjuredDeadCameraActive", Value::Bool(true))?;
                    Ok(Value::None)
                }),
            )
            .unwrap();
            let views = Rc::new(std::cell::Cell::new(0));
            vm.override_script(
                "ToyInjured.ToyInjuredPawn.CalcInjuredDeadCamera",
                Rc::new(move |c| {
                    views.set(views.get() + 1);
                    if views.get() == 3 {
                        set(c.vm, pawn, "bInjuredDeadCameraActive", Value::Bool(false))?;
                        c.vm.space.heap.get_mut(pawn)?.state = None;
                        let cb = c.vm.space.names.intern("ShowRespawnDialog");
                        ow_world::timers::timers_of(c.vm)?.borrow_mut().set(pawn, rate, looping, cb, pawn);
                    }
                    Ok(Value::None)
                }),
            )
            .unwrap();
            let calls = respawn_calls.clone();
            vm.override_script(
                "ToyInjured.ToyInjuredPawn.ShowRespawnDialog",
                Rc::new(move |c| {
                    calls.set(calls.get() + 1);
                    let info = object(c.vm, controller, "PlayerReplicationInfo")?.unwrap();
                    let cash = crate::down::currency_on_hand(c.vm, info, 0)?;
                    crate::down::set_currency_on_hand(c.vm, info, 0, cash - 100)?;
                    Ok(Value::None)
                }),
            )
            .unwrap();
            set(vm, pawn, "TotalBleedoutTime", Value::Float(1.0)).unwrap();
            set(vm, pawn, "NumSuccessiveInjuries", Value::Float(1.0)).unwrap();
        }
        run.apply("cash:500");
        let injured_state = run.world().vm.space.names.intern("Injured");
        run.world().vm.space.heap.get_mut(pawn).unwrap().state = Some(injured_state);
        (run, controller, respawn_calls, dir)
    };

    // 1. Negative-rate one-shot: fires once, records 1 Fee row, and clears respawn_at so fallback never fires again.
    let (mut run_neg, ctrl_neg, calls_neg, _dir_neg) = setup(-1.0, false);
    run_neg.apply("bleed:25:0.25");
    assert!(run_neg.errors().is_empty(), "{:?}", run_neg.errors());
    assert_eq!(calls_neg.get(), 1, "negative-rate one-shot must run ShowRespawnDialog once without fallback rerun");
    assert!(run_neg.respawn_at < 0.0, "fallback respawn_at must be cleared");
    assert_eq!(run_neg.fee_rows.len(), 1, "{:?}", run_neg.fee_rows);
    assert_eq!(run_neg.fee_rows[0].cash, 500);
    assert_eq!(run_neg.fee_rows[0].charged, 100);
    let info_neg = object(&mut run_neg.world().vm, ctrl_neg, "PlayerReplicationInfo").unwrap().unwrap();
    assert_eq!(crate::down::currency_on_hand(&mut run_neg.world().vm, info_neg, 0).unwrap(), 400);

    // 2. Overflowing positive-rate loop (Rate = 2^-31, delta = 1.0 -> trunc_i32 == i32::MIN <= 0): 0 callbacks,
    //    no Fee row recorded, currency untouched, and fallback respawn_at left set (>= 0.0).
    let overflow_rate = 1.0_f32 / 2_147_483_648.0_f32;
    let (mut run_ovf, ctrl_ovf, calls_ovf, _dir_ovf) = setup(overflow_rate, true);
    run_ovf.apply("bleed:8:1.0");
    assert!(run_ovf.errors().is_empty(), "{:?}", run_ovf.errors());
    assert_eq!(calls_ovf.get(), 0, "overflowing loop must fire 0 ShowRespawnDialog callbacks");
    assert!(run_ovf.fee_rows.is_empty(), "overflowing loop must record no Fee row: {:?}", run_ovf.fee_rows);
    assert!(run_ovf.respawn_at >= 0.0, "overflowing loop must not clear fallback respawn_at");
    let info_ovf = object(&mut run_ovf.world().vm, ctrl_ovf, "PlayerReplicationInfo").unwrap().unwrap();
    assert_eq!(crate::down::currency_on_hand(&mut run_ovf.world().vm, info_ovf, 0).unwrap(), 500);
}

/// Review r2 (#825), finding 4: if an earlier timer callback writes and a later callback returns an unprefixed
/// `NotYet`, `update_bridge_timers` marks it with `after_partial_writes` (preserving kind and record) and `Run::apply`
/// latches its sticky stop.
#[test]
fn timer_pass_marks_not_yet_after_partial_writes_and_latches_sticky_stop() {
    use ow_core::notyet::PARTIAL_WRITES_PREFIX;
    use ow_core::{Missing, NotYet};
    use ow_object::heap::Origin;
    use ow_vm::api::FunctionDecl;

    let (mut w, _dir) = world_with(ParityMode::Off, vec![("ToyInjured.upk", fixture::toy_injured())]);
    let (info, controller, pawn) = {
        let vm = &mut w.vm;
        let base = vm.find_class("ToyInjured.ToyInjuredPawn").unwrap();
        let sub = vm.space.classes.define("Test.StickyTimerPawn", Some(base), vec![]).unwrap();
        let f1 = FunctionDecl::native(
            ow_core::ObjectPath::parse("Test.StickyTimerPawn.TimerWriteFirst").unwrap(),
            "Test.StickyTimerPawn.TimerWriteFirst",
        )
        .with_owner(sub);
        let id1 = vm.declare_function(f1).unwrap();
        vm.declare_method(sub, "TimerWriteFirst", None, id1).unwrap();
        let f2 = FunctionDecl::native(
            ow_core::ObjectPath::parse("Test.StickyTimerPawn.TimerStopSecond").unwrap(),
            "Test.StickyTimerPawn.TimerStopSecond",
        )
        .with_owner(sub);
        let id2 = vm.declare_function(f2).unwrap();
        vm.declare_method(sub, "TimerStopSecond", None, id2).unwrap();
        let info = make(vm, "Engine.WorldInfo");
        let controller = make(vm, "WillowGame.WillowPlayerController");
        let pri = make(vm, "WillowGame.WillowPlayerReplicationInfo");
        set(vm, controller, "PlayerReplicationInfo", Value::Object(Some(pri))).unwrap();
        set(vm, pri, "Owner", Value::Object(Some(controller))).unwrap();
        let pawn = vm.space.alloc(sub, "StickyPawn", None, Origin::Runtime).unwrap();
        set(vm, pawn, "Controller", Value::Object(Some(controller))).unwrap();
        vm.register_native_for(
            id1,
            Rc::new(move |c| {
                set(c.vm, pawn, "HealthVar", Value::Float(42.0))?;
                Ok(Value::None)
            }),
        )
        .unwrap();
        vm.register_native_for(
            id2,
            Rc::new(|_| Err(NotYet::not_ported("cb2 unported stop", "TIMER_TEST_REC").into())),
        )
        .unwrap();
        let n1 = vm.space.names.intern("TimerWriteFirst");
        let n2 = vm.space.names.intern("TimerStopSecond");
        let timers = ow_world::timers::timers_of(vm).unwrap();
        let mut t = timers.borrow_mut();
        t.set(pawn, 0.5, false, n1, pawn);
        t.set(pawn, 0.5, false, n2, pawn);
        (info, controller, pawn)
    };
    w.actors().borrow_mut().place_world_info(info).unwrap();
    let fake = Rc::new(FakeBridge {
        controller,
        pawn,
        class: None,
        level: std::cell::Cell::new(1),
        pool: Rc::new(std::cell::Cell::new(0.0f32)),
        set: std::cell::RefCell::new(Vec::new()),
        select_stop: std::cell::RefCell::new(None),
        selects: std::cell::Cell::new(0),
    });
    let mut run = Run::with_bridge(w, Some(fake)).unwrap();
    run.apply("tick:1.0");
    assert_eq!(get(&mut run.world().vm, pawn, "HealthVar").unwrap(), Some(Value::Float(42.0)));
    match &run.class_switch_stop {
        Some(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted, "{n}");
            assert_eq!(n.record, "TIMER_TEST_REC", "{n}");
            assert_eq!(n.what, format!("{PARTIAL_WRITES_PREFIX}cb2 unported stop"), "{n}");
        }
        other => panic!("expected latched NotYet after partial writes, got {other:?}"),
    }
    let time_when_stopped = run.world_now().unwrap();
    run.apply("tick:5.0");
    assert_eq!(run.world_now().unwrap(), time_when_stopped, "sticky stop blocks subsequent steps");
}

/// NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md section 7, items 7 & 8 (updated in review r1 of #830 with production
/// `WorldController` / `ControllerPool` queries from #822):
/// - On an Off combat world (including with a pre-existing map-spawned local player already at `ControllerList` head),
///   `spawn:` (AI mind) and `player:` (extra player controller) prepend newest-first without dropping the existing
///   head and log the literal approved harness-join line (`UNVERIFIED`). Reference leaves `ControllerList` untouched.
/// - With `links5_13_14::install_queries` active, `EngineQuery::WorldController` returns `[extra_player, mind,
///   map_player]` at indices `0..=2` and `None` at index `3`, and `EngineQuery::ControllerPool` skips the AI `mind`
///   (`Ok(None)`).
/// - `player:` and `spawn:` steps encountering an unloaded link in `ControllerList` return `NotRead` carrying the
///   partial-writes prefix (preserving `Missing::NotRead` and `RECORD_CONTROLLER_JOIN`) and latch `Run::sticky_stop`.
#[test]
fn controller_list_joins_across_combat_steps_and_marks_unloaded_link_sticky() {
    use ow_attr::api::{AttrWorld, EngineQuery};
    use ow_world::actors::{RECORD_CONTROLLER_JOIN, WorldList, list_members};

    const EXPECTED_SUFFIX: &str = " joins WorldInfo.ControllerList at its harness spawn, as the game's controller \
         post-begin-play step does (UNVERIFIED)";

    // 1. Pre-existing map-spawned player head + spawn: (AI mind) + player: (extra player) in Off -> newest first.
    let (mut run, _dir) = fresh(ParityMode::Off);
    crate::links5_13_14::install_queries(&mut run.world().vm).unwrap();
    let wi = run.world().actors().borrow().world_info().expect("placed WorldInfo");
    let map_player = {
        let vm = &mut run.world().vm;
        let cls = vm.find_class("WillowGame.WillowPlayerController").unwrap();
        let c = ow_vm::interp::instantiate_from_defaults(vm, cls).unwrap();
        assert!(ow_world::actors::join_controller(vm, c).unwrap());
        c
    };
    run.apply("spawn:ToyPawns/Pawn_Armored:4");
    assert_eq!(run.errors(), Vec::<String>::new());
    let mind = run.pawns[0].enemy.mind;
    assert_eq!(
        list_members(&run.world().vm.space, wi, WorldList::Controllers).unwrap(),
        vec![mind, map_player],
        "AI mind prepended ahead of map-spawned local player"
    );
    let obj_path = |space: &ow_object::heap::ObjectSpace, o: ObjRef| -> String {
        let mut parts = Vec::new();
        let mut cur = Some(o);
        while let Some(c) = cur {
            let x = space.heap.get(c).unwrap();
            parts.push(space.names.text(x.name).into_owned());
            cur = x.outer;
        }
        parts.reverse();
        parts.join(".")
    };
    let expected_mind_line = format!(
        "harness input: {}{EXPECTED_SUFFIX}",
        obj_path(&run.world().vm.space, mind)
    );
    assert!(
        run.world().vm.log.contains(&expected_mind_line),
        "expected exact harness join line {expected_mind_line:?} in {:?}",
        run.world().vm.log
    );

    run.apply("player:5");
    assert_eq!(run.errors(), Vec::<String>::new());
    let extra_player = run.players[0].controller;
    assert_eq!(
        list_members(&run.world().vm.space, wi, WorldList::Controllers).unwrap(),
        vec![extra_player, mind, map_player],
        "extra player prepended ahead of mind and map-spawned local player"
    );
    let expected_player_line = format!(
        "harness input: {}{EXPECTED_SUFFIX}",
        obj_path(&run.world().vm.space, extra_player)
    );
    assert!(
        run.world().vm.log.contains(&expected_player_line),
        "expected exact harness join line {expected_player_line:?} in {:?}",
        run.world().vm.log
    );
    assert_eq!(
        run.world()
            .vm
            .log
            .iter()
            .filter(|l| **l == expected_mind_line || **l == expected_player_line)
            .count(),
        2,
        "harness join logged once each for mind and extra player"
    );

    // Production `WorldController` queries at indices 0..=3 and `ControllerPool` skipping the AI mind even though
    // the mind's ResourcePoolManager has a mapped health pool.
    {
        let vm = &mut run.world().vm;
        assert_eq!(
            vm.engine_query(EngineQuery::WorldController { index: 0 }, extra_player).unwrap(),
            Some(extra_player),
            "index 0 is newest (extra_player)"
        );
        assert_eq!(
            vm.engine_query(EngineQuery::WorldController { index: 1 }, extra_player).unwrap(),
            Some(mind),
            "index 1 is AI mind"
        );
        assert_eq!(
            vm.engine_query(EngineQuery::WorldController { index: 2 }, extra_player).unwrap(),
            Some(map_player),
            "index 2 is map-spawned local player"
        );
        assert_eq!(
            vm.engine_query(EngineQuery::WorldController { index: 3 }, extra_player).unwrap(),
            None,
            "index 3 past end"
        );
        let Some(Value::Object(Some(mind_mgr))) = crate::hit::access::get(vm, mind, "ResourcePoolManager").unwrap() else {
            panic!("AI mind must have a ResourcePoolManager");
        };
        let mind_pool = (0..ow_world::pools::POOL_SLOTS)
            .find_map(|i| ow_world::pools::slot(&vm.space, mind_mgr, i).unwrap())
            .expect("AI mind must have a mapped health pool");
        let Some(Value::Object(Some(pool_def))) = crate::hit::access::get(vm, mind_pool, "Definition").unwrap() else {
            panic!("mind health pool must have a Definition");
        };
        let Some(Value::Object(Some(health_res))) = crate::hit::access::get(vm, pool_def, "Resource").unwrap() else {
            panic!("mind health pool Definition must have a Resource");
        };
        assert_eq!(
            ow_world::pools::existing_pool(vm, mind_mgr, health_res).unwrap().data,
            Some(mind_pool),
            "sanity: AI mind's ResourcePoolManager actually maps health_res to mind_pool"
        );
        assert_eq!(
            vm.engine_query(EngineQuery::ControllerPool { resource: health_res }, mind).unwrap(),
            None,
            "ControllerPool skips AI mind (not a PlayerController) even for its mapped health resource"
        );
    }

    // 2. Reference leaves ControllerList untouched and logs no harness-join line.
    let (mut r_run, _r_dir) = fresh(ParityMode::Reference);
    let r_wi = r_run.world().actors().borrow().world_info().expect("placed WorldInfo");
    r_run.apply("spawn:ToyPawns/Pawn_Armored:4");
    r_run.apply("player:5");
    assert_eq!(r_run.errors(), Vec::<String>::new());
    assert!(list_members(&r_run.world().vm.space, r_wi, WorldList::Controllers).unwrap().is_empty());
    assert!(!r_run.world().vm.log.iter().any(|l| l.contains("joins WorldInfo.ControllerList")));

    // 3. `player:` encountering an unloaded link in ControllerList -> NotRead + partial-writes prefix + sticky stop.
    let (mut p_run, _p_dir) = fresh(ParityMode::Off);
    let p_wi = p_run.world().actors().borrow().world_info().expect("placed WorldInfo");
    {
        let vm = &mut p_run.world().vm;
        let ctrl_cls = vm.find_class("Engine.Controller").unwrap();
        let lazy = vm.space.alloc_stand_in(ctrl_cls, "LazyHead", ow_object::heap::Origin::Default { class: ctrl_cls }).unwrap();
        crate::hit::access::set(vm, p_wi, "ControllerList", Value::Object(Some(lazy))).unwrap();
    }
    p_run.apply("player:5");
    match p_run.sticky_stop() {
        Some(VmError::NotYet(n)) => {
            assert_eq!(n.missing, ow_core::Missing::NotRead);
            assert_eq!(n.record, RECORD_CONTROLLER_JOIN);
            assert!(ow_core::notyet::is_partial_writes(&n.what), "{n}");
        }
        other => panic!("expected sticky NotRead after partial writes on player:, got {other:?}"),
    }
    p_run.apply("tick:0.1");
    assert!(
        p_run.results.last().unwrap().contains("stopped after partial writes"),
        "later step blocked after player: sticky stop: {:?}",
        p_run.results.last()
    );

    // 4. `spawn:` encountering an unloaded link in ControllerList -> NotRead + partial-writes prefix + sticky stop.
    let (mut s_run, _s_dir) = fresh(ParityMode::Off);
    let s_wi = s_run.world().actors().borrow().world_info().expect("placed WorldInfo");
    {
        let vm = &mut s_run.world().vm;
        let ctrl_cls = vm.find_class("Engine.Controller").unwrap();
        let lazy = vm.space.alloc_stand_in(ctrl_cls, "LazyHead", ow_object::heap::Origin::Default { class: ctrl_cls }).unwrap();
        crate::hit::access::set(vm, s_wi, "ControllerList", Value::Object(Some(lazy))).unwrap();
    }
    s_run.apply("spawn:ToyPawns/Pawn_Armored:4");
    match s_run.sticky_stop() {
        Some(VmError::NotYet(n)) => {
            assert_eq!(n.missing, ow_core::Missing::NotRead);
            assert_eq!(n.record, RECORD_CONTROLLER_JOIN);
            assert!(ow_core::notyet::is_partial_writes(&n.what), "{n}");
        }
        other => panic!("expected sticky NotRead after partial writes on spawn:, got {other:?}"),
    }
    s_run.apply("tick:0.1");
    assert!(
        s_run.results.last().unwrap().contains("stopped after partial writes"),
        "later step blocked after spawn: sticky stop: {:?}",
        s_run.results.last()
    );
}

/// Review r1 (#830, MED 4): `hit::spawn_player` sets the controller's `Role` and `WorldInfo` and immediately joins it
/// into `WorldInfo.ControllerList` BEFORE writing the pawn's `Role` and `WorldInfo`, so a pawn field failure does not
/// prevent the controller join (`NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md` section 4.2).
#[test]
fn spawn_player_joins_controller_before_writing_pawn_role_and_world_info() {
    use ow_package::testkit::reflect::Declarations;
    use ow_world::actors::{Actors, WorldList, list_members};

    let core = {
        let mut d = Declarations::new(&[]);
        let obj = d.cls("Object", 0);
        d.cls("Package", obj);
        d.build()
    };
    let engine = {
        let mut d = Declarations::new(&["Byte", "Object", "Bool"]);
        let cp = d.p.add_import("Core", "Package", 0, "Core");
        let obj = d.p.add_import("Core", "Class", cp, "Object");
        let actor = d.cls("Actor", obj);
        d.prop("Byte", actor, "Role", 0);
        d.prop("Object", actor, "WorldInfo", obj);
        d.prop("Bool", actor, "bDeleteMe", 0);
        let wi = d.cls("WorldInfo", actor);
        d.prop("Object", wi, "ControllerList", obj);
        let ctrl = d.cls("Controller", actor);
        d.prop("Object", ctrl, "NextController", obj);
        d.prop("Object", ctrl, "PlayerReplicationInfo", obj);
        d.prop("Object", ctrl, "Pawn", obj);
        d.build()
    };
    let willow = {
        let mut d = Declarations::new(&["Int", "Object"]);
        let cp = d.p.add_import("Core", "Package", 0, "Core");
        let obj = d.p.add_import("Core", "Class", cp, "Object");
        let ep = d.p.add_import("Core", "Package", 0, "Engine");
        let ctrl = d.p.add_import("Core", "Class", ep, "Controller");
        d.cls("WillowPlayerController", ctrl);
        // Deliberately omit `Role` / `WorldInfo` on `WillowPlayerPawn` (deriving directly from `Core.Object`) so
        // writing pawn `Role` fails AFTER the controller join.
        d.cls("WillowPlayerPawn", obj);
        let pri = d.cls("WillowPlayerReplicationInfo", obj);
        d.prop("Int", pri, "ExpLevel", 0);
        d.build()
    };
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-spawn-player-order-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let _guard = Dir(dir.clone());
    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Core.upk", core.as_slice()),
            ("Engine.upk", engine.as_slice()),
            ("WillowGame.upk", willow.as_slice()),
        ],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    crate::hit::Pack.register(&mut vm).unwrap();
    let actor = vm.find_class("Engine.Actor").unwrap();
    let wi_cls = vm.find_class("Engine.WorldInfo").unwrap();
    let wi = vm.instantiate(wi_cls, "WorldInfo_0").unwrap();
    let mut actors = Actors::new(actor);
    actors.place_world_info(wi).unwrap();
    vm.add_service(actors).unwrap();
    crate::hit::with_state(&vm, |s| {
        s.world = Some(wi);
        s.authority = 3;
    })
    .unwrap();

    let err = crate::hit::spawn_player(&mut vm, 5).unwrap_err();
    assert!(
        matches!(&err, VmError::Script { message, .. } if message.contains("Role")),
        "expected failure on missing pawn Role, got {err:?}"
    );
    let members = list_members(&vm.space, wi, WorldList::Controllers).unwrap();
    assert_eq!(members.len(), 1, "controller already joined before pawn Role/WorldInfo write failed");
    assert!(
        vm.log.iter().any(|l| {
            l.starts_with("harness input: ")
                && l.ends_with(
                    " joins WorldInfo.ControllerList at its harness spawn, as the game's controller \
                     post-begin-play step does (UNVERIFIED)",
                )
        }),
        "expected literal harness join log line: {:?}",
        vm.log
    );
}


/// Regression (Sol r1 MED 2): `TryFullBodyGib` raising `OnDeathGib` through `run::raise_behavior_event` carries
/// `InstigatedBy` into the death provider's `BVARLINK_Output` connection-0 object variable.
#[test]
fn try_full_body_gib_on_death_gib_delivers_instigator_to_death_provider() {
    use ow_behavior::registry::{Handler, register};
    use ow_object::ids::PropAddr;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_vm::api::FunctionDecl;
    use packages::{Ev, Seq, Spec, VLink, beh, install, provider_package};

    let death_seq = Seq {
        name: "Death",
        enabled_on_spawn: Some(true),
        events: vec![Ev {
            name: "OnDeathGib",
            enabled: None,
            max: None,
            retrigger: None,
            vars: (0, 1),
            links: (0, 1),
        }],
        behaviors: vec![beh("GibB", "Behavior_ToySame", (0, 0))],
        links: vec![(0, -1, 0.0)],
        variables: vec![("InstigatorVar", "BVAR_Object")],
        vlinks: vec![VLink("InstigatedBy", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };
    let files = install(&[(
        "ToyGibDeath",
        provider_package(&Spec::new("ToyGibDeath", vec![death_seq], vec![])),
    )]);
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-gib-provider-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let _guard = Dir(dir.clone());
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();
    crate::hit::with_state(&vm, |s| {
        s.on_behavior_event = Some(Rc::new(raise_behavior_event));
    })
    .unwrap();

    let core_obj = vm.find_class("Core.Object").unwrap();
    let o = PropKind::Object { class: core_obj };
    let byte = PropKind::Byte { enum_: None };
    let d = |names: &mut ow_object::names::NameTable, n: &str, k: PropKind| PropertyDecl::new(names.intern(n), k);
    let ak_sid = vm
        .space
        .classes
        .define_struct(
            "Engine.AkEvent.AkPlayingInfo",
            None,
            vec![
                d(&mut vm.space.names, "SourceComponent", o.clone()),
                d(&mut vm.space.names, "AkPlayingId", PropKind::Int),
            ],
        )
        .unwrap();
    let wi_cls = vm
        .space
        .classes
        .define("Engine.WorldInfo", Some(core_obj), vec![d(&mut vm.space.names, "NetMode", byte)])
        .unwrap();
    let dd_cls = vm
        .space
        .classes
        .define(
            "WillowGame.BodyClassDeathDefinition",
            Some(core_obj),
            vec![
                d(&mut vm.space.names, "bCensorGibs", PropKind::Bool),
                d(&mut vm.space.names, "BehaviorProviderDefinition", o.clone()),
            ],
        )
        .unwrap();
    let pawn_cls = vm
        .space
        .classes
        .define(
            "WillowGame.WillowPawn",
            Some(core_obj),
            vec![
                d(&mut vm.space.names, "WorldInfo", o.clone()),
                d(&mut vm.space.names, "MyDeathDef", o.clone()),
                d(&mut vm.space.names, "bGibbed", PropKind::Bool),
                d(&mut vm.space.names, "bDidServerGibPawn", PropKind::Bool),
                d(&mut vm.space.names, "bHidden", PropKind::Bool),
                d(&mut vm.space.names, "bNetDirty", PropKind::Bool),
                d(&mut vm.space.names, "bSkipHiddenReplication", PropKind::Bool),
                d(&mut vm.space.names, "Components", PropKind::Array(Box::new(o.clone()))),
                d(&mut vm.space.names, "DyingScream", PropKind::Struct(ak_sid)),
            ],
        )
        .unwrap();
    let ai_cls = vm
        .space
        .classes
        .define("WillowGame.WillowAIPawn", Some(pawn_cls), vec![])
        .unwrap();
    let check_fn = vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse("WillowGame.WillowPawn.CheckGoToDyingState").unwrap(),
                "WillowPawn.CheckGoToDyingState()",
            )
            .with_owner(pawn_cls),
        )
        .unwrap();
    vm.declare_method(pawn_cls, "CheckGoToDyingState", None, check_fn).unwrap();
    vm.register_native("WillowPawn.CheckGoToDyingState()", Rc::new(|_| Ok(Value::None)))
        .unwrap();

    let bpd = def(&mut vm, "ToyGibDeath");
    let world = vm.space.alloc(wi_cls, "WI", None, ow_object::heap::Origin::Runtime).unwrap();
    let death = vm
        .space
        .alloc(dd_cls, "DeathDef", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    let pawn = vm
        .space
        .alloc(ai_cls, "GibTarget", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    let instigator = vm
        .space
        .alloc(core_obj, "GibInstigator", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    let set_v = |vm: &mut Vm, obj: ObjRef, name: &str, v: Value| {
        let cls = vm.space.heap.get(obj).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.write(obj, PropAddr::scalar(p), v).unwrap();
    };
    set_v(&mut vm, death, "BehaviorProviderDefinition", Value::Object(Some(bpd)));
    set_v(&mut vm, pawn, "WorldInfo", Value::Object(Some(world)));
    set_v(&mut vm, pawn, "MyDeathDef", Value::Object(Some(death)));
    set_v(&mut vm, pawn, "bDidServerGibPawn", Value::Bool(true));

    let seen_instigator: Rc<RefCell<Option<Option<ObjRef>>>> = Rc::new(RefCell::new(None));
    let seen_in = Rc::clone(&seen_instigator);
    register(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(move |_vm, p, _id, _event| {
            let live = p.variables("Death")[0].live;
            *seen_in.borrow_mut() = Some(live);
            Ok(Vec::new())
        }),
    )
    .unwrap();

    assert!(
        crate::bcyl_tail::try_full_body_gib(&mut vm, pawn, 80.0, Some(instigator), None, None).unwrap(),
        "gib must succeed"
    );
    assert_eq!(
        *seen_instigator.borrow(),
        Some(Some(instigator)),
        "OnDeathGib must bind InstigatedBy into the death provider's BVAR_Object output variable"
    );
}

/// Regression (Sol r1 HIGH 1): a post-commit non-`NotYet` failure (`VmError::StepLimit`) in `TryFullBodyGib`'s
/// trailing `CheckGoToDyingState` preserves the `StepLimit` cause AND latches `Run`'s sticky stop so subsequent steps
/// and snapshots do not run against the half-gibbed pawn.
#[test]
fn run_apply_latches_sticky_stop_on_post_commit_gib_step_limit() {
    use ow_object::ids::PropAddr;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_vm::api::FunctionDecl;

    let (mut run, _dir) = fresh(ParityMode::Off);
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    run.apply("player:8");
    assert!(run.errors().is_empty(), "setup errors: {:?}", run.errors());

    // Build a gib-ready synthetic pawn inside `run.world.vm` whose trailing `CheckGoToDyingState` hits `StepLimit`
    // AFTER `bGibbed` and `bHidden` were committed, and trigger it during a `hit:0:10:none` step.
    let gib_pawn = {
        let vm = &mut run.world.vm;
        let actor_cls = vm.find_class("Engine.Actor").unwrap();
        let o = PropKind::Object { class: actor_cls };
        let byte = PropKind::Byte { enum_: None };
        let d = |names: &mut ow_object::names::NameTable, n: &str, k: PropKind| PropertyDecl::new(names.intern(n), k);
        let ak_sid = vm
            .space
            .classes
            .define_struct(
                "Test.GibStepLimitAk",
                None,
                vec![
                    d(&mut vm.space.names, "SourceComponent", o.clone()),
                    d(&mut vm.space.names, "AkPlayingId", PropKind::Int),
                ],
            )
            .unwrap();
        let wi_cls = vm.find_class("Engine.WorldInfo").unwrap();
        let wi = vm.space.alloc(wi_cls, "GibWI", None, ow_object::heap::Origin::Runtime).unwrap();
        let dd_cls = vm
            .space
            .classes
            .define(
                "Test.GibStepLimitDeathDef",
                Some(actor_cls),
                vec![
                    d(&mut vm.space.names, "bCensorGibs", PropKind::Bool),
                    d(&mut vm.space.names, "BehaviorProviderDefinition", o.clone()),
                ],
            )
            .unwrap();
        let willow_pawn = vm.find_class("WillowGame.WillowPawn").unwrap();
        let gib_cls = vm
            .space
            .classes
            .define(
                "Test.GibStepLimitPawn",
                Some(willow_pawn),
                vec![
                    d(&mut vm.space.names, "WorldInfo", o.clone()),
                    d(&mut vm.space.names, "MyDeathDef", o.clone()),
                    d(&mut vm.space.names, "bGibbed", PropKind::Bool),
                    d(&mut vm.space.names, "bDidServerGibPawn", PropKind::Bool),
                    d(&mut vm.space.names, "bHidden", PropKind::Bool),
                    d(&mut vm.space.names, "bNetDirty", PropKind::Bool),
                    d(&mut vm.space.names, "bSkipHiddenReplication", PropKind::Bool),
                    d(&mut vm.space.names, "Components", PropKind::Array(Box::new(o.clone()))),
                    d(&mut vm.space.names, "DyingScream", PropKind::Struct(ak_sid)),
                ],
            )
            .unwrap();
        let check_fn = vm
            .declare_function(
                FunctionDecl::native(
                    ow_core::ObjectPath::parse("Test.GibStepLimitPawn.CheckGoToDyingState").unwrap(),
                    "Test.GibStepLimitPawn.CheckGoToDyingState()",
                )
                .with_owner(gib_cls),
            )
            .unwrap();
        vm.declare_method(gib_cls, "CheckGoToDyingState", None, check_fn).unwrap();
        vm.register_native(
            "Test.GibStepLimitPawn.CheckGoToDyingState()",
            Rc::new(|_| Err(VmError::StepLimit)),
        )
        .unwrap();
        let td_fn = vm
            .declare_function(
                FunctionDecl::native(
                    ow_core::ObjectPath::parse("Test.GibStepLimitPawn.TakeDamage").unwrap(),
                    "Test.GibStepLimitPawn.TakeDamage()",
                )
                .with_owner(gib_cls),
            )
            .unwrap();
        vm.declare_method(gib_cls, "TakeDamage", None, td_fn).unwrap();
        let _ = byte;
        let death = vm.space.alloc(dd_cls, "GibDD", None, ow_object::heap::Origin::Runtime).unwrap();
        let pawn = vm
            .space
            .alloc(gib_cls, "GibStepLimitTarget", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        let set_v = |vm: &mut Vm, obj: ObjRef, name: &str, v: Value| {
            let cls = vm.space.heap.get(obj).unwrap().class;
            let p = vm.space.prop(cls, name).unwrap();
            vm.space.write(obj, PropAddr::scalar(p), v).unwrap();
        };
        set_v(vm, pawn, "WorldInfo", Value::Object(Some(wi)));
        set_v(vm, pawn, "MyDeathDef", Value::Object(Some(death)));
        set_v(vm, pawn, "bDidServerGibPawn", Value::Bool(true));
        vm.register_native(
            "Test.GibStepLimitPawn.TakeDamage()",
            Rc::new(move |c| {
                let me = c.this.unwrap();
                let _ = crate::bcyl_tail::try_full_body_gib(c.vm, me, 80.0, None, None, None)?;
                Ok(Value::None)
            }),
        )
        .unwrap();
        pawn
    };

    run.pawns[0].enemy.pawn = gib_pawn;
    run.apply("hit:0:10::Bullet");

    // 1. Gib state was already committed before trailing CheckGoToDyingState hit StepLimit.
    let read_bool = |vm: &Vm, obj: ObjRef, name: &str| -> Value {
        let cls = vm.space.heap.get(obj).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.read(obj, PropAddr::scalar(p)).unwrap().clone()
    };
    assert_eq!(read_bool(&run.world.vm, gib_pawn, "bGibbed"), Value::Bool(true));
    assert_eq!(read_bool(&run.world.vm, gib_pawn, "bHidden"), Value::Bool(true));

    // 2. Run latched sticky stop preserving the exact StepLimit cause.
    assert!(
        matches!(run.sticky_stop(), Some(VmError::StepLimit)),
        "expected sticky StepLimit stop after post-commit gib failure, got {:?}",
        run.sticky_stop()
    );
    assert!(
        !run.results.last().unwrap().contains("\"state\":"),
        "no state snapshot may run after sticky stop: {:?}",
        run.results.last()
    );

    // 3. Subsequent steps are refused immediately by the latched stop.
    run.apply("seed:1");
    assert!(
        run.results.last().unwrap().contains("step limit"),
        "later step must return latched StepLimit error: {:?}",
        run.results.last()
    );
}

/// Regression (Sol r2 HIGH 1 & MED 2): a post-commit `StepLimit` during a **bridged** `hit` step must NOT be swallowed
/// into `HitReport::default()` by the bridge guard; it must latch `Run`'s sticky stop immediately (skipping step
/// snapshots and later steps), and `Run::report` must invoke zero VM getters after the sticky stop.
#[test]
fn bridged_hit_latches_post_commit_gib_step_limit_and_report_runs_zero_getters() {
    use ow_object::ids::PropAddr;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_vm::api::FunctionDecl;

    let (mut run, _fake, _dir) = bridged(ParityMode::Off, false);
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    assert!(run.errors().is_empty(), "setup errors: {:?}", run.errors());

    let gib_pawn = {
        let vm = &mut run.world.vm;
        let actor_cls = vm.find_class("Engine.Actor").unwrap();
        let o = PropKind::Object { class: actor_cls };
        let d = |names: &mut ow_object::names::NameTable, n: &str, k: PropKind| PropertyDecl::new(names.intern(n), k);
        let ak_sid = vm
            .space
            .classes
            .define_struct(
                "Test.BridgedGibAk",
                None,
                vec![
                    d(&mut vm.space.names, "SourceComponent", o.clone()),
                    d(&mut vm.space.names, "AkPlayingId", PropKind::Int),
                ],
            )
            .unwrap();
        let wi_cls = vm.find_class("Engine.WorldInfo").unwrap();
        let wi = vm.space.alloc(wi_cls, "BridgedGibWI", None, ow_object::heap::Origin::Runtime).unwrap();
        let dd_cls = vm
            .space
            .classes
            .define(
                "Test.BridgedGibDeathDef",
                Some(actor_cls),
                vec![
                    d(&mut vm.space.names, "bCensorGibs", PropKind::Bool),
                    d(&mut vm.space.names, "BehaviorProviderDefinition", o.clone()),
                ],
            )
            .unwrap();
        let willow_pawn = vm.find_class("WillowGame.WillowPawn").unwrap();
        let gib_cls = vm
            .space
            .classes
            .define(
                "Test.BridgedGibPawn",
                Some(willow_pawn),
                vec![
                    d(&mut vm.space.names, "WorldInfo", o.clone()),
                    d(&mut vm.space.names, "MyDeathDef", o.clone()),
                    d(&mut vm.space.names, "bGibbed", PropKind::Bool),
                    d(&mut vm.space.names, "bDidServerGibPawn", PropKind::Bool),
                    d(&mut vm.space.names, "bHidden", PropKind::Bool),
                    d(&mut vm.space.names, "bNetDirty", PropKind::Bool),
                    d(&mut vm.space.names, "bSkipHiddenReplication", PropKind::Bool),
                    d(&mut vm.space.names, "Components", PropKind::Array(Box::new(o.clone()))),
                    d(&mut vm.space.names, "DyingScream", PropKind::Struct(ak_sid)),
                ],
            )
            .unwrap();
        let check_fn = vm
            .declare_function(
                FunctionDecl::native(
                    ow_core::ObjectPath::parse("Test.BridgedGibPawn.CheckGoToDyingState").unwrap(),
                    "Test.BridgedGibPawn.CheckGoToDyingState()",
                )
                .with_owner(gib_cls),
            )
            .unwrap();
        vm.declare_method(gib_cls, "CheckGoToDyingState", None, check_fn).unwrap();
        vm.register_native(
            "Test.BridgedGibPawn.CheckGoToDyingState()",
            Rc::new(|_| Err(VmError::StepLimit)),
        )
        .unwrap();
        let td_fn = vm
            .declare_function(
                FunctionDecl::native(
                    ow_core::ObjectPath::parse("Test.BridgedGibPawn.TakeDamage").unwrap(),
                    "Test.BridgedGibPawn.TakeDamage()",
                )
                .with_owner(gib_cls),
            )
            .unwrap();
        vm.declare_method(gib_cls, "TakeDamage", None, td_fn).unwrap();
        vm.register_native(
            "Test.BridgedGibPawn.TakeDamage()",
            Rc::new(move |c| {
                let me = c.this.unwrap();
                let _ = crate::bcyl_tail::try_full_body_gib(c.vm, me, 80.0, None, None, None)?;
                Ok(Value::None)
            }),
        )
        .unwrap();
        // Note: `WillowGame.WillowPawn` already declares real UnrealScript `GetHealth`, `GetMaxHealth`, and
        // `IsResourcePoolValid` getters, so any call to `state_json` advances `vm.steps()`.
        let death = vm
            .space
            .alloc(dd_cls, "BridgedGibDD", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        let pawn = vm
            .space
            .alloc(gib_cls, "BridgedGibTarget", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        let set_v = |vm: &mut Vm, obj: ObjRef, name: &str, v: Value| {
            let cls = vm.space.heap.get(obj).unwrap().class;
            let p = vm.space.prop(cls, name).unwrap();
            vm.space.write(obj, PropAddr::scalar(p), v).unwrap();
        };
        set_v(vm, pawn, "WorldInfo", Value::Object(Some(wi)));
        set_v(vm, pawn, "MyDeathDef", Value::Object(Some(death)));
        set_v(vm, pawn, "bDidServerGibPawn", Value::Bool(true));
        pawn
    };

    run.pawns[0].enemy.pawn = gib_pawn;
    // Note: hit_with invokes GetHealth before TakeDamage (normal pre-hit health read), so record calls right AFTER
    // `run.apply("hit:0:10::Bullet")` for the report check AND verify bridged hit did not swallow StepLimit!
    run.apply("hit:0:10::Bullet");

    // 1. Bridged hit must NOT substitute HitReport::default() or record hit rows; sticky StepLimit latched immediately!
    assert!(
        matches!(run.sticky_stop(), Some(VmError::StepLimit)),
        "bridged hit must latch StepLimit immediately, got {:?}",
        run.sticky_stop()
    );
    assert!(run.hit_counts.is_empty(), "bridged hit must not record hit count after partial gib stop");
    assert!(
        run.results.last().unwrap().contains("step limit"),
        "bridged hit result must record StepLimit error: {:?}",
        run.results.last()
    );
    assert!(
        !run.results.last().unwrap().contains("\"state\":"),
        "no step snapshot may run after bridged partial gib stop: {:?}",
        run.results.last()
    );

    // 2. Subsequent step does NOT run and preserves original StepLimit latch.
    let steps_before_later = run.world.vm.steps();
    run.apply("hit:0:10::Bullet");
    assert!(matches!(run.sticky_stop(), Some(VmError::StepLimit)));
    assert_eq!(run.world.vm.steps(), steps_before_later, "later step must run zero VM steps");

    // 3. Final report (`Run::report`) invokes ZERO VM getters and advances zero VM counters after sticky stop!
    let steps_before_report = run.world.vm.steps();
    let loads_before_report = run.world.vm.class_code_loads();
    let defs_before_report = run.world.vm.defs.load_transitions();
    let report = run.report(0.0);
    assert_eq!(run.world.vm.steps(), steps_before_report, "Run::report must advance zero VM steps");
    assert_eq!(
        run.world.vm.class_code_loads(),
        loads_before_report,
        "Run::report must trigger zero class code loads"
    );
    assert_eq!(
        run.world.vm.defs.load_transitions(),
        defs_before_report,
        "Run::report must trigger zero definition loads"
    );
    assert!(report.contains("\"stopped\":true"), "report pawns must mark stopped=true: {report}");
    assert!(!report.contains("report pawn "), "report must not add pawn-getter errors: {report}");
}

/// Regression (Sol r2 MED 3): when a behavior running on the pawn's death provider calls `TryFullBodyGib`, the death
/// provider is already held so `OnDeathGib` is deferred to `drain`. If that deferred `OnDeathGib` fails with
/// `StepLimit` after `TryFullBodyGib` already committed `bGibbed`/`bHidden`, `drain` must latch `StepLimit` into
/// `CombatState::partial_commit_stop` so the sticky stop fires even through a bridged `Run`.
#[test]
fn deferred_on_death_gib_step_limit_latches_partial_commit_stop() {
    use ow_behavior::provider::BehaviorError;
    use ow_behavior::registry::{Handler, register};
    use ow_object::ids::PropAddr;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_vm::api::FunctionDecl;
    use packages::{Ev, Seq, Spec, beh, install, provider_package};

    let death_seq = Seq {
        name: "Death",
        enabled_on_spawn: Some(true),
        events: vec![
            Ev {
                name: "OnDeath",
                enabled: None,
                max: None,
                retrigger: None,
                vars: (0, 0),
                links: (0, 1),
            },
            Ev {
                name: "OnDeathGib",
                enabled: None,
                max: None,
                retrigger: None,
                vars: (0, 0),
                links: (1, 1),
            },
        ],
        behaviors: vec![
            beh("TriggerGib", "Behavior_ToySame", (0, 0)),
            beh("GibStepLimit", "Behavior_ToySame", (0, 0)),
        ],
        links: vec![(0, -1, 0.0), (1, -1, 0.0)],
        ..Seq::default()
    };
    let files = install(&[(
        "ToyDeferredGib",
        provider_package(&Spec::new("ToyDeferredGib", vec![death_seq], vec![])),
    )]);
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-deferred-gib-stop-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let _guard = Dir(dir.clone());
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();
    crate::hit::with_state(&vm, |s| {
        s.on_behavior_event = Some(Rc::new(raise_behavior_event));
    })
    .unwrap();

    let core_obj = vm.find_class("Core.Object").unwrap();
    let o = PropKind::Object { class: core_obj };
    let byte = PropKind::Byte { enum_: None };
    let d = |names: &mut ow_object::names::NameTable, n: &str, k: PropKind| PropertyDecl::new(names.intern(n), k);
    let ak_sid = vm
        .space
        .classes
        .define_struct(
            "Engine.AkEvent.AkPlayingInfo",
            None,
            vec![
                d(&mut vm.space.names, "SourceComponent", o.clone()),
                d(&mut vm.space.names, "AkPlayingId", PropKind::Int),
            ],
        )
        .unwrap();
    let wi_cls = vm
        .space
        .classes
        .define("Engine.WorldInfo", Some(core_obj), vec![d(&mut vm.space.names, "NetMode", byte)])
        .unwrap();
    let dd_cls = vm
        .space
        .classes
        .define(
            "WillowGame.BodyClassDeathDefinition",
            Some(core_obj),
            vec![
                d(&mut vm.space.names, "bCensorGibs", PropKind::Bool),
                d(&mut vm.space.names, "BehaviorProviderDefinition", o.clone()),
            ],
        )
        .unwrap();
    let pawn_cls = vm
        .space
        .classes
        .define(
            "WillowGame.WillowPawn",
            Some(core_obj),
            vec![
                d(&mut vm.space.names, "WorldInfo", o.clone()),
                d(&mut vm.space.names, "MyDeathDef", o.clone()),
                d(&mut vm.space.names, "bGibbed", PropKind::Bool),
                d(&mut vm.space.names, "bDidServerGibPawn", PropKind::Bool),
                d(&mut vm.space.names, "bHidden", PropKind::Bool),
                d(&mut vm.space.names, "bNetDirty", PropKind::Bool),
                d(&mut vm.space.names, "bSkipHiddenReplication", PropKind::Bool),
                d(&mut vm.space.names, "Components", PropKind::Array(Box::new(o.clone()))),
                d(&mut vm.space.names, "DyingScream", PropKind::Struct(ak_sid)),
            ],
        )
        .unwrap();
    let ai_cls = vm
        .space
        .classes
        .define("WillowGame.WillowAIPawn", Some(pawn_cls), vec![])
        .unwrap();
    let check_fn = vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse("WillowGame.WillowPawn.CheckGoToDyingState").unwrap(),
                "WillowPawn.CheckGoToDyingState()",
            )
            .with_owner(pawn_cls),
        )
        .unwrap();
    vm.declare_method(pawn_cls, "CheckGoToDyingState", None, check_fn).unwrap();
    vm.register_native("WillowPawn.CheckGoToDyingState()", Rc::new(|_| Ok(Value::None)))
        .unwrap();

    let bpd = def(&mut vm, "ToyDeferredGib");
    let world = vm.space.alloc(wi_cls, "WI", None, ow_object::heap::Origin::Runtime).unwrap();
    let death = vm
        .space
        .alloc(dd_cls, "DeathDef", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    let pawn = vm
        .space
        .alloc(ai_cls, "DeferredGibTarget", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    let set_v = |vm: &mut Vm, obj: ObjRef, name: &str, v: Value| {
        let cls = vm.space.heap.get(obj).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.write(obj, PropAddr::scalar(p), v).unwrap();
    };
    set_v(&mut vm, death, "BehaviorProviderDefinition", Value::Object(Some(bpd)));
    set_v(&mut vm, pawn, "WorldInfo", Value::Object(Some(world)));
    set_v(&mut vm, pawn, "MyDeathDef", Value::Object(Some(death)));
    set_v(&mut vm, pawn, "bDidServerGibPawn", Value::Bool(true));

    // While the death provider is held by OnDeath, TriggerGib calls TryFullBodyGib -> commits bGibbed/bHidden,
    // defers OnDeathGib, and returns Ok(true). Then drain delivers OnDeathGib -> GibStepLimit returns StepLimit!
    let gib_returned_ok = Rc::new(std::cell::Cell::new(false));
    let gib_ok_in = Rc::clone(&gib_returned_ok);
    register(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(move |vm, _p, _id, event| match event {
            "OnDeath" => {
                let ok = crate::bcyl_tail::try_full_body_gib(vm, pawn, 80.0, None, None, None)
                    .map_err(BehaviorError::Vm)?;
                gib_ok_in.set(ok);
                Ok(Vec::new())
            }
            "OnDeathGib" => Err(BehaviorError::Vm(VmError::StepLimit)),
            other => panic!("unexpected event {other}"),
        }),
    )
    .unwrap();

    let err = raise_behavior_event(
        &mut vm,
        &crate::death::BehaviorEvent {
            pawn,
            definition: Some(death),
            killer: None,
            name: "OnDeath".to_string(),
            broadcast: false,
            target: BehaviorTarget::Death,
            payload: None,
        },
    )
    .unwrap_err();

    assert!(gib_returned_ok.get(), "TryFullBodyGib must have committed and returned Ok(true) before drain");
    assert!(matches!(err, VmError::StepLimit), "expected StepLimit from deferred OnDeathGib, got {err:?}");
    let p_gibbed = vm.space.prop(ai_cls, "bGibbed").unwrap();
    assert_eq!(vm.space.read(pawn, PropAddr::scalar(p_gibbed)).unwrap(), &Value::Bool(true));
    let latched = crate::hit::with_state(&vm, |s| s.partial_commit_stop.clone()).unwrap();
    assert!(
        matches!(latched, Some(VmError::StepLimit)),
        "deferred OnDeathGib StepLimit must latch CombatState::partial_commit_stop, got {latched:?}"
    );
}

/// Regression (Sol r3 High): if a bridged call (`hit`, `swing`, or `bleed`) latches `CombatState::partial_commit_stop`
/// during execution and still returns `Ok(...)`, the driver must halt immediately with the latched stop — without
/// recording rows, processing kills/loot, invoking player getters, or advancing another bleed frame.
#[test]
fn bridged_ok_return_with_latched_partial_commit_stop_halts_hit_swing_and_bleed() {
    use ow_object::heap::Origin;
    use ow_vm::api::FunctionDecl;

    // Part A: bridged `hit` returns `Ok(HitReport)` after latching `partial_commit_stop` inside `TakeDamage`.
    // Also proves (Sol r4 Med 2) zero post-damage victim getters (`GetHealth`/`IsDemigodMode`) dispatch and the
    // damage pipeline is cleanly released.
    {
        let (mut run, _fake, _dir) = bridged(ParityMode::Off, false);
        run.apply("spawn:ToyPawns/Pawn_Toy:4");
        assert!(run.errors().is_empty(), "setup errors: {:?}", run.errors());

        let demigod_calls = Rc::new(std::cell::Cell::new(0u32));
        let demigod_in = Rc::clone(&demigod_calls);
        let pawn = {
            let vm = &mut run.world.vm;
            let willow_pawn = vm.find_class("WillowGame.WillowPawn").unwrap();
            let sub = vm
                .space
                .classes
                .define("Test.OkLatchHitPawn", Some(willow_pawn), vec![])
                .unwrap();
            let td = vm
                .declare_function(
                    FunctionDecl::native(
                        ow_core::ObjectPath::parse("Test.OkLatchHitPawn.TakeDamage").unwrap(),
                        "Test.OkLatchHitPawn.TakeDamage()",
                    )
                    .with_owner(sub),
                )
                .unwrap();
            vm.declare_method(sub, "TakeDamage", None, td).unwrap();
            let dg = vm
                .declare_function(
                    FunctionDecl::native(
                        ow_core::ObjectPath::parse("Test.OkLatchHitPawn.IsDemigodMode").unwrap(),
                        "Test.OkLatchHitPawn.IsDemigodMode()",
                    )
                    .with_owner(sub),
                )
                .unwrap();
            vm.declare_method(sub, "IsDemigodMode", None, dg).unwrap();
            let p = vm.space.alloc(sub, "OkLatchHitTarget", None, Origin::Runtime).unwrap();
            vm.register_native(
                "Test.OkLatchHitPawn.TakeDamage()",
                Rc::new(move |c| {
                    // Record a pending kill and latch partial_commit_stop, then return Ok so TakeDamage returns Ok.
                    crate::hit::with_state(c.vm, |s| {
                        s.kills.push(crate::xp::Kill {
                            killed: Some(p),
                            killed_level: 4,
                            award: 100.0,
                            credits: Vec::new(),
                        });
                        s.partial_commit_stop = Some(VmError::StepLimit);
                    })?;
                    Ok(Value::None)
                }),
            )
            .unwrap();
            vm.register_native(
                "Test.OkLatchHitPawn.IsDemigodMode()",
                Rc::new(move |_| {
                    demigod_in.set(demigod_in.get() + 1);
                    Ok(Value::Bool(false))
                }),
            )
            .unwrap();
            p
        };
        run.pawns[0].enemy.pawn = pawn;

        let rows_before = run.rows.clone();
        run.world.vm.census = Some(ow_vm::api::CallCensus::default());
        run.apply("hit:0:10::Bullet");
        let census = run.world.vm.census.take().unwrap();
        let get_health_calls: u64 = census
            .native_calls
            .iter()
            .chain(census.script_calls.iter())
            .chain(census.stub_calls.iter())
            .filter(|(k, _)| k.contains("GetHealth"))
            .map(|(_, v)| *v)
            .sum();
        assert!(
            matches!(run.sticky_stop(), Some(VmError::StepLimit)),
            "bridged Ok-return hit must latch StepLimit, got {:?}",
            run.sticky_stop()
        );
        assert_eq!(
            get_health_calls,
            1,
            "hit_with must not call victim GetHealth after TakeDamage latches partial_commit_stop (census={census:?})"
        );
        assert_eq!(
            demigod_calls.get(),
            1,
            "hit_with must not call victim IsDemigodMode after TakeDamage latches partial_commit_stop"
        );
        assert_eq!(
            crate::hit::pipeline_counts(&run.world.vm).unwrap().1,
            0,
            "hit_with must release the damage pipeline before returning the latched stop"
        );
        assert!(run.hit_counts.is_empty(), "hit must not increment hit_counts after partial_commit_stop");
        assert!(run.kill_rows.is_empty(), "hit must not record kill_rows after partial_commit_stop");
        assert_eq!(run.kills_seen, 0, "hit must not consume kills after partial_commit_stop");
        assert_eq!(run.rows, rows_before, "hit must not record rows after partial_commit_stop");
        assert!(
            !run.results.last().unwrap().contains("\"state\":"),
            "no post-step snapshot after latched partial_commit_stop: {:?}",
            run.results.last()
        );
    }

    // Part B: bridged `swing` returns `Ok(Swing)` after latching `partial_commit_stop` inside player `TakeDamage`.
    // Also proves (Sol r4 Med 2) zero post-damage victim getters (`GetHealth`/`IsDemigodMode`) dispatch and the
    // damage pipeline is cleanly released.
    {
        struct CountingBridge {
            inner: Rc<FakeBridge>,
            pawn_override: ObjRef,
            level_calls: Rc<std::cell::Cell<u32>>,
        }
        impl PlayerBridge for CountingBridge {
            fn player_controller(&self) -> ObjRef {
                self.inner.player_controller()
            }
            fn player_pawn(&self, _vm: &mut Vm) -> Result<ObjRef, VmError> {
                Ok(self.pawn_override)
            }
            fn set_player_experience(&self, vm: &mut Vm, level: i32, exp: i64) -> Result<(), VmError> {
                self.inner.set_player_experience(vm, level, exp)
            }
            fn update_experience_pool(&self, vm: &mut Vm) -> Result<(), VmError> {
                self.inner.update_experience_pool(vm)
            }
            fn take_gains(&self) -> Vec<BridgeGain> {
                self.inner.take_gains()
            }
            fn player_level(&self, vm: &Vm) -> Result<i32, VmError> {
                self.level_calls.set(self.level_calls.get() + 1);
                self.inner.player_level(vm)
            }
            fn experience_pool(&self) -> f32 {
                self.inner.experience_pool()
            }
            fn errors(&self) -> Vec<String> {
                self.inner.errors()
            }
            fn player_class(&self, vm: &mut Vm) -> Result<Option<ObjRef>, VmError> {
                self.inner.player_class(vm)
            }
            fn select_player_class(&self, vm: &mut Vm) -> Result<(), VmError> {
                self.inner.select_player_class(vm)
            }
        }

        let (mut run, fake, _dir) = bridged(ParityMode::Off, false);
        run.apply("spawn:ToyPawns/Pawn_Toy:4");
        assert!(run.errors().is_empty(), "setup errors: {:?}", run.errors());

        let demigod_calls = Rc::new(std::cell::Cell::new(0u32));
        let demigod_in = Rc::clone(&demigod_calls);
        let victim = {
            let vm = &mut run.world.vm;
            let willow_pawn = vm.find_class("WillowGame.WillowPawn").unwrap();
            let sub = vm
                .space
                .classes
                .define("Test.OkLatchSwingPlayer", Some(willow_pawn), vec![])
                .unwrap();
            let td = vm
                .declare_function(
                    FunctionDecl::native(
                        ow_core::ObjectPath::parse("Test.OkLatchSwingPlayer.TakeDamage").unwrap(),
                        "Test.OkLatchSwingPlayer.TakeDamage()",
                    )
                    .with_owner(sub),
                )
                .unwrap();
            vm.declare_method(sub, "TakeDamage", None, td).unwrap();
            let dg = vm
                .declare_function(
                    FunctionDecl::native(
                        ow_core::ObjectPath::parse("Test.OkLatchSwingPlayer.IsDemigodMode").unwrap(),
                        "Test.OkLatchSwingPlayer.IsDemigodMode()",
                    )
                    .with_owner(sub),
                )
                .unwrap();
            vm.declare_method(sub, "IsDemigodMode", None, dg).unwrap();
            vm.register_native(
                "Test.OkLatchSwingPlayer.TakeDamage()",
                Rc::new(move |c| {
                    crate::hit::with_state(c.vm, |s| {
                        s.partial_commit_stop = Some(VmError::StepLimit);
                    })?;
                    Ok(Value::None)
                }),
            )
            .unwrap();
            vm.register_native(
                "Test.OkLatchSwingPlayer.IsDemigodMode()",
                Rc::new(move |_| {
                    demigod_in.set(demigod_in.get() + 1);
                    Ok(Value::Bool(false))
                }),
            )
            .unwrap();
            let p = vm.space.alloc(sub, "OkLatchSwingVictim", None, Origin::Runtime).unwrap();
            set(vm, p, "Controller", Value::Object(Some(fake.controller))).unwrap();
            p
        };
        let level_calls = Rc::new(std::cell::Cell::new(0u32));
        run.bridge = Some(Rc::new(CountingBridge {
            inner: fake,
            pawn_override: victim,
            level_calls: Rc::clone(&level_calls),
        }));

        let rows_before = run.rows.clone();
        run.world.vm.census = Some(ow_vm::api::CallCensus::default());
        run.apply("swing:0:Melee_Toy");
        let census = run.world.vm.census.take().unwrap();
        let get_health_calls: u64 = census
            .native_calls
            .iter()
            .chain(census.script_calls.iter())
            .chain(census.stub_calls.iter())
            .filter(|(k, _)| k.contains("GetHealth"))
            .map(|(_, v)| *v)
            .sum();
        assert!(
            matches!(run.sticky_stop(), Some(VmError::StepLimit)),
            "bridged Ok-return swing must latch StepLimit, got {:?}",
            run.sticky_stop()
        );
        assert_eq!(
            get_health_calls,
            1,
            "swing hit_with must not call victim GetHealth after TakeDamage latches partial_commit_stop (census={census:?})"
        );
        assert_eq!(
            demigod_calls.get(),
            1,
            "swing hit_with must not call victim IsDemigodMode after TakeDamage latches partial_commit_stop"
        );
        assert_eq!(
            crate::hit::pipeline_counts(&run.world.vm).unwrap().1,
            0,
            "swing hit_with must release the damage pipeline before returning the latched stop"
        );
        assert_eq!(run.rows, rows_before, "swing must not record arrival/ratio rows after partial_commit_stop");
        assert_eq!(
            level_calls.get(),
            0,
            "swing must not invoke post-swing player_json() getters after partial_commit_stop"
        );
        assert!(
            !run.results.last().unwrap().contains("\"state\":"),
            "no post-step snapshot after latched partial_commit_stop: {:?}",
            run.results.last()
        );
    }

    // Part C: bridged `bleed` returns `Ok(())` on frame 1 after latching `partial_commit_stop` inside `Tick`.
    {
        let (mut run, fake, _dir) = bridged_with(ParityMode::Off, false, "ToyInjured.ToyInjuredPawn");
        let tick_calls = Rc::new(std::cell::Cell::new(0u32));
        let tick_calls_in = Rc::clone(&tick_calls);
        let pawn = fake.pawn;
        {
            let vm = &mut run.world.vm;
            set(vm, pawn, "TotalBleedoutTime", Value::Float(1.0)).unwrap();
            set(vm, pawn, "NumSuccessiveInjuries", Value::Float(1.0)).unwrap();
            let injured_state = vm.space.names.intern("Injured");
            vm.space.heap.get_mut(pawn).unwrap().state = Some(injured_state);
            vm.override_script(
                "ToyInjured.ToyInjuredPawn.Tick",
                Rc::new(move |c| {
                    tick_calls_in.set(tick_calls_in.get() + 1);
                    set(c.vm, pawn, "InjuredDeadState", Value::Byte(1))?;
                    crate::hit::with_state(c.vm, |s| {
                        s.partial_commit_stop = Some(VmError::StepLimit);
                    })?;
                    Ok(Value::None)
                }),
            )
            .unwrap();
        }

        // Request 5 frames (0.5 s at 0.1 s dt): frame 1 latches partial_commit_stop while returning Ok(()).
        run.apply("bleed:0.5:0.1");
        assert!(
            matches!(run.sticky_stop(), Some(VmError::StepLimit)),
            "bridged Ok-return bleed must latch StepLimit, got {:?}",
            run.sticky_stop()
        );
        assert_eq!(
            tick_calls.get(),
            1,
            "bleed must halt immediately after frame 1 and not advance to subsequent frames"
        );
        assert!(
            !run.rows.contains_key("down.bleed_over.1"),
            "bleed must not record post-Tick rows after partial_commit_stop: {:?}",
            run.rows
        );
        assert!(
            !run.results.last().unwrap().contains("\"state\":"),
            "no post-step snapshot after latched partial_commit_stop: {:?}",
            run.results.last()
        );
    }
}

/// Regression (pre-Sol r4 audit Med 1): if a timer callback inside `update_bridge_timers` or a tick hook inside
/// `Run::tick` latches `CombatState::partial_commit_stop` while returning `Ok(())`, the driver must halt immediately —
/// without clearing `respawn_at` / recording a `Fee` row in `update_bridge_timers`, and without running
/// `run_tick_hooks`, `update_experience_pool`, `take_gains`, or `player_json()` in `Run::tick`.
#[test]
fn timer_or_tick_hook_ok_return_with_latched_partial_commit_stop_halts_fee_and_tick() {
    struct CountingTickBridge {
        inner: Rc<FakeBridge>,
        exp_updates: Rc<std::cell::Cell<u32>>,
        level_calls: Rc<std::cell::Cell<u32>>,
    }
    impl PlayerBridge for CountingTickBridge {
        fn player_controller(&self) -> ObjRef {
            self.inner.player_controller()
        }
        fn player_pawn(&self, vm: &mut Vm) -> Result<ObjRef, VmError> {
            self.inner.player_pawn(vm)
        }
        fn set_player_experience(&self, vm: &mut Vm, level: i32, exp: i64) -> Result<(), VmError> {
            self.inner.set_player_experience(vm, level, exp)
        }
        fn update_experience_pool(&self, vm: &mut Vm) -> Result<(), VmError> {
            self.exp_updates.set(self.exp_updates.get() + 1);
            self.inner.update_experience_pool(vm)
        }
        fn take_gains(&self) -> Vec<BridgeGain> {
            self.inner.take_gains()
        }
        fn player_level(&self, vm: &Vm) -> Result<i32, VmError> {
            self.level_calls.set(self.level_calls.get() + 1);
            self.inner.player_level(vm)
        }
        fn experience_pool(&self) -> f32 {
            self.inner.experience_pool()
        }
        fn errors(&self) -> Vec<String> {
            self.inner.errors()
        }
        fn player_class(&self, vm: &mut Vm) -> Result<Option<ObjRef>, VmError> {
            self.inner.player_class(vm)
        }
        fn select_player_class(&self, vm: &mut Vm) -> Result<(), VmError> {
            self.inner.select_player_class(vm)
        }
    }

    // Part A (Sol r4 High): armed looping `ShowRespawnDialog` timer (3 firings in 1.0 s at rate 0.3 s) PLUS a second
    // due timer (`SecondTimerCallback`) on the same actor. First firing latches `partial_commit_stop` while returning
    // `Ok(())`: must halt inside `ow_world::timers::update_pass` immediately — no 2nd/3rd looping firing, no second
    // timer callback, no `respawn_at` clear / `Fee` push, no tick hooks, no `update_experience_pool` / `player_json()`.
    {
        use ow_vm::api::FunctionDecl;

        let (mut run, fake, _dir) = bridged_with(ParityMode::Off, false, "ToyInjured.ToyInjuredPawn");
        let pawn = fake.pawn;
        let exp_updates = Rc::new(std::cell::Cell::new(0u32));
        let level_calls = Rc::new(std::cell::Cell::new(0u32));
        let tick_hook_calls = Rc::new(std::cell::Cell::new(0u32));
        let tick_hook_calls_in = Rc::clone(&tick_hook_calls);
        let first_timer_calls = Rc::new(std::cell::Cell::new(0u32));
        let first_timer_in = Rc::clone(&first_timer_calls);
        let second_timer_calls = Rc::new(std::cell::Cell::new(0u32));
        let second_timer_in = Rc::clone(&second_timer_calls);
        run.bridge = Some(Rc::new(CountingTickBridge {
            inner: fake,
            exp_updates: Rc::clone(&exp_updates),
            level_calls: Rc::clone(&level_calls),
        }));
        run.respawn_at = 5.0;
        {
            let vm = &mut run.world.vm;
            let obj_cls = vm.find_class("Engine.Object").unwrap();
            let target_cls = vm
                .space
                .classes
                .define("Test.SecondTimerTarget", Some(obj_cls), vec![])
                .unwrap();
            let cb1 = vm.space.names.intern("ShowRespawnDialog");
            let cb2 = vm.space.names.intern("SecondTimerCallback");
            let f2 = vm
                .declare_function(
                    FunctionDecl::native(
                        ow_core::ObjectPath::parse("Test.SecondTimerTarget.SecondTimerCallback").unwrap(),
                        "Test.SecondTimerTarget.SecondTimerCallback()",
                    )
                    .with_owner(target_cls),
                )
                .unwrap();
            vm.declare_method(target_cls, "SecondTimerCallback", None, f2).unwrap();
            vm.register_native(
                "Test.SecondTimerTarget.SecondTimerCallback()",
                Rc::new(move |_| {
                    second_timer_in.set(second_timer_in.get() + 1);
                    Ok(Value::None)
                }),
            )
            .unwrap();
            let second_target = vm
                .space
                .alloc(target_cls, "SecondTimerObj", None, ow_object::heap::Origin::Runtime)
                .unwrap();
            {
                let timers = ow_world::timers::timers_of(vm).unwrap();
                let mut guard = timers.borrow_mut();
                // Looping timer (rate 0.3 s -> 3 firings on tick:1.0) followed by a second due timer (rate 0.5 s).
                guard.set(pawn, 0.3, true, cb1, pawn);
                guard.set(pawn, 0.5, false, cb2, second_target);
            }
            vm.override_script(
                "ToyInjured.ToyInjuredPawn.ShowRespawnDialog",
                Rc::new(move |c| {
                    first_timer_in.set(first_timer_in.get() + 1);
                    crate::hit::with_state(c.vm, |s| {
                        s.partial_commit_stop = Some(VmError::StepLimit);
                    })?;
                    Ok(Value::None)
                }),
            )
            .unwrap();
            ow_world::world::add_tick_hook(
                vm,
                "test_timer_latch_must_not_run",
                Rc::new(move |_vm, _dt| {
                    tick_hook_calls_in.set(tick_hook_calls_in.get() + 1);
                    Ok(())
                }),
            )
            .unwrap();
        }

        run.apply("tick:1.0");
        assert!(
            matches!(run.sticky_stop(), Some(VmError::StepLimit)),
            "timer Ok-return latch must stop tick with StepLimit, got {:?}",
            run.sticky_stop()
        );
        assert_eq!(
            first_timer_calls.get(),
            1,
            "looping timer must halt after firing #1 when partial_commit_stop latches"
        );
        assert_eq!(
            second_timer_calls.get(),
            0,
            "second due timer must not run after first timer latches partial_commit_stop"
        );
        assert!(run.fee_rows.is_empty(), "update_bridge_timers must not push Fee rows: {:?}", run.fee_rows);
        assert_eq!(run.respawn_at, 5.0, "update_bridge_timers must not clear respawn_at after latch");
        assert_eq!(tick_hook_calls.get(), 0, "tick must not run tick hooks after timer latch");
        assert_eq!(exp_updates.get(), 0, "tick must not update experience pool after timer latch");
        assert_eq!(level_calls.get(), 0, "tick must not call player_json() after timer latch");
    }

    // Part B (Sol r4 High): first tick hook in `run_tick_hooks` latches `partial_commit_stop` while returning
    // `Ok(())` during `tick`. Must halt immediately before a second tick hook, `update_experience_pool`, and
    // `player_json()`.
    {
        let (mut run, fake, _dir) = bridged_with(ParityMode::Off, false, "ToyInjured.ToyInjuredPawn");
        let exp_updates = Rc::new(std::cell::Cell::new(0u32));
        let level_calls = Rc::new(std::cell::Cell::new(0u32));
        let first_hook_calls = Rc::new(std::cell::Cell::new(0u32));
        let first_hook_in = Rc::clone(&first_hook_calls);
        let second_hook_calls = Rc::new(std::cell::Cell::new(0u32));
        let second_hook_in = Rc::clone(&second_hook_calls);
        run.bridge = Some(Rc::new(CountingTickBridge {
            inner: fake,
            exp_updates: Rc::clone(&exp_updates),
            level_calls: Rc::clone(&level_calls),
        }));
        ow_world::world::add_tick_hook(
            &mut run.world.vm,
            "test_tick_hook_latches_ok",
            Rc::new(move |vm, _dt| {
                first_hook_in.set(first_hook_in.get() + 1);
                crate::hit::with_state(vm, |s| {
                    s.partial_commit_stop = Some(VmError::StepLimit);
                })?;
                Ok(())
            }),
        )
        .unwrap();
        ow_world::world::add_tick_hook(
            &mut run.world.vm,
            "test_second_tick_hook_must_not_run",
            Rc::new(move |_vm, _dt| {
                second_hook_in.set(second_hook_in.get() + 1);
                Ok(())
            }),
        )
        .unwrap();

        run.apply("tick:1.0");
        assert!(
            matches!(run.sticky_stop(), Some(VmError::StepLimit)),
            "tick hook Ok-return latch must stop tick with StepLimit, got {:?}",
            run.sticky_stop()
        );
        assert_eq!(first_hook_calls.get(), 1, "first tick hook ran once");
        assert_eq!(
            second_hook_calls.get(),
            0,
            "second tick hook must not run after first tick hook latches partial_commit_stop"
        );
        assert_eq!(exp_updates.get(), 0, "tick must not update experience pool after tick-hook latch");
        assert_eq!(level_calls.get(), 0, "tick must not call player_json() after tick-hook latch");
    }

    // Part C (Sol r4 Med 3): `b.update_experience_pool(&mut self.world.vm)` latches `partial_commit_stop` while
    // returning `Ok(())` during `tick`. Must halt immediately before draining `b.take_gains()` or running
    // `self.player_json()` getters (`player_level`, `GetHealth`, `GetMaxHealth`).
    {
        struct LatchExpPoolBridge {
            inner: Rc<FakeBridge>,
            pending_gains: Rc<std::cell::RefCell<Vec<BridgeGain>>>,
            take_gains_calls: Rc<std::cell::Cell<u32>>,
            level_calls: Rc<std::cell::Cell<u32>>,
        }
        impl PlayerBridge for LatchExpPoolBridge {
            fn player_controller(&self) -> ObjRef {
                self.inner.player_controller()
            }
            fn player_pawn(&self, vm: &mut Vm) -> Result<ObjRef, VmError> {
                self.inner.player_pawn(vm)
            }
            fn set_player_experience(&self, vm: &mut Vm, level: i32, exp: i64) -> Result<(), VmError> {
                self.inner.set_player_experience(vm, level, exp)
            }
            fn update_experience_pool(&self, vm: &mut Vm) -> Result<(), VmError> {
                crate::hit::with_state(vm, |s| {
                    s.partial_commit_stop = Some(VmError::StepLimit);
                })?;
                Ok(())
            }
            fn take_gains(&self) -> Vec<BridgeGain> {
                self.take_gains_calls.set(self.take_gains_calls.get() + 1);
                std::mem::take(&mut *self.pending_gains.borrow_mut())
            }
            fn player_level(&self, vm: &Vm) -> Result<i32, VmError> {
                self.level_calls.set(self.level_calls.get() + 1);
                self.inner.player_level(vm)
            }
            fn experience_pool(&self) -> f32 {
                self.inner.experience_pool()
            }
            fn errors(&self) -> Vec<String> {
                self.inner.errors()
            }
            fn player_class(&self, vm: &mut Vm) -> Result<Option<ObjRef>, VmError> {
                self.inner.player_class(vm)
            }
            fn select_player_class(&self, vm: &mut Vm) -> Result<(), VmError> {
                self.inner.select_player_class(vm)
            }
        }

        let (mut run, fake, _dir) = bridged_with(ParityMode::Off, false, "ToyInjured.ToyInjuredPawn");
        let pending_gains = Rc::new(std::cell::RefCell::new(vec![BridgeGain {
            kind: "xp",
            amount: 50,
            health: 100.0,
            maximum: 100.0,
        }]));
        let take_gains_calls = Rc::new(std::cell::Cell::new(0u32));
        let level_calls = Rc::new(std::cell::Cell::new(0u32));
        run.bridge = Some(Rc::new(LatchExpPoolBridge {
            inner: fake,
            pending_gains: Rc::clone(&pending_gains),
            take_gains_calls: Rc::clone(&take_gains_calls),
            level_calls: Rc::clone(&level_calls),
        }));

        run.world.vm.census = Some(ow_vm::api::CallCensus::default());
        run.apply("tick:1.0");
        let census = run.world.vm.census.take().unwrap();
        let getter_calls: u64 = census
            .native_calls
            .iter()
            .chain(census.script_calls.iter())
            .chain(census.stub_calls.iter())
            .filter(|(k, _)| k.contains("GetHealth") || k.contains("GetMaxHealth"))
            .map(|(_, v)| *v)
            .sum();
        assert!(
            matches!(run.sticky_stop(), Some(VmError::StepLimit)),
            "update_experience_pool Ok-return latch must stop tick with StepLimit, got {:?}",
            run.sticky_stop()
        );
        assert_eq!(take_gains_calls.get(), 0, "tick must not drain take_gains() after update_experience_pool latch");
        assert_eq!(pending_gains.borrow().len(), 1, "pending gains must remain queued after latch");
        assert_eq!(level_calls.get(), 0, "tick must not call player_level() after latch");
        assert_eq!(
            getter_calls,
            0,
            "tick must not call GetHealth/GetMaxHealth after update_experience_pool latch (census={census:?})"
        );
        assert!(
            !run.results.last().unwrap().contains("\"state\":"),
            "no post-step snapshot after update_experience_pool latch: {:?}",
            run.results.last()
        );
    }

    // Part D (Sol r4 High): unmarked `NotYet` latched after VM state writes inside a timer callback or tick hook
    // preserves `after_partial_writes` when returned by `update_pass` / `run_tick_hooks`.
    {
        let (mut run, fake, _dir) = bridged_with(ParityMode::Off, false, "ToyInjured.ToyInjuredPawn");
        let pawn = fake.pawn;
        ow_world::world::add_tick_hook(
            &mut run.world.vm,
            "test_tick_hook_writes_and_latches_not_yet",
            Rc::new(move |vm, _dt| {
                set(vm, pawn, "InjuredDeadState", Value::Byte(2))?;
                crate::hit::with_state(vm, |s| {
                    s.partial_commit_stop = Some(ow_core::NotYet::not_ported("toy post-write stop", "TEST").into());
                })?;
                Ok(())
            }),
        )
        .unwrap();
        let err = ow_world::world::run_tick_hooks(&mut run.world.vm, 0.1).unwrap_err();
        match err {
            VmError::NotYet(n) => {
                assert!(
                    ow_core::notyet::is_partial_writes(&n.what),
                    "tick hook post-write NotYet stop must be marked after_partial_writes: {n}"
                );
            }
            other => panic!("expected marked NotYet, got {other:?}"),
        }
    }
}

/// PR #889 Sol r1 finding 1: Kernel-owned `AIDefinition.OnKilledPawn` must propagate BOTH `with_provider` Result
/// layers during preflight and firing, and mark post-provider-mutation refusals with `after_partial_writes` even when
/// `heap.committed_writes()` did not change.
#[test]
fn sol_r1_kernel_on_killed_pawn_propagates_errors_and_marks_provider_partial_writes() {
    use ow_behavior::kernel::natives as kernel_natives;
    use ow_behavior::registry::{Handler, register as register_behavior};
    use ow_core::ObjectPath;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::StructValue;
    use ow_vm::api::{FunctionDecl, NativePack};
    use packages::{Seq, Spec, VLink, beh, ev, install, provider_package};

    // 1. BadPayloadProv: OnKilledPawn outputs to a BVAR_NamedKismetVariable -> check_payload refuses with NotYet.
    let mut bad_ev = ev("OnKilledPawn", (0, 1));
    bad_ev.vars = (0, 1);
    let bad_seq = Seq {
        name: "BadSeq",
        enabled_on_spawn: Some(true),
        events: vec![bad_ev],
        behaviors: vec![beh("B0", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KismetKilled", "BVAR_NamedKismetVariable")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };

    // 2. FailFireProv: OnKilledPawn outputs to a BVAR_Object (passes check_payload), fires (mutating trigger_count
    //    and variable live object with 0 heap writes!), and its behavior handler refuses with NotYet.
    let mut fail_ev = ev("OnKilledPawn", (0, 1));
    fail_ev.vars = (0, 1);
    let fail_seq = Seq {
        name: "FailSeq",
        enabled_on_spawn: Some(true),
        events: vec![fail_ev],
        behaviors: vec![beh("B1", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KilledObj", "BVAR_Object")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object", "Int", "Struct"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let ai_def_cls = d.cls("AIDefinition", object);
    d.prop("Object", ai_def_cls, "BehaviorProviderDefinition", object);

    let mut files = install(&[
        ("BadPayloadProv", provider_package(&Spec::new("BadPayloadProv", vec![bad_seq], vec![]))),
        ("FailFireProv", provider_package(&Spec::new("FailFireProv", vec![fail_seq], vec![]))),
    ]);
    files.push(("SolR1Kernel.upk".into(), d.build()));
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-solr1-f1-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let _guard = Dir(dir);

    let obj_cls = vm.find_class("Core.Object").unwrap();
    let n_pid = vm.space.names.intern("PID");
    let handle_st = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.BehaviorConsumerHandle",
            None,
            vec![PropertyDecl::new(n_pid, PropKind::Int)],
        )
        .unwrap();
    let bk_cls = vm
        .space
        .classes
        .define("GearboxFramework.BehaviorKernel", Some(obj_cls), vec![])
        .unwrap();
    let p_consumer = PropertyDecl::new(
        vm.space.names.intern("Consumer"),
        PropKind::Object { class: obj_cls },
    );
    let r_handle = PropertyDecl::new(
        vm.space.names.intern("ReturnValue"),
        PropKind::Struct(handle_st),
    );
    let p_handle_out = PropertyDecl::new(
        vm.space.names.intern("ConsumerHandle"),
        PropKind::Struct(handle_st),
    )
    .with_flags(PropertyDecl::OUT);
    let p_prov_def = PropertyDecl::new(
        vm.space.names.intern("ProviderDefinition"),
        PropKind::Object { class: obj_cls },
    );
    let p_killed = PropertyDecl::new(
        vm.space.names.intern("Killed"),
        PropKind::Object { class: obj_cls },
    );
    let f_reg_consumer = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("GearboxFramework.BehaviorKernel.RegisterBehaviorConsumer").unwrap(),
                "BehaviorKernel.RegisterBehaviorConsumer(object)",
            )
            .with_owner(bk_cls)
            .with_params(vec![p_consumer])
            .with_result(r_handle),
        )
        .unwrap();
    let f_init_prov = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("GearboxFramework.BehaviorKernel.IntializeBehaviorProviderForConsumer").unwrap(),
                "BehaviorKernel.IntializeBehaviorProviderForConsumer(out BehaviorConsumerHandle,object)",
            )
            .with_owner(bk_cls)
            .with_params(vec![p_handle_out.clone(), p_prov_def]),
        )
        .unwrap();
    let ai_cls = vm.find_class("SolR1Kernel.AIDefinition").unwrap();
    let f_on_killed = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_KILLED_PAWN).unwrap(),
                "AIDefinition.OnKilledPawn(out BehaviorConsumerHandle,object)",
            )
            .with_owner(ai_cls)
            .with_params(vec![p_handle_out, p_killed]),
        )
        .unwrap();

    ow_behavior::kernel::natives::Pack.register(&mut vm).unwrap();
    crate::l3_l5_tail::register(&mut vm).unwrap();
    register_behavior(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(|_vm, _p, _id, _ev| {
            Err(BehaviorError::Vm(
                NotYet::not_ported("synthetic failing behavior with zero heap writes", crate::l3_l5_tail::RECORD)
                    .into(),
            ))
        }),
    )
    .unwrap();

    let consumer = vm.instantiate(obj_cls, "Consumer_0").unwrap();
    let victim = vm.instantiate(obj_cls, "Victim_0").unwrap();
    let bad_bpd = def(&mut vm, "BadPayloadProv");
    let fail_bpd = def(&mut vm, "FailFireProv");
    let bad_path = ow_behavior::provider::stock_path(&vm, bad_bpd).unwrap();
    let fail_path = ow_behavior::provider::stock_path(&vm, fail_bpd).unwrap();

    let reg = vm.call(f_reg_consumer, None, vec![Value::Object(Some(consumer))]).unwrap();
    let handle_val = reg.ret.clone();
    let pid = kernel_natives::consumer_pid(&vm, &handle_val).unwrap();
    vm.call(f_init_prov, None, vec![handle_val.clone(), Value::Object(Some(bad_bpd))])
        .unwrap();
    vm.call(f_init_prov, None, vec![handle_val.clone(), Value::Object(Some(fail_bpd))])
        .unwrap();

    // Case A: Unsupported payload fails in preflight (NOT swallowed) and consumes 0 triggers.
    let ai_bad = vm.instantiate(ai_cls, "AiBad").unwrap();
    crate::hit::access::set(&mut vm, ai_bad, "BehaviorProviderDefinition", Value::Object(Some(bad_bpd))).unwrap();
    let err_pre = vm
        .call(f_on_killed, Some(ai_bad), vec![handle_val.clone(), Value::Object(Some(victim))])
        .unwrap_err();
    assert!(
        matches!(&err_pre, VmError::NotYet(n) if !ow_core::notyet::is_partial_writes(&n.what)),
        "unsupported payload must propagate preflight NotYet cleanly without partial-writes: {err_pre:?}"
    );
    let bad_triggers = kernel_natives::with_provider(&mut vm, pid, &bad_path, |_vm, p| {
        p.event_trigger_count("OnKilledPawn")
    })
    .unwrap()
    .unwrap();
    assert_eq!(bad_triggers, 0, "preflight refusal must not consume any trigger");

    // Case B: Firing error propagates (NOT swallowed) AND carries after_partial_writes because provider state
    // (trigger_count + variable) mutated even though heap.committed_writes() did NOT change.
    let ai_fail = vm.instantiate(ai_cls, "AiFail").unwrap();
    crate::hit::access::set(&mut vm, ai_fail, "BehaviorProviderDefinition", Value::Object(Some(fail_bpd))).unwrap();
    let writes_before = vm.space.heap.committed_writes();
    let err_fire = vm
        .call(f_on_killed, Some(ai_fail), vec![handle_val, Value::Object(Some(victim))])
        .unwrap_err();
    assert_eq!(vm.space.heap.committed_writes(), writes_before, "0 heap writes occurred");
    assert!(
        matches!(&err_fire, VmError::NotYet(n) if ow_core::notyet::is_partial_writes(&n.what)),
        "post-provider-mutation firing error must propagate with after_partial_writes: {err_fire:?}"
    );
    let fail_triggers = kernel_natives::with_provider(&mut vm, pid, &fail_path, |_vm, p| {
        p.event_trigger_count("OnKilledPawn")
    })
    .unwrap()
    .unwrap();
    assert_eq!(fail_triggers, 1, "provider trigger_count moved before handler refused");
    let _ = StructValue { ty: handle_st, fields: vec![] };
}

/// PR #889 Sol r1 finding 2: Combat-owned `AIDefinition.OnKilledPawn` must route to `Which::Ai(ai_def)` (NOT
/// `Which::Death`), even when a death provider is already cached on the pawn, and carry the `Killed` payload through
/// both immediate and deferred dispatch.
#[test]
fn sol_r1_combat_owned_ai_event_routes_to_ai_provider_with_killed_payload_despite_cached_death_provider() {
    use ow_behavior::kernel::natives as kernel_natives;
    use ow_behavior::registry::{Handler, register as register_behavior};
    use ow_core::ObjectPath;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::StructValue;
    use ow_vm::api::{FunctionDecl, NativePack};
    use packages::{Seq, Spec, VLink, beh, ev, install, provider_package};

    let death_seq = Seq {
        name: "DeathSeq",
        enabled_on_spawn: Some(true),
        events: vec![ev("OnPlayDeathPizazz", (0, 1)), ev("OnKilledPawn", (1, 1))],
        behaviors: vec![
            beh("DeathPizazz", "Behavior_ToySame", (0, 0)),
            beh("DeathWrongTarget", "Behavior_ToySame", (0, 0)),
        ],
        links: vec![(0, -1, 0.0), (1, -1, 0.0)],
        ..Seq::default()
    };
    let mut ai_ev = ev("OnKilledPawn", (0, 1));
    ai_ev.vars = (0, 1);
    let ai_seq = Seq {
        name: "AiSeq",
        enabled_on_spawn: Some(true),
        events: vec![ai_ev],
        behaviors: vec![beh("AiGotKill", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KilledPawn", "BVAR_Object")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyAiPawn", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    d.prop("Object", pawn_cls, "MyDeathDef", object);
    let holder_cls = d.cls("ToyHolder", object);
    d.prop("Object", holder_cls, "BehaviorProviderDefinition", object);

    let mut files = install(&[
        ("ToyDeathOnly", provider_package(&Spec::new("ToyDeathOnly", vec![death_seq], vec![]))),
        ("ToyAiDef", provider_package(&Spec::new("ToyAiDef", vec![ai_seq], vec![]))),
    ]);
    files.push(("SolR1AiRoute.upk".into(), d.build()));
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-solr1-f2-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let _guard = Dir(dir);

    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();
    crate::hit::with_state(&vm, |s| {
        s.on_behavior_event = Some(Rc::new(raise_behavior_event));
    })
    .unwrap();

    let obj_cls = vm.find_class("Core.Object").unwrap();
    let holder_id = vm.find_class("SolR1AiRoute.ToyHolder").unwrap();
    let n_pid = vm.space.names.intern("PID");
    let handle_st = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.BehaviorConsumerHandle",
            None,
            vec![PropertyDecl::new(n_pid, PropKind::Int)],
        )
        .unwrap();
    let p_handle_out = PropertyDecl::new(
        vm.space.names.intern("ConsumerHandle"),
        PropKind::Struct(handle_st),
    )
    .with_flags(PropertyDecl::OUT);
    let p_killed = PropertyDecl::new(
        vm.space.names.intern("Killed"),
        PropKind::Object { class: obj_cls },
    );
    let f_on_killed = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_KILLED_PAWN).unwrap(),
                "AIDefinition.OnKilledPawn(out BehaviorConsumerHandle,object)",
            )
            .with_owner(holder_id)
            .with_params(vec![p_handle_out, p_killed]),
        )
        .unwrap();
    crate::l3_l5_tail::register(&mut vm).unwrap();

    let pawn = make(&mut vm, "SolR1AiRoute.ToyAiPawn");
    let victim1 = make(&mut vm, "SolR1AiRoute.ToyAiPawn");
    let victim2 = make(&mut vm, "SolR1AiRoute.ToyAiPawn");
    let death_bpd = def(&mut vm, "ToyDeathOnly");
    let ai_bpd = def(&mut vm, "ToyAiDef");
    let death_holder = make(&mut vm, "SolR1AiRoute.ToyHolder");
    let ai_holder = make(&mut vm, "SolR1AiRoute.ToyHolder");
    crate::hit::access::set(&mut vm, death_holder, "BehaviorProviderDefinition", Value::Object(Some(death_bpd))).unwrap();
    crate::hit::access::set(&mut vm, ai_holder, "BehaviorProviderDefinition", Value::Object(Some(ai_bpd))).unwrap();
    crate::hit::access::set(&mut vm, pawn, "MyDeathDef", Value::Object(Some(death_holder))).unwrap();

    let pid = kernel_natives::allocate(&mut vm, crate::death::CONSUMER_OWNER, 200).unwrap();
    crate::hit::with_state(&vm, |s| {
        s.consumers.insert(pid, pawn);
    })
    .unwrap();
    let handle_val = Value::Struct(Rc::new(StructValue {
        ty: handle_st,
        fields: vec![Value::Int(pid)],
    }));

    // Track every (behavior_name, live_killed_object) observed; on the first AiGotKill, raise a nested
    // OnKilledPawn(victim2) onto the SAME running AI provider to exercise deferred dispatch with payload.
    let seen: Rc<RefCell<Vec<(String, Option<ObjRef>)>>> = Rc::new(RefCell::new(Vec::new()));
    let seen_c = Rc::clone(&seen);
    let nested_sent = Rc::new(std::cell::Cell::new(false));
    let nested_flag = Rc::clone(&nested_sent);
    let handle_nested = handle_val.clone();
    register_behavior(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(move |vm, p, id, _ev| {
            let bname = p.behavior(id).name.clone();
            let live = p.variables("AiSeq").first().and_then(|v| v.live);
            seen_c.borrow_mut().push((bname.clone(), live));
            if bname == "AiGotKill" && !nested_flag.get() {
                nested_flag.set(true);
                vm.call(f_on_killed, Some(ai_holder), vec![handle_nested.clone(), Value::Object(Some(victim2))])
                    .map_err(BehaviorError::Vm)?;
            }
            Ok(Vec::new())
        }),
    )
    .unwrap();

    // 1. Pre-populate and cache Which::Death on `pawn`.
    let death_ev = BehaviorEvent {
        pawn,
        definition: Some(death_holder),
        killer: None,
        name: "OnPlayDeathPizazz".into(),
        broadcast: false,
        target: BehaviorTarget::Death,
        payload: None,
    };
    raise_behavior_event(&mut vm, &death_ev).unwrap();
    assert_eq!(seen.borrow().as_slice(), &[("DeathPizazz".to_string(), None)]);

    // 2. Call AIDefinition.OnKilledPawn(handle, victim1): must hit Which::Ai(ai_holder) (NOT cached Which::Death)
    //    with Killed == Some(victim1), then drain the deferred nested OnKilledPawn with Killed == Some(victim2).
    vm.call(f_on_killed, Some(ai_holder), vec![handle_val, Value::Object(Some(victim1))])
        .unwrap();
    assert_eq!(
        seen.borrow().as_slice(),
        &[
            ("DeathPizazz".to_string(), None),
            ("AiGotKill".to_string(), Some(victim1)),
            ("AiGotKill".to_string(), Some(victim2)),
        ],
        "AI provider must receive both immediate (victim1) and deferred (victim2) Killed payloads without hitting DeathWrongTarget"
    );
    let death_kill_count = providers(&vm)
        .unwrap()
        .borrow()
        .held
        .get(&(pawn, Which::Death))
        .and_then(|h| h.provider.as_ref())
        .map(|p| p.event_trigger_count("OnKilledPawn"))
        .unwrap();
    assert_eq!(death_kill_count, 0, "cached Which::Death provider must not receive AI events");
}

/// Cross-lane pre-Sol #889 audit regressions:
/// 1. Med: `fire_or_defer`'s `payload: None` branch (`WillowAIDefinition.OnRevivedPlayerMaster` via `Owner::Crate`)
///    must snapshot `Provider::state_snapshot()` and mark an escaping `NotYet` with `after_partial_writes` when
///    provider-only state mutated (even with 0 VM heap writes).
/// 2. Low: a cold `Which::Ai(ai_def)` whose `check_payload` refuses with `NotYet` must NOT allocate a consumer PID
///    in `Kernel` or leave a cached entry in `Providers::held`.
#[test]
fn combat_owned_ai_none_payload_marks_provider_partial_writes_and_cold_payload_preflight_leaves_no_cache() {
    use ow_behavior::kernel::natives as kernel_natives;
    use ow_behavior::registry::{Handler, register as register_behavior};
    use ow_core::ObjectPath;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::StructValue;
    use ow_vm::api::{FunctionDecl, NativePack};
    use packages::{Seq, Spec, VLink, beh, ev, install, provider_package};

    // 1. Provider for OnRevivedPlayerMaster (payload: None) whose behavior refuses with NotYet (0 heap writes).
    let revive_seq = Seq {
        name: "ReviveSeq",
        enabled_on_spawn: Some(true),
        events: vec![ev("OnRevivedPlayerMaster", (0, 1))],
        behaviors: vec![beh("ReviveRefuse", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        ..Seq::default()
    };
    // 2. Provider for OnKilledPawn binding `BVAR_NamedKismetVariable` so `check_payload` returns `NotYet::not_read`.
    let mut bad_ev = ev("OnKilledPawn", (0, 1));
    bad_ev.vars = (0, 1);
    let bad_seq = Seq {
        name: "BadPayloadSeq",
        enabled_on_spawn: Some(true),
        events: vec![bad_ev],
        behaviors: vec![beh("NeverRuns", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KismetVar", "BVAR_NamedKismetVariable")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyAiPawn2", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    d.prop("Object", pawn_cls, "MyDeathDef", object);
    let holder_cls = d.cls("ToyHolder2", object);
    d.prop("Object", holder_cls, "BehaviorProviderDefinition", object);

    let mut files = install(&[
        ("ToyReviveFail", provider_package(&Spec::new("ToyReviveFail", vec![revive_seq], vec![]))),
        ("ToyBadPayload", provider_package(&Spec::new("ToyBadPayload", vec![bad_seq], vec![]))),
    ]);
    files.push(("AuditAiFixes.upk".into(), d.build()));
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-audit889-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let _guard = Dir(dir);

    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();
    crate::hit::with_state(&vm, |s| {
        s.on_behavior_event = Some(Rc::new(raise_behavior_event));
    })
    .unwrap();

    let obj_cls = vm.find_class("Core.Object").unwrap();
    let holder_id = vm.find_class("AuditAiFixes.ToyHolder2").unwrap();
    let n_pid = vm.space.names.intern("PID");
    let handle_st = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.BehaviorConsumerHandle",
            None,
            vec![PropertyDecl::new(n_pid, PropKind::Int)],
        )
        .unwrap();
    let p_handle_out = PropertyDecl::new(
        vm.space.names.intern("ConsumerHandle"),
        PropKind::Struct(handle_st),
    )
    .with_flags(PropertyDecl::OUT);
    let p_killed = PropertyDecl::new(
        vm.space.names.intern("Killed"),
        PropKind::Object { class: obj_cls },
    );
    let f_on_revived = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_REVIVED_PLAYER_MASTER).unwrap(),
                "WillowAIDefinition.OnRevivedPlayerMaster(out BehaviorConsumerHandle)",
            )
            .with_owner(holder_id)
            .with_params(vec![p_handle_out.clone()]),
        )
        .unwrap();
    let f_on_killed = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_KILLED_PAWN).unwrap(),
                "AIDefinition.OnKilledPawn(out BehaviorConsumerHandle,object)",
            )
            .with_owner(holder_id)
            .with_params(vec![p_handle_out, p_killed]),
        )
        .unwrap();
    crate::l3_l5_tail::register(&mut vm).unwrap();

    let pawn = make(&mut vm, "AuditAiFixes.ToyAiPawn2");
    let victim = make(&mut vm, "AuditAiFixes.ToyAiPawn2");
    let revive_bpd = def(&mut vm, "ToyReviveFail");
    let bad_bpd = def(&mut vm, "ToyBadPayload");
    let revive_holder = make(&mut vm, "AuditAiFixes.ToyHolder2");
    let bad_holder = make(&mut vm, "AuditAiFixes.ToyHolder2");
    crate::hit::access::set(&mut vm, revive_holder, "BehaviorProviderDefinition", Value::Object(Some(revive_bpd)))
        .unwrap();
    crate::hit::access::set(&mut vm, bad_holder, "BehaviorProviderDefinition", Value::Object(Some(bad_bpd))).unwrap();

    // Claim PID 200 for the combat-owned consumer; PID 1 remains free so we can detect any unwanted register_consumer.
    let pid = kernel_natives::allocate(&mut vm, crate::death::CONSUMER_OWNER, 200).unwrap();
    crate::hit::with_state(&vm, |s| {
        s.consumers.insert(pid, pawn);
    })
    .unwrap();
    let handle_val = Value::Struct(Rc::new(StructValue {
        ty: handle_st,
        fields: vec![Value::Int(pid)],
    }));

    register_behavior(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(|_vm, _p, _id, _ev| {
            Err(BehaviorError::Vm(
                ow_core::NotYet::not_read("revive handler refusal", "NATIVE_L3_L5_TAIL.md").into(),
            ))
        }),
    )
    .unwrap();

    // Pre-decode both BPDs so their subobjects are resident while both Which::Ai providers stay cold in Providers.
    let _ = ow_behavior::provider::decode(&mut vm, bad_bpd).unwrap();
    let _ = ow_behavior::provider::decode(&mut vm, revive_bpd).unwrap();

    // Case 1 (Low): Cold Which::Ai(bad_holder) fails check_payload BEFORE register_consumer or caching in Providers.
    assert!(kernel_natives::owner_of(&vm, 1).unwrap().is_none(), "PID 1 must start free");
    let err_pre = vm
        .call(
            f_on_killed,
            Some(bad_holder),
            vec![handle_val.clone(), Value::Object(Some(victim))],
        )
        .unwrap_err();
    assert!(
        matches!(&err_pre, VmError::NotYet(n) if !ow_core::notyet::is_partial_writes(&n.what)),
        "cold check_payload refusal must stay unmarked NotYet: {err_pre:?}"
    );
    assert!(
        kernel_natives::owner_of(&vm, 1).unwrap().is_none(),
        "cold check_payload refusal must not allocate a consumer PID in Kernel"
    );
    assert!(
        !providers(&vm)
            .unwrap()
            .borrow()
            .held
            .contains_key(&(pawn, Which::Ai(bad_bpd))),
        "cold check_payload refusal must not leave a cached provider in Providers::held"
    );

    // Case 2 (Med): OnRevivedPlayerMaster (payload: None) mutates provider trigger_count before handler refuses with
    // NotYet (0 heap writes, 0 loads, 0 draws) -> fire_or_defer must mark the escaping NotYet with after_partial_writes.
    let vm_marks = |vm: &Vm| {
        (
            vm.space.heap.committed_writes(),
            vm.rng.draws(),
            vm.defs.load_transitions(),
            vm.class_code_loads(),
        )
    };
    let marks_before = vm_marks(&vm);
    let err_revive = vm
        .call(f_on_revived, Some(revive_holder), vec![handle_val])
        .unwrap_err();
    assert_eq!(vm_marks(&vm), marks_before, "0 VM writes/draws/loads occurred — only provider state moved");
    assert!(
        matches!(&err_revive, VmError::NotYet(n) if ow_core::notyet::is_partial_writes(&n.what)),
        "OnRevivedPlayerMaster provider-only mutation before NotYet must carry after_partial_writes: {err_revive:?}"
    );
    let revive_triggers = providers(&vm)
        .unwrap()
        .borrow()
        .held
        .get(&(pawn, Which::Ai(revive_bpd)))
        .and_then(|h| h.provider.as_ref())
        .map(|p| p.event_trigger_count("OnRevivedPlayerMaster"))
        .unwrap();
    assert_eq!(revive_triggers, 1, "provider trigger_count moved before handler refused");
}

/// PR #889 Sol r2 finding 1 (High): when an `OnRevivedPlayerMaster` handler mutates its provider's trigger count and
/// defers an `OnKilledPawn` onto the same provider whose payload fails `check_payload` during `drain()`, the outer
/// `as_raise` MUST mark the escaping `NotYet` with `after_partial_writes`.
#[test]
fn sol_r2_deferred_ai_preflight_refusal_after_provider_mutation_marks_partial_writes() {
    use ow_behavior::kernel::natives as kernel_natives;
    use ow_behavior::registry::{Handler, register as register_behavior};
    use ow_core::ObjectPath;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::StructValue;
    use ow_vm::api::{FunctionDecl, NativePack};
    use packages::{Seq, Spec, VLink, beh, ev, install, provider_package};

    let mut bad_killed_ev = ev("OnKilledPawn", (1, 1));
    bad_killed_ev.vars = (0, 1);
    let seq = Seq {
        name: "ReviveThenBadKill",
        enabled_on_spawn: Some(true),
        events: vec![ev("OnRevivedPlayerMaster", (0, 1)), bad_killed_ev],
        behaviors: vec![
            beh("DeferBadKill", "Behavior_ToySame", (0, 0)),
            beh("NeverRuns", "Behavior_ToySame", (0, 0)),
        ],
        links: vec![(0, 0, 0.0), (1, 0, 0.0)],
        variables: vec![("KismetKilled", "BVAR_NamedKismetVariable")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyAiPawnR2", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    d.prop("Object", pawn_cls, "MyDeathDef", object);
    let holder_cls = d.cls("ToyHolderR2", object);
    d.prop("Object", holder_cls, "BehaviorProviderDefinition", object);

    let mut files = install(&[(
        "ToyDeferBadKill",
        provider_package(&Spec::new("ToyDeferBadKill", vec![seq], vec![])),
    )]);
    files.push(("SolR2Defer.upk".into(), d.build()));
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-solr2-defer-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let _guard = Dir(dir);

    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();
    with_state(&vm, |s| s.on_behavior_event = Some(Rc::new(raise_behavior_event))).unwrap();

    let pawn_id = vm.find_class("SolR2Defer.ToyAiPawnR2").unwrap();
    let holder_id = vm.find_class("SolR2Defer.ToyHolderR2").unwrap();
    let bpd = def(&mut vm, "ToyDeferBadKill");
    let _ = ow_behavior::provider::decode(&mut vm, bpd).unwrap();

    let pawn = vm.space.alloc(pawn_id, "Pawn_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let victim = vm.space.alloc(pawn_id, "Victim_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let ai_holder = vm.space.alloc(holder_id, "AiHolder_0", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_holder, "BehaviorProviderDefinition", Value::Object(Some(bpd))).unwrap();

    let handle_sid = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.BehaviorConsumerHandle",
            None,
            vec![PropertyDecl::new(vm.space.names.intern("PID"), PropKind::Int)],
        )
        .unwrap();
    let p_handle = PropertyDecl::new(vm.space.names.intern("ConsumerHandle"), PropKind::Struct(handle_sid))
        .with_flags(PropertyDecl::OUT);
    let p_killed = PropertyDecl::new(vm.space.names.intern("Killed"), PropKind::Object { class: pawn_id });
    let f_revive = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_REVIVED_PLAYER_MASTER).unwrap(),
                "WillowAIDefinition.OnRevivedPlayerMaster(out BehaviorConsumerHandle)",
            )
            .with_owner(holder_id)
            .with_params(vec![p_handle.clone()]),
        )
        .unwrap();
    let f_killed = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_KILLED_PAWN).unwrap(),
                "AIDefinition.OnKilledPawn(out BehaviorConsumerHandle,object)",
            )
            .with_owner(holder_id)
            .with_params(vec![p_handle, p_killed]),
        )
        .unwrap();
    crate::l3_l5_tail::register(&mut vm).unwrap();

    let pid = kernel_natives::allocate(&mut vm, crate::death::CONSUMER_OWNER, 210).unwrap();
    with_state(&vm, |s| {
        s.consumers.insert(pid, pawn);
    })
    .unwrap();
    let handle_val = Value::Struct(Rc::new(StructValue {
        ty: handle_sid,
        fields: vec![Value::Int(pid)],
    }));

    let handle_for_cb = handle_val.clone();
    register_behavior(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(move |vm, p, id, _| {
            if p.behavior(id).name == "DeferBadKill" {
                // Defer a failing-preflight OnKilledPawn onto the exact same held provider!
                vm.call(f_killed, Some(ai_holder), vec![handle_for_cb.clone(), Value::Object(Some(victim))])
                    .map_err(ow_behavior::provider::BehaviorError::Vm)?;
            }
            Ok(Vec::new())
        }),
    )
    .unwrap();

    let err = vm.call(f_revive, Some(ai_holder), vec![handle_val]).unwrap_err();
    assert!(
        matches!(&err, VmError::NotYet(n) if ow_core::notyet::is_partial_writes(&n.what)),
        "deferred check_payload NotYet after OnRevivedPlayerMaster mutated provider state must carry after_partial_writes: {err:?}"
    );
    let triggers = providers(&vm)
        .unwrap()
        .borrow()
        .held
        .get(&(pawn, Which::Ai(bpd)))
        .and_then(|h| h.provider.as_ref())
        .map(|p| p.event_trigger_count("OnRevivedPlayerMaster"))
        .unwrap();
    assert_eq!(triggers, 1, "OnRevivedPlayerMaster trigger count was committed before deferred failure");
}

/// PR #889 Sol r2 finding 2 (Med): combat-owned AI event dispatch must inspect BOTH `BehaviorProviderDefinition` and
/// `AIBehaviorProviderDefinition`, preflighting all applicable providers before firing and dispatching to both.
#[test]
fn sol_r2_combat_owned_ai_event_dispatches_to_both_behavior_and_ai_behavior_providers() {
    use ow_behavior::kernel::natives as kernel_natives;
    use ow_behavior::registry::{Handler, register as register_behavior};
    use ow_core::ObjectPath;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::StructValue;
    use ow_vm::api::{FunctionDecl, NativePack};
    use packages::{Seq, Spec, VLink, beh, ev, install, provider_package};

    // First provider: does NOT handle OnKilledPawn (only OnOther).
    let other_seq = Seq {
        name: "OtherSeq",
        enabled_on_spawn: Some(true),
        events: vec![ev("OnOther", (0, 1))],
        behaviors: vec![beh("OtherBeh", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        ..Seq::default()
    };
    // Second provider (AIBehaviorProviderDefinition): handles OnKilledPawn with BVAR_Object payload.
    let mut kill_ev = ev("OnKilledPawn", (0, 1));
    kill_ev.vars = (0, 1);
    let kill_seq = Seq {
        name: "AiKillSeq",
        enabled_on_spawn: Some(true),
        events: vec![kill_ev],
        behaviors: vec![beh("AiKillBeh", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KilledObj", "BVAR_Object")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };
    // Third provider: failing-preflight BVAR_NamedKismetVariable on OnKilledPawn (to verify preflight before firing).
    let mut bad_ev = ev("OnKilledPawn", (0, 1));
    bad_ev.vars = (0, 1);
    let bad_seq = Seq {
        name: "BadKillSeq",
        enabled_on_spawn: Some(true),
        events: vec![bad_ev],
        behaviors: vec![beh("NeverRuns", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KismetVar", "BVAR_NamedKismetVariable")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyAiPawnDual", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    d.prop("Object", pawn_cls, "MyDeathDef", object);
    let ai_cls = d.cls("ToyDualAiDef", object);
    d.prop("Object", ai_cls, "BehaviorProviderDefinition", object);
    d.prop("Object", ai_cls, "AIBehaviorProviderDefinition", object);

    let mut files = install(&[
        ("ToyOtherProv", provider_package(&Spec::new("ToyOtherProv", vec![other_seq], vec![]))),
        ("ToyAiKillProv", provider_package(&Spec::new("ToyAiKillProv", vec![kill_seq], vec![]))),
        ("ToyBadKillProv", provider_package(&Spec::new("ToyBadKillProv", vec![bad_seq], vec![]))),
    ]);
    files.push(("SolR2Dual.upk".into(), d.build()));
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-solr2-dual-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let _guard = Dir(dir);

    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();
    with_state(&vm, |s| s.on_behavior_event = Some(Rc::new(raise_behavior_event))).unwrap();

    let pawn_id = vm.find_class("SolR2Dual.ToyAiPawnDual").unwrap();
    let ai_id = vm.find_class("SolR2Dual.ToyDualAiDef").unwrap();
    let other_bpd = def(&mut vm, "ToyOtherProv");
    let kill_bpd = def(&mut vm, "ToyAiKillProv");
    let bad_bpd = def(&mut vm, "ToyBadKillProv");
    for bpd in [other_bpd, kill_bpd, bad_bpd] {
        let _ = ow_behavior::provider::decode(&mut vm, bpd).unwrap();
    }

    let pawn = vm.space.alloc(pawn_id, "Pawn_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let victim = vm.space.alloc(pawn_id, "Victim_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let ai_def = vm.space.alloc(ai_id, "DualAiDef_0", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_def, "BehaviorProviderDefinition", Value::Object(Some(other_bpd))).unwrap();
    set(&mut vm, ai_def, "AIBehaviorProviderDefinition", Value::Object(Some(kill_bpd))).unwrap();

    let handle_sid = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.BehaviorConsumerHandle",
            None,
            vec![PropertyDecl::new(vm.space.names.intern("PID"), PropKind::Int)],
        )
        .unwrap();
    let p_handle = PropertyDecl::new(vm.space.names.intern("ConsumerHandle"), PropKind::Struct(handle_sid))
        .with_flags(PropertyDecl::OUT);
    let p_killed = PropertyDecl::new(vm.space.names.intern("Killed"), PropKind::Object { class: pawn_id });
    let f_killed = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_KILLED_PAWN).unwrap(),
                "AIDefinition.OnKilledPawn(out BehaviorConsumerHandle,object)",
            )
            .with_owner(ai_id)
            .with_params(vec![p_handle, p_killed]),
        )
        .unwrap();
    crate::l3_l5_tail::register(&mut vm).unwrap();

    let seen: Rc<std::cell::RefCell<Vec<(String, Option<ObjRef>)>>> = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen_cb = Rc::clone(&seen);
    register_behavior(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(move |_vm, p, id, _| {
            let name = p.behavior(id).name.clone();
            let live = p.variables("AiKillSeq").first().and_then(|v| v.live);
            seen_cb.borrow_mut().push((name, live));
            Ok(Vec::new())
        }),
    )
    .unwrap();

    let pid = kernel_natives::allocate(&mut vm, crate::death::CONSUMER_OWNER, 220).unwrap();
    with_state(&vm, |s| {
        s.consumers.insert(pid, pawn);
    })
    .unwrap();
    let handle_val = Value::Struct(Rc::new(StructValue {
        ty: handle_sid,
        fields: vec![Value::Int(pid)],
    }));

    // 1. Both fields populated, only AIBehaviorProviderDefinition handles OnKilledPawn -> must fire with Killed == Some(victim).
    vm.call(f_killed, Some(ai_def), vec![handle_val.clone(), Value::Object(Some(victim))]).unwrap();
    assert_eq!(seen.borrow().as_slice(), &[("AiKillBeh".to_string(), Some(victim))]);

    // 2. Preflight across BOTH providers before firing: BehaviorProviderDefinition=kill_bpd,
    //    AIBehaviorProviderDefinition=bad_bpd -> refuses unmarked NotYet without firing kill_bpd again.
    seen.borrow_mut().clear();
    let ai_def_bad = vm.space.alloc(ai_id, "DualAiDef_Bad", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_def_bad, "BehaviorProviderDefinition", Value::Object(Some(kill_bpd))).unwrap();
    set(&mut vm, ai_def_bad, "AIBehaviorProviderDefinition", Value::Object(Some(bad_bpd))).unwrap();
    let err = vm
        .call(f_killed, Some(ai_def_bad), vec![handle_val, Value::Object(Some(victim))])
        .unwrap_err();
    assert!(
        matches!(&err, VmError::NotYet(n) if !ow_core::notyet::is_partial_writes(&n.what)),
        "failing second-provider preflight must refuse unmarked before first provider fires: {err:?}"
    );
    assert!(seen.borrow().is_empty(), "first provider must not fire when second provider fails preflight");
}

/// PR #889 Sol r2 finding 3 (Med): `OnRevivedPlayerMaster` must apply the exact same `link_id = 0` filter on both
/// kernel-owned (`Owner::Kernel`) and combat-owned (`Owner::Crate`) routes — a nonzero link (`link_id = 1`) must NOT
/// fire on either route, while link `0` fires on both.
#[test]
fn sol_r2_on_revived_player_master_link_filter_matches_kernel_and_combat_routes() {
    use ow_behavior::kernel::natives as kernel_natives;
    use ow_behavior::registry::{Handler, register as register_behavior};
    use ow_core::ObjectPath;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::StructValue;
    use ow_vm::api::{FunctionDecl, NativePack};
    use packages::{Seq, Spec, beh, ev, install, provider_package};

    let seq = Seq {
        name: "ReviveLinks",
        enabled_on_spawn: Some(true),
        events: vec![ev("OnRevivedPlayerMaster", (0, 2))],
        behaviors: vec![
            beh("LinkZeroBeh", "Behavior_ToySame", (0, 0)),
            beh("LinkOneBeh", "Behavior_ToySame", (0, 0)),
        ],
        links: vec![(0, 0, 0.0), (1, 1, 0.0)],
        ..Seq::default()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyAiPawnLink", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    d.prop("Object", pawn_cls, "MyDeathDef", object);
    let ai_cls = d.cls("ToyAiDefLink", object);
    d.prop("Object", ai_cls, "BehaviorProviderDefinition", object);

    let mut files = install(&[(
        "ToyReviveLink",
        provider_package(&Spec::new("ToyReviveLink", vec![seq], vec![])),
    )]);
    files.push(("SolR2Link.upk".into(), d.build()));
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-solr2-link-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let _guard = Dir(dir);

    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();
    with_state(&vm, |s| s.on_behavior_event = Some(Rc::new(raise_behavior_event))).unwrap();

    let obj_cls = vm.find_class("Core.Object").unwrap();
    let pawn_id = vm.find_class("SolR2Link.ToyAiPawnLink").unwrap();
    let ai_id = vm.find_class("SolR2Link.ToyAiDefLink").unwrap();
    let bpd = def(&mut vm, "ToyReviveLink");
    let _ = ow_behavior::provider::decode(&mut vm, bpd).unwrap();
    let pawn = vm.space.alloc(pawn_id, "Pawn_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let consumer = vm.instantiate(obj_cls, "Consumer_0").unwrap();
    let ai_def = vm.space.alloc(ai_id, "AiDef_0", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_def, "BehaviorProviderDefinition", Value::Object(Some(bpd))).unwrap();

    let bk_cls = vm.space.classes.define("GearboxFramework.BehaviorKernel", Some(obj_cls), vec![]).unwrap();
    let handle_sid = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.BehaviorConsumerHandle",
            None,
            vec![PropertyDecl::new(vm.space.names.intern("PID"), PropKind::Int)],
        )
        .unwrap();
    let p_consumer = PropertyDecl::new(vm.space.names.intern("Consumer"), PropKind::Object { class: obj_cls });
    let r_handle = PropertyDecl::new(vm.space.names.intern("ReturnValue"), PropKind::Struct(handle_sid));
    let p_handle = PropertyDecl::new(vm.space.names.intern("ConsumerHandle"), PropKind::Struct(handle_sid))
        .with_flags(PropertyDecl::OUT);
    let p_prov_def = PropertyDecl::new(vm.space.names.intern("ProviderDefinition"), PropKind::Object { class: obj_cls });
    let f_reg_consumer = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("GearboxFramework.BehaviorKernel.RegisterBehaviorConsumer").unwrap(),
                "BehaviorKernel.RegisterBehaviorConsumer(object)",
            )
            .with_owner(bk_cls)
            .with_params(vec![p_consumer])
            .with_result(r_handle),
        )
        .unwrap();
    let f_init_prov = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("GearboxFramework.BehaviorKernel.IntializeBehaviorProviderForConsumer").unwrap(),
                "BehaviorKernel.IntializeBehaviorProviderForConsumer(out BehaviorConsumerHandle,object)",
            )
            .with_owner(bk_cls)
            .with_params(vec![p_handle.clone(), p_prov_def]),
        )
        .unwrap();
    let f_revive = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_REVIVED_PLAYER_MASTER).unwrap(),
                "WillowAIDefinition.OnRevivedPlayerMaster(out BehaviorConsumerHandle)",
            )
            .with_owner(ai_id)
            .with_params(vec![p_handle]),
        )
        .unwrap();
    ow_behavior::kernel::natives::Pack.register(&mut vm).unwrap();
    crate::l3_l5_tail::register(&mut vm).unwrap();

    let seen: Rc<std::cell::RefCell<Vec<String>>> = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen_cb = Rc::clone(&seen);
    register_behavior(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(move |_vm, p, id, _| {
            seen_cb.borrow_mut().push(p.behavior(id).name.clone());
            Ok(Vec::new())
        }),
    )
    .unwrap();

    // 1. Kernel-owned route: only LinkZeroBeh runs (LinkOneBeh on link 1 is filtered out).
    let kernel_handle = vm.call(f_reg_consumer, None, vec![Value::Object(Some(consumer))]).unwrap().ret;
    vm.call(f_init_prov, None, vec![kernel_handle.clone(), Value::Object(Some(bpd))]).unwrap();
    vm.call(f_revive, Some(ai_def), vec![kernel_handle]).unwrap();
    let kernel_seen = seen.borrow().clone();
    assert_eq!(kernel_seen, vec!["LinkZeroBeh".to_string()], "kernel-owned must run only link 0");

    // 2. Combat-owned route: must match kernel-owned identically (only LinkZeroBeh runs, LinkOneBeh skipped).
    seen.borrow_mut().clear();
    let combat_pid = kernel_natives::allocate(&mut vm, crate::death::CONSUMER_OWNER, 230).unwrap();
    with_state(&vm, |s| {
        s.consumers.insert(combat_pid, pawn);
    })
    .unwrap();
    let combat_handle = Value::Struct(Rc::new(StructValue {
        ty: handle_sid,
        fields: vec![Value::Int(combat_pid)],
    }));
    vm.call(f_revive, Some(ai_def), vec![combat_handle]).unwrap();
    let combat_seen = seen.borrow().clone();
    assert_eq!(combat_seen, kernel_seen, "combat-owned must match kernel-owned link 0 filter");
}

/// PR #889 Sol r3 finding 1 (High): when a cold provider's `OnBehaviorSequenceEnabled` commits a trigger count and
/// queues a deferred event whose payload validation fails in `drain()`, while the original event matches no entry,
/// the newly cached provider retains its registration trigger count so the escaping `NotYet` MUST carry
/// `after_partial_writes()`.
#[test]
fn sol_r3_cold_provider_registration_trigger_count_before_deferred_failure_marks_partial_writes() {
    use ow_behavior::registry::{Handler, register as register_behavior};
    use packages::{Seq, Spec, VLink, beh, ev, install, provider_package};

    let mut bad_killed_ev = ev("OnKilledPawn", (1, 1));
    bad_killed_ev.vars = (0, 1);
    let seq = Seq {
        name: "ColdRegSeq",
        enabled_on_spawn: Some(true),
        events: vec![ev("OnBehaviorSequenceEnabled", (0, 1)), bad_killed_ev],
        behaviors: vec![
            beh("RegDeferBadKill", "Behavior_ToySame", (0, 0)),
            beh("NeverRuns", "Behavior_ToySame", (0, 0)),
        ],
        links: vec![(0, -1, 0.0), (1, -1, 0.0)],
        variables: vec![("KismetKilled", "BVAR_NamedKismetVariable")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyColdRegPawn", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    d.prop("Object", pawn_cls, "MyDeathDef", object);
    let holder_cls = d.cls("ToyColdRegHolder", object);
    d.prop("Object", holder_cls, "BehaviorProviderDefinition", object);

    let mut files = install(&[(
        "ToyColdRegProv",
        provider_package(&Spec::new("ToyColdRegProv", vec![seq], vec![])),
    )]);
    files.push(("SolR3ColdReg.upk".into(), d.build()));
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-solr3-coldreg-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let _guard = Dir(dir);

    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();

    let pawn_id = vm.find_class("SolR3ColdReg.ToyColdRegPawn").unwrap();
    let holder_id = vm.find_class("SolR3ColdReg.ToyColdRegHolder").unwrap();
    let bpd = def(&mut vm, "ToyColdRegProv");
    // Pre-decode bpd so VM load_transitions stay 0-delta during the raise (proving provider registration tracking
    // alone triggers after_partial_writes).
    let _ = ow_behavior::provider::decode(&mut vm, bpd).unwrap();

    let pawn = vm.space.alloc(pawn_id, "Pawn_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let victim = vm.space.alloc(pawn_id, "Victim_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let holder = vm.space.alloc(holder_id, "DeathHolder_0", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, holder, "BehaviorProviderDefinition", Value::Object(Some(bpd))).unwrap();
    set(&mut vm, pawn, "MyDeathDef", Value::Object(Some(holder))).unwrap();

    register_behavior(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(move |vm, p, id, _| {
            if p.behavior(id).name == "RegDeferBadKill" {
                let deferred_bad = BehaviorEvent {
                    pawn,
                    definition: Some(holder),
                    killer: Some(victim),
                    name: "OnKilledPawn".to_string(),
                    broadcast: false,
                    target: BehaviorTarget::Death,
                    payload: Some(vec![ow_behavior::kernel::PayloadElement::object(Some(victim))]),
                };
                raise_behavior_event(vm, &deferred_bad).map_err(ow_behavior::provider::BehaviorError::Vm)?;
            }
            Ok(Vec::new())
        }),
    )
    .unwrap();

    let marks_before = (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    );
    // Original event matches NO entry on the cold provider; only OnBehaviorSequenceEnabled fires during registration.
    let outer = BehaviorEvent {
        pawn,
        definition: Some(holder),
        killer: None,
        name: "OnUnmatchedEvent".to_string(),
        broadcast: false,
        target: BehaviorTarget::Death,
        payload: None,
    };
    let err = raise_behavior_event(&mut vm, &outer).unwrap_err();
    assert!(
        matches!(&err, VmError::NotYet(n) if ow_core::notyet::is_partial_writes(&n.what)),
        "escaping NotYet after cold provider registration committed trigger counts must carry after_partial_writes: {err:?}"
    );
    let marks_after = (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    );
    assert_eq!(marks_after, marks_before, "no VM heap/RNG/load mutations occurred; tracking is provider-state only");
    let (reg_triggers, kill_triggers) = providers(&vm)
        .unwrap()
        .borrow()
        .held
        .get(&(pawn, Which::Death))
        .and_then(|h| h.provider.as_ref())
        .map(|p| {
            (
                p.event_trigger_count("OnBehaviorSequenceEnabled"),
                p.event_trigger_count("OnKilledPawn"),
            )
        })
        .expect("cold provider remained cached in Providers::held after registration");
    assert_eq!(reg_triggers, 1, "OnBehaviorSequenceEnabled trigger count survived in cached provider");
    assert_eq!(kill_triggers, 0, "deferred OnKilledPawn failed check_payload before incrementing its trigger count");
}

/// PR #889 Sol r3 finding 2 (Med): when provider A is currently lent out (`provider: None`) and raises `OnKilledPawn`
/// across `[A, B]` (or `[B, A]`) where A has an unsupported payload binding and sibling B is idle, `preflight_ai_providers`
/// MUST validate A too and refuse BEFORE B runs (zero fires on B).
#[test]
fn sol_r3_reentrant_multi_provider_preflight_checks_lent_out_provider_before_idle_sibling() {
    use ow_behavior::kernel::natives as kernel_natives;
    use ow_behavior::registry::{Handler, register as register_behavior};
    use ow_core::ObjectPath;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::StructValue;
    use ow_vm::api::{FunctionDecl, NativePack};
    use packages::{Seq, Spec, VLink, beh, ev, install, provider_package};

    // Provider A: handles OnRevivedPlayerMaster (raises OnKilledPawn while A is lent out) AND has an unsupported
    // BVAR_NamedKismetVariable binding on OnKilledPawn.
    let mut bad_kill_ev = ev("OnKilledPawn", (1, 1));
    bad_kill_ev.vars = (0, 1);
    let seq_a = Seq {
        name: "ProvASeq",
        enabled_on_spawn: Some(true),
        events: vec![ev("OnRevivedPlayerMaster", (0, 1)), bad_kill_ev],
        behaviors: vec![
            beh("RaiseKillOnBoth", "Behavior_ToySame", (0, 0)),
            beh("NeverRunsA", "Behavior_ToySame", (0, 0)),
        ],
        links: vec![(0, 0, 0.0), (1, 0, 0.0)],
        variables: vec![("KismetVar", "BVAR_NamedKismetVariable")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };
    // Provider B: idle sibling with a valid BVAR_Object binding on OnKilledPawn.
    let mut ok_kill_ev = ev("OnKilledPawn", (0, 1));
    ok_kill_ev.vars = (0, 1);
    let seq_b = Seq {
        name: "ProvBSeq",
        enabled_on_spawn: Some(true),
        events: vec![ok_kill_ev],
        behaviors: vec![beh("SiblingBRuns", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KilledObj", "BVAR_Object")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyReentrantPawn", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    d.prop("Object", pawn_cls, "MyDeathDef", object);
    let ai_cls = d.cls("ToyReentrantAiDef", object);
    d.prop("Object", ai_cls, "BehaviorProviderDefinition", object);
    d.prop("Object", ai_cls, "AIBehaviorProviderDefinition", object);

    let mut files = install(&[
        ("ToyProvA", provider_package(&Spec::new("ToyProvA", vec![seq_a], vec![]))),
        ("ToyProvB", provider_package(&Spec::new("ToyProvB", vec![seq_b], vec![]))),
    ]);
    files.push(("SolR3Reentrant.upk".into(), d.build()));
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-solr3-reentrant-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let _guard = Dir(dir);

    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();
    with_state(&vm, |s| s.on_behavior_event = Some(Rc::new(raise_behavior_event))).unwrap();

    let pawn_id = vm.find_class("SolR3Reentrant.ToyReentrantPawn").unwrap();
    let ai_id = vm.find_class("SolR3Reentrant.ToyReentrantAiDef").unwrap();
    let prov_a = def(&mut vm, "ToyProvA");
    let prov_b = def(&mut vm, "ToyProvB");

    let pawn = vm.space.alloc(pawn_id, "Pawn_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let victim = vm.space.alloc(pawn_id, "Victim_0", None, ow_object::heap::Origin::Runtime).unwrap();
    // Order 1: [prov_b, prov_a] (idle B comes FIRST in prov_defs while lent-out A comes second!).
    let ai_def_ba = vm.space.alloc(ai_id, "AiDef_BA", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_def_ba, "BehaviorProviderDefinition", Value::Object(Some(prov_b))).unwrap();
    set(&mut vm, ai_def_ba, "AIBehaviorProviderDefinition", Value::Object(Some(prov_a))).unwrap();
    // Order 2: [prov_a, prov_b].
    let ai_def_ab = vm.space.alloc(ai_id, "AiDef_AB", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_def_ab, "BehaviorProviderDefinition", Value::Object(Some(prov_a))).unwrap();
    set(&mut vm, ai_def_ab, "AIBehaviorProviderDefinition", Value::Object(Some(prov_b))).unwrap();

    let handle_sid = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.BehaviorConsumerHandle",
            None,
            vec![PropertyDecl::new(vm.space.names.intern("PID"), PropKind::Int)],
        )
        .unwrap();
    let p_handle = PropertyDecl::new(vm.space.names.intern("ConsumerHandle"), PropKind::Struct(handle_sid))
        .with_flags(PropertyDecl::OUT);
    let p_killed = PropertyDecl::new(vm.space.names.intern("Killed"), PropKind::Object { class: pawn_id });
    let f_revive = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_REVIVED_PLAYER_MASTER).unwrap(),
                "WillowAIDefinition.OnRevivedPlayerMaster(out BehaviorConsumerHandle)",
            )
            .with_owner(ai_id)
            .with_params(vec![p_handle.clone()]),
        )
        .unwrap();
    let f_killed = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_KILLED_PAWN).unwrap(),
                "AIDefinition.OnKilledPawn(out BehaviorConsumerHandle,object)",
            )
            .with_owner(ai_id)
            .with_params(vec![p_handle, p_killed]),
        )
        .unwrap();
    crate::l3_l5_tail::register(&mut vm).unwrap();

    let pid = kernel_natives::allocate(&mut vm, crate::death::CONSUMER_OWNER, 240).unwrap();
    with_state(&vm, |s| {
        s.consumers.insert(pid, pawn);
    })
    .unwrap();
    let handle_val = Value::Struct(Rc::new(StructValue {
        ty: handle_sid,
        fields: vec![Value::Int(pid)],
    }));

    let b_fires: Rc<std::cell::Cell<usize>> = Rc::new(std::cell::Cell::new(0));
    let inner_err_ba: Rc<std::cell::RefCell<Option<VmError>>> = Rc::new(std::cell::RefCell::new(None));
    let inner_err_ab: Rc<std::cell::RefCell<Option<VmError>>> = Rc::new(std::cell::RefCell::new(None));
    let b_fires_cb = Rc::clone(&b_fires);
    let err_ba_cb = Rc::clone(&inner_err_ba);
    let err_ab_cb = Rc::clone(&inner_err_ab);
    let handle_cb = handle_val.clone();
    register_behavior(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(move |vm, p, id, _| {
            let name = p.behavior(id).name.as_str();
            if name == "SiblingBRuns" {
                b_fires_cb.set(b_fires_cb.get() + 1);
            } else if name == "RaiseKillOnBoth" {
                // Provider A is currently lent out (`provider: None` in Providers::held).
                let r1 = vm.call(f_killed, Some(ai_def_ba), vec![handle_cb.clone(), Value::Object(Some(victim))]);
                *err_ba_cb.borrow_mut() = r1.err();
                let r2 = vm.call(f_killed, Some(ai_def_ab), vec![handle_cb.clone(), Value::Object(Some(victim))]);
                *err_ab_cb.borrow_mut() = r2.err();
            }
            Ok(Vec::new())
        }),
    )
    .unwrap();

    vm.call(f_revive, Some(ai_def_ab), vec![handle_val]).unwrap();
    assert_eq!(b_fires.get(), 0, "idle sibling provider B must NEVER fire when lent-out provider A fails preflight");
    assert!(
        matches!(inner_err_ba.borrow().as_ref(), Some(VmError::NotYet(n)) if !ow_core::notyet::is_partial_writes(&n.what)),
        "order [B, A] must refuse preflight before B runs: {:?}",
        inner_err_ba.borrow()
    );
    assert!(
        matches!(inner_err_ab.borrow().as_ref(), Some(VmError::NotYet(n)) if !ow_core::notyet::is_partial_writes(&n.what)),
        "order [A, B] must refuse preflight before B runs: {:?}",
        inner_err_ab.borrow()
    );
    assert!(
        providers(&vm)
            .unwrap()
            .borrow()
            .held
            .get(&(pawn, Which::Ai(prov_b)))
            .and_then(|h| h.provider.as_ref())
            .map_or(0, |p| p.event_trigger_count("OnKilledPawn"))
            == 0,
        "sibling provider B must have 0 OnKilledPawn triggers"
    );
}

/// PR #889 Sol r3 finding 3 (Med): cold preflight on an unloaded provider definition (and on a resident provider whose
/// child behaviors/conditions are unloaded) MUST NOT mutate VM residency (`loaded` set, `load_transitions`, heap size,
/// or committed writes) when refusing an unsupported payload binding, while valid cold providers still load and run
/// cleanly after preflight.
#[test]
fn sol_r3_cold_unloaded_provider_preflight_is_load_free_and_leaves_vm_residency_unchanged() {
    use ow_behavior::kernel::natives as kernel_natives;
    use ow_behavior::registry::{Handler, register as register_behavior};
    use ow_core::ObjectPath;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::StructValue;
    use ow_vm::api::{FunctionDecl, NativePack};
    use packages::{Seq, Spec, VLink, beh, ev, install, provider_package};

    let mut bad_ev = ev("OnKilledPawn", (0, 1));
    bad_ev.vars = (0, 1);
    let bad_seq = Seq {
        name: "ColdBadSeq",
        enabled_on_spawn: Some(true),
        condition: true,
        events: vec![bad_ev],
        behaviors: vec![beh("ColdBadBeh", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KismetVar", "BVAR_NamedKismetVariable")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };
    let mut good_ev = ev("OnKilledPawn", (0, 1));
    good_ev.vars = (0, 1);
    let good_seq = Seq {
        name: "ColdGoodSeq",
        enabled_on_spawn: Some(true),
        condition: true,
        events: vec![good_ev],
        behaviors: vec![beh("ColdGoodBeh", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KilledObj", "BVAR_Object")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyColdPrePawn", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    d.prop("Object", pawn_cls, "MyDeathDef", object);
    let ai_cls = d.cls("ToyColdPreAiDef", object);
    d.prop("Object", ai_cls, "BehaviorProviderDefinition", object);

    let mut files = install(&[
        ("ToyColdBad1", provider_package(&Spec::new("ToyColdBad1", vec![bad_seq.clone()], vec![]))),
        ("ToyColdBad2", provider_package(&Spec::new("ToyColdBad2", vec![bad_seq], vec![]))),
        ("ToyColdGood", provider_package(&Spec::new("ToyColdGood", vec![good_seq], vec![]))),
    ]);
    files.push(("SolR3ColdPre.upk".into(), d.build()));
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-solr3-coldpre-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let _guard = Dir(dir);

    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();
    with_state(&vm, |s| s.on_behavior_event = Some(Rc::new(raise_behavior_event))).unwrap();

    let pawn_id = vm.find_class("SolR3ColdPre.ToyColdPrePawn").unwrap();
    let ai_id = vm.find_class("SolR3ColdPre.ToyColdPreAiDef").unwrap();
    let unloaded_def = |vm: &mut Vm, pkg_name: &str, export_name: &str| -> ObjRef {
        let pkg_id = vm
            .defs
            .code_mut()
            .1
            .load(&ow_core::PackageName::parse(pkg_name).unwrap())
            .unwrap();
        let export_idx = vm
            .defs
            .packages()
            .get(pkg_id)
            .find_export(export_name)
            .unwrap()
            .unwrap();
        vm.defs.handle_of_ref(&mut vm.space, pkg_id, export_idx).unwrap()
    };
    let cold_bad_bpd = unloaded_def(&mut vm, "ToyColdBad1", "ToyColdBad1");
    let res_bad_bpd = def(&mut vm, "ToyColdBad2");
    let cold_good_bpd = unloaded_def(&mut vm, "ToyColdGood", "ToyColdGood");
    assert!(vm.defs.is_unloaded(&vm.space, cold_bad_bpd), "cold_bad_bpd must start unloaded");
    assert!(vm.defs.is_unloaded(&vm.space, cold_good_bpd), "cold_good_bpd must start unloaded");
    // res_bad_bpd itself is resident (loaded via `def`), while its child behavior and enable condition remain unloaded.
    assert!(vm.defs.is_loaded(&vm.space, res_bad_bpd));

    let pawn = vm.space.alloc(pawn_id, "Pawn_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let victim = vm.space.alloc(pawn_id, "Victim_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let ai_cold_bad = vm.space.alloc(ai_id, "AiColdBad", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_cold_bad, "BehaviorProviderDefinition", Value::Object(Some(cold_bad_bpd))).unwrap();
    let ai_res_bad = vm.space.alloc(ai_id, "AiResBad", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_res_bad, "BehaviorProviderDefinition", Value::Object(Some(res_bad_bpd))).unwrap();
    let ai_cold_good = vm.space.alloc(ai_id, "AiColdGood", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_cold_good, "BehaviorProviderDefinition", Value::Object(Some(cold_good_bpd))).unwrap();

    let handle_sid = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.BehaviorConsumerHandle",
            None,
            vec![PropertyDecl::new(vm.space.names.intern("PID"), PropKind::Int)],
        )
        .unwrap();
    let p_handle = PropertyDecl::new(vm.space.names.intern("ConsumerHandle"), PropKind::Struct(handle_sid))
        .with_flags(PropertyDecl::OUT);
    let p_killed = PropertyDecl::new(vm.space.names.intern("Killed"), PropKind::Object { class: pawn_id });
    let f_killed = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_KILLED_PAWN).unwrap(),
                "AIDefinition.OnKilledPawn(out BehaviorConsumerHandle,object)",
            )
            .with_owner(ai_id)
            .with_params(vec![p_handle, p_killed]),
        )
        .unwrap();
    crate::l3_l5_tail::register(&mut vm).unwrap();

    let seen: Rc<std::cell::RefCell<Vec<(String, Option<ObjRef>)>>> = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen_cb = Rc::clone(&seen);
    register_behavior(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(move |_vm, p, id, _| {
            let name = p.behavior(id).name.clone();
            let live = p.variables("ColdGoodSeq").first().and_then(|v| v.live);
            seen_cb.borrow_mut().push((name, live));
            Ok(Vec::new())
        }),
    )
    .unwrap();

    let pid = kernel_natives::allocate(&mut vm, crate::death::CONSUMER_OWNER, 250).unwrap();
    with_state(&vm, |s| {
        s.consumers.insert(pid, pawn);
    })
    .unwrap();
    let handle_val = Value::Struct(Rc::new(StructValue {
        ty: handle_sid,
        fields: vec![Value::Int(pid)],
    }));

    let residency = |vm: &Vm| {
        (
            vm.defs.load_transitions(),
            vm.space.heap.len(),
            vm.space.heap.committed_writes(),
            vm.class_code_loads(),
            vm.rng.draws(),
        )
    };

    // 1. Fully cold/unloaded provider with unsupported payload binding -> refuses unmarked with ZERO residency changes.
    let before_cold = residency(&vm);
    let err_cold = vm
        .call(f_killed, Some(ai_cold_bad), vec![handle_val.clone(), Value::Object(Some(victim))])
        .unwrap_err();
    assert!(
        matches!(&err_cold, VmError::NotYet(n) if !ow_core::notyet::is_partial_writes(&n.what)),
        "cold unloaded preflight refusal must stay unmarked NotYet: {err_cold:?}"
    );
    assert_eq!(residency(&vm), before_cold, "cold unloaded preflight refusal must not mutate VM residency or heap");
    assert!(vm.defs.is_unloaded(&vm.space, cold_bad_bpd), "cold_bad_bpd must remain unloaded");
    assert!(!vm.defs.is_loaded(&vm.space, cold_bad_bpd), "cold_bad_bpd must not become loaded");
    assert!(!providers(&vm).unwrap().borrow().held.contains_key(&(pawn, Which::Ai(cold_bad_bpd))));

    // 2. Resident provider whose behaviors & enable condition are still unloaded -> refuses unmarked with ZERO loads.
    let before_res = residency(&vm);
    let err_res = vm
        .call(f_killed, Some(ai_res_bad), vec![handle_val.clone(), Value::Object(Some(victim))])
        .unwrap_err();
    assert!(
        matches!(&err_res, VmError::NotYet(n) if !ow_core::notyet::is_partial_writes(&n.what)),
        "resident preflight refusal must stay unmarked NotYet: {err_res:?}"
    );
    assert_eq!(residency(&vm), before_res, "resident preflight refusal must not load child behaviors/conditions");
    assert!(!providers(&vm).unwrap().borrow().held.contains_key(&(pawn, Which::Ai(res_bad_bpd))));

    // 3. Valid cold/unloaded provider STILL loads cleanly after preflight and executes with Killed == Some(victim).
    vm.call(f_killed, Some(ai_cold_good), vec![handle_val, Value::Object(Some(victim))]).unwrap();
    assert!(vm.defs.is_loaded(&vm.space, cold_good_bpd), "valid cold provider must load after passing preflight");
    assert_eq!(seen.borrow().as_slice(), &[("ColdGoodBeh".to_string(), Some(victim))]);
}

/// PR #889 Sol r4 finding 1 (High): cold preflight MUST preview the effective `BehaviorSequences` property via
/// `DefStore::with_definition_preview` (honoring archetypes AND pending overlays) without mutating VM residency:
/// (a) a cold provider inheriting `BehaviorSequences` from an archetype refuses bad bindings before sibling A runs and
///     accepts valid inherited bindings;
/// (b) a cold provider whose pending overlay changes an `OnKilledPawn` variable to `BVAR_NamedKismetVariable` refuses
///     before sibling A runs while keeping the provider unloaded and the overlay pending.
#[test]
fn sol_r4_cold_preflight_honors_archetype_and_pending_overlay_with_zero_residency_change() {
    use ow_behavior::kernel::natives as kernel_natives;
    use ow_behavior::registry::{Handler, register as register_behavior};
    use ow_core::ObjectPath;
    use ow_defs::overlay::{Overlay, OverlayKind, Patch, PatchValue};
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::StructValue;
    use ow_package::testkit::{Export, PackageBuilder};
    use ow_vm::api::{FunctionDecl, NativePack};
    use packages::{Seq, Spec, VLink, beh, ev, install, provider_package};

    let mut bad_ev = ev("OnKilledPawn", (0, 1));
    bad_ev.vars = (0, 1);
    let bad_seq = Seq {
        name: "ArchBadSeq",
        enabled_on_spawn: Some(true),
        events: vec![bad_ev],
        behaviors: vec![beh("ArchBadBeh", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KismetVar", "BVAR_NamedKismetVariable")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };
    let mut good_ev = ev("OnKilledPawn", (0, 1));
    good_ev.vars = (0, 1);
    let good_seq = Seq {
        name: "ArchGoodSeq",
        enabled_on_spawn: Some(true),
        events: vec![good_ev.clone()],
        behaviors: vec![beh("ArchGoodBeh", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KilledObj", "BVAR_Object")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };
    let sibling_seq = Seq {
        name: "SiblingSeq",
        enabled_on_spawn: Some(true),
        events: vec![good_ev.clone()],
        behaviors: vec![beh("SiblingRuns", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KilledObj", "BVAR_Object")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };
    let overlaid_seq = Seq {
        name: "OverlaidSeq",
        enabled_on_spawn: Some(true),
        events: vec![good_ev],
        behaviors: vec![beh("OverlaidBeh", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KilledObj", "BVAR_Object")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };

    // Package with two child providers whose own tag streams omit `BehaviorSequences`, inheriting via archetype.
    let child_pkg = {
        let mut p = PackageBuilder::new_empty();
        let gearbox = p.add_import("Core", "Package", 0, "GearboxFramework");
        let bpd_cls = p.add_import("Core", "Class", gearbox, "BehaviorProviderDefinition");
        let pkg_bad = p.add_import("Core", "Package", 0, "ToyArchBad");
        let arch_bad = p.add_import("GearboxFramework", "BehaviorProviderDefinition", pkg_bad, "ToyArchBad");
        let pkg_good = p.add_import("Core", "Package", 0, "ToyArchGood");
        let arch_good = p.add_import("GearboxFramework", "BehaviorProviderDefinition", pkg_good, "ToyArchGood");
        let mut empty_payload = 0i32.to_le_bytes().to_vec();
        empty_payload.extend_from_slice(&p.none());
        let mut child_bad = Export::new(bpd_cls, "ChildBadProv", empty_payload.clone());
        child_bad.archetype = arch_bad;
        p.add_export_with(child_bad);
        let mut child_good = Export::new(bpd_cls, "ChildGoodProv", empty_payload);
        child_good.archetype = arch_good;
        p.add_export_with(child_good);
        p.build()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyR4ArchPawn", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    d.prop("Object", pawn_cls, "MyDeathDef", object);
    let ai_cls = d.cls("ToyR4ArchAiDef", object);
    d.prop("Object", ai_cls, "BehaviorProviderDefinition", object);
    d.prop("Object", ai_cls, "AIBehaviorProviderDefinition", object);

    let mut files = install(&[
        ("ToyArchBad", provider_package(&Spec::new("ToyArchBad", vec![bad_seq], vec![]))),
        ("ToyArchGood", provider_package(&Spec::new("ToyArchGood", vec![good_seq], vec![]))),
        ("ToySibling", provider_package(&Spec::new("ToySibling", vec![sibling_seq], vec![]))),
        ("ToyColdOverlay", provider_package(&Spec::new("ToyColdOverlay", vec![overlaid_seq], vec![]))),
    ]);
    files.push(("ToyArchChild.upk".into(), child_pkg));
    files.push(("SolR4Arch.upk".into(), d.build()));
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-solr4-arch-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let _guard = Dir(dir);

    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();
    with_state(&vm, |s| s.on_behavior_event = Some(Rc::new(raise_behavior_event))).unwrap();

    let pawn_id = vm.find_class("SolR4Arch.ToyR4ArchPawn").unwrap();
    let ai_id = vm.find_class("SolR4Arch.ToyR4ArchAiDef").unwrap();
    let unloaded = |vm: &mut Vm, pkg_name: &str, export_name: &str| -> ObjRef {
        let pkg_id = vm
            .defs
            .code_mut()
            .1
            .load(&ow_core::PackageName::parse(pkg_name).unwrap())
            .unwrap();
        let export_idx = vm
            .defs
            .packages()
            .get(pkg_id)
            .find_export(export_name)
            .unwrap()
            .unwrap();
        vm.defs.handle_of_ref(&mut vm.space, pkg_id, export_idx).unwrap()
    };
    let child_bad = unloaded(&mut vm, "ToyArchChild", "ChildBadProv");
    let child_good = unloaded(&mut vm, "ToyArchChild", "ChildGoodProv");
    let sibling = def(&mut vm, "ToySibling");
    let cold_overlaid = unloaded(&mut vm, "ToyColdOverlay", "ToyColdOverlay");
    assert!(vm.defs.is_unloaded(&vm.space, child_bad));
    assert!(vm.defs.is_unloaded(&vm.space, child_good));
    assert!(vm.defs.is_unloaded(&vm.space, cold_overlaid));

    // Push a pending overlay changing cold_overlaid's OnKilledPawn variable type from BVAR_Object to
    // BVAR_NamedKismetVariable while cold_overlaid remains unloaded.
    let overlay_id = vm
        .defs
        .push_overlay(
            &mut vm.space,
            Overlay::new(
                "sol_r4_pending",
                OverlayKind::Test,
                vec![Patch::new(
                    ObjectPath::parse("ToyColdOverlay.ToyColdOverlay").unwrap(),
                    "BehaviorSequences[0].VariableData[0].Type",
                    PatchValue::Text("BVAR_NamedKismetVariable".into()),
                )],
            ),
        )
        .unwrap();
    let status_before = vm.defs.overlay_status(overlay_id).unwrap().clone();
    assert_eq!((status_before.pending, status_before.applied), (1, 0));
    assert!(vm.defs.is_unloaded(&vm.space, cold_overlaid));

    let pawn = vm.space.alloc(pawn_id, "Pawn_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let victim = vm.space.alloc(pawn_id, "Victim_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let ai_arch_bad = vm.space.alloc(ai_id, "AiArchBad", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_arch_bad, "BehaviorProviderDefinition", Value::Object(Some(sibling))).unwrap();
    set(&mut vm, ai_arch_bad, "AIBehaviorProviderDefinition", Value::Object(Some(child_bad))).unwrap();
    let ai_arch_good = vm.space.alloc(ai_id, "AiArchGood", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_arch_good, "BehaviorProviderDefinition", Value::Object(Some(child_good))).unwrap();
    let ai_overlaid = vm.space.alloc(ai_id, "AiOverlaid", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_overlaid, "BehaviorProviderDefinition", Value::Object(Some(sibling))).unwrap();
    set(&mut vm, ai_overlaid, "AIBehaviorProviderDefinition", Value::Object(Some(cold_overlaid))).unwrap();

    let handle_sid = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.BehaviorConsumerHandle",
            None,
            vec![PropertyDecl::new(vm.space.names.intern("PID"), PropKind::Int)],
        )
        .unwrap();
    let p_handle = PropertyDecl::new(vm.space.names.intern("ConsumerHandle"), PropKind::Struct(handle_sid))
        .with_flags(PropertyDecl::OUT);
    let p_killed = PropertyDecl::new(vm.space.names.intern("Killed"), PropKind::Object { class: pawn_id });
    let f_killed = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_KILLED_PAWN).unwrap(),
                "AIDefinition.OnKilledPawn(out BehaviorConsumerHandle,object)",
            )
            .with_owner(ai_id)
            .with_params(vec![p_handle, p_killed]),
        )
        .unwrap();
    crate::l3_l5_tail::register(&mut vm).unwrap();

    let seen: Rc<std::cell::RefCell<Vec<(String, Option<ObjRef>)>>> = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen_cb = Rc::clone(&seen);
    register_behavior(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(move |_vm, p, id, _| {
            let name = p.behavior(id).name.clone();
            let live = p
                .variables("ArchGoodSeq")
                .first()
                .or_else(|| p.variables("SiblingSeq").first())
                .and_then(|v| v.live);
            seen_cb.borrow_mut().push((name, live));
            Ok(Vec::new())
        }),
    )
    .unwrap();

    let pid = kernel_natives::allocate(&mut vm, crate::death::CONSUMER_OWNER, 260).unwrap();
    with_state(&vm, |s| {
        s.consumers.insert(pid, pawn);
    })
    .unwrap();
    let handle_val = Value::Struct(Rc::new(StructValue {
        ty: handle_sid,
        fields: vec![Value::Int(pid)],
    }));
    let residency = |vm: &Vm| {
        (
            vm.defs.load_transitions(),
            vm.space.heap.len(),
            vm.space.heap.committed_writes(),
            vm.class_code_loads(),
            vm.rng.draws(),
        )
    };

    // (a1) Cold provider inheriting bad OnKilledPawn binding from archetype -> refuses BEFORE sibling runs, 0 residency change.
    let before = residency(&vm);
    let err = vm
        .call(f_killed, Some(ai_arch_bad), vec![handle_val.clone(), Value::Object(Some(victim))])
        .unwrap_err();
    assert!(
        matches!(&err, VmError::NotYet(n) if !ow_core::notyet::is_partial_writes(&n.what)),
        "cold archetype bad binding must refuse unmarked before sibling fires: {err:?}"
    );
    assert_eq!(residency(&vm), before, "archetype preview refusal must leave VM residency & writes unchanged");
    assert!(vm.defs.is_unloaded(&vm.space, child_bad));
    assert!(seen.borrow().is_empty(), "sibling must not fire when archetype-inherited cold provider fails preflight");

    // (b) Cold provider with pending overlay rewriting BVAR_Object -> BVAR_NamedKismetVariable -> refuses BEFORE
    //     sibling runs, with 0 residency change and overlay still pending.
    let before = residency(&vm);
    let err = vm
        .call(f_killed, Some(ai_overlaid), vec![handle_val.clone(), Value::Object(Some(victim))])
        .unwrap_err();
    assert!(
        matches!(&err, VmError::NotYet(n) if !ow_core::notyet::is_partial_writes(&n.what)),
        "cold overlaid bad binding must refuse unmarked before sibling fires: {err:?}"
    );
    assert_eq!(residency(&vm), before, "overlay preview refusal must leave VM residency & writes unchanged");
    assert!(vm.defs.is_unloaded(&vm.space, cold_overlaid));
    let status_after = vm.defs.overlay_status(overlay_id).unwrap();
    assert_eq!((status_after.pending, status_after.applied), (1, 0), "preview must not consume pending overlay");
    assert!(seen.borrow().is_empty(), "sibling must not fire when overlaid cold provider fails preflight");

    // (a2) Cold provider inheriting valid OnKilledPawn binding from archetype -> passes preflight, loads, and executes.
    vm.call(f_killed, Some(ai_arch_good), vec![handle_val, Value::Object(Some(victim))]).unwrap();
    assert!(vm.defs.is_loaded(&vm.space, child_good));
    assert_eq!(seen.borrow().as_slice(), &[("ArchGoodBeh".to_string(), Some(victim))]);
}

/// PR #889 Sol r4 finding 3 (Med): when two indexed package files share the same filename stem (`AmbiguousName` on
/// name lookup), cold preflight MUST resolve the handle's exact recorded `(PackageId, export_index)` instead of
/// re-looking up by stem.
#[test]
fn sol_r4_cold_preflight_uses_exact_package_id_when_two_indexed_files_share_stem() {
    use ow_behavior::kernel::natives as kernel_natives;
    use ow_behavior::registry::{Handler, register as register_behavior};
    use ow_core::{ObjectPath, PackageName};
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::StructValue;
    use ow_vm::api::{FunctionDecl, NativePack};
    use packages::{Seq, Spec, VLink, beh, ev, install, provider_package};

    let mut bad_ev = ev("OnKilledPawn", (0, 1));
    bad_ev.vars = (0, 1);
    let bad_seq = Seq {
        name: "StemBadSeq",
        enabled_on_spawn: Some(true),
        events: vec![bad_ev],
        behaviors: vec![beh("StemBadBeh", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KismetVar", "BVAR_NamedKismetVariable")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };
    let mut good_ev = ev("OnKilledPawn", (0, 1));
    good_ev.vars = (0, 1);
    let good_seq = Seq {
        name: "StemGoodSeq",
        enabled_on_spawn: Some(true),
        events: vec![good_ev],
        behaviors: vec![beh("StemGoodBeh", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KilledObj", "BVAR_Object")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyStemPawn", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    d.prop("Object", pawn_cls, "MyDeathDef", object);
    let ai_cls = d.cls("ToyStemAiDef", object);
    d.prop("Object", ai_cls, "BehaviorProviderDefinition", object);

    let dir = std::env::temp_dir().join(format!(
        "ow-combat-solr4-stem-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub_a")).unwrap();
    std::fs::create_dir_all(dir.join("sub_b")).unwrap();
    let _guard = Dir(dir.clone());

    for (name, bytes) in install(&[]) {
        std::fs::write(dir.join(&name), &bytes).unwrap();
    }
    std::fs::write(dir.join("SolR4Stem.upk"), d.build()).unwrap();
    let path_a = dir.join("sub_a").join("DupStem.upk");
    let path_b = dir.join("sub_b").join("DupStem.upk");
    std::fs::write(&path_a, provider_package(&Spec::new("DupBadProv", vec![bad_seq], vec![]))).unwrap();
    std::fs::write(&path_b, provider_package(&Spec::new("DupGoodProv", vec![good_seq], vec![]))).unwrap();

    let defs = DefStore::open(dir, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );

    // Confirm looking up "DupStem" by stem is indeed ambiguous.
    assert!(
        vm.defs
            .code_mut()
            .1
            .load(&PackageName::parse("DupStem").unwrap())
            .is_err(),
        "DupStem must be ambiguous by stem across sub_a and sub_b"
    );

    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();
    with_state(&vm, |s| s.on_behavior_event = Some(Rc::new(raise_behavior_event))).unwrap();

    let pkg_a = vm.defs.code_mut().1.load_path(&path_a).unwrap();
    let idx_a = vm.defs.packages().get(pkg_a).find_export("DupBadProv").unwrap().unwrap();
    let bad_bpd = vm.defs.handle_of_ref(&mut vm.space, pkg_a, idx_a).unwrap();

    let pkg_b = vm.defs.code_mut().1.load_path(&path_b).unwrap();
    let idx_b = vm.defs.packages().get(pkg_b).find_export("DupGoodProv").unwrap().unwrap();
    let good_bpd = vm.defs.handle_of_ref(&mut vm.space, pkg_b, idx_b).unwrap();

    assert!(vm.defs.is_unloaded(&vm.space, bad_bpd));
    assert!(vm.defs.is_unloaded(&vm.space, good_bpd));

    let pawn_id = vm.find_class("SolR4Stem.ToyStemPawn").unwrap();
    let ai_id = vm.find_class("SolR4Stem.ToyStemAiDef").unwrap();
    let pawn = vm.space.alloc(pawn_id, "Pawn_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let victim = vm.space.alloc(pawn_id, "Victim_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let ai_bad = vm.space.alloc(ai_id, "AiStemBad", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_bad, "BehaviorProviderDefinition", Value::Object(Some(bad_bpd))).unwrap();
    let ai_good = vm.space.alloc(ai_id, "AiStemGood", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_good, "BehaviorProviderDefinition", Value::Object(Some(good_bpd))).unwrap();

    let handle_sid = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.BehaviorConsumerHandle",
            None,
            vec![PropertyDecl::new(vm.space.names.intern("PID"), PropKind::Int)],
        )
        .unwrap();
    let p_handle = PropertyDecl::new(vm.space.names.intern("ConsumerHandle"), PropKind::Struct(handle_sid))
        .with_flags(PropertyDecl::OUT);
    let p_killed = PropertyDecl::new(vm.space.names.intern("Killed"), PropKind::Object { class: pawn_id });
    let f_killed = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_KILLED_PAWN).unwrap(),
                "AIDefinition.OnKilledPawn(out BehaviorConsumerHandle,object)",
            )
            .with_owner(ai_id)
            .with_params(vec![p_handle, p_killed]),
        )
        .unwrap();
    crate::l3_l5_tail::register(&mut vm).unwrap();

    let seen: Rc<std::cell::RefCell<Vec<(String, Option<ObjRef>)>>> = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen_cb = Rc::clone(&seen);
    register_behavior(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(move |_vm, p, id, _| {
            let name = p.behavior(id).name.clone();
            let live = p.variables("StemGoodSeq").first().and_then(|v| v.live);
            seen_cb.borrow_mut().push((name, live));
            Ok(Vec::new())
        }),
    )
    .unwrap();

    let pid = kernel_natives::allocate(&mut vm, crate::death::CONSUMER_OWNER, 270).unwrap();
    with_state(&vm, |s| {
        s.consumers.insert(pid, pawn);
    })
    .unwrap();
    let handle_val = Value::Struct(Rc::new(StructValue {
        ty: handle_sid,
        fields: vec![Value::Int(pid)],
    }));

    let before = (vm.defs.load_transitions(), vm.space.heap.len(), vm.space.heap.committed_writes());
    let err = vm
        .call(f_killed, Some(ai_bad), vec![handle_val.clone(), Value::Object(Some(victim))])
        .unwrap_err();
    assert!(
        matches!(&err, VmError::NotYet(n) if !ow_core::notyet::is_partial_writes(&n.what)),
        "duplicate-stem cold bad provider must refuse with NotYet (not AmbiguousName): {err:?}"
    );
    assert_eq!(
        (vm.defs.load_transitions(), vm.space.heap.len(), vm.space.heap.committed_writes()),
        before,
        "duplicate-stem preflight refusal must leave VM residency & writes unchanged"
    );
    assert!(vm.defs.is_unloaded(&vm.space, bad_bpd));

    vm.call(f_killed, Some(ai_good), vec![handle_val, Value::Object(Some(victim))]).unwrap();
    assert!(vm.defs.is_loaded(&vm.space, good_bpd));
    assert_eq!(seen.borrow().as_slice(), &[("StemGoodBeh".to_string(), Some(victim))]);
}

/// PR #889 Sol r4 finding 2 (Med): when a resident definition is edited on the heap AFTER `Provider::new`, a
/// re-entrant multi-provider raise while provider A is lent out alongside idle sibling B MUST check A's cached
/// immutable `Held.schema` (not the edited heap definition) and refuse BEFORE B fires.
#[test]
fn sol_r4_lent_out_preflight_checks_cached_provider_schema_after_heap_definition_edit() {
    use ow_behavior::kernel::natives as kernel_natives;
    use ow_behavior::registry::{Handler, register as register_behavior};
    use ow_core::ObjectPath;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::StructValue;
    use ow_vm::api::{FunctionDecl, NativePack};
    use packages::{Seq, Spec, VLink, beh, ev, install, provider_package};

    let mut bad_kill_ev = ev("OnKilledPawn", (1, 1));
    bad_kill_ev.vars = (0, 1);
    let seq_a = Seq {
        name: "EditedASeq",
        enabled_on_spawn: Some(true),
        events: vec![ev("OnRevivedPlayerMaster", (0, 1)), bad_kill_ev],
        behaviors: vec![
            beh("EditAndRaiseKill", "Behavior_ToySame", (0, 0)),
            beh("NeverRunsA", "Behavior_ToySame", (0, 0)),
        ],
        links: vec![(0, 0, 0.0), (1, 0, 0.0)],
        variables: vec![("KismetVar", "BVAR_NamedKismetVariable")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };
    let mut ok_kill_ev = ev("OnKilledPawn", (0, 1));
    ok_kill_ev.vars = (0, 1);
    let seq_b = Seq {
        name: "IdleBSeq",
        enabled_on_spawn: Some(true),
        events: vec![ok_kill_ev],
        behaviors: vec![beh("SiblingBRuns", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KilledObj", "BVAR_Object")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyEditSchemaPawn", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    d.prop("Object", pawn_cls, "MyDeathDef", object);
    let ai_cls = d.cls("ToyEditSchemaAiDef", object);
    d.prop("Object", ai_cls, "BehaviorProviderDefinition", object);
    d.prop("Object", ai_cls, "AIBehaviorProviderDefinition", object);

    let mut files = install(&[
        ("ToyEditA", provider_package(&Spec::new("ToyEditA", vec![seq_a], vec![]))),
        ("ToyIdleB", provider_package(&Spec::new("ToyIdleB", vec![seq_b], vec![]))),
    ]);
    files.push(("SolR4EditSchema.upk".into(), d.build()));
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-solr4-edit-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let _guard = Dir(dir);

    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();
    with_state(&vm, |s| s.on_behavior_event = Some(Rc::new(raise_behavior_event))).unwrap();

    let pawn_id = vm.find_class("SolR4EditSchema.ToyEditSchemaPawn").unwrap();
    let ai_id = vm.find_class("SolR4EditSchema.ToyEditSchemaAiDef").unwrap();
    let prov_a = def(&mut vm, "ToyEditA");
    let prov_b = def(&mut vm, "ToyIdleB");

    let pawn = vm.space.alloc(pawn_id, "Pawn_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let victim = vm.space.alloc(pawn_id, "Victim_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let ai_def_ba = vm.space.alloc(ai_id, "AiDef_BA", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_def_ba, "BehaviorProviderDefinition", Value::Object(Some(prov_b))).unwrap();
    set(&mut vm, ai_def_ba, "AIBehaviorProviderDefinition", Value::Object(Some(prov_a))).unwrap();

    let handle_sid = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.BehaviorConsumerHandle",
            None,
            vec![PropertyDecl::new(vm.space.names.intern("PID"), PropKind::Int)],
        )
        .unwrap();
    let p_handle = PropertyDecl::new(vm.space.names.intern("ConsumerHandle"), PropKind::Struct(handle_sid))
        .with_flags(PropertyDecl::OUT);
    let p_killed = PropertyDecl::new(vm.space.names.intern("Killed"), PropKind::Object { class: pawn_id });
    let f_revive = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_REVIVED_PLAYER_MASTER).unwrap(),
                "WillowAIDefinition.OnRevivedPlayerMaster(out BehaviorConsumerHandle)",
            )
            .with_owner(ai_id)
            .with_params(vec![p_handle.clone()]),
        )
        .unwrap();
    let f_killed = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_KILLED_PAWN).unwrap(),
                "AIDefinition.OnKilledPawn(out BehaviorConsumerHandle,object)",
            )
            .with_owner(ai_id)
            .with_params(vec![p_handle, p_killed]),
        )
        .unwrap();
    crate::l3_l5_tail::register(&mut vm).unwrap();

    let pid = kernel_natives::allocate(&mut vm, crate::death::CONSUMER_OWNER, 280).unwrap();
    with_state(&vm, |s| {
        s.consumers.insert(pid, pawn);
    })
    .unwrap();
    let handle_val = Value::Struct(Rc::new(StructValue {
        ty: handle_sid,
        fields: vec![Value::Int(pid)],
    }));

    let b_fires: Rc<std::cell::Cell<usize>> = Rc::new(std::cell::Cell::new(0));
    let inner_err: Rc<std::cell::RefCell<Option<VmError>>> = Rc::new(std::cell::RefCell::new(None));
    let b_fires_cb = Rc::clone(&b_fires);
    let inner_err_cb = Rc::clone(&inner_err);
    let handle_cb = handle_val.clone();
    register_behavior(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(move |vm, p, id, _| {
            let name = p.behavior(id).name.as_str();
            if name == "SiblingBRuns" {
                b_fires_cb.set(b_fires_cb.get() + 1);
            } else if name == "EditAndRaiseKill" {
                // Edit prov_a's heap BehaviorSequences to empty while prov_a is lent out; re-reading the heap object
                // would wrongly pass preflight and fire sibling B before failing in drain() against A's cached schema.
                set(vm, prov_a, "BehaviorSequences", Value::Array(Rc::new(Vec::new())))
                    .map_err(ow_behavior::provider::BehaviorError::Vm)?;
                let r = vm.call(f_killed, Some(ai_def_ba), vec![handle_cb.clone(), Value::Object(Some(victim))]);
                *inner_err_cb.borrow_mut() = r.err();
            }
            Ok(Vec::new())
        }),
    )
    .unwrap();

    vm.call(f_revive, Some(ai_def_ba), vec![handle_val]).unwrap();
    assert_eq!(b_fires.get(), 0, "idle sibling B must NOT fire when lent-out provider A's cached schema fails preflight");
    assert!(
        matches!(inner_err.borrow().as_ref(), Some(VmError::NotYet(n)) if !ow_core::notyet::is_partial_writes(&n.what)),
        "lent-out preflight must check cached Held.schema and refuse before B runs: {:?}",
        inner_err.borrow()
    );
}

/// PR #889 Sol r5 finding 1 (High): cold preflight refusal whose archetype lives in an initially **unopened**
/// dependency package MUST NOT open that package in the live `PackageStore`, register new classes/names in live
/// `ClassTable`/`NameTable`, bump live `Heap` generations, or change `load_transitions`/`committed_writes`.
#[test]
fn sol_r5_cold_preflight_refusal_with_unopened_dep_leaves_package_store_tables_and_heap_gen_unchanged() {
    use ow_behavior::kernel::natives as kernel_natives;
    use ow_core::ObjectPath;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::StructValue;
    use ow_package::testkit::{Export, PackageBuilder};
    use ow_vm::api::{FunctionDecl, NativePack};
    use packages::{Seq, Spec, VLink, beh, ev, install, provider_package};

    let mut bad_ev = ev("OnKilledPawn", (0, 1));
    bad_ev.vars = (0, 1);
    let bad_seq = Seq {
        name: "UnopenedArchSeq",
        enabled_on_spawn: Some(true),
        events: vec![bad_ev],
        behaviors: vec![beh("UnopenedArchBeh", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KismetVar", "BVAR_NamedKismetVariable")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };

    // Child provider whose archetype sits in `ToyUnopenedArch.upk`, which is NOT opened before preflight.
    let child_pkg = {
        let mut p = PackageBuilder::new_empty();
        let gearbox = p.add_import("Core", "Package", 0, "GearboxFramework");
        let bpd_cls = p.add_import("Core", "Class", gearbox, "BehaviorProviderDefinition");
        let dep_pkg = p.add_import("Core", "Package", 0, "ToyUnopenedArch");
        let arch_ref = p.add_import("GearboxFramework", "BehaviorProviderDefinition", dep_pkg, "ToyUnopenedArch");
        let mut empty_payload = 0i32.to_le_bytes().to_vec();
        empty_payload.extend_from_slice(&p.none());
        let mut child = Export::new(bpd_cls, "ColdChildOfUnopened", empty_payload);
        child.archetype = arch_ref;
        p.add_export_with(child);
        p.build()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyR5Pawn", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    d.prop("Object", pawn_cls, "MyDeathDef", object);
    let ai_cls = d.cls("ToyR5AiDef", object);
    d.prop("Object", ai_cls, "BehaviorProviderDefinition", object);

    let mut files = install(&[(
        "ToyUnopenedArch",
        provider_package(&Spec::new("ToyUnopenedArch", vec![bad_seq], vec![])),
    )]);
    files.push(("ToyR5Child.upk".into(), child_pkg));
    files.push(("SolR5Iso.upk".into(), d.build()));
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-solr5-iso-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let _guard = Dir(dir);

    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();
    with_state(&vm, |s| s.on_behavior_event = Some(Rc::new(raise_behavior_event))).unwrap();

    let pawn_id = vm.find_class("SolR5Iso.ToyR5Pawn").unwrap();
    let ai_id = vm.find_class("SolR5Iso.ToyR5AiDef").unwrap();
    let child_pkg_id = vm
        .defs
        .code_mut()
        .1
        .load(&ow_core::PackageName::parse("ToyR5Child").unwrap())
        .unwrap();
    let child_idx = vm
        .defs
        .packages()
        .get(child_pkg_id)
        .find_export("ColdChildOfUnopened")
        .unwrap()
        .unwrap();
    let cold_child = vm.defs.handle_of_ref(&mut vm.space, child_pkg_id, child_idx).unwrap();
    assert!(vm.defs.is_unloaded(&vm.space, cold_child));

    let pawn = vm.space.alloc(pawn_id, "Pawn_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let victim = vm.space.alloc(pawn_id, "Victim_0", None, ow_object::heap::Origin::Runtime).unwrap();
    let ai_def = vm.space.alloc(ai_id, "AiR5", None, ow_object::heap::Origin::Runtime).unwrap();
    set(&mut vm, ai_def, "BehaviorProviderDefinition", Value::Object(Some(cold_child))).unwrap();

    let handle_sid = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.BehaviorConsumerHandle",
            None,
            vec![PropertyDecl::new(vm.space.names.intern("PID"), PropKind::Int)],
        )
        .unwrap();
    let p_handle = PropertyDecl::new(vm.space.names.intern("ConsumerHandle"), PropKind::Struct(handle_sid))
        .with_flags(PropertyDecl::OUT);
    let p_killed = PropertyDecl::new(vm.space.names.intern("Killed"), PropKind::Object { class: pawn_id });
    let f_killed = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(crate::l3_l5_tail::ON_KILLED_PAWN).unwrap(),
                "AIDefinition.OnKilledPawn(out BehaviorConsumerHandle,object)",
            )
            .with_owner(ai_id)
            .with_params(vec![p_handle, p_killed]),
        )
        .unwrap();
    crate::l3_l5_tail::register(&mut vm).unwrap();

    let pid = kernel_natives::allocate(&mut vm, crate::death::CONSUMER_OWNER, 290).unwrap();
    with_state(&vm, |s| {
        s.consumers.insert(pid, pawn);
    })
    .unwrap();
    let handle_val = Value::Struct(Rc::new(StructValue {
        ty: handle_sid,
        fields: vec![Value::Int(pid)],
    }));

    let loaded_pkg_names = |vm: &Vm| -> Vec<String> {
        let store = vm.defs.packages();
        (0..store.loaded_count())
            .map(|i| store.get(i as u32).name.clone())
            .collect()
    };
    let pkgs_before = loaded_pkg_names(&vm);
    assert!(
        !pkgs_before.iter().any(|n| n.eq_ignore_ascii_case("ToyUnopenedArch")),
        "ToyUnopenedArch must start unopened in live PackageStore: {pkgs_before:?}"
    );
    let classes_before = format!("{:?}", vm.space.classes);
    let names_before = format!("{:?}", vm.space.names);
    let heap_before = format!("{:?}", vm.space.heap);
    let counters_before = (
        vm.defs.load_transitions(),
        vm.space.heap.committed_writes(),
        vm.class_code_loads(),
        vm.rng.draws(),
    );
    // Capture the exact next ObjRef (index + generation) that an untouched heap hands out.
    let expected_next = vm
        .space
        .clone()
        .alloc(pawn_id, "GenProbe", None, ow_object::heap::Origin::Runtime)
        .unwrap();

    let err = vm
        .call(f_killed, Some(ai_def), vec![handle_val, Value::Object(Some(victim))])
        .unwrap_err();
    assert!(
        matches!(&err, VmError::NotYet(n) if !ow_core::notyet::is_partial_writes(&n.what)),
        "cold preflight refusal via unopened archetype dep must stay unmarked NotYet: {err:?}"
    );
    assert_eq!(loaded_pkg_names(&vm), pkgs_before, "live PackageStore must not open ToyUnopenedArch during preview");
    assert_eq!(format!("{:?}", vm.space.classes), classes_before, "live ClassTable must be unchanged");
    assert_eq!(format!("{:?}", vm.space.names), names_before, "live NameTable must be unchanged");
    assert_eq!(format!("{:?}", vm.space.heap), heap_before, "live Heap must be unchanged");
    assert_eq!(
        (
            vm.defs.load_transitions(),
            vm.space.heap.committed_writes(),
            vm.class_code_loads(),
            vm.rng.draws(),
        ),
        counters_before,
        "load_transitions, committed_writes, class_code_loads, and rng draws must be unchanged"
    );
    assert!(vm.defs.is_unloaded(&vm.space, cold_child));
    let actual_next = vm
        .space
        .alloc(pawn_id, "GenProbe", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    assert_eq!(
        actual_next, expected_next,
        "next Heap allocation must receive the exact same handle index and generation as without preview"
    );
}

/// PR #889 Sol r6 finding 1 (Med): `enum_names_read_only` MUST follow `PackageStore::load`'s unique indexed-path
/// lookup (`loaded_named`), NOT scan `0..loaded_count()` by stem:
/// (a) duplicate indexed `GearboxFramework` stems fail preflight with `AmbiguousName` even when one copy is already
///     loaded via `load_path`, refusing BEFORE an earlier warmed sibling AI provider fires;
/// (b) a differently-pathed decoy `GearboxFramework.upk` (with swapped enum positions) loaded via `load_path` does NOT
///     hijack enum lookup away from the uniquely indexed `GearboxFramework.upk`.
#[test]
fn sol_r6_enum_names_read_only_matches_unique_indexed_gearbox_framework() {
    use ow_behavior::kernel::natives as kernel_natives;
    use ow_behavior::registry::{Handler, register as register_behavior};
    use ow_core::ObjectPath;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::StructValue;
    use ow_vm::api::{FunctionDecl, NativePack};
    use packages::{Seq, Spec, VLink, beh, ev, install, provider_package};

    let mut good_ev = ev("OnKilledPawn", (0, 1));
    good_ev.vars = (0, 1);
    let sibling_seq = Seq {
        name: "SiblingSeq",
        enabled_on_spawn: Some(true),
        events: vec![good_ev.clone()],
        behaviors: vec![beh("SiblingRuns", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KilledObj", "BVAR_Object")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };
    let mut bad_ev = ev("OnKilledPawn", (0, 1));
    bad_ev.vars = (0, 1);
    let cold_bad_seq = Seq {
        name: "ColdBadSeq",
        enabled_on_spawn: Some(true),
        events: vec![bad_ev],
        behaviors: vec![beh("NeverRuns", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KismetVar", "BVAR_NamedKismetVariable")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };
    let cold_ok_seq = Seq {
        name: "ColdOkSeq",
        enabled_on_spawn: Some(true),
        events: vec![good_ev],
        behaviors: vec![beh("ColdOkBeh", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        variables: vec![("KilledObj", "BVAR_Object")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyR6Pawn", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    d.prop("Object", pawn_cls, "MyDeathDef", object);
    let ai_cls = d.cls("ToyR6AiDef", object);
    d.prop("Object", ai_cls, "BehaviorProviderDefinition", object);
    d.prop("Object", ai_cls, "AIBehaviorProviderDefinition", object);

    // --- Part (a): duplicate indexed GearboxFramework fails preflight with AmbiguousName before warm sibling fires ---
    {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-solr6-ambig-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let _guard = Dir(dir.clone());

        let mut files = install(&[
            ("ToyR6Sibling", provider_package(&Spec::new("ToyR6Sibling", vec![sibling_seq], vec![]))),
            ("ToyR6ColdOk", provider_package(&Spec::new("ToyR6ColdOk", vec![cold_ok_seq], vec![]))),
        ]);
        files.push(("SolR6.upk".into(), d.build()));
        let mut gfw_bytes = Vec::new();
        for (name, bytes) in &files {
            if name == "GearboxFramework.upk" {
                gfw_bytes = bytes.clone();
            }
            std::fs::write(dir.join(name), bytes).unwrap();
        }

        let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::new_empty()),
            ParityMode::Off,
        );
        ow_vm::natives_core::register(&mut vm).unwrap();
        crate::hit::Pack.register(&mut vm).unwrap();
        vm.add_service(Providers::default()).unwrap();
        with_state(&vm, |s| s.on_behavior_event = Some(Rc::new(raise_behavior_event))).unwrap();

        let pawn_id = vm.find_class("SolR6.ToyR6Pawn").unwrap();
        let ai_id = vm.find_class("SolR6.ToyR6AiDef").unwrap();
        let sibling_bpd = def(&mut vm, "ToyR6Sibling");
        let cold_pkg = vm
            .defs
            .code_mut()
            .1
            .load(&ow_core::PackageName::parse("ToyR6ColdOk").unwrap())
            .unwrap();
        let cold_idx = vm
            .defs
            .packages()
            .get(cold_pkg)
            .find_export("ToyR6ColdOk")
            .unwrap()
            .unwrap();
        let cold_bpd = vm.defs.handle_of_ref(&mut vm.space, cold_pkg, cold_idx).unwrap();

        let pawn = vm.space.alloc(pawn_id, "Pawn_0", None, ow_object::heap::Origin::Runtime).unwrap();
        let victim = vm.space.alloc(pawn_id, "Victim_0", None, ow_object::heap::Origin::Runtime).unwrap();
        let ai_warm = vm.space.alloc(ai_id, "AiWarm", None, ow_object::heap::Origin::Runtime).unwrap();
        set(&mut vm, ai_warm, "BehaviorProviderDefinition", Value::Object(Some(sibling_bpd))).unwrap();
        let ai_both = vm.space.alloc(ai_id, "AiBoth", None, ow_object::heap::Origin::Runtime).unwrap();
        set(&mut vm, ai_both, "BehaviorProviderDefinition", Value::Object(Some(sibling_bpd))).unwrap();
        set(&mut vm, ai_both, "AIBehaviorProviderDefinition", Value::Object(Some(cold_bpd))).unwrap();

        let handle_sid = vm
            .space
            .classes
            .define_struct(
                "GearboxFramework.BehaviorConsumerHandle",
                None,
                vec![PropertyDecl::new(vm.space.names.intern("PID"), PropKind::Int)],
            )
            .unwrap();
        let p_handle = PropertyDecl::new(vm.space.names.intern("ConsumerHandle"), PropKind::Struct(handle_sid))
            .with_flags(PropertyDecl::OUT);
        let p_killed = PropertyDecl::new(vm.space.names.intern("Killed"), PropKind::Object { class: pawn_id });
        let f_killed = vm
            .declare_function(
                FunctionDecl::native(
                    ObjectPath::parse(crate::l3_l5_tail::ON_KILLED_PAWN).unwrap(),
                    "AIDefinition.OnKilledPawn(out BehaviorConsumerHandle,object)",
                )
                .with_owner(ai_id)
                .with_params(vec![p_handle, p_killed]),
            )
            .unwrap();
        crate::l3_l5_tail::register(&mut vm).unwrap();

        let seen: Rc<std::cell::RefCell<Vec<String>>> = Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen_cb = Rc::clone(&seen);
        register_behavior(
            &mut vm,
            "WillowGame.Behavior_ToySame",
            Handler::run(move |_vm, p, id, _| {
                seen_cb.borrow_mut().push(p.behavior(id).name.clone());
                Ok(Vec::new())
            }),
        )
        .unwrap();

        let pid = kernel_natives::allocate(&mut vm, crate::death::CONSUMER_OWNER, 295).unwrap();
        with_state(&vm, |s| {
            s.consumers.insert(pid, pawn);
        })
        .unwrap();
        let handle_val = Value::Struct(Rc::new(StructValue {
            ty: handle_sid,
            fields: vec![Value::Int(pid)],
        }));

        // Warm sibling_bpd in Providers::held so it succeeds in-memory preflight.
        vm.call(f_killed, Some(ai_warm), vec![handle_val.clone(), Value::Object(Some(victim))]).unwrap();
        assert_eq!(seen.borrow().as_slice(), &["SiblingRuns".to_string()]);
        seen.borrow_mut().clear();

        // Now add a second indexed GearboxFramework.upk and re-scan, keeping one copy loaded via load_path.
        std::fs::create_dir_all(dir.join("dup")).unwrap();
        std::fs::write(dir.join("dup").join("GearboxFramework.upk"), &gfw_bytes).unwrap();
        vm.defs.code_mut().1.scan().unwrap();
        let _ = vm.defs.code_mut().1.load_path(&dir.join("GearboxFramework.upk")).unwrap();

        // Preflight on [sibling_bpd (warm), cold_bpd (cold)] MUST fail with AmbiguousName BEFORE sibling_bpd fires.
        let err = vm
            .call(f_killed, Some(ai_both), vec![handle_val, Value::Object(Some(victim))])
            .unwrap_err();
        assert!(
            err.to_string().to_ascii_lowercase().contains("ambiguous"),
            "duplicate indexed GearboxFramework must fail preflight with AmbiguousName: {err:?}"
        );
        assert!(
            seen.borrow().is_empty(),
            "warm sibling AI provider must NOT fire when second provider fails preflight with AmbiguousName"
        );
    }

    // --- Part (b): differently-pathed decoy GearboxFramework loaded via load_path does not hijack enum lookup ---
    {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-solr6-decoy-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let outside = std::env::temp_dir().join(format!(
            "ow-combat-solr6-outside-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let _guard1 = Dir(dir.clone());
        let _guard2 = Dir(outside.clone());

        for (name, bytes) in install(&[(
            "ToyR6DecoyBad",
            provider_package(&Spec::new("ToyR6DecoyBad", vec![cold_bad_seq], vec![])),
        )]) {
            std::fs::write(dir.join(&name), &bytes).unwrap();
        }
        // Build a decoy GearboxFramework.upk outside the scanned root with BVAR_Object and BVAR_NamedKismetVariable
        // SWAPPED in EBehaviorVariableType (so reading the decoy would wrongly treat index 7 as BVAR_Object).
        let decoy_gfw = {
            let mut dd = ow_package::testkit::reflect::Declarations::new(&["Byte"]);
            let core = dd.p.add_import("Core", "Package", 0, "Core");
            let obj = dd.p.add_import("Core", "Class", core, "Object");
            let bpd = dd.cls("BehaviorProviderDefinition", obj);
            let mut swapped = packages::VARIABLE_TYPES;
            swapped.swap(1, 7);
            dd.enum_(bpd, "EBehaviorVariableType", &swapped);
            dd.enum_(bpd, "EBehaviorVariableLinkType", &packages::LINK_TYPES);
            dd.build()
        };
        let decoy_path = outside.join("GearboxFramework.upk");
        std::fs::write(&decoy_path, &decoy_gfw).unwrap();

        let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::new_empty()),
            ParityMode::Off,
        );
        // Load the real cold provider handle first (which loads dir/GearboxFramework.upk), then re-scan to clear
        // `loaded` cache and load ONLY the decoy outside copy via load_path so `packages[0..]` has the decoy while
        // the uniquely indexed `dir/GearboxFramework.upk` is NOT in `loaded`.
        let bad_pkg = vm
            .defs
            .code_mut()
            .1
            .load(&ow_core::PackageName::parse("ToyR6DecoyBad").unwrap())
            .unwrap();
        let bad_idx = vm
            .defs
            .packages()
            .get(bad_pkg)
            .find_export("ToyR6DecoyBad")
            .unwrap()
            .unwrap();
        let bad_bpd = vm.defs.handle_of_ref(&mut vm.space, bad_pkg, bad_idx).unwrap();
        // Force rescan (clears `loaded` map) and load ONLY the decoy outside GearboxFramework.upk.
        vm.defs.code_mut().1.scan().unwrap();
        let _ = vm.defs.code_mut().1.load_path(&decoy_path).unwrap();
        assert!(
            vm.defs
                .packages()
                .loaded_named(&ow_core::PackageName::parse("GearboxFramework").unwrap())
                .unwrap()
                .is_none(),
            "uniquely indexed GearboxFramework.upk must not be in `loaded` yet"
        );
        let loaded_before = vm.defs.packages().loaded_count();

        // check_payload_definition MUST read the uniquely indexed dir/GearboxFramework.upk (not the decoy!),
        // detecting BVAR_NamedKismetVariable and refusing with NotYet without mutating live PackageStore.
        let payload = [ow_behavior::kernel::PayloadElement::object(None)];
        let err = ow_behavior::kernel::check_payload_definition(&vm, bad_bpd, "OnKilledPawn", &payload).unwrap_err();
        assert!(
            matches!(err, ow_behavior::provider::BehaviorError::Vm(VmError::NotYet(_))),
            "check_payload_definition must read uniquely indexed GearboxFramework (not decoy): {err:?}"
        );
        assert_eq!(
            vm.defs.packages().loaded_count(),
            loaded_before,
            "reading uniquely indexed GearboxFramework in preview_clone must not mutate live PackageStore"
        );
    }
}

/// PR #889 merge review finding 1 (Medium): a nested AI raise (`depth > 1`) that re-enters a lent provider and
/// consumes a `MaxTriggerCount = 1` event before hitting a provider-only `NotYet` while registering a cold sibling
/// MUST mark its inner refusal `after_partial_writes` (without double-prefixing if it also escapes the outer raise),
/// while a write-free nested preflight refusal stays unmarked.
#[test]
fn nested_ai_raise_marks_partial_writes_after_lent_provider_mutation_and_keeps_preflight_unmarked() {
    use ow_behavior::registry::{Handler, register as register_behavior};
    use packages::{Seq, Spec, VLink, beh, ev, install, provider_package};

    let mut inner_step_ev = ev("OnInnerStep", (1, 1));
    inner_step_ev.max = Some(1);
    let mut killed_ok_ev = ev("OnKilledPawn", (2, 1));
    killed_ok_ev.vars = (0, 1);
    let seq_a = Seq {
        name: "NestASeq",
        enabled_on_spawn: Some(true),
        events: vec![ev("OnOuterStart", (0, 1)), inner_step_ev, killed_ok_ev],
        behaviors: vec![
            beh("OuterLend", "Behavior_ToySame", (0, 0)),
            beh("InnerNoop", "Behavior_ToySame", (0, 0)),
            beh("KilledNoop", "Behavior_ToySame", (0, 0)),
        ],
        links: vec![(0, 0, 0.0), (1, 0, 0.0), (2, 0, 0.0)],
        variables: vec![("OkKilled", "BVAR_Object")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };
    let seq_cold_b = Seq {
        name: "NestColdBSeq",
        enabled_on_spawn: Some(true),
        events: vec![ev("OnBehaviorSequenceEnabled", (0, 1))],
        behaviors: vec![beh("ColdBFail", "Behavior_ToySame", (0, 0))],
        links: vec![(0, -1, 0.0)],
        ..Seq::default()
    };
    let mut bad_preflight_ev = ev("OnKilledPawn", (0, 1));
    bad_preflight_ev.vars = (0, 1);
    let seq_bad_preflight = Seq {
        name: "NestBadPreflightSeq",
        enabled_on_spawn: Some(true),
        events: vec![bad_preflight_ev],
        behaviors: vec![beh("NeverRuns", "Behavior_ToySame", (0, 0))],
        links: vec![(0, -1, 0.0)],
        variables: vec![("KismetKilled", "BVAR_NamedKismetVariable")],
        vlinks: vec![VLink("Killed", "BVARLINK_Output", 0, (0, 1))],
        linked: vec![0],
        ..Seq::default()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyNestPawn", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    let ai_cls = d.cls("ToyNestAiDef", object);
    d.prop("Object", ai_cls, "BehaviorProviderDefinition", object);
    d.prop("Object", ai_cls, "AIBehaviorProviderDefinition", object);

    let mut files = install(&[
        ("ToyNestA", provider_package(&Spec::new("ToyNestA", vec![seq_a], vec![]))),
        (
            "ToyNestColdB",
            provider_package(&Spec::new("ToyNestColdB", vec![seq_cold_b], vec![])),
        ),
        (
            "ToyNestBadPreflight",
            provider_package(&Spec::new("ToyNestBadPreflight", vec![seq_bad_preflight], vec![])),
        ),
    ]);
    files.push(("SolMergeNest.upk".into(), d.build()));
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-merge-nest-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let _guard = Dir(dir);

    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    vm.add_service(Providers::default()).unwrap();

    let pawn_id = vm.find_class("SolMergeNest.ToyNestPawn").unwrap();
    let ai_id = vm.find_class("SolMergeNest.ToyNestAiDef").unwrap();
    let a_bpd = def(&mut vm, "ToyNestA");
    let cold_b_bpd = def(&mut vm, "ToyNestColdB");
    let bad_preflight_bpd = def(&mut vm, "ToyNestBadPreflight");
    // Pre-decode all provider definitions so VM load transitions stay 0-delta during the nested raises.
    let _ = ow_behavior::provider::decode(&mut vm, a_bpd).unwrap();
    let _ = ow_behavior::provider::decode(&mut vm, cold_b_bpd).unwrap();
    let _ = ow_behavior::provider::decode(&mut vm, bad_preflight_bpd).unwrap();

    let pawn = vm
        .space
        .alloc(pawn_id, "Pawn_0", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    let victim = vm
        .space
        .alloc(pawn_id, "Victim_0", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    let ai_outer = vm
        .space
        .alloc(ai_id, "AiOuter", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    set(&mut vm, ai_outer, "BehaviorProviderDefinition", Value::Object(Some(a_bpd))).unwrap();
    let ai_mut_then_fail = vm
        .space
        .alloc(ai_id, "AiMutThenFail", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    set(&mut vm, ai_mut_then_fail, "BehaviorProviderDefinition", Value::Object(Some(a_bpd))).unwrap();
    set(
        &mut vm,
        ai_mut_then_fail,
        "AIBehaviorProviderDefinition",
        Value::Object(Some(cold_b_bpd)),
    )
    .unwrap();
    let ai_preflight_fail = vm
        .space
        .alloc(ai_id, "AiPreflightFail", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    set(&mut vm, ai_preflight_fail, "BehaviorProviderDefinition", Value::Object(Some(a_bpd))).unwrap();
    set(
        &mut vm,
        ai_preflight_fail,
        "AIBehaviorProviderDefinition",
        Value::Object(Some(bad_preflight_bpd)),
    )
    .unwrap();

    let inner_preflight_out: Rc<RefCell<Option<VmError>>> = Rc::new(RefCell::new(None));
    let inner_mut_out: Rc<RefCell<Option<VmError>>> = Rc::new(RefCell::new(None));
    let preflight_slot = Rc::clone(&inner_preflight_out);
    let mut_slot = Rc::clone(&inner_mut_out);

    register_behavior(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(move |vm, p, id, _| match p.behavior(id).name.as_str() {
            "OuterLend" => {
                lent(vm, pawn, Which::Ai(a_bpd), p, |vm| {
                    // (a) Write-free nested preflight refusal at depth 2 must remain UNMARKED.
                    let preflight_err = raise_behavior_event(
                        vm,
                        &BehaviorEvent {
                            pawn,
                            definition: Some(ai_preflight_fail),
                            killer: Some(victim),
                            name: "OnKilledPawn".into(),
                            broadcast: false,
                            target: BehaviorTarget::AiDefinition,
                            payload: Some(vec![ow_behavior::kernel::PayloadElement::object(Some(victim))]),
                        },
                    )
                    .unwrap_err();
                    *preflight_slot.borrow_mut() = Some(preflight_err);

                    // (b) Nested raise at depth 2 mutates lent provider A (consumes MaxTriggerCount=1 on OnInnerStep),
                    // then hits a provider-only NotYet while registering cold sibling B: MUST be marked partial writes.
                    let mut_err = raise_behavior_event(
                        vm,
                        &BehaviorEvent {
                            pawn,
                            definition: Some(ai_mut_then_fail),
                            killer: None,
                            name: "OnInnerStep".into(),
                            broadcast: false,
                            target: BehaviorTarget::AiDefinition,
                            payload: None,
                        },
                    )
                    .unwrap_err();
                    *mut_slot.borrow_mut() = Some(mut_err.clone());
                    // Also propagate out through the outer depth-1 raise to verify no double-prefixing.
                    Err(mut_err)
                })
                .map_err(ow_behavior::provider::BehaviorError::Vm)?;
                Ok(Vec::new())
            }
            "ColdBFail" => Err(ow_behavior::provider::BehaviorError::Vm(
                ow_core::NotYet::not_read("toy cold sibling refusal", "test").into(),
            )),
            _ => Ok(Vec::new()),
        }),
    )
    .unwrap();

    // Warm provider A first (so A is already cached before the outer raise).
    raise_behavior_event(
        &mut vm,
        &BehaviorEvent {
            pawn,
            definition: Some(ai_outer),
            killer: None,
            name: "OnWarmupNoop".into(),
            broadcast: false,
            target: BehaviorTarget::AiDefinition,
            payload: None,
        },
    )
    .unwrap();

    let marks_before = (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    );
    let outer_err = raise_behavior_event(
        &mut vm,
        &BehaviorEvent {
            pawn,
            definition: Some(ai_outer),
            killer: None,
            name: "OnOuterStart".into(),
            broadcast: false,
            target: BehaviorTarget::AiDefinition,
            payload: None,
        },
    )
    .unwrap_err();
    let marks_after = (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    );
    assert_eq!(marks_after, marks_before, "zero VM heap/RNG/load writes occurred");

    let preflight_err = inner_preflight_out.borrow_mut().take().expect("preflight ran");
    assert!(
        matches!(&preflight_err, VmError::NotYet(n) if !ow_core::notyet::is_partial_writes(&n.what)),
        "write-free nested preflight refusal at depth > 1 must stay unmarked: {preflight_err:?}"
    );

    let inner_mut_err = inner_mut_out.borrow_mut().take().expect("nested mutating raise ran");
    assert!(
        matches!(
            &inner_mut_err,
            VmError::NotYet(n)
                if matches!(n.missing, ow_core::Missing::NotRead)
                    && ow_core::notyet::is_partial_writes(&n.what)
        ),
        "inner depth > 1 refusal after consuming MaxTriggerCount=1 on lent provider A must carry after_partial_writes: {inner_mut_err:?}"
    );
    assert_eq!(
        outer_err, inner_mut_err,
        "propagating an already-marked inner NotYet through outer depth 1 must not double-prefix it"
    );

    let inner_triggers = providers(&vm)
        .unwrap()
        .borrow()
        .held
        .get(&(pawn, Which::Ai(a_bpd)))
        .and_then(|h| h.provider.as_ref())
        .map(|p| p.event_trigger_count("OnInnerStep"));
    assert_eq!(inner_triggers, Some(1), "lent provider A consumed OnInnerStep MaxTriggerCount=1");
}

/// PR #889 merge review finding 2 (Medium): when a warm provider B mutates (consumes a `MaxTriggerCount = 1` trigger)
/// and panics, and a cold provider A's registration callback catches the panic and returns a provider-only `NotYet`
/// with zero VM writes, `CheckoutGuard::drop` restores B AND bumps `mutation_seq`, so the escaping refusal is marked
/// `after_partial_writes` in `ParityMode::Off` while `ParityMode::Reference` remains untouched.
#[test]
fn checkout_guard_drop_records_mutation_on_caught_panic_for_off_and_leaves_reference_untouched() {
    use ow_behavior::registry::{Handler, register as register_behavior};
    use packages::{Seq, Spec, beh, ev, install, provider_package};

    let mut panic_ev = ev("OnConsumeAndPanic", (0, 1));
    panic_ev.max = Some(1);
    let seq_b = Seq {
        name: "PanicBSeq",
        enabled_on_spawn: Some(true),
        events: vec![panic_ev],
        behaviors: vec![beh("TriggerPanic", "Behavior_ToySame", (0, 0))],
        links: vec![(0, -1, 0.0)],
        ..Seq::default()
    };
    let seq_a = Seq {
        name: "ColdCatchASeq",
        enabled_on_spawn: Some(true),
        events: vec![ev("OnBehaviorSequenceEnabled", (0, 1))],
        behaviors: vec![beh("CatchAndRefuse", "Behavior_ToySame", (0, 0))],
        links: vec![(0, -1, 0.0)],
        ..Seq::default()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyCatchPawn", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    d.prop("Object", pawn_cls, "MyDeathDef", object);
    let holder_cls = d.cls("ToyCatchHolder", object);
    d.prop("Object", holder_cls, "BehaviorProviderDefinition", object);

    let mut files = install(&[
        ("ToyPanicB", provider_package(&Spec::new("ToyPanicB", vec![seq_b], vec![]))),
        ("ToyColdA", provider_package(&Spec::new("ToyColdA", vec![seq_a], vec![]))),
    ]);
    files.push(("SolMergeCatch.upk".into(), d.build()));
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();

    for mode in [ParityMode::Off, ParityMode::Reference] {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-merge-catch-{mode:?}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, mode).unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::new_empty()),
            mode,
        );
        let _guard = Dir(dir);

        ow_vm::natives_core::register(&mut vm).unwrap();
        crate::hit::Pack.register(&mut vm).unwrap();
        vm.add_service(Providers::default()).unwrap();

        let pawn_id = vm.find_class("SolMergeCatch.ToyCatchPawn").unwrap();
        let holder_id = vm.find_class("SolMergeCatch.ToyCatchHolder").unwrap();
        let b_bpd = def(&mut vm, "ToyPanicB");
        let a_bpd = def(&mut vm, "ToyColdA");
        // Pre-decode both provider definitions so VM load transitions stay 0-delta during the raise.
        let _ = ow_behavior::provider::decode(&mut vm, b_bpd).unwrap();
        let _ = ow_behavior::provider::decode(&mut vm, a_bpd).unwrap();

        let pawn = vm
            .space
            .alloc(pawn_id, "Pawn_0", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        let death_holder = vm
            .space
            .alloc(holder_id, "DeathHolder_0", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        set(&mut vm, death_holder, "BehaviorProviderDefinition", Value::Object(Some(b_bpd))).unwrap();
        set(&mut vm, pawn, "MyDeathDef", Value::Object(Some(death_holder))).unwrap();
        let class_holder = vm
            .space
            .alloc(holder_id, "ClassHolder_0", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        set(&mut vm, class_holder, "BehaviorProviderDefinition", Value::Object(Some(a_bpd))).unwrap();
        set(&mut vm, pawn, "AIClass", Value::Object(Some(class_holder))).unwrap();

        register_behavior(
            &mut vm,
            "WillowGame.Behavior_ToySame",
            Handler::run(move |vm, p, id, _| match p.behavior(id).name.as_str() {
                "TriggerPanic" => panic!("toy panic after warm provider B consumed MaxTriggerCount=1"),
                "CatchAndRefuse" => {
                    let fire_b = BehaviorEvent {
                        pawn,
                        definition: Some(death_holder),
                        killer: None,
                        name: "OnConsumeAndPanic".into(),
                        broadcast: false,
                        target: BehaviorTarget::Death,
                        payload: None,
                    };
                    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let _ = raise_behavior_event(vm, &fire_b);
                    }));
                    assert!(caught.is_err(), "warm provider B panic must unwind to catch_unwind");
                    Err(ow_behavior::provider::BehaviorError::Vm(
                        ow_core::NotYet::not_read("toy post-catch refusal", "test").into(),
                    ))
                }
                _ => Ok(Vec::new()),
            }),
        )
        .unwrap();

        // Warm provider B in Providers::held before the outer raise.
        raise_behavior_event(
            &mut vm,
            &BehaviorEvent {
                pawn,
                definition: Some(death_holder),
                killer: None,
                name: "OnWarmupNoop".into(),
                broadcast: false,
                target: BehaviorTarget::Death,
                payload: None,
            },
        )
        .unwrap();

        let marks_before = (
            vm.space.heap.committed_writes(),
            vm.rng.draws(),
            vm.defs.load_transitions(),
            vm.class_code_loads(),
        );
        // Outer raise registers cold provider A -> catches warm provider B's panic -> returns NotYet (A never cached).
        let err = raise_behavior_event(
            &mut vm,
            &BehaviorEvent {
                pawn,
                definition: Some(class_holder),
                killer: None,
                name: "OnOuterClass".into(),
                broadcast: false,
                target: BehaviorTarget::AiDefinition,
                payload: None,
            },
        )
        .unwrap_err();
        let marks_after = (
            vm.space.heap.committed_writes(),
            vm.rng.draws(),
            vm.defs.load_transitions(),
            vm.class_code_loads(),
        );
        assert_eq!(marks_after, marks_before, "zero VM heap/RNG/load writes occurred in {mode:?}");

        // Warm provider B was restored by CheckoutGuard::drop with trigger count 1, while failed cold A was removed.
        settled(&vm, 1);
        let b_triggers = providers(&vm)
            .unwrap()
            .borrow()
            .held
            .get(&(pawn, Which::Death))
            .and_then(|h| h.provider.as_ref())
            .map(|p| p.event_trigger_count("OnConsumeAndPanic"));
        assert_eq!(
            b_triggers,
            Some(1),
            "CheckoutGuard::drop must restore warm provider B with its consumed trigger count in {mode:?}"
        );

        match mode {
            ParityMode::Off => assert!(
                matches!(
                    &err,
                    VmError::NotYet(n)
                        if matches!(n.missing, ow_core::Missing::NotRead)
                            && ow_core::notyet::is_partial_writes(&n.what)
                ),
                "Off must mark escaping NotYet after caught panic mutated warm provider B: {err:?}"
            ),
            ParityMode::Reference => assert!(
                matches!(
                    &err,
                    VmError::NotYet(n)
                        if matches!(n.missing, ow_core::Missing::NotRead)
                            && !ow_core::notyet::is_partial_writes(&n.what)
                ),
                "Reference mode must remain untouched (unmarked NotYet): {err:?}"
            ),
        }
    }
}

/// PR #889 merge review r2 (Medium): when a nested AI raise registers cold provider A (retaining it in `s.held` and
/// `Kernel` with an otherwise unchanged `ProviderStateSnapshot`), fires an unhandled event on A, and then hits a
/// provider-only `NotYet` while registering cold sibling B, `Off` MUST mark the refusal `after_partial_writes` while
/// `Reference` remains untouched and a standalone failed registration (no provider retained) stays unmarked.
#[test]
fn cold_provider_retention_marks_partial_writes_when_sibling_registration_refuses() {
    use ow_behavior::registry::{Handler, register as register_behavior};
    use packages::{Seq, Spec, beh, ev, install, provider_package};

    let seq_quiet_a = Seq {
        name: "QuietASeq",
        enabled_on_spawn: Some(true),
        events: vec![ev("OnSomethingElse", (0, 1))],
        behaviors: vec![beh("NoopA", "Behavior_ToySame", (0, 0))],
        links: vec![(0, 0, 0.0)],
        ..Seq::default()
    };
    let seq_fail_b = Seq {
        name: "FailBSeq",
        enabled_on_spawn: Some(true),
        events: vec![ev("OnBehaviorSequenceEnabled", (0, 1))],
        behaviors: vec![beh("FailColdB", "Behavior_ToySame", (0, 0))],
        links: vec![(0, -1, 0.0)],
        ..Seq::default()
    };

    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let pawn_cls = d.cls("ToyRetainPawn", object);
    d.prop("Object", pawn_cls, "AIClass", object);
    let ai_cls = d.cls("ToyRetainAiDef", object);
    d.prop("Object", ai_cls, "BehaviorProviderDefinition", object);
    d.prop("Object", ai_cls, "AIBehaviorProviderDefinition", object);

    let mut files = install(&[
        ("ToyQuietA", provider_package(&Spec::new("ToyQuietA", vec![seq_quiet_a], vec![]))),
        ("ToyFailB", provider_package(&Spec::new("ToyFailB", vec![seq_fail_b], vec![]))),
    ]);
    files.push(("SolMergeRetain.upk".into(), d.build()));
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();

    for mode in [ParityMode::Off, ParityMode::Reference] {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-merge-retain-{mode:?}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let defs = DefStore::from_synthetic(&dir, &refs, IdentityPolicy::FirstInScanOrder, mode).unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::new_empty()),
            mode,
        );
        let _guard = Dir(dir);

        ow_vm::natives_core::register(&mut vm).unwrap();
        crate::hit::Pack.register(&mut vm).unwrap();
        vm.add_service(Providers::default()).unwrap();

        let pawn_id = vm.find_class("SolMergeRetain.ToyRetainPawn").unwrap();
        let ai_id = vm.find_class("SolMergeRetain.ToyRetainAiDef").unwrap();
        let a_bpd = def(&mut vm, "ToyQuietA");
        let b_bpd = def(&mut vm, "ToyFailB");
        let _ = ow_behavior::provider::decode(&mut vm, a_bpd).unwrap();
        let _ = ow_behavior::provider::decode(&mut vm, b_bpd).unwrap();

        let pawn = vm
            .space
            .alloc(pawn_id, "Pawn_0", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        let ai_only_b = vm
            .space
            .alloc(ai_id, "AiOnlyB", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        set(&mut vm, ai_only_b, "BehaviorProviderDefinition", Value::Object(Some(b_bpd))).unwrap();
        let ai_pair = vm
            .space
            .alloc(ai_id, "AiPair", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        set(&mut vm, ai_pair, "BehaviorProviderDefinition", Value::Object(Some(a_bpd))).unwrap();
        set(&mut vm, ai_pair, "AIBehaviorProviderDefinition", Value::Object(Some(b_bpd))).unwrap();

        register_behavior(
            &mut vm,
            "WillowGame.Behavior_ToySame",
            Handler::run(|_, p, id, _| match p.behavior(id).name.as_str() {
                "FailColdB" => Err(ow_behavior::provider::BehaviorError::Vm(
                    ow_core::NotYet::not_read("toy cold sibling b refusal", "test").into(),
                )),
                _ => Ok(Vec::new()),
            }),
        )
        .unwrap();

        // 1. Standalone failed cold registration (nothing retained in s.held): MUST stay unmarked in both modes.
        let failed_only = raise_behavior_event(
            &mut vm,
            &BehaviorEvent {
                pawn,
                definition: Some(ai_only_b),
                killer: None,
                name: "OnUnmatchedStep".into(),
                broadcast: false,
                target: BehaviorTarget::AiDefinition,
                payload: None,
            },
        )
        .unwrap_err();
        assert!(
            matches!(
                &failed_only,
                VmError::NotYet(n)
                    if matches!(n.missing, ow_core::Missing::NotRead)
                        && !ow_core::notyet::is_partial_writes(&n.what)
            ),
            "failed cold registration with nothing retained must stay unmarked in {mode:?}: {failed_only:?}"
        );
        assert!(providers(&vm).unwrap().borrow().held.is_empty());

        // 2. Nested raise (depth 2): cold A registers quietly (unchanged snapshot, retained in s.held) and does not
        // handle OnUnmatchedStep, then cold sibling B fails registration with provider-only NotYet.
        let marks_before = (
            vm.space.heap.committed_writes(),
            vm.rng.draws(),
            vm.defs.load_transitions(),
            vm.class_code_loads(),
        );
        let mut inner_err: Option<VmError> = None;
        as_raise(&mut vm, |vm| {
            let err = raise_behavior_event(
                vm,
                &BehaviorEvent {
                    pawn,
                    definition: Some(ai_pair),
                    killer: None,
                    name: "OnUnmatchedStep".into(),
                    broadcast: false,
                    target: BehaviorTarget::AiDefinition,
                    payload: None,
                },
            )
            .unwrap_err();
            inner_err = Some(err);
            Ok(())
        })
        .unwrap();
        let marks_after = (
            vm.space.heap.committed_writes(),
            vm.rng.draws(),
            vm.defs.load_transitions(),
            vm.class_code_loads(),
        );
        assert_eq!(marks_after, marks_before, "zero VM heap/RNG/load writes occurred in {mode:?}");

        let service = providers(&vm).unwrap();
        let s = service.borrow();
        assert!(
            s.held.get(&(pawn, Which::Ai(a_bpd))).and_then(|h| h.provider.as_ref()).is_some(),
            "cold provider A must remain cached in s.held in {mode:?}"
        );
        assert!(
            !s.held.contains_key(&(pawn, Which::Ai(b_bpd))),
            "failed cold sibling B must not remain in s.held in {mode:?}"
        );
        drop(s);

        let err = inner_err.expect("nested raise returned error");
        match mode {
            ParityMode::Off => assert!(
                matches!(
                    &err,
                    VmError::NotYet(n)
                        if matches!(n.missing, ow_core::Missing::NotRead)
                            && ow_core::notyet::is_partial_writes(&n.what)
                ),
                "Off must mark escaping NotYet after cold provider A was retained in s.held: {err:?}"
            ),
            ParityMode::Reference => assert!(
                matches!(
                    &err,
                    VmError::NotYet(n)
                        if matches!(n.missing, ow_core::Missing::NotRead)
                            && !ow_core::notyet::is_partial_writes(&n.what)
                ),
                "Reference mode must remain untouched (unmarked NotYet): {err:?}"
            ),
        }
    }
}
