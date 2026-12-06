//! Owner: lane IMPL-MAPLOAD-GAMEINFO. Tests of the game info routine and the map route on the world fixture (invented
//! packages, AGENTS.md rule 9), whose `Probe` notes 11 `PreBeginPlay`, 12 `PostBeginPlay`, 13 `SetInitialState` and
//! 17 `InitGame`. The fixture's `WorldInfo.Game` holds an `Actor`, so `Engine.Probe` stands for the configured game.

use super::*;

use ow_core::Missing;
use ow_core::notyet::is_partial_writes;

use crate::world::mapload::bringup::{BringUpOptions, RouteMode, bring_up_map_for_play};
use crate::world::tests::{Fx, fx_in, run};

const PROBE: GameInfoInput<'static> = GameInfoInput { options: "", default_game: Some("Engine.Probe") };
const EVERY: BringUpOptions = BringUpOptions { reset_time: true, mode: RouteMode::EveryActor };

fn set(f: &mut Fx, o: ObjRef, name: &str, v: Value) {
    actors::set_field(&mut f.w.vm.space, o, name, v).unwrap();
}

fn game_of(f: &Fx) -> Value {
    actors::field(&f.w.vm.space, f.wi, "Game").unwrap()
}

fn listed(f: &Fx) -> usize {
    f.w.actors().borrow().list().len()
}

/// A refusal before anything changed: a `NotYet` of `missing`, unmarked.
fn unmarked(e: VmError, missing: Missing) -> String {
    let VmError::NotYet(n) = e else { panic!("expected a NotYet, got {e:?}") };
    assert_eq!(n.missing, missing, "{}", n.what);
    assert!(!is_partial_writes(&n.what), "unmarked: {}", n.what);
    n.what.to_string()
}

/// Every class the bring-up visits loads at every physics level (the installed defaults do).
fn load_everywhere(f: &mut Fx) {
    for class in ["Probe", "WorldInfo"] {
        let cdo = f.w.vm.defs.class_default(&mut f.w.vm.space, &format!("Engine.{class}")).unwrap();
        for level in ["bLoadIfPhysXLevel0", "bLoadIfPhysXLevel1", "bLoadIfPhysXLevel2"] {
            actors::set_field(&mut f.w.vm.space, cdo, level, Value::Bool(true)).unwrap();
        }
    }
    let wi = f.wi;
    for level in ["bLoadIfPhysXLevel0", "bLoadIfPhysXLevel1", "bLoadIfPhysXLevel2"] {
        set(f, wi, level, Value::Bool(true));
    }
}

#[test]
fn the_ini_reader_takes_default_game_from_its_section_only() {
    let read = |t: &str| default_game_from_ini(t).unwrap();
    let ini = "; a comment\n[Engine.GameReplicationInfo]\nDefaultGame=Wrong.Section\n\n[engine.gameinfo]\n\
               ; DefaultGame=Commented.Out\n  defaultgame = Toy.ToyGame \nDefaultServerGame=Toy.Server\n";
    assert_eq!(read(ini).as_deref(), Some("Toy.ToyGame"), "any case, trimmed, its section only");
    assert_eq!(read("[Engine.GameInfo]\nDefaultServerGame=Toy.Server\n"), None, "no key");
    assert_eq!(read("[Engine.GameInfo]\nDefaultGame=\n"), None, "an empty value");
    assert_eq!(read("DefaultGame=Toy.NoSection\n"), None, "outside any section");
    assert_eq!(read("[Engine.GameInfo]\r\nDefaultGame=Toy.Crlf\r\n").as_deref(), Some("Toy.Crlf"));
    assert_eq!(read("\u{feff}[Engine.GameInfo]\nDefaultGame=Toy.Bom\n").as_deref(), Some("Toy.Bom"), "a BOM skipped");
}

/// UE3 config INI parsing (`NATIVE_MAPLOAD_GAPS.md` section 1.4, §5 vector 1): quotes + escapes, duplicate
/// last-wins, overlay operators (`+`, `-`, `.`, `!`), `Read` literal keys, and `WillowGame.ini` overriding
/// `DefaultGame.ini`.
#[test]
fn the_ini_reader_handles_quotes_escapes_duplicates_operators_and_layering() {
    let read = |t: &str| default_game_from_ini(t).unwrap();
    // Duplicate plain keys: last assignment wins (same section or repeated section).
    assert_eq!(
        read("[Engine.GameInfo]\nDefaultGame=Pkg.First\nDefaultGame=Pkg.Second\n").as_deref(),
        Some("Pkg.Second")
    );
    assert_eq!(
        read("[Engine.GameInfo]\nDefaultGame=Pkg.First\n[Engine.Other]\n[Engine.GameInfo]\ndefaultgame=Pkg.Second\n")
            .as_deref(),
        Some("Pkg.Second")
    );
    // Quoted values and escapes (`\\`, `\"`, `\n`, `\XX`).
    assert_eq!(read("[Engine.GameInfo]\nDefaultGame=\"TestPkg.TestGame\"\n").as_deref(), Some("TestPkg.TestGame"));
    assert_eq!(
        read("[Engine.GameInfo]\nDefaultGame=\"TestPkg.\\\"A\\n\\41\" ignored trailing\n").as_deref(),
        Some("TestPkg.\"A\nA")
    );
    // Overlay `!` clears all entries for key; `-` removes single matching pair exposing earlier `.` entry.
    assert_eq!(read("[Engine.GameInfo]\nDefaultGame=Pkg.First\n!DefaultGame=\n"), None);
    assert_eq!(
        read("[Engine.GameInfo]\n.DefaultGame=Pkg.First\n.DefaultGame=Pkg.Second\n-DefaultGame=Pkg.Second\n")
            .as_deref(),
        Some("Pkg.First")
    );
    // `+` add-unique.
    assert_eq!(
        read("[Engine.GameInfo]\n+DefaultGame=Pkg.A\n+DefaultGame=Pkg.B\n+DefaultGame=Pkg.A\n").as_deref(),
        Some("Pkg.B")
    );
    // `Read` mode treats prefix chars as literal key characters.
    assert_eq!(game_ini_key("[Engine.GameInfo]\n+DefaultGame=Pkg.Literal\n", "DefaultGame", false), None);
    assert_eq!(
        game_ini_key("[Engine.GameInfo]\n+DefaultGame=Pkg.Literal\n", "+DefaultGame", false).as_deref(),
        Some("Pkg.Literal")
    );
    // Layering: BaseGame.ini (Read) -> DefaultGame.ini (Combine) -> WillowGame.ini (Read) overrides DefaultGame.ini.
    let base = "[Engine.GameInfo]\nDefaultGame=Pkg.Base\nDefaultServerGame=Pkg.BaseServer\n";
    let def = "[Engine.GameInfo]\nDefaultGame=Pkg.Default\n";
    let user = "[Engine.GameInfo]\nDefaultGame=Pkg.UserOverride\n";
    assert_eq!(
        merged_game_ini_key(&[(base, false), (def, true), (user, false)], "DefaultGame").as_deref(),
        Some("Pkg.UserOverride")
    );
    assert_eq!(
        merged_game_ini_key(&[(base, false), (def, true), (user, false)], "DefaultServerGame").as_deref(),
        Some("Pkg.BaseServer")
    );
}

/// The installed reader caps the file (review r1 of #537): a file over the cap is refused, one at the cap is read.
#[test]
fn the_installed_ini_read_is_capped() {
    let root = std::env::temp_dir().join(format!("ow-world-ini-cap-{}", std::process::id()));
    let config = root.join("WillowGame/Config");
    std::fs::create_dir_all(&config).unwrap();
    let head = b"[Engine.GameInfo]\nDefaultGame=Toy.Capped\n;";
    let mut at_cap = head.to_vec();
    at_cap.resize(usize::try_from(MAX_INI_BYTES).unwrap(), b' ');
    std::fs::write(config.join("DefaultGame.ini"), &at_cap).unwrap();
    assert_eq!(installed_default_game(&root).unwrap().as_deref(), Some("Toy.Capped"));
    at_cap.push(b' ');
    std::fs::write(config.join("DefaultGame.ini"), &at_cap).unwrap();
    let e = installed_default_game(&root).unwrap_err();
    assert!(matches!(&e, VmError::Script { message, .. } if message.contains("larger than")), "{e:?}");
    let _ = std::fs::remove_dir_all(&root);
}

/// The mark follows the game RNG's draws too (review r1 of #537): a draw alone moves it.
#[test]
fn a_rng_draw_moves_the_write_mark() {
    run(|| {
        let mut f = fx_in(false, ParityMode::Off);
        let mark = WriteMark::now(&f.w.vm);
        f.w.vm.rng.script(ow_core::rand::ScriptStream::ALL[0]).frand();
        assert!(mark.moved(&f.w.vm));
    });
}

#[test]
fn the_game_option_is_found_in_the_joined_options() {
    assert_eq!(game_option(""), None);
    assert_eq!(game_option("?Name=Toy?Listen"), None);
    assert_eq!(game_option("?Name=Toy?game=Toy.ToyGame"), Some("Toy.ToyGame"));
    assert_eq!(game_option("?GAME=Toy.A?GAME=Toy.B"), Some("Toy.A"), "the first");
}

/// The configured default (`DefaultGameType` None, no `GAME=`): the class is spawned before play begins (no event
/// raised), appended to the actor list and stored in `WorldInfo.Game`.
#[test]
fn the_configured_default_is_spawned_into_world_info_game() {
    run(|| {
        let mut f = fx_in(false, ParityMode::Off);
        let before = listed(&f);
        let spawned = spawn_game_info(&mut f.w, &PROBE).unwrap();
        let game = spawned.game.expect("spawned game");
        assert_eq!(spawned.branch, GameInfoBranch::ConfiguredDefault);
        assert_eq!(spawned.class, "Engine.Probe");
        assert_eq!(game_of(&f), Value::Object(Some(game)));
        assert_eq!(ow_attr::eval::class_path(&f.w.vm.space, game), "Engine.Probe");
        assert_eq!(listed(&f), before + 1);
        assert_eq!(f.w.actors().borrow().list().last(), Some(&game), "appended last");
        assert!(f.all_notes().is_empty(), "the world has not begun play: no begin-play events");
        // A second call finds it there and does nothing.
        let mark = WriteMark::now(&f.w.vm);
        let again = spawn_game_info(&mut f.w, &PROBE).unwrap();
        assert_eq!((again.game, again.branch), (Some(game), GameInfoBranch::AlreadySet));
        assert!(mark.still(&f.w.vm), "nothing written");
    });
}

/// Settled game info setup branches (`NATIVE_MAPLOAD_GAPS.md` section 1.1–1.2):
/// - `NM_Client` returns `ClientSkipped` with `game: None` and writes nothing;
/// - `begun_play() == true`, `DefaultGameType`, and `GAME=` all succeed instead of refusing `NotRead`.
#[test]
fn settled_game_info_branches_run_without_not_read() {
    // 1. NM_Client: exact no-op, zero writes/loads.
    run(|| {
        let mut f = fx_in(false, ParityMode::Off);
        let wi = f.wi;
        set(&mut f, wi, "NetMode", Value::Byte(NET_MODE_CLIENT));
        let (mark, before) = (WriteMark::now(&f.w.vm), listed(&f));
        let out = spawn_game_info(&mut f.w, &PROBE).unwrap();
        assert_eq!((out.game, out.branch), (None, GameInfoBranch::ClientSkipped));
        assert!(mark.still(&f.w.vm));
        assert_eq!((game_of(&f), listed(&f)), (Value::Object(None), before));
    });
    // 2. After play began (`begun_play() == true`): spawns normally.
    run(|| {
        let mut f = fx_in(true, ParityMode::Off);
        let out = spawn_game_info(&mut f.w, &PROBE).unwrap();
        assert_eq!(out.branch, GameInfoBranch::ConfiguredDefault);
        assert!(out.game.is_some());
    });
    // 3. DefaultGameType set: selects DefaultGameType.
    run(|| {
        let mut f = fx_in(false, ParityMode::Off);
        let c = f.class("Probe");
        let wi = f.wi;
        set(&mut f, wi, "DefaultGameType", Value::Class(Some(c)));
        let out = spawn_game_info(&mut f.w, &GameInfoInput { options: "", default_game: None }).unwrap();
        assert_eq!((out.branch, out.class.as_str()), (GameInfoBranch::DefaultGameType, "Engine.Probe"));
        assert_eq!(game_of(&f), Value::Object(out.game));
    });
    // 4. GAME= URL option: loads and spawns.
    run(|| {
        let mut f = fx_in(false, ParityMode::Off);
        let out = spawn_game_info(&mut f.w, &GameInfoInput { options: "?Name=Toy?game=Engine.Probe", default_game: None }).unwrap();
        assert_eq!((out.branch, out.class.as_str()), (GameInfoBranch::UrlOption, "Engine.Probe"));
        assert_eq!(game_of(&f), Value::Object(out.game));
    });
}

/// §5 vector 2: full `SetGameInfo` precedence with `Engine.GameInfo`, `GameInfoClassAliases`, `SetGameType` on the
/// selected class's CDO, `DefaultServerGame` on `?Listen` / listen server, `GAME=` failure fallthrough to
/// `DefaultGameType`, and missing `DefaultGame` falling back to `Engine.GameInfo` without calling `SetGameType`.
#[test]
fn set_game_info_precedence_aliases_set_game_type_cdo_and_engine_fallback() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use ow_attr::AttributeSystem;
    use ow_balance::types::{AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use ow_package::testkit::script::{CPF_OUT, CPF_PARM, CPF_RET, FunctionSpec, Param, ScriptToy};
    use ow_vm::api::{NativeCall, Vm};
    use crate::world::BalanceState;

    const NATIVE: u32 = 0x400 | 0x20000;
    let mut t = ScriptToy::with_imports(&[
        "Class", "Function", "ScriptStruct", "Enum", "IntProperty", "FloatProperty", "BoolProperty", "ByteProperty",
        "StrProperty", "ObjectProperty", "ClassProperty", "ArrayProperty", "StructProperty",
    ]);
    let object = t.class("Object", 0);
    let vec_s = toy_struct(&mut t, object, "Vector", None);
    for f in ["X", "Y", "Z"] { t.prop("Float", vec_s, f, 0, 0); }
    let rot_s = toy_struct(&mut t, object, "Rotator", None);
    for f in ["Pitch", "Yaw", "Roll"] { t.prop("Int", rot_s, f, 0, 0); }
    let actor = t.class("Actor", object);
    for b in [
        "bStatic", "bNoDelete", "bDeleteMe", "bPendingDelete", "bCollideWorld", "bCollideWhenPlacing",
        "bCollideActors", "bNetTemporary", "bShouldBaseAtStartup",
    ] { t.prop("Bool", actor, b, 0, 0); }
    for b in ["Role", "RemoteRole", "TickGroup", "Physics"] { t.prop("Byte", actor, b, 0, 0); }
    for f in ["LifeSpan", "CreationTime"] { t.prop("Float", actor, f, 0, 0); }
    for o in ["Owner", "Base", "Instigator", "WorldInfo"] { t.prop("Object", actor, o, 0, actor); }
    t.prop("Struct", actor, "Location", 0, vec_s);
    t.prop("Struct", actor, "Rotation", 0, rot_s);
    for a in ["Attached", "Touching", "GeneratedEvents", "Components", "AllComponents"] {
        toy_array_of(&mut t, actor, a, "Object", object);
    }
    let gi = t.class("GameInfo", actor);
    let alias_s = toy_struct(&mut t, gi, "GameClassShortName", None);
    t.prop("Str", alias_s, "ShortName", 0, 0);
    t.prop("Str", alias_s, "GameClassName", 0, 0);
    toy_array_of(&mut t, gi, "GameInfoClassAliases", "Struct", alias_s);
    let set_gt_params = [Param::new("Str", "MapName"), Param::new("Str", "Options"), Param::new("Str", "Portal")];
    let set_gt_fn = t
        .function(gi, "SetGameType", &set_gt_params, None, &[], &FunctionSpec::new(NATIVE, "SetGameType"), |_| None)
        .function;
    t.prop_tail(
        "Class",
        set_gt_fn,
        "ReturnValue",
        CPF_PARM | CPF_OUT | CPF_RET,
        &ow_package::testkit::ints(&[t.import("Class"), gi]),
    );
    let _map_game = t.class("MapGame", gi);
    let _alias_game = t.class("AliasGame", gi);
    let _srv_game = t.class("ServerGame", gi);
    let _override_target = t.class("RedirectedGame", gi);
    let wi = t.class("WorldInfo", actor);
    t.prop("Object", wi, "Game", 0, gi);
    t.prop("Byte", wi, "NetMode", 0, 0);
    t.prop("Float", wi, "TimeSeconds", 0, 0);
    t.prop("Float", wi, "RealTimeSeconds", 0, 0);
    t.prop("Float", wi, "TimeDilation", 0, 0);
    t.prop_tail("Class", wi, "DefaultGameType", 0, &ow_package::testkit::ints(&[t.import("Class"), gi]));
    let pkg = t.p.build();

    let dir = std::env::temp_dir().join(format!("ow-world-gi-prec-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(&dir, &[("Engine.upk", &pkg)], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let calls: Rc<RefCell<Vec<(ObjRef, String)>>> = Rc::new(RefCell::new(Vec::new()));
    let seen = calls.clone();
    vm.register_native(
        "GameInfo.SetGameType(string,string,string)",
        Rc::new(move |c: &mut NativeCall<'_>| {
            let me = c.this.unwrap();
            let path = ow_attr::eval::class_path(&c.vm.space, me);
            seen.borrow_mut().push((me, path.clone()));
            let cls = if path == "Engine.AliasGame" {
                c.vm.find_class("Engine.RedirectedGame")?
            } else {
                c.vm.space.heap.get(me)?.class
            };
            Ok(Value::Class(Some(cls)))
        }),
    )
    .unwrap();
    let snap = BalanceSnapshot::new(
        Playthrough::NORMAL, OpLevel::NONE, PlayerCount::SINGLE,
        ExpLevel::new(8), GameStage(8), AwesomeLevel::new(0), LevelCapUpgrades::NONE,
    ).unwrap();
    let mut w = World::new(vm, BalanceState::new(snap), &[]).unwrap();
    let wi_cls = w.vm.find_class("Engine.WorldInfo").unwrap();
    let wi_obj = ow_vm::interp::instantiate_from_defaults(&mut w.vm, wi_cls).unwrap();
    w.actors().borrow_mut().place_world_info(wi_obj).unwrap();

    // Populate Engine.GameInfo CDO GameInfoClassAliases: shortalias -> Engine.AliasGame.
    let gi_cdo = w.vm.defs.class_default(&mut w.vm.space, "Engine.GameInfo").unwrap();
    let alias_ty = w.vm.space.classes.struct_by_path("Engine.GameInfo.GameClassShortName").unwrap();
    let mut alias_entry = w.vm.space.classes.struct_defaults(alias_ty).unwrap();
    {
        let layout = w.vm.space.classes.struct_layout(alias_ty).unwrap().clone();
        let si = layout.field(w.vm.space.names.find("ShortName").unwrap()).unwrap().0 as usize;
        let ci = layout.field(w.vm.space.names.find("GameClassName").unwrap()).unwrap().0 as usize;
        let s = alias_entry.struct_mut().unwrap();
        s.fields[si] = Value::Str("shortalias".into());
        s.fields[ci] = Value::Str("Engine.AliasGame".into());
    }
    actors::set_field(&mut w.vm.space, gi_cdo, "GameInfoClassAliases", Value::array(vec![alias_entry])).unwrap();

    // Case A: GAME=shortalias resolves alias, invokes SetGameType on Engine.AliasGame's CDO, honors returned RedirectedGame.
    let alias_cdo = w.vm.defs.class_default(&mut w.vm.space, "Engine.AliasGame").unwrap();
    let out = spawn_game_info_with(&mut w, &GameInfoOptions {
        map_name: "Test_P",
        options: "?GAME=SHORTALIAS",
        portal: "",
        default_game: Some("Engine.MapGame"),
        default_server_game: Some("Engine.ServerGame"),
    }).unwrap();
    assert_eq!((out.branch, out.class.as_str()), (GameInfoBranch::UrlOption, "Engine.RedirectedGame"));
    assert_eq!(*calls.borrow(), vec![(alias_cdo, "Engine.AliasGame".to_string())]);

    // Case B: GAME=Missing.Class logs warning and falls through to WorldInfo.DefaultGameType (MapGame), calling MapGame's CDO.
    actors::set_field(&mut w.vm.space, wi_obj, "Game", Value::Object(None)).unwrap();
    calls.borrow_mut().clear();
    let map_cls = w.vm.find_class("Engine.MapGame").unwrap();
    let map_cdo = w.vm.defs.class_default(&mut w.vm.space, "Engine.MapGame").unwrap();
    actors::set_field(&mut w.vm.space, wi_obj, "DefaultGameType", Value::Class(Some(map_cls))).unwrap();
    let out = spawn_game_info_with(&mut w, &GameInfoOptions {
        options: "?GAME=Missing.Class",
        ..Default::default()
    }).unwrap();
    assert_eq!((out.branch, out.class.as_str()), (GameInfoBranch::DefaultGameType, "Engine.MapGame"));
    assert_eq!(*calls.borrow(), vec![(map_cdo, "Engine.MapGame".to_string())]);
    assert!(w.vm.log.iter().any(|l| l.contains("WARNING: GameInfo class 'Missing.Class' not found")));

    // Case C: NM_ListenServer + ?Listen selects DefaultServerGame instead of DefaultGame.
    actors::set_field(&mut w.vm.space, wi_obj, "Game", Value::Object(None)).unwrap();
    actors::set_field(&mut w.vm.space, wi_obj, "DefaultGameType", Value::Class(None)).unwrap();
    actors::set_field(&mut w.vm.space, wi_obj, "NetMode", Value::Byte(NET_MODE_LISTEN_SERVER)).unwrap();
    calls.borrow_mut().clear();
    let srv_cdo = w.vm.defs.class_default(&mut w.vm.space, "Engine.ServerGame").unwrap();
    let out = spawn_game_info_with(&mut w, &GameInfoOptions {
        options: "?Listen",
        default_game: Some("Engine.MapGame"),
        default_server_game: Some("Engine.ServerGame"),
        ..Default::default()
    }).unwrap();
    assert_eq!((out.branch, out.class.as_str()), (GameInfoBranch::ConfiguredDefault, "Engine.ServerGame"));
    assert_eq!(*calls.borrow(), vec![(srv_cdo, "Engine.ServerGame".to_string())]);

    // Case D: DefaultGameType None, GAME= absent, DefaultGame missing -> spawns Engine.GameInfo and SKIPS SetGameType!
    actors::set_field(&mut w.vm.space, wi_obj, "Game", Value::Object(None)).unwrap();
    actors::set_field(&mut w.vm.space, wi_obj, "NetMode", Value::Byte(NET_MODE_STANDALONE)).unwrap();
    calls.borrow_mut().clear();
    let out = spawn_game_info_with(&mut w, &GameInfoOptions::default()).unwrap();
    assert_eq!((out.branch, out.class.as_str()), (GameInfoBranch::FallbackEngineGameInfo, "Engine.GameInfo"));
    assert!(out.game.is_some());
    assert!(calls.borrow().is_empty(), "Engine.GameInfo fallback must skip SetGameType");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Reference is unchanged: the C++ has no map load, so the routine is not ported there.
#[test]
fn reference_has_no_game_info_routine() {
    run(|| {
        let mut f = fx_in(false, ParityMode::Reference);
        let mark = WriteMark::now(&f.w.vm);
        unmarked(spawn_game_info(&mut f.w, &PROBE).unwrap_err(), Missing::NotPorted);
        assert!(mark.still(&f.w.vm) && game_of(&f) == Value::Object(None));
    });
}

/// A class that is not there is the note's not-found text with the field left empty; a class `WorldInfo.Game` cannot
/// hold is a data error before the spawn; a spawn refused for collision (a placement search with no collision service)
/// is that `NotYet`, marked, because the class lookup loaded the class's code before it (lane
/// GAMEINFO-COLLIDER-CODE-LOAD; the unmarked warm case is the next test).
#[test]
fn a_missing_or_unfit_class_and_a_refused_spawn_leave_the_field_empty() {
    run(|| {
        let mut f = fx_in(false, ParityMode::Off);
        let before = listed(&f);
        let e = spawn_game_info(&mut f.w, &GameInfoInput { default_game: Some("Engine.NoSuchGame"), ..PROBE });
        let e = e.unwrap_err();
        assert!(
            matches!(&e, VmError::Script { message, .. } if message.starts_with(&not_found_text("Engine.NoSuchGame"))),
            "no lazy load ran: unmarked ({e:?})"
        );
        let e = spawn_game_info(&mut f.w, &GameInfoInput { default_game: Some("Engine.Thing"), ..PROBE }).unwrap_err();
        assert!(matches!(&e, VmError::Script { message, .. } if message.contains("is not a class WorldInfo.Game can hold")), "{e:?}");
        let cdo = f.w.vm.defs.class_default(&mut f.w.vm.space, "Engine.Collider").unwrap();
        actors::set_field(&mut f.w.vm.space, cdo, "bCollideWorld", Value::Bool(true)).unwrap();
        let e = spawn_game_info(&mut f.w, &GameInfoInput { default_game: Some("Engine.Collider"), ..PROBE });
        let VmError::NotYet(n) = e.unwrap_err() else { panic!("the collision refusal") };
        assert!(is_partial_writes(&n.what), "marked after the class code load: {}", n.what);
        assert_eq!((game_of(&f), listed(&f)), (Value::Object(None), before));
    });
}

/// Lane GAMEINFO-COLLIDER-CODE-LOAD (#685's finding): the configured class's lookup is the game's own load
/// (NATIVE_MAP_LOAD.md section 3, "loaded once and cached"), and with the class's code cold it loads that code, a
/// write #518's three counters do not see. The spawn refused for collision after it is therefore marked "stopped after
/// partial writes", its kind kept.
#[test]
fn a_refused_spawn_after_a_class_code_load_is_marked() {
    run(|| {
        let mut f = fx_in(false, ParityMode::Off);
        let cdo = f.w.vm.defs.class_default(&mut f.w.vm.space, "Engine.Collider").unwrap();
        actors::set_field(&mut f.w.vm.space, cdo, "bCollideWorld", Value::Bool(true)).unwrap();
        let (mark, code) = (WriteMark::now(&f.w.vm), f.w.vm.class_code_loads());
        let e = spawn_game_info(&mut f.w, &GameInfoInput { default_game: Some("Engine.Collider"), ..PROBE });
        assert!(f.w.vm.class_code_loads() > code, "the lookup loaded the class's code");
        assert!(!mark.moved(&f.w.vm), "#518's three did not move: only the code load marks it");
        let VmError::NotYet(n) = e.unwrap_err() else { panic!("the collision refusal") };
        assert!(is_partial_writes(&n.what), "marked: {}", n.what);
        assert_eq!(n.missing, Missing::LayerAbsent("collision (the world's collision service, a SpawnCollision)"));
    });
}

/// The warm case: with the class's code already loaded, the lookup loads nothing, and the same refusal is unmarked,
/// as before.
#[test]
fn a_refused_spawn_with_the_class_code_loaded_is_unmarked() {
    run(|| {
        let mut f = fx_in(false, ParityMode::Off);
        let cdo = f.w.vm.defs.class_default(&mut f.w.vm.space, "Engine.Collider").unwrap();
        actors::set_field(&mut f.w.vm.space, cdo, "bCollideWorld", Value::Bool(true)).unwrap();
        f.w.vm.find_class("Engine.Collider").unwrap();
        let mark = WriteMark::now(&f.w.vm);
        let e = spawn_game_info(&mut f.w, &GameInfoInput { default_game: Some("Engine.Collider"), ..PROBE });
        unmarked(e.unwrap_err(), Missing::LayerAbsent("collision (the world's collision service, a SpawnCollision)"));
        assert!(mark.still(&f.w.vm), "nothing written or loaded, code included");
    });
}

/// The marking rule on #518's counters: a `NotYet` after a committed write is marked once, its kind and record kept;
/// one with no write since the mark is not; another error is returned as it is.
#[test]
fn a_not_yet_after_a_write_is_marked_once() {
    run(|| {
        let mut f = fx_in(false, ParityMode::Off);
        let mark = WriteMark::now(&f.w.vm);
        let refusal = || -> VmError { NotYet::not_read("an invented refusal", "docs/invented.md").into() };
        unmarked(mark.mark(&f.w.vm, refusal()), Missing::NotRead);
        f.w.vm.space.heap.note_write();
        let VmError::NotYet(n) = mark.mark(&f.w.vm, refusal()) else { panic!("a NotYet") };
        assert!(is_partial_writes(&n.what) && n.what.ends_with("an invented refusal"), "{}", n.what);
        assert_eq!((n.missing, n.record), (Missing::NotRead, "docs/invented.md"));
        let again = mark.mark(&f.w.vm, n.into());
        assert_eq!(again.to_string().matches("stopped after partial writes").count(), 1, "once");
        let script = VmError::Script { function: "f".into(), message: "m".into() };
        assert_eq!(mark.mark(&f.w.vm, script.clone()).to_string(), script.to_string());
    });
}

/// The map route: the game info is in `WorldInfo.Game` before the bring-up, so the bring-up raises its `InitGame`
/// first, then routes it with the other actors (it was appended last). The navigation list is the route's pending
/// `NotYet { NotRead }`. The route mode the note leaves open refuses before the spawn, unmarked.
#[test]
fn the_map_route_spawns_the_game_info_then_brings_the_map_up() {
    run(|| {
        let mut f = fx_in(false, ParityMode::Off);
        load_everywhere(&mut f);
        let c = f.class("Probe");
        let placed = ow_vm::interp::instantiate_from_defaults(&mut f.w.vm, c).unwrap();
        f.w.actors().borrow_mut().place(placed).unwrap();

        let up = bring_up_map_for_play(&mut f.w, &PROBE, EVERY).unwrap();
        let g = up.game_info.game.expect("game info");
        assert_eq!(up.bring_up.game, Some(g), "the bring-up took the routine's game info");
        assert!(up.bring_up.complete(), "{:?}", up.bring_up.failures);
        assert!(up.bring_up.routed.init_game);
        let expected = vec![(g, 17), (placed, 11), (g, 11), (placed, 12), (placed, 13), (g, 12), (g, 13)];
        assert_eq!(f.all_notes(), expected);
        assert_eq!(up.pending.len(), 1);
        assert_eq!(up.pending[0].missing, Missing::LayerAbsent("level binary tail / nav-list loader"));
        assert!(up.pending[0].what.contains("NavigationPointList"));
    });
}

/// Pre-Sol audit (#924): non-resident `EngineObject` and `LocalPlayer` refuse write-free with `NotRead` across
/// `spawn_game_info`, `bring_up_for_play`, `bring_up_map_for_play` (before `spawn_game_info` mutates the world),
/// and `spawn_play_actor`, with zero native shadows.
#[test]
fn non_resident_engine_and_player_refuse_write_free() {
    use ow_object::heap::Origin;
    use ow_object::layout::PropertyDecl;
    use crate::world::mapload::bringup::bring_up_for_play;
    use crate::world::mapload::player::{NetIdAnswer, PlayActorInput, spawn_play_actor};

    run(|| {
        let mut f = fx_in(false, ParityMode::Off);
        load_everywhere(&mut f);
        let obj = f.class("Object");
        let eng_cls = f
            .w
            .vm
            .space
            .classes
            .define(
                "Engine.GameEngine",
                Some(obj),
                vec![
                    PropertyDecl::new(f.w.vm.space.names.intern("Client"), PropKind::Object { class: obj }),
                    PropertyDecl::new(f.w.vm.space.names.intern("PhysXLevel"), PropKind::Int),
                    PropertyDecl::new(f.w.vm.space.names.intern("PendingLevelPlayerControllerClassName"), PropKind::Str),
                ],
            )
            .unwrap();
        let short_eng = f.w.vm.space.alloc_stand_in(eng_cls, "ShortEng", Origin::Default { class: eng_cls }).unwrap();
        f.w.vm.add_service(EngineObject(short_eng)).unwrap();

        let mark = WriteMark::now(&f.w.vm);
        unmarked(spawn_game_info(&mut f.w, &PROBE).unwrap_err(), Missing::NotRead);
        assert!(mark.still(&f.w.vm), "spawn_game_info write-free on unloaded EngineObject");

        let mark = WriteMark::now(&f.w.vm);
        unmarked(bring_up_for_play(&mut f.w, EVERY).unwrap_err(), Missing::NotRead);
        assert!(mark.still(&f.w.vm), "bring_up_for_play write-free on unloaded EngineObject");

        let mark = WriteMark::now(&f.w.vm);
        unmarked(bring_up_map_for_play(&mut f.w, &PROBE, EVERY).unwrap_err(), Missing::NotRead);
        assert!(mark.still(&f.w.vm), "bring_up_map_for_play write-free before GameInfo spawn");
        assert_eq!(game_of(&f), Value::Object(None));

        // Unloaded LocalPlayer refuses write-free in spawn_play_actor (both server and client modes).
        let lp_cls = f
            .w
            .vm
            .space
            .classes
            .define(
                "Engine.LocalPlayer",
                Some(obj),
                vec![PropertyDecl::new(f.w.vm.space.names.intern("Actor"), PropKind::Object { class: obj })],
            )
            .unwrap();
        let short_lp = f.w.vm.space.alloc_stand_in(lp_cls, "ShortLP", Origin::Default { class: lp_cls }).unwrap();
        let players = [short_lp];
        let input = PlayActorInput {
            url: "Map_P",
            game_players: &players,
            net_id: NetIdAnswer::Empty,
            remote_role: Some(1),
        };
        let mark = WriteMark::now(&f.w.vm);
        unmarked(spawn_play_actor(&mut f.w, short_lp, &input).unwrap_err(), Missing::NotRead);
        assert!(mark.still(&f.w.vm), "spawn_play_actor write-free on unloaded LocalPlayer");

        // Resident LocalPlayer + NM_Client + unloaded EngineObject refuses write-free in preflight before find_class.
        let lp = f.w.vm.space.alloc(lp_cls, "LP0", None, Origin::Runtime).unwrap();
        actors::set_field(&mut f.w.vm.space, f.wi, "NetMode", Value::Byte(NET_MODE_CLIENT)).unwrap();
        let players = [lp];
        let input = PlayActorInput {
            url: "Map_P",
            game_players: &players,
            net_id: NetIdAnswer::Empty,
            remote_role: Some(1),
        };
        let mark = WriteMark::now(&f.w.vm);
        unmarked(spawn_play_actor(&mut f.w, lp, &input).unwrap_err(), Missing::NotRead);
        assert!(mark.still(&f.w.vm), "NM_Client spawn_play_actor write-free on unloaded EngineObject");
        assert!(f.w.vm.native_shadows().is_empty(), "zero native shadows");
    });
}

/// Pre-Sol audit (#924):
/// - `strip_class_syntax` does not panic when a non-ASCII UTF-8 string crosses byte offset 5;
/// - `bring_up_for_play` refuses an unloaded `WorldInfo.Game` write-free in preflight;
/// - `NM_Client` `spawn_play_actor` validates `LocalPlayer.bSentSplitJoin` write-free before spawning.
#[test]
fn utf8_class_syntax_and_mapload_preflight_boundaries() {
    use ow_object::heap::Origin;
    use ow_object::layout::PropertyDecl;
    use crate::world::mapload::bringup::bring_up_for_play;
    use crate::world::mapload::player::{NetIdAnswer, PlayActorInput, spawn_play_actor};

    // 1. Multi-byte UTF-8 where byte 5 falls inside a char ("éééé" = 8 bytes).
    assert_eq!(strip_class_syntax("éééé"), "éééé");
    assert_eq!(strip_class_syntax("Class'Engine.GameInfo'"), "Engine.GameInfo");
    assert_eq!(strip_class_syntax("class'é.é'"), "é.é");

    run(|| {
        // 2. Unloaded WorldInfo.Game refuses write-free in bring_up_for_play (no TimeSeconds/bBegunPlay writes).
        let mut f = fx_in(false, ParityMode::Off);
        load_everywhere(&mut f);
        let gi_cls = f.class("Probe");
        let short_gi = f.w.vm.space.alloc_stand_in(gi_cls, "ShortGI", Origin::Default { class: gi_cls }).unwrap();
        actors::set_field(&mut f.w.vm.space, f.wi, "Game", Value::Object(Some(short_gi))).unwrap();
        let mark = WriteMark::now(&f.w.vm);
        unmarked(bring_up_for_play(&mut f.w, EVERY).unwrap_err(), Missing::NotRead);
        assert!(mark.still(&f.w.vm), "bring_up_for_play write-free on unloaded WorldInfo.Game");

        // 3. Mistyped LocalPlayer.bSentSplitJoin refuses write-free on NM_Client before spawning PlayerController.
        let obj = f.class("Object");
        let bad_lp_cls = f
            .w
            .vm
            .space
            .classes
            .define(
                "Engine.BadLocalPlayer",
                Some(obj),
                vec![
                    PropertyDecl::new(f.w.vm.space.names.intern("Actor"), PropKind::Object { class: obj }),
                    PropertyDecl::new(f.w.vm.space.names.intern("bSentSplitJoin"), PropKind::Int),
                ],
            )
            .unwrap();
        let bad_lp = f.w.vm.space.alloc(bad_lp_cls, "BadLP", None, Origin::Runtime).unwrap();
        actors::set_field(&mut f.w.vm.space, f.wi, "NetMode", Value::Byte(NET_MODE_CLIENT)).unwrap();
        let players = [bad_lp];
        let input = PlayActorInput {
            url: "Map_P",
            game_players: &players,
            net_id: NetIdAnswer::Empty,
            remote_role: Some(1),
        };
        let mark = WriteMark::now(&f.w.vm);
        assert!(matches!(spawn_play_actor(&mut f.w, bad_lp, &input), Err(VmError::Script { .. })));
        assert!(mark.still(&f.w.vm), "NM_Client mistyped bSentSplitJoin fails write-free");
    });
}

/// Pre-Sol audit (#924): direct and archetype-inherited skipped semantic properties on `WorldInfo` refuse write-free
/// with `NotRead` across `spawn_game_info`, `bring_up_for_play`, and `spawn_play_actor` in `ParityMode::Off`, while
/// `ParityMode::Reference` remains untouched (`NotPorted` / no skip refusal).
#[test]
fn skipped_direct_and_inherited_world_info_props_refuse_write_free_in_off() {
    use ow_package::testkit::{Export, PackageBuilder, ints};
    use ow_package::testkit::reflect::Declarations;
    use crate::world::mapload::bringup::{begin_play_reach, bring_up_for_play, game_info};
    use crate::world::mapload::player::{NetIdAnswer, PlayActorInput, spawn_play_actor};
    use crate::world::mapload::tests::{core, with_world};

    // Synthetic Engine.upk with WorldInfo + LocalPlayer + GameInfo declarations, plus a base WorldInfo export whose
    // `NetMode` tag has a mismatched type (`IntProperty` on a `Byte` field -> skipped by DefStore) and a child export
    // inheriting that skip via archetype.
    let engine_pkg = {
        let mut d = Declarations::new(&["Int", "Byte", "Bool", "Float", "Object", "Class"]);
        let core_imp = d.p.add_import("Core", "Package", 0, "Core");
        let object = d.p.add_import("Core", "Class", core_imp, "Object");
        let actor = d.cls("Actor", object);
        for f in ["bStatic", "bScriptInitialized", "bRouteBeginPlayEvenIfStatic", "bDeleteMe", "bNoDelete"] {
            d.prop("Bool", actor, f, 0);
        }
        d.default_object(actor, "Actor");
        let gi = d.cls("GameInfo", actor);
        d.default_object(gi, "GameInfo");
        let wi = d.cls("WorldInfo", actor);
        d.prop("Object", wi, "Game", gi);
        d.prop("Byte", wi, "NetMode", 0);
        let mut dgt = ow_package::testkit::reflect::PropSpec::new("Class", wi, "DefaultGameType");
        dgt.tail = Some(ints(&[object, gi]));
        d.prop_with(&dgt);
        d.prop("Bool", wi, "bBegunPlay", 0);
        d.prop("Bool", wi, "bStartup", 0);
        for t in ["TimeSeconds", "RealTimeSeconds", "AudioTimeSeconds"] {
            d.prop("Float", wi, t, 0);
        }
        d.default_object(wi, "WorldInfo");
        let lp = d.cls("LocalPlayer", object);
        d.prop("Object", lp, "Actor", actor);
        d.default_object(lp, "LocalPlayer");
        d.build()
    };
    let defs_pkg = {
        let mut p = PackageBuilder::new_empty();
        p.names(["None", "NetMode", "IntProperty"]);
        let eng = p.add_import("Core", "Package", 0, "Engine");
        let wi_cls = p.add_import("Core", "Class", eng, "WorldInfo");
        // Direct skip: NetMode declared as Byte, tagged as IntProperty (4-byte ordinary prefix at package root).
        let mut direct_body = vec![0u8; 4];
        direct_body.extend(p.tag("NetMode", "IntProperty", &ints(&[0])));
        direct_body.extend(p.none());
        let direct_idx = p.add_export_with(Export::new(wi_cls, "DirectSkipWI", direct_body));
        // Inherited skip: clean child whose archetype is DirectSkipWI.
        let mut child_body = vec![0u8; 4];
        child_body.extend(p.none());
        let mut child = Export::new(wi_cls, "InheritedSkipWI", child_body);
        child.archetype = direct_idx;
        p.add_export_with(child);
        p.build()
    };

    for (label, path) in [("direct", "SkipDefs.DirectSkipWI"), ("inherited", "SkipDefs.InheritedSkipWI")] {
        let files = vec![("Core.upk", core()), ("Engine.upk", engine_pkg.clone()), ("SkipDefs.upk", defs_pkg.clone())];
        with_world(label, files, ParityMode::Off, |w| {
            let wi_h = w
                .vm
                .defs
                .find(&mut w.vm.space, &ow_core::ObjectPath::parse(path).unwrap())
                .unwrap()
                .unwrap();
            let wi = w.vm.defs.load(&mut w.vm.space, wi_h).unwrap();
            let wi_cls = w.vm.space.heap.get(wi).unwrap().class;
            let nm_prop = w.vm.space.prop(wi_cls, "NetMode").unwrap();
            assert!(
                w.vm.defs.is_skipped_or_inherited(&w.vm.space, wi, nm_prop),
                "{label}: fixture must mark NetMode skipped (direct or inherited)"
            );
            if label == "inherited" {
                assert!(!w.vm.defs.is_skipped(&w.vm.space, wi, nm_prop), "inherited child has no direct skip");
            }
            w.actors().borrow_mut().place_world_info(wi).unwrap();
            let lp_cls = w.vm.find_class("Engine.LocalPlayer").unwrap();
            let lp = ow_vm::interp::instantiate_from_defaults(&mut w.vm, lp_cls).unwrap();
            let players = [lp];
            let play_in = PlayActorInput {
                url: "Map_P",
                game_players: &players,
                net_id: NetIdAnswer::Empty,
                remote_role: Some(1),
            };

            let mark = WriteMark::now(&w.vm);
            unmarked(spawn_game_info(w, &PROBE).unwrap_err(), Missing::NotRead);
            assert!(mark.still(&w.vm), "{label}: spawn_game_info write-free on skipped NetMode");

            let mark = WriteMark::now(&w.vm);
            unmarked(bring_up_for_play(w, EVERY).unwrap_err(), Missing::NotRead);
            assert!(mark.still(&w.vm), "{label}: bring_up_for_play write-free on skipped NetMode");

            let mark = WriteMark::now(&w.vm);
            unmarked(spawn_play_actor(w, lp, &play_in).unwrap_err(), Missing::NotRead);
            assert!(mark.still(&w.vm), "{label}: spawn_play_actor write-free on skipped NetMode");

            // Unrelated clean fields (Game, bBegunPlay) still read cleanly.
            assert_eq!(game_info(w).unwrap(), None, "{label}: clean Game field reads");
            assert_eq!(begin_play_reach(w).unwrap().world_info_begun_play, Some(false));
            assert!(w.vm.native_shadows().is_empty());
        });
    }

    // Reference mode stays untouched: spawn_game_info still returns NotPorted, bring_up_for_play does not apply Off skip refusal.
    let files = vec![("Core.upk", core()), ("Engine.upk", engine_pkg), ("SkipDefs.upk", defs_pkg)];
    with_world("ref-skip", files, ParityMode::Reference, |w| {
        let wi_h = w
            .vm
            .defs
            .find(&mut w.vm.space, &ow_core::ObjectPath::parse("SkipDefs.DirectSkipWI").unwrap())
            .unwrap()
            .unwrap();
        let wi = w.vm.defs.load(&mut w.vm.space, wi_h).unwrap();
        w.actors().borrow_mut().place_world_info(wi).unwrap();
        unmarked(spawn_game_info(w, &PROBE).unwrap_err(), Missing::NotPorted);
    });
}

// ------------------------------------------------------------------------------------------ installed

/// Sanctuary on the installed game (`OW_BL2_ROOT`) in Off through the map route: the map load, the game info routine
/// with the installed `DefaultGame.ini` and no URL options, then the bring-up. Writes
/// `local/p2/mapload-gameinfo/map_route_Off.md` (class paths and counts only): the class chosen, whether the script
/// filled `WorldInfo.GRI` and the GRI's `MissionTracker`, the failures on the game info itself (its first stop), and
/// the most common failures over the map.
#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT); writes local/p2/mapload-gameinfo/"]
fn sanctuary_through_the_map_route_on_the_installed_game() {
    use std::collections::BTreeMap;
    use std::fmt::Write as _;

    let root = std::env::var_os("OW_BL2_ROOT").expect("set OW_BL2_ROOT to the install folder");
    let root = std::path::PathBuf::from(root);
    let cooked = root.join("WillowGame/CookedPCConsole");
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/p2/mapload-gameinfo");
    std::fs::create_dir_all(&out).unwrap();
    let mode = ParityMode::Off;
    let started = std::time::Instant::now();
    let text = ow_vm::interp::on_vm_stack(move || {
        let default_game = installed_default_game(&root).map_err(|e| e.to_string())?;
        let defs = ow_defs::DefStore::open(cooked, ow_defs::identity::IdentityPolicy::FirstInScanOrder, mode)
            .expect("the store");
        let vm = ow_vm::api::Vm::new(
            ow_object::heap::ObjectSpace::new(),
            defs,
            std::rc::Rc::new(ow_attr::AttributeSystem::standard().map_err(|e| e.to_string())?),
            mode,
        )
        .with_stub_policy(ow_vm::api::StubPolicy::refuse_all());
        let snapshot = ow_balance::types::BalanceSnapshot::new(
            ow_balance::types::Playthrough::NORMAL,
            ow_balance::types::OpLevel::NONE,
            ow_balance::types::PlayerCount::SINGLE,
            ow_balance::types::ExpLevel::new(8),
            ow_balance::types::GameStage(8),
            ow_balance::types::AwesomeLevel::new(0),
            ow_balance::types::LevelCapUpgrades::NONE,
        )
        .map_err(|e| e.to_string())?;
        let mut w = World::new(vm, crate::world::BalanceState::new(snapshot), &[&ow_vm::natives_core::Pack])
            .map_err(|e| e.to_string())?;
        let report = super::super::load_map(&mut w, &ow_core::PackageName::parse("Sanctuary_P").unwrap())
            .map_err(|e| e.to_string())?;
        let mut r = String::new();
        let placed: usize = report.levels.iter().map(|l| l.placed_total).sum();
        let _ = writeln!(r, "# Sanctuary through the map route ({mode:?}; local, class paths and counts only)");
        let _ = writeln!(r, "levels {}, placed {placed}", report.levels.len());
        let _ = writeln!(r, "configured DefaultGame: {default_game:?}");
        let input = GameInfoInput { options: "", default_game: default_game.as_deref() };
        let up = match bring_up_map_for_play(&mut w, &input, EVERY) {
            Ok(up) => up,
            Err(e) => {
                let _ = writeln!(r, "map route refused: {e}");
                return Ok::<_, String>(r);
            }
        };
        let g = up.game_info.game.expect("spawned game info");
        let _ = writeln!(r, "game info: {} ({:?})", up.game_info.class, up.game_info.branch);
        let info = report.world_info;
        let space = &w.vm.space;
        // What the test asserts (the hub's scope, review r1 of #530): the class chosen, the spawn, WorldInfo.Game, and
        // the typed stop at the auto state on the game info's InitGame and PreBeginPlay. What the script made past
        // them (the GRI, the tracker) is reported, not asserted: the auto state is its own lane.
        assert_eq!(up.game_info.class, "WillowGame.WillowCoopGameInfo", "the configured DefaultGame");
        assert_eq!(up.game_info.branch, GameInfoBranch::ConfiguredDefault);
        assert_eq!(ow_attr::eval::class_path(space, g), "WillowGame.WillowCoopGameInfo", "the spawned actor");
        assert_eq!(actors::field(space, info, "Game").map_err(|e| e.to_string())?, Value::Object(Some(g)));
        assert!(w.actors().borrow().list().contains(&g), "the game info is in the actor list");
        let on_game: Vec<(&str, bool, bool, bool)> = up
            .bring_up
            .failures
            .iter()
            .filter(|x| x.actor == g)
            .map(|x| (x.step, x.not_yet, x.text.contains("GotoState('Auto')"), is_partial_writes(&x.text)))
            .collect();
        assert_eq!(
            on_game,
            vec![("InitGame", true, true, true), ("PreBeginPlay", true, true, true)],
            "the typed auto-state stop on the game info's own path, marked (review r1 of #537)"
        );
        let gri = actors::field(space, info, "GRI").map_err(|e| e.to_string())?;
        let _ = writeln!(r, "WorldInfo.GRI: {}", describe(space, &gri));
        if let Value::Object(Some(gri)) = gri {
            let tracker = actors::field(space, gri, "MissionTracker").map(|v| describe(space, &v));
            let _ = writeln!(r, "GRI.MissionTracker: {}", tracker.unwrap_or_else(|e| e.to_string()));
        }
        let _ = writeln!(r, "routed: {:?}", up.bring_up.routed);
        let _ = writeln!(r, "failures: {}", up.bring_up.failures.len());
        for x in up.bring_up.failures.iter().filter(|x| x.actor == g) {
            let _ = writeln!(r, "  on the game info: {}: {}", x.step, x.text.chars().take(300).collect::<String>());
        }
        let mut by: BTreeMap<(String, String), (usize, String)> = BTreeMap::new();
        for x in &up.bring_up.failures {
            let e = by.entry((x.step.to_string(), x.text.clone())).or_insert((0, x.class.clone()));
            e.0 += 1;
        }
        let mut sorted: Vec<_> = by.into_iter().collect();
        sorted.sort_by_key(|x| std::cmp::Reverse(x.1.0));
        for ((step, text), (n, class)) in sorted.iter().take(12) {
            let _ = writeln!(r, "  {n} x {step} (first {class}): {}", text.chars().take(200).collect::<String>());
        }
        for p in &up.pending {
            let _ = writeln!(r, "pending (map route): {p}");
        }
        Ok(r)
    })
    .expect("the VM thread")
    .expect("the map route");
    let text = format!("{text}elapsed {} ms\n", started.elapsed().as_millis());
    std::fs::write(out.join("map_route_Off.md"), &text).unwrap();
    print!("{text}");
}

fn describe(space: &ow_object::heap::ObjectSpace, v: &Value) -> String {
    match v {
        Value::Object(Some(o)) => ow_attr::eval::class_path(space, *o),
        Value::Object(None) => "None".into(),
        other => other.kind_name().to_string(),
    }
}

