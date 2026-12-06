//! Tests of the loot rules on the invented packages of `crate::run::fixture` with the loot part of
//! `loot/fixture.rs` (AGENTS.md rule 9). The expected values are the rules worked by hand on that data (the same data
//! as `tests/combat_test.py`'s loot section), and the whole-report digests are the C++ binary's output.

use std::path::PathBuf;

use ow_balance::types::Playthrough;
use ow_core::notyet::Missing;
use ow_object::value::Value;
use ow_vm::api::Vm;

use super::*;
use crate::run::combat_run;
use crate::run::tests::{fresh, run_steps, world};

/// Writes the fixture's packages to `OW_LOOT_FIXTURE` (default `local/p2/w6-loot/rust_fixture`), so the C++ binary
/// can run on the same bytes: `cargo test -p ow-combat -- --ignored write_loot_fixture`.
#[test]
#[ignore]
fn write_loot_fixture() {
    let dir = std::env::var("OW_LOOT_FIXTURE").map(PathBuf::from).unwrap_or_else(|_| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../local/p2/w6-loot/rust_fixture")
    });
    std::fs::create_dir_all(&dir).unwrap();
    for (name, bytes) in crate::run::fixture::files() {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The S-g step lists against the C++ binary
// ---------------------------------------------------------------------------------------------------------------

/// `seed:<seed> player:8`, then `kills` times a loot pawn of `balance` spawned at `level`/`stage` and hit.
fn kills(seed: u32, kills: usize, balance: &str, level: i32, stage: i32) -> String {
    let mut steps = vec![format!("seed:{seed}"), "player:8".to_string()];
    for i in 0..kills {
        steps.push(format!("spawn:ToyPawns/Pawn_Loot:{level}:{stage}:{balance}"));
        steps.push(format!("hit:{i}:10::Bullet"));
    }
    steps.join(" ")
}

/// The scenarios: name, steps, and the FNV-1a 64 of the C++ binary's stdout line for them (newline read as `\n`)
/// after [`normalize`]. Where they come from: `cargo test -p ow-combat -- --ignored write_loot_fixture` wrote the
/// fixture; `build/Release/ow-package.exe <dir>/ToyPawns.upk --combat-run --cooked <dir> <steps>` ran on it, the C++
/// binary built in this lane's worktree on main 34117d3, 2026-11-16, pc-hummer (the same digests came from a C++ build
/// of the earlier base d9679ce, whose `src/` is the same). The Rust report equals it in Reference mode only: Off mode
/// runs the installed `DropLootOnDeath`.
fn cases() -> Vec<(&'static str, String, u64)> {
    vec![
        ("loot_toy", kills(3, 12, "Balance_Toy", 4, 6), 0x8903_5317_ff2b_8766),
        ("loot_low", kills(3, 6, "Balance_Low", 4, 6), 0xdae4_a1c0_94e6_3359),
        ("loot_cap", kills(3, 2, "Balance_Toy", 4, 59), 0xefb9_d712_b29f_ab27),
        ("loot_none", kills(3, 1, "Balance_None", 4, 6), 0x8982_9ca3_5284_dd04),
        ("loot_seed5", kills(5, 8, "Balance_Toy", 4, 6), 0x53e9_0c6c_4054_3098),
        (
            "loot_default_seed",
            "player:8 spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy hit:0:10::Bullet spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy hit:1:10::Bullet".into(),
            0x3fe9_7718_1d9f_f573,
        ),
        (
            "rollpool",
            "seed:3 spawn:ToyPawns/Pawn_Loot:4:6:Balance_Low rollpool:0:Pool_Gated:4:5 rollpool:0:Pool_Gated:5:5 rollpool:0:Pool_Coins:4:7".into(),
            0x0e69_fba1_124f_ac39,
        ),
        (
            "rollpool2",
            "seed:7 spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy rollpool:0:Pool_Nested rollpool:0:Pool_Rand:7:6 rollpool:0:Pool_Fallback:3:2 rollpool:0:Pool_Empty rollpool:0:Pool_Coins:60:3".into(),
            0xd32c_5a12_d5ba_1389,
        ),
        (
            "lootbatch",
            "seed:5 player:8 lootbatch:ToyPawns/Pawn_Loot:4:6:5:toy spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy hit:0:10::Bullet lootbatch:ToyPawns/Pawn_Loot:3:9:2".into(),
            0x0362_69e7_17a1_509b,
        ),
        (
            "refusals",
            "seed:x rollpool:0 spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy rollpool:0 rollpool:0:NoSuchPool rollpool:0:Pool_Coins:x lootbatch:a lootbatch:a:1:1:1 spawn:ToyPawns/Pawn_Loot:4:6:NoBalance".into(),
            0xa6fd_5e11_3a60_73d1,
        ),
        (
            "seeds",
            "spawn:ToyPawns/Pawn_Toy:4 seed:4294967295 seed:4294967296 seed:-1".into(),
            0x2eb0_1324_f841_cbd0,
        ),
        (
            "two",
            "spawn:ToyPawns/Pawn_Loot:4:6:Balance_Two spawn:ToyPawns/Pawn_Loot:4:6:Balance_Loop".into(),
            0x20c8_3016_3807_b951,
        ),
    ]
}

/// FNV-1a 64.
fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Removes `,"<key>":<number>`.
fn drop_number_field(text: &str, key: &str) -> String {
    let pattern = format!(",\"{key}\":");
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(&pattern) {
        out.push_str(&rest[..at]);
        let after = &rest[at + pattern.len()..];
        let end = after
            .find(|c: char| !(c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e')))
            .unwrap_or(after.len());
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// W6-COMBAT's normalization (`ow-cli` `cmd/combat/tests.rs`): the two timing fields and the `SetHealth <value>`
/// event lines (the C++ pool half's log, which the Rust `SetHealth` does not write) removed.
fn normalize(text: &str) -> String {
    let text = drop_number_field(text, "milliseconds");
    let text = drop_number_field(&text, "elapsed_ms");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find("\"SetHealth ") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let close = after.find('"').map_or(after.len(), |i| i + 1);
        let after = &after[close..];
        rest = after.strip_prefix(',').unwrap_or(after);
    }
    out.push_str(rest);
    out
}

fn report(steps: &str, mode: ParityMode) -> (String, bool) {
    let (w, _dir) = world(mode);
    let steps: Vec<String> = steps.split(' ').map(str::to_string).collect();
    combat_run(w, &steps).unwrap()
}

#[test]
fn the_sg_step_lists_equal_the_cxx_binary_in_reference_mode() {
    for (name, steps, cxx) in cases() {
        let (text, _) = report(&steps, ParityMode::Reference);
        assert_eq!(
            fnv1a64(format!("{}\n", normalize(&text)).as_bytes()),
            cxx,
            "{name}: {text}"
        );
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Off mode: the replacement of the stand-in (architecture 6.1, "21 stand-in inventories")
// ---------------------------------------------------------------------------------------------------------------

fn json(text: &str) -> String {
    text.to_string()
}

#[test]
fn off_mode_makes_no_stand_in_inventory_for_non_willow_inventory_classes() {
    // The step list of tests/combat_loot_standin_test.py: Reference answers with 21 stand-ins; Off requires real
    // Engine.WillowInventory subclasses (which this C++-pinned toy fixture does not declare), so it makes no stand-in
    // inventory and errors cleanly before spawning any actor.
    let (mut run, _dir) = fresh(ParityMode::Off);
    run.apply("seed:3");
    run.apply("spawn:ToyPawns/Pawn_Loot:4:6:Balance_Low");
    run.apply("rollpool:0:Pool_Coins:4:7");
    let errors = run.errors().join("\n");
    assert!(errors.contains("rollpool:0:Pool_Coins:4:7: "), "{errors}");
    assert!(errors.contains("Engine.WillowInventory"), "{errors}");
    let text = run.report(0.0);
    assert!(!text.contains("loot.roll.Pool_Coins"), "{text}");
    // Reference makes the stand-ins.
    let (text, failed) = run_steps(
        ParityMode::Reference,
        &["seed:3", "spawn:ToyPawns/Pawn_Loot:4:6:Balance_Low", "rollpool:0:Pool_Coins:4:7"],
    );
    assert!(!failed, "{text}");
    assert!(text.contains("\"loot.roll.Pool_Coins.stage4.items\":21"), "{text}");
    assert!(json(&text).contains("{\"class\":\"WillowUsableItem\",\"drop_on_death\":true}"), "{text}");
}

#[test]
fn off_mode_stops_before_loot_at_unread_willow_hold_virtual() {
    let steps = ["seed:3", "player:8", "spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy", "hit:0:10::Bullet"];
    let (text, failed) = run_steps(ParityMode::Off, &steps);
    assert!(failed && text.contains("AIComponent has no DemigodHolds array"), "{text}");
    // Off stops before the loot script, at the Willow component's demigod list (the toy AIComponent declares no DemigodHolds (the combat fixture is pinned against the C++ digests); since decision 2026-11-19-43 Off reads the Willow component's demigod list, so it stops there).
    assert!(!text.contains("WillowGame.WillowPawn.DropLootOnDeath"), "{text}");
    assert!(!text.contains("\"loot\":"), "{text}");
    assert!(!text.contains("DropLootOnDeath: item stage"), "{text}");
    let (text, failed) = run_steps(ParityMode::Reference, &steps);
    assert!(!failed, "{text}");
    assert!(text.contains("\"loot\":{\"item_stage\":7,"), "{text}");
    assert!(text.contains("DropLootOnDeath: item stage 7, 6 pools rolled (1 carried-gear pools skipped)"), "{text}");
}

#[test]
fn off_mode_loot_batch_is_not_yet_before_any_kill() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    run.apply("player:8");
    run.apply("lootbatch:ToyPawns/Pawn_Loot:4:6:3");
    assert!(run.enemy(0).is_none(), "no pawn was spawned");
    let errors = run.errors().join("\n");
    assert!(errors.contains("lootbatch in Off mode") && errors.contains("not ported to Rust yet"), "{errors}");
}

#[test]
fn a_variance_formula_is_the_cxx_note_in_reference_and_evaluated_in_off() {
    let (mut run, _dir) = fresh(ParityMode::Reference);
    run.apply("spawn:ToyPawns/Pawn_Loot:4:6:Balance_Low");
    let pawn = run.enemy(0).unwrap().pawn;
    let vm = &mut run.world().vm;
    let pool = crate::run::tests::def(vm, "Pool_Coins");
    let f = vm.find_function(FROM_POOL).unwrap();
    let args = vec![
        Value::Object(Some(pool)),
        Value::Int(4),
        Value::Int(0),
        Value::Object(Some(pawn)),
        Value::array(Vec::new()),
        Value::Object(Some(pool)),
    ];
    let r = vm.call(f, None, args);
    assert_eq!(r.unwrap().ret, Value::Bool(true));
    assert!(
        vm.log.iter().any(|l| l
            == "UNIMPLEMENTED SpawnBalancedInventoryFromPool: a game stage variance formula (not implemented)")
    );
}

// ---------------------------------------------------------------------------------------------------------------
// The spawn's loot setup and SetupPawnItemPoolList (both modes)
// ---------------------------------------------------------------------------------------------------------------

fn setup_of(text: &str) -> String {
    let at = text.find("\"loot_setup\":").expect("a loot setup");
    let rest = &text[at..];
    rest[..rest.find('}').unwrap() + 1].to_string()
}

#[test]
fn the_item_stage_is_the_game_stage_plus_the_truncated_offset_or_the_experience_level() {
    for mode in [ParityMode::Reference, ParityMode::Off] {
        // BaseItemGameStage 1: the game stage 6 plus trunc(1.9) = 7.
        let (text, _) = run_steps(mode, &["spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy"]);
        assert!(setup_of(&text).contains("\"item_stage\":7"), "{text}");
        // BaseItemGameStage 0: the experience level 4, offset 0.
        let (text, _) = run_steps(mode, &["spawn:ToyPawns/Pawn_Loot:4:6:Balance_Low"]);
        assert!(setup_of(&text).contains("\"item_stage\":4"), "{text}");
        // The stage 59 + 1 = 60 is kept (the cap applies to an item's level only).
        let (text, _) = run_steps(mode, &["spawn:ToyPawns/Pawn_Loot:4:59:Balance_Toy"]);
        assert!(setup_of(&text).contains("\"item_stage\":60"), "{text}");
    }
}

#[test]
fn the_pool_list_is_the_included_lists_depth_first_then_the_own_pools() {
    for mode in [ParityMode::Reference, ParityMode::Off] {
        // The custom included list List_B (which includes List_C first) replaces the default List_A; the custom own
        // list is empty, so the default own list stays. Pool_Ready is listed (the death roll skips it).
        let (text, _) = run_steps(mode, &["spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy"]);
        assert!(
            setup_of(&text).contains(
                "\"pools\":[\"Pool_Half\",\"Pool_Coins\",\"Pool_Ready\",\"Pool_Gated\",\"Pool_Nested\",\"Pool_Rand\",\"Pool_Fallback\"]"
            ),
            "{text}"
        );
    }
}

#[test]
fn the_setup_logs_the_cxx_event_line() {
    // The line goes to the event list, which the next hit clears before it starts (as the C++ does).
    let (mut run, _dir) = fresh(ParityMode::Reference);
    run.apply("spawn:ToyPawns/Pawn_Loot:4:6:Balance_None");
    run.apply("spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy");
    let events = with_state(&run.world().vm, |s| s.events.clone()).unwrap();
    assert!(events.contains(&"SetupPawnItemPoolList Balance_None: 0 pools, item game stage 6 (no list)".to_string()), "{events:?}");
    assert!(events.contains(&"SetupPawnItemPoolList Balance_Toy: 7 pools, item game stage 7".to_string()), "{events:?}");
}

#[test]
fn a_balance_with_no_playthrough_entry_gets_no_list_and_answers_false() {
    for mode in [ParityMode::Reference, ParityMode::Off] {
        let (text, failed) = run_steps(mode, &["spawn:ToyPawns/Pawn_Loot:4:6:Balance_None"]);
        assert_eq!(failed, mode == ParityMode::Off, "{text}");
        // Off: the toy AIComponent declares no DemigodHolds (the combat fixture is pinned against the C++ digests); since decision 2026-11-19-43 Off reads the Willow component's demigod list, so it stops there.
        if failed { assert!(text.contains("AIComponent has no DemigodHolds array"), "{text}"); }
        assert!(setup_of(&text).contains("\"pools\":[]"), "{text}");
    }
}

/// A run over the fixture in `mode` whose world is on playthrough `pt`, with a loot pawn of `balance` spawned.
fn on_playthrough(mode: ParityMode, pt: Playthrough, balance: &str) -> (crate::run::Run, crate::run::tests::Dir) {
    let (mut run, dir) = fresh(mode);
    {
        let vm = &mut run.world().vm;
        let state = vm.service::<BalanceState>().unwrap();
        state.borrow_mut().snapshot.playthrough = pt;
    }
    run.apply(&format!("spawn:ToyPawns/Pawn_Loot:4:6:{balance}"));
    (run, dir)
}

fn pool_list(run: &mut crate::run::Run) -> Vec<String> {
    let pawn = run.enemy(0).expect("spawned").pawn;
    let vm = &mut run.world().vm;
    let list = get(vm, pawn, "ItemPoolList").unwrap().unwrap();
    items(&list)
        .iter()
        .map(|e| path_of(vm, field(vm, e, "ItemPool").as_ref().and_then(object_of)))
        .collect()
}

#[test]
fn off_mode_reads_the_world_playthrough_at_most_the_last_entry_and_reference_reads_the_first() {
    let first = ["Pool_Half", "Pool_Coins", "Pool_Ready", "Pool_Gated", "Pool_Coins"];
    let second = ["Pool_Never", "Pool_Coins"];
    let (mut run, _d) = on_playthrough(ParityMode::Off, Playthrough::NORMAL, "Balance_Two");
    assert_eq!(pool_list(&mut run), first);
    let (mut run, _d) = on_playthrough(ParityMode::Off, Playthrough::TVHM, "Balance_Two");
    assert_eq!(pool_list(&mut run), second);
    // Past the last entry: the last one.
    let (mut run, _d) = on_playthrough(ParityMode::Off, Playthrough::UVHM, "Balance_Two");
    assert_eq!(pool_list(&mut run), second);
    // A one-entry balance on the second playthrough: its only entry.
    let (mut run, _d) = on_playthrough(ParityMode::Off, Playthrough::TVHM, "Balance_Low");
    assert_eq!(pool_list(&mut run).len(), 7);
    // Reference: the C++ models the first playthrough only.
    let (mut run, _d) = on_playthrough(ParityMode::Reference, Playthrough::TVHM, "Balance_Two");
    assert_eq!(pool_list(&mut run), first);
}

#[test]
fn a_list_that_includes_itself_is_refused_in_off_mode_and_stops_at_the_cxx_depth_in_reference() {
    let (text, _) = run_steps(ParityMode::Off, &["spawn:ToyPawns/Pawn_Loot:4:6:Balance_Loop"]);
    assert!(text.contains("combat loot: the item pool list List_Loop includes itself"), "{text}");
    let (text, _) = run_steps(ParityMode::Reference, &["spawn:ToyPawns/Pawn_Loot:4:6:Balance_Loop"]);
    assert!(text.contains("combat loot: item pool lists nest too deep"), "{text}");
}

#[test]
fn off_mode_without_the_balance_state_is_not_yet_for_the_playthrough() {
    let mut vm = Vm::new(
        ow_object::heap::ObjectSpace::new(),
        ow_defs::DefStore::new_empty(),
        std::rc::Rc::new(ow_attr::AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    match play_through_index(&mut vm, 2).unwrap_err() {
        VmError::NotYet(n) => assert!(matches!(n.missing, Missing::LayerAbsent(_)), "{n}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(play_through_index(&mut vm, 0).unwrap(), None);
    let mut vm = Vm::new(
        ow_object::heap::ObjectSpace::new(),
        ow_defs::DefStore::new_empty(),
        std::rc::Rc::new(ow_attr::AttributeSystem::new_empty()),
        ParityMode::Reference,
    );
    assert_eq!(play_through_index(&mut vm, 3).unwrap(), Some(0));
}

// ---------------------------------------------------------------------------------------------------------------
// The pool roll (Reference: combat_loot.cpp's reading of NATIVE_LOOT.md)
// ---------------------------------------------------------------------------------------------------------------

/// The rows of a Reference run.
fn rows(steps: &[&str]) -> String {
    let (text, failed) = run_steps(ParityMode::Reference, steps);
    assert!(!failed, "{text}");
    text
}

#[test]
fn the_stage_gate_closes_below_the_minimum_and_draws_nothing() {
    let text = rows(&[
        "seed:3",
        "spawn:ToyPawns/Pawn_Loot:4:6:Balance_Low",
        "rollpool:0:Pool_Gated:4:5",
        "rollpool:0:Pool_Gated:5:5",
    ]);
    assert!(text.contains("\"loot.roll.Pool_Gated.stage4.true\":0,\"loot.roll.Pool_Gated.stage5.items\":5"), "{text}");
    assert!(text.contains("\"loot.roll.Pool_Gated.stage4.items\":0"), "{text}");
    assert!(text.contains("\"loot.roll.Pool_Gated.stage5.true\":5"), "{text}");
}

#[test]
fn a_pool_whose_balances_give_no_candidate_fails_each_pick() {
    // Pool_Inner's only balance (Bal_Gem) has the grade window 5 to 100: at stage 3 the gate passes (a balance entry)
    // but no candidate exists, so every pick fails and the call answers false.
    let text = rows(&["spawn:ToyPawns/Pawn_Loot:4:6:Balance_Low", "rollpool:0:Pool_Inner:3:2", "rollpool:0:Pool_Inner:5:2"]);
    assert!(text.contains("\"loot.roll.Pool_Inner.stage3.true\":0"), "{text}");
    assert!(text.contains("\"loot.roll.Pool_Inner.stage3.items\":0"), "{text}");
    assert!(text.contains("\"loot.roll.Pool_Inner.stage5.true\":2"), "{text}");
    // An empty pool fails its gate (no reachable entry).
    let text = rows(&["spawn:ToyPawns/Pawn_Loot:4:6:Balance_Low", "rollpool:0:Pool_Empty:5:1"]);
    assert!(text.contains("\"loot.roll.Pool_Empty.stage5.true\":0"), "{text}");
}

#[test]
fn an_empty_nested_pool_takes_no_share_and_the_outer_flag_ands_into_the_item() {
    // Pool_Nested: the empty pool (weight 1000) is absent, so the inner pool always rolls its gem, whose own flag is
    // true but the outer entry's is false.
    let text = rows(&["seed:11", "spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy", "rollpool:0:Pool_Nested:7:20"]);
    assert!(text.contains("\"loot.roll.Pool_Nested.stage7.true\":20"), "{text}");
    assert!(text.contains("\"loot.roll.Pool_Nested.stage7.items\":20"), "{text}");
    assert!(text.contains("\"inventories\":[{\"class\":\"WillowWeapon\",\"drop_on_death\":false}]"), "{text}");
    // An entry naming an empty pool and a balance uses the balance.
    let text = rows(&["spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy", "rollpool:0:Pool_Fallback:7:3"]);
    assert!(text.contains("\"loot.roll.Pool_Fallback.stage7.items\":3"), "{text}");
    assert!(text.contains("{\"class\":\"WillowUsableItem\",\"drop_on_death\":true}"), "{text}");
}

#[test]
fn a_random_integer_quantity_reaches_both_ends() {
    let mut seen = DetSet::new();
    let (mut run, _dir) = fresh(ParityMode::Reference);
    run.apply("spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy");
    let pawn = run.enemy(0).unwrap().pawn;
    for _ in 0..40 {
        let vm = &mut run.world().vm;
        let pool = crate::run::tests::def(vm, "Pool_Rand");
        let mut made = Vec::new();
        assert!(spawn_from_pool(vm, pool, 7, 0, Some(pawn), true, &mut made, 0).unwrap());
        seen.insert(made.len());
    }
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), vec![2, 3, 4]);
}

type DetSet<T> = ow_core::DetSet<T>;

#[test]
fn weights_one_to_three_pick_about_a_quarter_coins_and_the_entry_flag_decides_the_drop() {
    let text = rows(&[
        "seed:3",
        "player:8",
        "spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy",
        "rollpool:0:Pool_Coins:7:60",
    ]);
    assert!(text.contains("\"loot.roll.Pool_Coins.stage7.items\":180"), "{text}");
    let (mut run, _dir) = fresh(ParityMode::Reference);
    run.apply("seed:3");
    run.apply("spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy");
    let pawn = run.enemy(0).unwrap().pawn;
    let vm = &mut run.world().vm;
    let pool = crate::run::tests::def(vm, "Pool_Coins");
    let mut made = Vec::new();
    for _ in 0..60 {
        assert!(spawn_from_pool(vm, pool, 7, 0, Some(pawn), true, &mut made, 0).unwrap());
    }
    let coins = made.iter().filter(|i| i.balance == "Bal_Coin").count();
    assert_eq!(made.len(), 180);
    assert!((22..=68).contains(&coins), "{coins}");
    for item in &made {
        // Bal_Coin's entry flag is true, Bal_Gem's false; the classes come from the balances' definitions.
        let (class, flag) = if item.balance == "Bal_Coin" { ("WillowUsableItem", true) } else { ("WillowWeapon", false) };
        assert_eq!((item.class_name.as_str(), item.drop_on_death, item.level), (class, flag, 7));
        assert_eq!(item.manufacturer, "Mfr_Toy");
    }
    // The caller's flag false makes every item undroppable.
    let mut made = Vec::new();
    spawn_from_pool(vm, pool, 7, 0, Some(pawn), false, &mut made, 0).unwrap();
    assert!(made.iter().all(|i| !i.drop_on_death));
}

#[test]
fn a_grade_window_that_excludes_the_stage_gives_no_candidate_and_the_level_is_capped() {
    let (mut run, _dir) = fresh(ParityMode::Reference);
    run.apply("spawn:ToyPawns/Pawn_Loot:4:6:Balance_Low");
    let pawn = run.enemy(0).unwrap().pawn;
    let vm = &mut run.world().vm;
    let pool = crate::run::tests::def(vm, "Pool_Coins");
    let mut made = Vec::new();
    for _ in 0..10 {
        spawn_from_pool(vm, pool, 4, 0, Some(pawn), true, &mut made, 0).unwrap();
    }
    assert!(made.iter().all(|i| i.balance == "Bal_Coin" && i.level == 4), "{made:?}");
    let mut made = Vec::new();
    spawn_from_pool(vm, pool, 60, 0, Some(pawn), true, &mut made, 0).unwrap();
    assert!(made.iter().all(|i| i.level == 50), "{made:?}");
}

#[test]
fn the_same_seed_repeats_the_record_another_does_not_and_the_default_is_the_cxx_seed() {
    let a = normalize(&report(&kills(5, 6, "Balance_Toy", 4, 6), ParityMode::Reference).0);
    let b = normalize(&report(&kills(5, 6, "Balance_Toy", 4, 6), ParityMode::Reference).0);
    let c = normalize(&report(&kills(6, 6, "Balance_Toy", 4, 6), ParityMode::Reference).0);
    assert_eq!(a, b);
    assert_ne!(a, c);
    // Without a seed step the generator starts at DEFAULT_SEED.
    let steps = "player:8 spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy hit:0:10::Bullet";
    let default = normalize(&report(steps, ParityMode::Reference).0);
    let explicit = normalize(&report(&format!("seed:{DEFAULT_SEED} {steps}"), ParityMode::Reference).0);
    assert_eq!(default.replace(&format!("{{\"step\":\"seed:{DEFAULT_SEED}\",\"result\":{{}}}},"), ""), default);
    assert_eq!(
        explicit.replace(&format!("{{\"step\":\"seed:{DEFAULT_SEED}\",\"result\":{{}}}},"), ""),
        default
    );
}

#[test]
fn the_seed_step_restarts_the_loot_stream_of_each_mode() {
    for (mode, stream, other) in [
        (ParityMode::Reference, REFERENCE_STREAM, OFF_STREAM),
        (ParityMode::Off, OFF_STREAM, REFERENCE_STREAM),
    ] {
        let (mut run, _dir) = fresh(mode);
        let untouched = run.world().vm.rng.crt(other).clone();
        run.apply("seed:9");
        let vm = &mut run.world().vm;
        assert_eq!(vm.rng.crt(stream).state, 9);
        assert_eq!(*vm.rng.crt(other), untouched);
    }
    // Reference starts from the C++ default seed.
    let (mut run, _dir) = fresh(ParityMode::Reference);
    assert_eq!(run.world().vm.rng.crt(REFERENCE_STREAM).state, DEFAULT_SEED);
}

// ---------------------------------------------------------------------------------------------------------------
// The death roll (Reference)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_death_roll_skips_ready_pools_draws_first_and_tries_a_pool_at_most_its_chance() {
    let (text, failed) = report(&kills(3, 30, "Balance_Toy", 4, 6), ParityMode::Reference);
    assert!(!failed, "{text}");
    let drops = text.matches("\"loot\":{\"item_stage\":7,").count();
    assert_eq!(drops, 30);
    // Chance 0.5: tried exactly when the draw is at most 0.5; chance 1: always tried, 3 picks.
    let (mut run, _dir) = fresh(ParityMode::Reference);
    run.apply("seed:3");
    run.apply("player:8");
    for i in 0..30 {
        run.apply("spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy");
        run.apply(&format!("hit:{i}:10::Bullet"));
    }
    let _ = run.report(0.0);
    // The records are reported and kept.
    let all = drops_from(&run.world().vm, 0).unwrap();
    assert_eq!(all.len(), 30);
    let mut half = 0;
    for d in &all {
        let names: Vec<&str> = d.pools.iter().map(|p| leaf(&p.pool)).collect();
        assert_eq!(names, ["Pool_Half", "Pool_Coins", "Pool_Gated", "Pool_Nested", "Pool_Rand", "Pool_Fallback"]);
        let h = &d.pools[0];
        assert_eq!(h.tried, h.roll <= 0.5);
        half += usize::from(h.tried);
        let c = &d.pools[1];
        assert!(c.tried && c.returned && c.items.len() == 3, "{c:?}");
        for item in &c.items {
            assert_eq!(item.dropped, item.drop_on_death);
        }
    }
    assert!((8..=22).contains(&half), "{half}");
}

#[test]
fn an_item_is_dropped_when_its_flag_is_set_unless_a_weapon_falls_below_kill_z() {
    assert!(is_dropped(true, false, true));
    assert!(is_dropped(true, true, false));
    assert!(!is_dropped(true, true, true));
    assert!(!is_dropped(false, false, false));
    assert!(below_kill_z(Some(-5.0), Some(0.0)));
    assert!(!below_kill_z(Some(5.0), Some(0.0)));
    assert!(!below_kill_z(None, Some(0.0)));
    assert!(!below_kill_z(Some(-5.0), None));
}

#[test]
fn a_pawn_without_the_item_stage_drops_nothing() {
    let (mut run, _dir) = fresh(ParityMode::Reference);
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    let pawn = run.enemy(0).unwrap().pawn;
    let vm = &mut run.world().vm;
    drop_loot(vm, pawn).unwrap();
    assert_eq!(drop_count(vm).unwrap(), 0);
}

// ---------------------------------------------------------------------------------------------------------------
// Reports and the batch sums
// ---------------------------------------------------------------------------------------------------------------

fn item(balance: &str, level: i32, dropped: bool) -> LootItem {
    LootItem {
        pool: "P".into(),
        balance: balance.into(),
        manufacturer: "M".into(),
        class_name: "C".into(),
        class: None,
        level,
        drop_on_death: dropped,
        dropped,
    }
}

fn pool(name: &str, chance: f64, tried: bool, returned: bool, items: Vec<LootItem>) -> LootPool {
    LootPool {
        pool: format!("G.{name}"),
        chance,
        roll: 0.25,
        tried,
        returned,
        items,
        ..LootPool::default()
    }
}

/// A real object to stand for a pawn in a record (the run is kept alive with it).
fn some_object() -> (ObjRef, crate::run::Run, crate::run::tests::Dir) {
    let (mut run, dir) = fresh(ParityMode::Off);
    let o = crate::run::tests::make(&mut run.world().vm, "WillowGame.ItemPool");
    (o, run, dir)
}

#[test]
fn the_loot_json_and_rows_are_the_cxx_shapes() {
    let (pawn, _run, _dir) = some_object();
    let mut failed = pool("Pool_B", 0.5, false, false, Vec::new());
    failed.error = "bad \"x\"".into();
    let drop = LootDrop {
        pawn,
        stage: 7,
        awesome: 0,
        below_kill_z: false,
        pools: vec![pool("Pool_A", 1.0, true, true, vec![item("Bal_X", 7, true), item("Bal_Y", 7, false)]), failed],
    };
    assert_eq!(
        loot_json(&drop),
        "{\"item_stage\":7,\"awesome\":0,\"below_kill_z\":false,\"pools\":[{\"pool\":\"G.Pool_A\",\"chance\":1,\"roll\":0.25,\
         \"tried\":true,\"returned\":true,\"items\":[{\"balance\":\"Bal_X\",\"manufacturer\":\"M\",\"class\":\"C\",\"level\":7,\
         \"drop_on_death\":true,\"dropped\":true},{\"balance\":\"Bal_Y\",\"manufacturer\":\"M\",\"class\":\"C\",\"level\":7,\
         \"drop_on_death\":false,\"dropped\":false}]},{\"pool\":\"G.Pool_B\",\"chance\":0.5,\"roll\":0.25,\"tried\":false,\
         \"returned\":false,\"error\":\"bad \\\"x\\\"\",\"items\":[]}]}"
    );
    let rows: Vec<(String, f64)> = loot_rows(&drop, "Loot.L4.1");
    assert_eq!(
        rows,
        vec![
            ("loot.Loot.L4.1.Pool_A.returned".to_string(), 1.0),
            ("loot.Loot.L4.1.Pool_A.items".to_string(), 2.0),
            ("loot.Loot.L4.1.item_stage".to_string(), 7.0),
            ("loot.Loot.L4.1.pools_tried".to_string(), 1.0),
            ("loot.Loot.L4.1.items_dropped".to_string(), 1.0),
        ]
    );
}

#[test]
fn a_batch_sums_the_rolls_per_pool_with_the_cxx_keys() {
    let (pawn, _run, _dir) = some_object();
    let mut batch = Batch::new();
    let mut errored = pool("Pool_Ammo", 0.0, false, false, Vec::new());
    errored.error = "x".into();
    batch.add(&LootDrop {
        pawn,
        stage: 6,
        awesome: 0,
        below_kill_z: false,
        pools: vec![
            pool("Pool_Money_1or2", 0.25, true, true, vec![item("M", 6, true), item("M", 6, true)]),
            errored.clone(),
        ],
    })
    .unwrap();
    batch.add(&LootDrop {
        pawn,
        stage: 7,
        awesome: 0,
        below_kill_z: false,
        pools: vec![
            pool("Pool_Money_1or2", 0.5, true, false, vec![item("M", 6, false)]),
            errored,
        ],
    })
    .unwrap();
    assert_eq!(batch.kills(), 2);
    let got: Vec<(String, f64)> = batch.rows("t");
    let expect: Vec<(&str, f64)> = vec![
        ("loot.batch.t.n", 2.0),
        ("loot.batch.t.stage.6", 1.0),
        ("loot.batch.t.stage.7", 1.0),
        ("loot.batch.t.stage_min", 6.0),
        ("loot.batch.t.stage_max", 7.0),
        ("loot.batch.t.level_mismatch", 1.0),
        ("loot.batch.t.Pool_Ammo.chance", 0.0),
        ("loot.batch.t.Pool_Ammo.chance_max", 0.0),
        ("loot.batch.t.Pool_Ammo.tried", 0.0),
        ("loot.batch.t.Pool_Ammo.true", 0.0),
        ("loot.batch.t.Pool_Ammo.items", 0.0),
        ("loot.batch.t.Pool_Ammo.dropped", 0.0),
        ("loot.batch.t.Pool_Ammo.errors", 2.0),
        ("loot.batch.t.Pool_Money_1or2.chance", 0.25),
        ("loot.batch.t.Pool_Money_1or2.chance_max", 0.5),
        ("loot.batch.t.Pool_Money_1or2.tried", 2.0),
        ("loot.batch.t.Pool_Money_1or2.true", 1.0),
        ("loot.batch.t.Pool_Money_1or2.items", 3.0),
        ("loot.batch.t.Pool_Money_1or2.dropped", 2.0),
        ("loot.batch.t.Pool_Money_1or2.qty.1", 1.0),
        ("loot.batch.t.Pool_Money_1or2.qty.2", 1.0),
    ];
    let expect: Vec<(String, f64)> = expect.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    assert_eq!(got, expect);
}

// ---------------------------------------------------------------------------------------------------------------
// The loot-spawn behavior handlers
// ---------------------------------------------------------------------------------------------------------------

// The invented provider packages of the `ow-behavior` tests (that crate's file; it uses only `ow_package::testkit`).
#[allow(dead_code)]
#[path = "../../../ow-behavior/src/kernel/fixtures/packages.rs"]
mod packages;

static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// A VM in `mode` over the `ow-behavior` fixture's install, its `WillowGame` replaced by one that declares
/// `Behavior_SpawnLoot`, and the provider `ToyLoot`: event `Ping` runs that behavior, then `After`. Loot is enabled.
fn spawn_loot_provider(mode: ParityMode) -> (Vm, ow_behavior::kernel::Provider, crate::run::tests::Dir) {
    use packages::{Seq, Spec, beh, ev, install, provider_package};
    let main = Seq {
        name: "Main",
        enabled_on_spawn: Some(true),
        events: vec![ev("Ping", (0, 1))],
        behaviors: vec![
            beh("Loot", "Behavior_SpawnLoot", (1, 1)),
            beh("After", "Behavior_SpawnLoot", (0, 0)),
        ],
        links: vec![(0, -1, 0.0), (1, -1, 0.0)],
        ..Seq::default()
    };
    let mut files = install(&[("ToyLoot", provider_package(&Spec::new("ToyLoot", vec![main], vec![])))]);
    let mut d = ow_package::testkit::reflect::Declarations::new(&["Object", "Struct", "Bool"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let context = d.struct_("ToyContext", None);
    d.prop("Bool", context, "bSupportsDefaultOutputLink", 0);
    let class = d.cls("Behavior_SpawnLoot", object);
    d.prop("Struct", class, "Context", context);
    for f in &mut files {
        if f.0 == "WillowGame.upk" {
            f.1 = d.build();
        }
    }
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-loot-behavior-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs =
        ow_defs::DefStore::from_synthetic(&dir, &refs, ow_defs::identity::IdentityPolicy::FirstInScanOrder, mode)
            .unwrap();
    let mut vm = Vm::new(
        ow_object::heap::ObjectSpace::new(),
        defs,
        std::rc::Rc::new(ow_attr::AttributeSystem::new_empty()),
        mode,
    );
    ow_vm::natives_core::register(&mut vm).unwrap();
    enable(&mut vm).unwrap();
    let definition = crate::run::tests::def(&mut vm, "ToyLoot");
    let p = ow_behavior::kernel::Provider::new(&mut vm, definition).unwrap();
    (vm, p, crate::run::tests::Dir(dir))
}

#[test]
fn a_loot_spawn_behavior_is_unsupported_on_its_branch_and_the_event_goes_on_in_both_modes() {
    for mode in [ParityMode::Reference, ParityMode::Off] {
        let (mut vm, mut p, _dir) = spawn_loot_provider(mode);
        // Nothing is registered for the loot-spawn classes: the registry's default answers.
        for class in SPAWN_BEHAVIORS {
            assert_eq!(
                ow_behavior::registry::lookup(&vm, class).unwrap_err().missing,
                Missing::NotPorted,
                "{class}"
            );
        }
        // The event returns: the branch stops at the unsupported behavior (recorded with its NotYet), not the event.
        p.fire_event(&mut vm, "Ping", &ow_core::DetMap::new(), -1, &[]).unwrap();
        assert_eq!(
            p.errors,
            vec!["unsupported behavior class WillowGame.Behavior_SpawnLoot (Loot)".to_string()],
            "{mode:?}"
        );
        assert_eq!(p.not_yet.len(), 1);
        assert_eq!(p.not_yet[0].missing, Missing::NotPorted);
        assert!(p.trace.contains(&"Ping -> Loot".to_string()), "{:?}", p.trace);
        assert!(!p.trace.contains(&"Ping -> After".to_string()), "{:?}", p.trace);
        // And a second event still runs.
        p.fire_event(&mut vm, "Ping", &ow_core::DetMap::new(), -1, &[]).unwrap();
        assert_eq!(p.errors.len(), 2);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// One owner for the pool native's key, and no half-done enable (review r1 of PR #340)
// ---------------------------------------------------------------------------------------------------------------

/// The key the fixture's package set declares for `path`.
fn key_of(vm: &mut Vm, path: &str) -> String {
    declared_native(vm, path).expect("declared native").1
}

#[test]
fn the_pool_native_is_the_loot_one_whichever_pack_registers_first() {
    for mode in [ParityMode::Reference, ParityMode::Off] {
        // ow-inventory's natives first, then loot. The fixture's key differs from the installed one (`object` where
        // the installed `SpawnedInventory` is an `array`), so this order test cannot put both packs on one key; it
        // shows that ow-inventory leaves the fixture's key unbound and loot then binds it.
        let (mut w, _dir) = world(mode);
        ow_inventory::spawn::register(&mut w.vm).unwrap();
        let key = key_of(&mut w.vm, FROM_POOL);
        assert_ne!(key, ow_inventory::spawn::FROM_POOL);
        assert!(!w.vm.has_native(&key), "ow-inventory binds nothing on the fixture's key");
        enable(&mut w.vm).unwrap();
        let key = key_of(&mut w.vm, FROM_POOL);
        assert!(w.vm.has_native(&key));
        assert!(!w.vm.has_native(ow_inventory::spawn::FROM_POOL));
        // Loot first, then ow-inventory's natives.
        let (mut w, _dir) = world(mode);
        enable(&mut w.vm).unwrap();
        ow_inventory::spawn::register(&mut w.vm).unwrap();
        let key = key_of(&mut w.vm, FROM_POOL);
        assert!(w.vm.has_native(&key));
        assert!(w.vm.has_native(ow_inventory::spawn::FROM_BALANCE));
    }
}

#[test]
fn enable_refuses_a_loot_key_another_pack_bound_before_binding_anything() {
    for path in [FROM_POOL, SETUP] {
        let (mut w, _dir) = world(ParityMode::Reference);
        let key = key_of(&mut w.vm, path);
        let other: ow_vm::api::NativeFn = std::rc::Rc::new(|_c: &mut NativeCall<'_>| Ok(Value::None));
        w.vm.register_native(&key, other).unwrap();
        let before = w.vm.rng.crt(REFERENCE_STREAM).clone();
        for _ in 0..2 {
            // A second call is refused too: no half-done state answers Ok.
            match enable(&mut w.vm).unwrap_err() {
                VmError::Registration { key: k, .. } => assert_eq!(k, key),
                other => panic!("{other:?}"),
            }
        }
        assert!(w.vm.service::<LootState>().is_none());
        assert_eq!(*w.vm.rng.crt(REFERENCE_STREAM), before, "no reseed");
        // The other key was not bound either (every key is checked before any is bound).
        let other_path = if path == FROM_POOL { SETUP } else { FROM_POOL };
        let other_key = key_of(&mut w.vm, other_path);
        assert!(!w.vm.has_native(&other_key), "{path}");
    }
    // After a success, a second call does nothing.
    let (mut w, _dir) = world(ParityMode::Reference);
    enable(&mut w.vm).unwrap();
    enable(&mut w.vm).unwrap();
}

// ---------------------------------------------------------------------------------------------------------------
// What the Reference death roll catches (review r1 of PR #340)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_not_yet_in_a_pool_chance_stops_the_reference_death_roll() {
    let (mut run, _dir) = fresh(ParityMode::Reference);
    run.apply("player:8");
    run.apply("spawn:ToyPawns/Pawn_Loot:4:6:Balance_Unread");
    run.apply("hit:0:10::Bullet");
    let errors = run.errors().join("\n");
    assert!(errors.starts_with("hit:0:10::Bullet: "), "{errors}");
    assert!(errors.contains("ToyUnreadValueResolver"), "{errors}");
    assert_eq!(drop_count(&run.world().vm).unwrap(), 0, "no roll recorded");
}

#[test]
fn a_data_error_in_a_pool_quantity_is_not_evaluated_and_the_reference_roll_goes_on() {
    // Pool_Bare's quantity definition lacks ValueFormula and the other fields the Rust evaluator reads: an attribute
    // system data error (the C++ reads the fields as absent). Reference reports the pool, as the C++ reports what it
    // catches, and rolls the next pool.
    let (mut run, _dir) = fresh(ParityMode::Reference);
    run.apply("player:8");
    run.apply("spawn:ToyPawns/Pawn_Loot:4:6:Balance_Bare");
    run.apply("hit:0:10::Bullet");
    assert!(!run.failed(), "{:?}", run.errors());
    let drops = drops(&run.world().vm).unwrap();
    assert_eq!(drops.len(), 1);
    let pools = &drops[0].pools;
    assert_eq!(pools.len(), 2);
    assert_eq!(leaf(&pools[0].pool), "Pool_Bare");
    assert!(pools[0].error.contains("ValueFormula"), "{:?}", pools[0]);
    assert!(!pools[0].tried && pools[0].items.is_empty());
    assert_eq!(leaf(&pools[1].pool), "Pool_Coins");
    assert!(pools[1].error.is_empty() && pools[1].tried && pools[1].items.len() == 3, "{:?}", pools[1]);
    let events = with_state(&run.world().vm, |s| s.events.clone()).unwrap();
    assert!(events.iter().any(|e| e.starts_with("loot Pool_Bare: not evaluated (") && e.contains("ValueFormula")), "{events:?}");
}

#[test]
fn a_rule_error_is_reported_on_its_pool_and_keeps_the_items_made_before_it() {
    // Pool_Partial: four picks between a coin and Pool_Self, whose picks nest until the depth bound (a rule error).
    // Some seed makes a coin before the first nesting pick.
    let mut kept = None;
    for seed in 0..64u32 {
        let (mut run, _dir) = fresh(ParityMode::Reference);
        run.apply(&format!("seed:{seed}"));
        run.apply("player:8");
        run.apply("spawn:ToyPawns/Pawn_Loot:4:6:Balance_Partial");
        run.apply("hit:0:10::Bullet");
        assert!(!run.failed(), "{:?}", run.errors());
        let drops = drops(&run.world().vm).unwrap();
        let pool = &drops[0].pools[0];
        assert_eq!(pool.error, "combat loot: item pools nest too deep");
        assert!(!pool.tried);
        if !pool.items.is_empty() {
            kept = Some(pool.items.clone());
            break;
        }
    }
    let kept = kept.expect("a seed with an item before the error");
    assert!(kept.iter().all(|i| i.balance == "Bal_Coin" && !i.dropped), "{kept:?}");
}

#[test]
fn the_drop_loot_override_body_is_not_yet_in_off_mode() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    run.apply("spawn:ToyPawns/Pawn_Loot:4:6:Balance_Toy");
    let pawn = run.enemy(0).unwrap().pawn;
    let vm = &mut run.world().vm;
    match drop_loot(vm, pawn).unwrap_err() {
        VmError::NotYet(n) => assert_eq!(n.missing, Missing::NotPorted),
        other => panic!("{other:?}"),
    }
    assert_eq!(drop_count(vm).unwrap(), 0);
}

// ---------------------------------------------------------------------------------------------------------------
// The local player's pool (lane FIX-ATTR-RESOLVERS, decision 2026-11-16-73)
// ---------------------------------------------------------------------------------------------------------------

/// The local player's pool through the world's query, from `source`.
fn local_pool(run: &mut crate::run::Run, resource: ObjRef, source: ObjRef) -> Result<Option<ObjRef>, ow_attr::api::AttrError> {
    use ow_attr::api::{AttrWorld, EngineQuery};
    run.world().vm.engine_query(EngineQuery::LocalPlayerPool { resource }, source)
}

#[test]
fn the_local_player_pool_is_the_first_players_health_pool_for_its_resource_in_reference_only() {
    let (mut run, _d) = fresh(ParityMode::Reference);
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    let pawn = run.enemy(0).expect("spawned").pawn;
    let vm = &mut run.world().vm;
    let pool = ow_world::pools::health_pool(&vm.space, pawn).unwrap().expect("the toy pawn's health pool");
    let definition = crate::hit::access::object(vm, pool, "Definition").unwrap().expect("a pool definition");
    let resource = crate::hit::access::object(vm, definition, "Resource").unwrap().expect("a resource");
    // No player yet: nothing.
    assert_eq!(local_pool(&mut run, resource, pawn).unwrap(), None);
    // A player whose pawn holds that pool (the toy pawn stands in for the player's): its pool, for its resource only.
    run.apply("player:8");
    let vm = &mut run.world().vm;
    let controller = with_state(vm, |s| s.players[0]).unwrap();
    crate::hit::access::set(vm, controller, "Pawn", Value::Object(Some(pawn))).unwrap();
    assert_eq!(local_pool(&mut run, resource, pawn).unwrap(), Some(pool));
    assert_eq!(local_pool(&mut run, definition, pawn).unwrap(), None, "another resource: none");
}

#[test]
fn off_mode_registers_no_local_player_pool() {
    let (mut run, _d) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let actor = vm.find_class("Engine.Actor").unwrap();
    let o = ow_vm::interp::instantiate_from_defaults(vm, actor).unwrap();
    match local_pool(&mut run, o, o) {
        Err(ow_attr::api::AttrError::NotYet(n)) => assert!(matches!(n.missing, Missing::LayerAbsent(_))),
        other => panic!("{other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Off-mode ItemPool.SpawnBalancedInventoryFromPool and loot_after observation (lane IMPL-L5-OFF-LOOT-DROP-AND-REPORTING)
// ---------------------------------------------------------------------------------------------------------------

/// Builds an invented `ParityMode::Off` VM with `Engine.WillowInventory` subclasses (`WillowWeapon`, `WillowItem`)
/// declaring `SetGameStage`, `SetAwesomeLevel`, `InitializeInventory`, `SourceDefinitionName`, `bDropOnDeath`, and
/// `bShopsHaveInfiniteQuantity`, plus `Actors` (`WorldInfo`) and `BalanceState`.
struct OffPoolFixture {
    vm: Vm,
    dir: PathBuf,
    world_info: ObjRef,
    from_pool_fn: ow_object::ids::FuncId,
    drop_loot_fn: ow_object::ids::FuncId,
    ammo_mult_fn: ow_object::ids::FuncId,
    init_data_sid: ow_object::ids::StructId,
    bal_entry_sid: ow_object::ids::StructId,
    mfr_entry_sid: ow_object::ids::StructId,
    grade_entry_sid: ow_object::ids::StructId,
    stage_win_sid: ow_object::ids::StructId,
    grade_mod_sid: ow_object::ids::StructId,
    pool_cls: ClassId,
    bal_cls: ClassId,
    inv_def_cls: ClassId,
    mfr_cls: ClassId,
    attr_cls: ClassId,
    init_def_cls: ClassId,
    const_res_cls: ClassId,
    prop_res_cls: ClassId,
    no_ctx_cls: ClassId,
    actor_ctx_cls: ClassId,
    weapon_cls: ClassId,
    fail_post_begin_weapon_cls: ClassId,
    step_limit_destroyed_weapon_cls: ClassId,
    pickup_cls: ClassId,
    non_inv_cls: ClassId,
    pawn_cls: ClassId,
    drop_body: Rc<RefCell<Option<NativeFn>>>,
    init_inv_hook: Rc<RefCell<Option<NativeFn>>>,
    post_begin_hook: Rc<RefCell<Option<NativeFn>>>,
}

impl Drop for OffPoolFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl OffPoolFixture {
    fn new(mode: ParityMode) -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        use ow_attr::registry::AttributeSystem;
        use ow_balance::types::{
            AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
        };
        use ow_core::ObjectPath;
        use ow_defs::DefStore;
        use ow_defs::identity::IdentityPolicy;
        use ow_object::heap::{ObjectSpace, Origin};
        use ow_object::layout::{PropKind, PropertyDecl};
        use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
        use ow_vm::api::{FunctionDecl, NativeCall};

        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ow-loot-off-pool-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let core = {
            let mut t = ScriptToy::new(&[]);
            t.class("Object", 0);
            t.build()
        };
        let engine_pkg = {
            const NATIVE_FN: u32 = 0x1 | 0x2 | 0x400;
            let mut t = ScriptToy::new(&[
                "Bool", "Byte", "Int", "Float", "Name", "Object", "Array", "Struct",
            ]);
            let core_pkg = t.p.add_import("Core", "Package", 0, "Core");
            let obj = t.p.add_import("Core", "Class", core_pkg, "Object");
            let add_struct = |t: &mut ScriptToy, owner: i32, name: &str| {
                let mut e = ow_package::testkit::Export::new(t.import("ScriptStruct"), name, vec![0u8; 16]);
                e.outer = owner;
                t.p.add_export_with(e)
            };
            let add_array = |t: &mut ScriptToy, owner: i32, name: &str, elem_type: i32| {
                let array_ref = t.p.next_export() + 1;
                let inner = t.prop("Object", array_ref, name, 0, elem_type);
                let arr = t.prop("Array", owner, name, 0, inner);
                assert_eq!(arr, array_ref);
            };
            let actor = t.class("Actor", obj);
            let vec_s = add_struct(&mut t, actor, "Vector");
            t.prop("Float", vec_s, "X", 0, 0);
            t.prop("Float", vec_s, "Y", 0, 0);
            t.prop("Float", vec_s, "Z", 0, 0);
            let rot_s = add_struct(&mut t, actor, "Rotator");
            t.prop("Int", rot_s, "Pitch", 0, 0);
            t.prop("Int", rot_s, "Yaw", 0, 0);
            t.prop("Int", rot_s, "Roll", 0, 0);
            for b in [
                "bStatic", "bNoDelete", "bDeleteMe", "bPendingDelete", "bBlockActors",
                "bCollideActors", "bCollideWorld", "bCollideWhenPlacing", "bNoEncroachCheck",
                "bShouldBaseAtStartup", "bNetTemporary", "bTearOff", "bNetDirty",
                "bMovable", "bWorldGeometry", "bHardAttach",
            ] {
                t.prop("Bool", actor, b, 0, 0);
            }
            let enum_cls = t.p.add_import("Core", "Class", core_pkg, "Enum");
            let mut role_payload = ow_package::testkit::ints(&[0]);
            role_payload.extend_from_slice(&t.none);
            let role_values = [
                "ROLE_None",
                "ROLE_SimulatedProxy",
                "ROLE_AutonomousProxy",
                "ROLE_Authority",
            ];
            role_payload.extend(ow_package::testkit::ints(&[0, role_values.len() as i32]));
            for v in role_values {
                let bytes = t.p.fname(v, 0);
                role_payload.extend_from_slice(&bytes);
            }
            let mut role_enum = ow_package::testkit::Export::new(enum_cls, "ENetRole", role_payload);
            role_enum.outer = actor;
            let role_enum = t.p.add_export_with(role_enum);
            t.prop("Byte", actor, "Role", 0, role_enum);
            for by in ["RemoteRole", "Physics"] {
                t.prop("Byte", actor, by, 0, 0);
            }
            t.prop("Float", actor, "CreationTime", 0, 0);
            for o in ["WorldInfo", "Owner", "Instigator", "Base", "BaseSkelComponent"] {
                t.prop("Object", actor, o, 0, obj);
            }
            t.prop("Name", actor, "BaseBoneName", 0, 0);
            t.prop("Struct", actor, "Location", 0, vec_s);
            t.prop("Struct", actor, "Rotation", 0, rot_s);
            t.prop("Struct", actor, "RelativeLocation", 0, vec_s);
            t.prop("Struct", actor, "RelativeRotation", 0, rot_s);
            add_array(&mut t, actor, "Attached", obj);
            add_array(&mut t, actor, "Components", obj);
            add_array(&mut t, actor, "AllComponents", obj);
            add_array(&mut t, actor, "Touching", obj);
            add_array(&mut t, actor, "GeneratedEvents", obj);
            t.function(
                actor,
                "LostChild",
                &[Param { type_ref: obj, ..Param::new("Object", "Other") }],
                None,
                &[],
                &FunctionSpec::new(0x2 | 0x800 | 0x20000, "LostChild"),
                |_| {
                    let mut a = Asm::new();
                    a.stmt().return_nothing();
                    a.end();
                    Some(a)
                },
            );
            t.function(
                actor,
                "BaseChange",
                &[],
                None,
                &[],
                &FunctionSpec::new(0x2 | 0x800 | 0x20000, "BaseChange"),
                |_| {
                    let mut a = Asm::new();
                    a.stmt().return_nothing();
                    a.end();
                    Some(a)
                },
            );
            let inv = t.class("WillowInventory", actor);
            t.prop("Name", inv, "SourceDefinitionName", 0, 0);
            t.prop("Bool", inv, "bDropOnDeath", 0, 0);
            t.prop("Bool", inv, "bShopsHaveInfiniteQuantity", 0, 0);
            t.prop("Int", inv, "GameStage", 0, 0);
            t.prop("Int", inv, "AwesomeLevel", 0, 0);
            t.prop("Int", inv, "ExpLevel", 0, 0);
            t.prop("Object", inv, "InitBalance", 0, obj);
            t.prop("Object", inv, "InitMfr", 0, obj);
            t.prop("Int", inv, "InitGrade", 0, 0);
            t.prop("Object", inv, "InitContext", 0, obj);
            t.function(
                inv,
                "SetGameStage",
                &[Param::new("Int", "Stage")],
                None,
                &[],
                &FunctionSpec::new(NATIVE_FN, "SetGameStage"),
                |_| None,
            );
            t.function(
                inv,
                "SetAwesomeLevel",
                &[Param::new("Int", "Level")],
                None,
                &[],
                &FunctionSpec::new(NATIVE_FN, "SetAwesomeLevel"),
                |_| None,
            );
            t.function(
                inv,
                "InitializeInventory",
                &[
                    Param { type_ref: obj, ..Param::new("Object", "Bal") },
                    Param { type_ref: obj, ..Param::new("Object", "Mfr") },
                    Param::new("Int", "Grade"),
                    Param { type_ref: obj, ..Param::new("Object", "Ctx") },
                ],
                None,
                &[],
                &FunctionSpec::new(NATIVE_FN, "InitializeInventory"),
                |_| None,
            );
            let mut empty = ow_package::testkit::ints(&[0]);
            empty.extend_from_slice(&t.none);
            t.p.add_export(actor, "Default__Actor", empty.clone());
            t.p.add_export(inv, "Default__WillowInventory", empty);
            t.build()
        };
        let wg_pkg = {
            const NATIVE_FN: u32 = 0x1 | 0x2 | 0x400;
            const SCRIPT_FN: u32 = 0x1 | 0x2 | 0x20000;
            let mut t = ScriptToy::new(&["Int", "Float", "Object"]);
            let core_pkg = t.p.add_import("Core", "Package", 0, "Core");
            let obj = t.p.add_import("Core", "Class", core_pkg, "Object");
            let eng = t.p.add_import("Core", "Package", 0, "Engine");
            let actor = t.p.add_import("Core", "Class", eng, "Actor");
            let inv = t.p.add_import("Core", "Class", eng, "WillowInventory");
            let weapon = t.class("WillowWeapon", inv);
            let fail_weapon = t.class("WillowWeaponFailPostBeginPlay", weapon);
            t.function(
                fail_weapon,
                "PostBeginPlay",
                &[],
                None,
                &[],
                &FunctionSpec::new(NATIVE_FN, "PostBeginPlay"),
                |_| None,
            );
            let step_limit_weapon = t.class("WillowWeaponStepLimitDestroyed", weapon);
            t.function(
                step_limit_weapon,
                "Destroyed",
                &[],
                None,
                &[],
                &FunctionSpec::new(SCRIPT_FN, "Destroyed"),
                |_| {
                    // Self-loop at offset 0 so `Destroyed()` deterministically hits `VmError::StepLimit`.
                    let mut a = Asm::new();
                    let _ = a.stmt().jump();
                    a.end();
                    Some(a)
                },
            );
            let pickup = t.class("WillowPickup", actor);
            t.prop("Object", pickup, "Inventory", 0, obj);
            let pawn = t.class("WillowPawn", actor);
            let toy_drop_body = t.function(
                pawn,
                "ToyDropBody",
                &[],
                None,
                &[],
                &FunctionSpec::new(NATIVE_FN, "ToyDropBody"),
                |_| None,
            );
            t.function(
                pawn,
                "DropLootOnDeath",
                &[],
                None,
                &[],
                &FunctionSpec::new(SCRIPT_FN, "DropLootOnDeath"),
                |_| {
                    let mut a = Asm::new();
                    a.stmt().final_function(toy_drop_body.function, |_| {});
                    a.stmt().return_nothing();
                    a.end();
                    Some(a)
                },
            );
            let bal_mod = t.class("BalanceModifierDefinition", obj);
            t.function(
                bal_mod,
                "GetAmmoDropsPerPlayerMultiplier",
                &[
                    Param { type_ref: obj, ..Param::new("Object", "Context") },
                    Param::new("Int", "GameStage"),
                ],
                Some(("Float", 0)),
                &[],
                &FunctionSpec::new(NATIVE_FN, "GetAmmoDropsPerPlayerMultiplier"),
                |_| None,
            );
            let mut empty = ow_package::testkit::ints(&[0]);
            empty.extend_from_slice(&t.none);
            t.p.add_export(weapon, "Default__WillowWeapon", empty.clone());
            t.p.add_export(fail_weapon, "Default__WillowWeaponFailPostBeginPlay", empty.clone());
            t.p.add_export(step_limit_weapon, "Default__WillowWeaponStepLimitDestroyed", empty.clone());
            t.p.add_export(pickup, "Default__WillowPickup", empty.clone());
            t.p.add_export(pawn, "Default__WillowPawn", empty);
            t.build()
        };
        let files: [(&str, &[u8]); 3] = [
            ("Core.upk", core.as_slice()),
            ("Engine.upk", engine_pkg.as_slice()),
            ("WillowGame.upk", wg_pkg.as_slice()),
        ];
        let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
        let attrs = AttributeSystem::standard().unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), mode);
        let core_obj = vm.find_class("Core.Object").unwrap();
        let d = |vm: &mut Vm, n: &str, k: PropKind| PropertyDecl::new(vm.space.names.intern(n), k);
        let def_cls = |vm: &mut Vm, path: &str, base: ClassId, props: &[(&str, PropKind)]| {
            let decls: Vec<_> = props.iter().map(|(n, k)| d(vm, n, k.clone())).collect();
            vm.space.classes.define(path, Some(base), decls).unwrap()
        };
        let obj_k = PropKind::Object { class: core_obj };
        let cls_k = PropKind::Class { meta: core_obj };

        let init_data_sid = {
            let fields = vec![
                d(&mut vm, "BaseValueConstant", PropKind::Float),
                d(&mut vm, "BaseValueAttribute", obj_k.clone()),
                d(&mut vm, "InitializationDefinition", obj_k.clone()),
                d(&mut vm, "BaseValueScaleConstant", PropKind::Float),
            ];
            vm.space
                .classes
                .define_struct("Engine.AttributeInitializationDefinition.AttributeInitializationData", None, fields)
                .unwrap()
        };
        let rand_var_sid = {
            let fields = vec![
                d(&mut vm, "bEnabled", PropKind::Bool),
                d(&mut vm, "bUseIntegerRandomization", PropKind::Bool),
                d(&mut vm, "LowerBound", PropKind::Struct(init_data_sid)),
                d(&mut vm, "UpperBound", PropKind::Struct(init_data_sid)),
            ];
            vm.space.classes.define_struct("Engine.ToyRandVar", None, fields).unwrap()
        };
        let enabled_sid = |vm: &mut Vm, path: &str, flags: &[&str]| {
            let fields = flags.iter().map(|f| d(vm, f, PropKind::Bool)).collect();
            vm.space.classes.define_struct(path, None, fields).unwrap()
        };
        let formula_sid = enabled_sid(&mut vm, "Engine.ToyFormula", &["bEnabled"]);
        let cond_sid = enabled_sid(&mut vm, "Engine.ToyCond", &["bEnabled"]);
        let range_sid = enabled_sid(
            &mut vm,
            "Engine.ToyRange",
            &["bEnableMinValueRestriction", "bEnableMaxValueRestriction"],
        );
        let init_def_cls = def_cls(
            &mut vm,
            "Engine.AttributeInitializationDefinition",
            core_obj,
            &[
                ("BaseValueMode", PropKind::Byte { enum_: None }),
                ("RandomVariance", PropKind::Struct(rand_var_sid)),
                ("ValueFormula", PropKind::Struct(formula_sid)),
                ("ConditionalInitialization", PropKind::Struct(cond_sid)),
                ("RangeRestriction", PropKind::Struct(range_sid)),
                ("RoundingMode", PropKind::Byte { enum_: None }),
            ],
        );
        let attr_cls = def_cls(
            &mut vm,
            "Engine.AttributeDefinition",
            core_obj,
            &[
                ("ContextResolverChain", PropKind::Array(Box::new(obj_k.clone()))),
                ("ValueResolverChain", PropKind::Array(Box::new(obj_k.clone()))),
            ],
        );
        let const_res_cls = def_cls(
            &mut vm,
            "GearboxFramework.ConstantAttributeValueResolver",
            core_obj,
            &[("ConstantValue", PropKind::Float)],
        );
        let prop_res_cls = def_cls(
            &mut vm,
            "Engine.ObjectPropertyAttributeValueResolver",
            core_obj,
            &[("PropertyName", PropKind::Name)],
        );
        let no_ctx_cls = def_cls(&mut vm, "GearboxFramework.NoContextNeededAttributeContextResolver", core_obj, &[]);
        let actor_ctx_cls = def_cls(&mut vm, "GearboxFramework.ActorAttributeContextResolver", core_obj, &[]);

        let actor_cls = vm.find_class("Engine.Actor").unwrap();
        let wi_cls = def_cls(
            &mut vm,
            "Engine.WorldInfo",
            actor_cls,
            &[
                ("NetMode", PropKind::Byte { enum_: None }),
                ("TimeSeconds", PropKind::Float),
                ("KillZ", PropKind::Float),
            ],
        );
        let willow_pawn_cls = vm.find_class("WillowGame.WillowPawn").unwrap();
        let pawn_cls = {
            let decls = vec![
                d(&mut vm, "ToyQty", PropKind::Float).with_flags(PropertyDecl::PLAIN_ATTRIBUTE),
                d(&mut vm, "GameStageForSpawnedInventory", PropKind::Int),
                d(&mut vm, "AwesomeLevel", PropKind::Int),
                d(&mut vm, "bIsDead", PropKind::Bool),
                d(&mut vm, "bPlayedDeath", PropKind::Bool),
            ];
            vm.space
                .classes
                .define("WillowGame.WillowAIPawn", Some(willow_pawn_cls), decls)
                .unwrap()
        };
        let _ = vm.find_class("Engine.WillowInventory").unwrap();
        let weapon_cls = vm.find_class("WillowGame.WillowWeapon").unwrap();
        let fail_post_begin_weapon_cls = vm.find_class("WillowGame.WillowWeaponFailPostBeginPlay").unwrap();
        let step_limit_destroyed_weapon_cls = vm.find_class("WillowGame.WillowWeaponStepLimitDestroyed").unwrap();
        let pickup_cls = vm.find_class("WillowGame.WillowPickup").unwrap();
        let non_inv_cls = def_cls(&mut vm, "WillowGame.NotAnInventory", actor_cls, &[]);
        let fail_pbp_fn = vm
            .find_function("WillowGame.WillowWeaponFailPostBeginPlay.PostBeginPlay")
            .unwrap();
        let post_begin_hook: Rc<RefCell<Option<NativeFn>>> = Rc::new(RefCell::new(None));
        let post_begin_hook_ref = post_begin_hook.clone();
        vm.register_native_for(
            fail_pbp_fn,
            Rc::new(move |c: &mut NativeCall<'_>| {
                let hook = post_begin_hook_ref.borrow().clone();
                if let Some(f) = hook {
                    f(c)
                } else {
                    crate::hit::access::set(c.vm, c.this.unwrap(), "Role", Value::Byte(3))?;
                    Err(NotYet::not_read("PostBeginPlay synthetic failure after insertion", RECORD).into())
                }
            }),
        )
        .unwrap();
        let drop_loot_fn = vm.find_function(DROP_LOOT).unwrap();
        let ammo_mult_fn = vm.find_function(AMMO_DROPS_MULTIPLIER).unwrap();
        let drop_body: Rc<RefCell<Option<NativeFn>>> = Rc::new(RefCell::new(None));
        let drop_body_ref = drop_body.clone();
        let toy_drop_body_fn = vm.find_function("WillowGame.WillowPawn.ToyDropBody").unwrap();
        vm.register_native_for(
            toy_drop_body_fn,
            Rc::new(move |c: &mut NativeCall<'_>| {
                let hook = drop_body_ref.borrow().clone();
                if let Some(f) = hook {
                    f(c)
                } else {
                    Ok(Value::None)
                }
            }),
        )
        .unwrap();
        let init_inv_hook: Rc<RefCell<Option<NativeFn>>> = Rc::new(RefCell::new(None));
        let init_inv_hook_ref = init_inv_hook.clone();

        // Bind toy SetGameStage, SetAwesomeLevel, and InitializeInventory on Engine.WillowInventory.
        let bind_inv_fn = |vm: &mut Vm, name: &str, body: NativeFn| {
            let path = format!("Engine.WillowInventory.{name}");
            let id = vm.find_function(&path).unwrap();
            vm.register_native_for(id, body).unwrap();
        };
        bind_inv_fn(
            &mut vm,
            "SetGameStage",
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = c.this.unwrap();
                let s = c.arg(0)?.clone();
                crate::hit::access::set(c.vm, me, "GameStage", s)?;
                crate::hit::access::set(c.vm, me, "Role", Value::Byte(3))?;
                Ok(Value::None)
            }),
        );
        bind_inv_fn(
            &mut vm,
            "SetAwesomeLevel",
            Rc::new(|c: &mut NativeCall<'_>| {
                let me = c.this.unwrap();
                let l = c.arg(0)?.clone();
                crate::hit::access::set(c.vm, me, "AwesomeLevel", l)?;
                Ok(Value::None)
            }),
        );
        bind_inv_fn(
            &mut vm,
            "InitializeInventory",
            Rc::new(move |c: &mut NativeCall<'_>| {
                let me = c.this.unwrap();
                let (b, m, g, ctx) = (c.arg(0)?.clone(), c.arg(1)?.clone(), c.arg(2)?.clone(), c.arg(3)?.clone());
                crate::hit::access::set(c.vm, me, "InitBalance", b)?;
                crate::hit::access::set(c.vm, me, "InitMfr", m)?;
                crate::hit::access::set(c.vm, me, "InitGrade", g)?;
                crate::hit::access::set(c.vm, me, "InitContext", ctx)?;
                let hook = init_inv_hook_ref.borrow().clone();
                if let Some(f) = hook {
                    return f(c);
                }
                Ok(Value::None)
            }),
        );

        let bal_entry_sid = {
            let fields = vec![
                d(&mut vm, "ItmPoolDefinition", obj_k.clone()),
                d(&mut vm, "InvBalanceDefinition", obj_k.clone()),
                d(&mut vm, "Probability", PropKind::Struct(init_data_sid)),
                d(&mut vm, "bDropOnDeath", PropKind::Bool),
            ];
            vm.space.classes.define_struct("WillowGame.BalancedInventoryData", None, fields).unwrap()
        };
        let pool_cls = def_cls(
            &mut vm,
            "WillowGame.ItemPoolDefinition",
            core_obj,
            &[
                ("BalancedItems", PropKind::Array(Box::new(PropKind::Struct(bal_entry_sid)))),
                ("Quantity", PropKind::Struct(init_data_sid)),
                ("MinGameStageRequirement", obj_k.clone()),
                ("MaxGameStageRequirement", obj_k.clone()),
                ("bSupportsGameStageVariance", PropKind::Bool),
                ("bEligibleForUncommonWeightMultiplier", PropKind::Bool),
                ("bShopsHaveInfiniteQuantity", PropKind::Bool),
            ],
        );
        let stage_win_sid = {
            let fields = vec![
                d(&mut vm, "MinGameStage", PropKind::Int),
                d(&mut vm, "MaxGameStage", PropKind::Int),
            ];
            vm.space.classes.define_struct("WillowGame.StageWindow", None, fields).unwrap()
        };
        let grade_mod_sid = {
            let fields = vec![
                d(&mut vm, "ExpLevel", PropKind::Int),
                d(&mut vm, "CustomInventoryDefinition", obj_k.clone()),
            ];
            vm.space.classes.define_struct("WillowGame.GradeModifiers", None, fields).unwrap()
        };
        let grade_entry_sid = {
            let fields = vec![
                d(&mut vm, "GameStageRequirement", PropKind::Struct(stage_win_sid)),
                d(&mut vm, "MinSpawnProbabilityModifier", PropKind::Struct(init_data_sid)),
                d(&mut vm, "MaxSpawnProbabilityModifier", PropKind::Struct(init_data_sid)),
                d(&mut vm, "GradeModifiers", PropKind::Struct(grade_mod_sid)),
            ];
            vm.space.classes.define_struct("WillowGame.GradeEntry", None, fields).unwrap()
        };
        let mfr_entry_sid = {
            let fields = vec![
                d(&mut vm, "Manufacturer", obj_k.clone()),
                d(&mut vm, "Grades", PropKind::Array(Box::new(PropKind::Struct(grade_entry_sid)))),
            ];
            vm.space.classes.define_struct("WillowGame.MfrEntry", None, fields).unwrap()
        };
        let bal_cls = def_cls(
            &mut vm,
            "WillowGame.InventoryBalanceDefinition",
            core_obj,
            &[
                ("InventoryDefinition", obj_k.clone()),
                ("Manufacturers", PropKind::Array(Box::new(PropKind::Struct(mfr_entry_sid)))),
                ("bInterpolateExpLevel", PropKind::Bool),
                ("BaseDefinition", obj_k.clone()),
            ],
        );
        let inv_def_cls = def_cls(
            &mut vm,
            "WillowGame.InventoryDefinition",
            core_obj,
            &[
                ("InventoryClass", cls_k),
                ("bShopsHaveInfiniteQuantity", PropKind::Bool),
            ],
        );
        let mfr_cls = def_cls(&mut vm, "WillowGame.ManufacturerDefinition", core_obj, &[]);
        let item_pool_cls = def_cls(&mut vm, "WillowGame.ItemPool", core_obj, &[]);
        let mut from_decl = FunctionDecl::native(ObjectPath::parse(FROM_POOL).unwrap(), FROM_POOL).with_owner(item_pool_cls);
        from_decl.params = vec![
            d(&mut vm, "Definition", obj_k.clone()).with_flags(PropertyDecl::PARAM),
            d(&mut vm, "GameStage", PropKind::Int).with_flags(PropertyDecl::PARAM),
            d(&mut vm, "AwesomeLevel", PropKind::Int).with_flags(PropertyDecl::PARAM),
            d(&mut vm, "ContextSource", obj_k.clone()).with_flags(PropertyDecl::PARAM),
            d(&mut vm, "SpawnedInventory", PropKind::Array(Box::new(obj_k.clone())))
                .with_flags(PropertyDecl::PARAM | PropertyDecl::OUT),
            d(&mut vm, "GameStageVarianceFormula", obj_k.clone())
                .with_flags(PropertyDecl::PARAM | PropertyDecl::OPTIONAL),
            d(&mut vm, "OuterPoolChance", PropKind::Float).with_flags(PropertyDecl::PARAM | PropertyDecl::OPTIONAL),
            d(&mut vm, "bInventoryMayDropOnDeath", PropKind::Bool)
                .with_flags(PropertyDecl::PARAM | PropertyDecl::OPTIONAL),
        ];
        let from_pool_fn = vm.declare_function(from_decl).unwrap();

        let _ = (Asm::new, FunctionSpec::new, Param::new);
        let snap = BalanceSnapshot::new(
            Playthrough::NORMAL,
            OpLevel::new(0).unwrap(),
            PlayerCount::SINGLE,
            ExpLevel::new(8),
            GameStage(6),
            AwesomeLevel::new(0),
            LevelCapUpgrades::NONE,
        )
        .unwrap();
        vm.add_service(BalanceState::new(snap)).unwrap();
        let actors = vm.add_service(ow_world::actors::Actors::new(actor_cls)).unwrap();
        let world_info = vm.space.alloc(wi_cls, "WorldInfo_0", None, Origin::Runtime).unwrap();
        crate::hit::access::set(&mut vm, world_info, "Role", Value::Byte(3)).unwrap();
        crate::hit::access::set(&mut vm, world_info, "WorldInfo", Value::Object(Some(world_info))).unwrap();
        crate::hit::access::set(&mut vm, world_info, "KillZ", Value::Float(-1000.0)).unwrap();
        actors.borrow_mut().place_world_info(world_info).unwrap();
        vm.add_service(crate::hit::CombatState::default()).unwrap();
        with_state(&vm, |s| s.world = Some(world_info)).unwrap();
        enable(&mut vm).unwrap();

        OffPoolFixture {
            vm,
            dir,
            world_info,
            from_pool_fn,
            drop_loot_fn,
            ammo_mult_fn,
            init_data_sid,
            bal_entry_sid,
            mfr_entry_sid,
            grade_entry_sid,
            stage_win_sid,
            grade_mod_sid,
            pool_cls,
            bal_cls,
            inv_def_cls,
            mfr_cls,
            attr_cls,
            init_def_cls,
            const_res_cls,
            prop_res_cls,
            no_ctx_cls,
            actor_ctx_cls,
            weapon_cls,
            fail_post_begin_weapon_cls,
            step_limit_destroyed_weapon_cls,
            pickup_cls,
            non_inv_cls,
            pawn_cls,
            drop_body,
            init_inv_hook,
            post_begin_hook,
        }
    }

    fn alloc(&mut self, cls: ClassId, name: &str) -> ObjRef {
        self.vm
            .space
            .alloc(cls, name, None, ow_object::heap::Origin::Runtime)
            .unwrap()
    }

    fn init_data(&self, constant: f32, attr: Option<ObjRef>, init_def: Option<ObjRef>, scale: f32) -> Value {
        Value::structure(
            self.init_data_sid,
            vec![
                Value::Float(constant),
                Value::Object(attr),
                Value::Object(init_def),
                Value::Float(scale),
            ],
        )
    }

    fn const_attr(&mut self, name: &str, v: f32) -> ObjRef {
        let ctx = self.alloc(self.no_ctx_cls, &format!("{name}_Ctx"));
        let res = self.alloc(self.const_res_cls, &format!("{name}_Res"));
        crate::hit::access::set(&mut self.vm, res, "ConstantValue", Value::Float(v)).unwrap();
        let attr = self.alloc(self.attr_cls, name);
        crate::hit::access::set(&mut self.vm, attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(ctx))]))
            .unwrap();
        crate::hit::access::set(&mut self.vm, attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(res))]))
            .unwrap();
        attr
    }

    fn prop_attr(&mut self, name: &str, prop: &str) -> ObjRef {
        let ctx = self.alloc(self.actor_ctx_cls, &format!("{name}_Ctx"));
        let res = self.alloc(self.prop_res_cls, &format!("{name}_Res"));
        let pname = self.vm.space.names.intern(prop);
        crate::hit::access::set(&mut self.vm, res, "PropertyName", Value::Name(pname)).unwrap();
        let attr = self.alloc(self.attr_cls, name);
        crate::hit::access::set(&mut self.vm, attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(ctx))]))
            .unwrap();
        crate::hit::access::set(&mut self.vm, attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(res))]))
            .unwrap();
        attr
    }

    fn make_balance(&mut self, name: &str, inv_cls: ClassId, infinite: bool, min_s: i32, max_s: i32) -> (ObjRef, ObjRef) {
        let def = self.alloc(self.inv_def_cls, &format!("{name}_Def"));
        crate::hit::access::set(&mut self.vm, def, "InventoryClass", Value::Class(Some(inv_cls))).unwrap();
        crate::hit::access::set(&mut self.vm, def, "bShopsHaveInfiniteQuantity", Value::Bool(infinite)).unwrap();
        let mfr = self.alloc(self.mfr_cls, &format!("{name}_Mfr"));
        let win = Value::structure(self.stage_win_sid, vec![Value::Int(min_s), Value::Int(max_s)]);
        let mods = Value::structure(self.grade_mod_sid, vec![Value::Int(1), Value::Object(None)]);
        let one = self.init_data(1.0, None, None, 1.0);
        let grade = Value::structure(self.grade_entry_sid, vec![win, one.clone(), one, mods]);
        let mfr_entry = Value::structure(self.mfr_entry_sid, vec![Value::Object(Some(mfr)), Value::array(vec![grade])]);
        let bal = self.alloc(self.bal_cls, name);
        crate::hit::access::set(&mut self.vm, bal, "InventoryDefinition", Value::Object(Some(def))).unwrap();
        crate::hit::access::set(&mut self.vm, bal, "Manufacturers", Value::array(vec![mfr_entry])).unwrap();
        crate::hit::access::set(&mut self.vm, bal, "bInterpolateExpLevel", Value::Bool(true)).unwrap();
        (bal, mfr)
    }

    fn pool_entry(
        &self,
        nested: Option<ObjRef>,
        balance: Option<ObjRef>,
        prob: Value,
        drop_on_death: bool,
    ) -> Value {
        Value::structure(
            self.bal_entry_sid,
            vec![
                Value::Object(nested),
                Value::Object(balance),
                prob,
                Value::Bool(drop_on_death),
            ],
        )
    }

    fn make_pool(&mut self, name: &str, qty: Value, entries: Vec<Value>, supports_var: bool) -> ObjRef {
        let p = self.alloc(self.pool_cls, name);
        crate::hit::access::set(&mut self.vm, p, "Quantity", qty).unwrap();
        crate::hit::access::set(&mut self.vm, p, "BalancedItems", Value::array(entries)).unwrap();
        crate::hit::access::set(&mut self.vm, p, "bSupportsGameStageVariance", Value::Bool(supports_var)).unwrap();
        p
    }
}

#[test]
fn off_spawn_from_pool_evaluates_context_variance_and_spawns_willow_inventory() {
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let (bal_ok, mfr_ok) = fx.make_balance("Bal_Gun", fx.weapon_cls, false, 1, 50);
    let (bal_bad, _) = fx.make_balance("Bal_NotInv", fx.non_inv_cls, false, 1, 50);
    let qty_attr = fx.prop_attr("Attr_PawnQty", "ToyQty");
    let min4 = fx.const_attr("Attr_Min4", 4.0);
    let max8 = fx.const_attr("Attr_Max8", 8.0);
    let pawn_two = fx.alloc(fx.pawn_cls, "Pawn_Two");
    crate::hit::access::set(&mut fx.vm, pawn_two, "ToyQty", Value::Float(2.0)).unwrap();
    let pawn_one = fx.alloc(fx.pawn_cls, "Pawn_One");
    crate::hit::access::set(&mut fx.vm, pawn_one, "ToyQty", Value::Float(1.0)).unwrap();

    // Variance formula: constant -5 (BaseValueMode = 0, RandomVariance enabled with LowerBound = UpperBound = -5).
    let vf = fx.alloc(fx.init_def_cls, "Var_Minus5");
    let minus5 = fx.init_data(-5.0, None, None, 1.0);
    let rv_val = get(&mut fx.vm, vf, "RandomVariance").unwrap().unwrap();
    let mut rv = rv_val;
    crate::hit::access::set_field(&mut fx.vm, &mut rv, "bEnabled", Value::Bool(true));
    crate::hit::access::set_field(&mut fx.vm, &mut rv, "LowerBound", minus5.clone());
    crate::hit::access::set_field(&mut fx.vm, &mut rv, "UpperBound", minus5);
    crate::hit::access::set(&mut fx.vm, vf, "RandomVariance", rv).unwrap();

    let empty_pool = fx.make_pool("Pool_Empty", fx.init_data(1.0, None, None, 1.0), vec![], true);
    let prob_hi = fx.init_data(1000.0, None, None, 1.0);
    let prob_one = fx.init_data(1.0, None, None, 1.0);
    let entries = vec![
        // Empty nested pool must take zero share even with weight 1000.
        fx.pool_entry(Some(empty_pool), None, prob_hi, true),
        fx.pool_entry(None, Some(bal_ok), prob_one.clone(), true),
    ];
    let pool = fx.make_pool("Pool_Loot", fx.init_data(0.0, Some(qty_attr), None, 1.0), entries, true);
    crate::hit::access::set(&mut fx.vm, pool, "MinGameStageRequirement", Value::Object(Some(min4))).unwrap();
    crate::hit::access::set(&mut fx.vm, pool, "MaxGameStageRequirement", Value::Object(Some(max8))).unwrap();
    crate::hit::access::set(&mut fx.vm, pool, "bShopsHaveInfiniteQuantity", Value::Bool(true)).unwrap();

    // 1. Gate fail (stage 3 < min 4): returns false, 0 RNG draws, 0 actors spawned.
    let before = fx.vm.rng.crt(OFF_STREAM).draws();
    let res = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool)),
                Value::Int(3),
                Value::Int(2),
                Value::Object(Some(pawn_two)),
                Value::array(vec![]),
            ],
        )
        .unwrap();
    assert_eq!(res.ret, Value::Bool(false), "stage below MinGameStageRequirement");
    assert_eq!(fx.vm.rng.crt(OFF_STREAM).draws(), before, "no RNG draw on gate fail");
    assert!(items(&res.outs[4]).is_empty());

    // 2. ContextSource qty = 2, variance -5 on stage 6 clamped to min 4, bInventoryMayDropOnDeath = false,
    //    preserves existing entry in out SpawnedInventory.
    let existing = Value::Object(Some(fx.world_info));
    let res = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool)),
                Value::Int(6),
                Value::Int(3),
                Value::Object(Some(pawn_two)),
                Value::array(vec![existing.clone()]),
                Value::Object(Some(vf)),
                Value::Float(1.0),
                Value::Bool(false),
            ],
        )
        .unwrap();
    assert_eq!(res.ret, Value::Bool(true));
    let out = items(&res.outs[4]);
    assert_eq!(out.len(), 3, "1 pre-existing + 2 context-driven spawns");
    assert_eq!(out[0], existing);
    let pool_name = fx.vm.space.heap.get(pool).unwrap().name;
    for v in &out[1..] {
        let item = object_of(v).expect("spawned WillowWeapon");
        assert_eq!(get(&mut fx.vm, item, "SourceDefinitionName").unwrap(), Some(Value::Name(pool_name)));
        assert_eq!(get(&mut fx.vm, item, "GameStage").unwrap(), Some(Value::Int(4)), "clamped to min 4");
        assert_eq!(get(&mut fx.vm, item, "AwesomeLevel").unwrap(), Some(Value::Int(3)));
        assert_eq!(get(&mut fx.vm, item, "InitBalance").unwrap(), Some(Value::Object(Some(bal_ok))));
        assert_eq!(get(&mut fx.vm, item, "InitMfr").unwrap(), Some(Value::Object(Some(mfr_ok))));
        assert_eq!(get(&mut fx.vm, item, "InitGrade").unwrap(), Some(Value::Int(4)));
        assert_eq!(get(&mut fx.vm, item, "InitContext").unwrap(), Some(Value::Object(Some(pawn_two))));
        assert_eq!(get(&mut fx.vm, item, "bDropOnDeath").unwrap(), Some(Value::Bool(false)));
        assert_eq!(get(&mut fx.vm, item, "bShopsHaveInfiniteQuantity").unwrap(), Some(Value::Bool(true)));
    }

    // 3. bSupportsGameStageVariance = false ignores variance formula; ContextSource pawn_one yields 1 item at stage 6.
    crate::hit::access::set(&mut fx.vm, pool, "bSupportsGameStageVariance", Value::Bool(false)).unwrap();
    let res = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn_one)),
                Value::array(vec![]),
                Value::Object(Some(vf)),
            ],
        )
        .unwrap();
    assert_eq!(res.ret, Value::Bool(true));
    let out = items(&res.outs[4]);
    assert_eq!(out.len(), 1);
    let item = object_of(&out[0]).unwrap();
    assert_eq!(get(&mut fx.vm, item, "GameStage").unwrap(), Some(Value::Int(6)));
    assert_eq!(get(&mut fx.vm, item, "bDropOnDeath").unwrap(), Some(Value::Bool(true)));

    // 4. Non-WillowInventory InventoryClass fails the pick honestly (returns false, spawns nothing).
    let bad_entry = fx.pool_entry(None, Some(bal_bad), prob_one.clone(), true);
    let bad_pool = fx.make_pool("Pool_BadClass", fx.init_data(1.0, None, None, 1.0), vec![bad_entry], true);
    let res = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(bad_pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn_one)),
                Value::array(vec![]),
            ],
        )
        .unwrap();
    assert_eq!(res.ret, Value::Bool(false));
    assert!(items(&res.outs[4]).is_empty());

    // 5. bEligibleForUncommonWeightMultiplier + Weight_2_Uncommon refuses honestly with NotYet::NotRead before draw.
    let w2 = fx.alloc(fx.init_def_cls, "Weight_2_Uncommon");
    let inner_ok = fx.make_pool(
        "Pool_Inner",
        fx.init_data(1.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_ok), prob_one, true)],
        true,
    );
    let unc_entry = fx.pool_entry(Some(inner_ok), None, fx.init_data(1.0, None, Some(w2), 1.0), true);
    let unc_pool = fx.make_pool("Pool_Uncommon", fx.init_data(1.0, None, None, 1.0), vec![unc_entry], true);
    crate::hit::access::set(&mut fx.vm, unc_pool, "bEligibleForUncommonWeightMultiplier", Value::Bool(true)).unwrap();
    let before = fx.vm.rng.crt(OFF_STREAM).draws();
    let err = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(unc_pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn_one)),
                Value::array(vec![]),
            ],
        )
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert_eq!(fx.vm.rng.crt(OFF_STREAM).draws(), before, "no draw before NotYet");
}

#[test]
fn off_observe_drop_emits_rows_for_zero_drop_and_nonzero_drop_kills_and_leaves_reference_unchanged() {
    use ow_object::heap::Origin;
    use ow_vm::api::NativeCall;

    // 1. Off mode: observation is scoped strictly to completed `WillowPawn.DropLootOnDeath` invocations and counts
    //    only live (`!bDeleteMe`) `WillowPickup` actors whose `Inventory` points to each spawned item; unobserved
    //    `chance`/`roll` serialize as `null` in JSON (not `0.0`).
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let (bal_ok, _) = fx.make_balance("Bal_Drop", fx.weapon_cls, false, 1, 50);
    let prob = fx.init_data(1.0, None, None, 1.0);

    // Zero-drop kill pawn: `DropLootOnDeath` must actually complete before `observe_off_drop` emits anything.
    let p_zero = fx.alloc(fx.pawn_cls, "Pawn_ZeroDrop");
    crate::hit::access::set(&mut fx.vm, p_zero, "GameStageForSpawnedInventory", Value::Int(6)).unwrap();
    crate::hit::access::set(&mut fx.vm, p_zero, "bIsDead", Value::Bool(true)).unwrap();
    assert!(
        observe_off_drop(&mut fx.vm, p_zero).unwrap().is_none(),
        "dead pawn without completed DropLootOnDeath emits no loot drop"
    );
    fx.vm.call(fx.drop_loot_fn, Some(p_zero), vec![]).unwrap();
    let d0 = observe_off_drop(&mut fx.vm, p_zero)
        .unwrap()
        .expect("completed 0-drop DropLootOnDeath emits LootDrop");
    let rows0 = loot_rows(&d0, "Baby.L6.1");
    assert_eq!(
        rows0,
        vec![
            ("loot.Baby.L6.1.item_stage".to_string(), 6.0),
            ("loot.Baby.L6.1.pools_tried".to_string(), 0.0),
            ("loot.Baby.L6.1.items_dropped".to_string(), 0.0),
        ]
    );
    assert!(
        observe_off_drop(&mut fx.vm, p_zero).unwrap().is_none(),
        "already-observed DropLootOnDeath does not duplicate loot.* rows"
    );

    // A pool call OUTSIDE `DropLootOnDeath` (even with `p_other` as ContextSource) must NEVER be observed as a drop.
    let p_other = fx.alloc(fx.pawn_cls, "Pawn_OutsideDrop");
    crate::hit::access::set(&mut fx.vm, p_other, "GameStageForSpawnedInventory", Value::Int(7)).unwrap();
    let pool_outside = fx.make_pool(
        "Pool_Outside",
        fx.init_data(1.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_ok), prob.clone(), true)],
        true,
    );
    fx.vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool_outside)),
                Value::Int(7),
                Value::Int(0),
                Value::Object(Some(p_other)),
                Value::array(vec![]),
            ],
        )
        .unwrap();
    assert!(
        observe_off_drop(&mut fx.vm, p_other).unwrap().is_none(),
        "pool call outside DropLootOnDeath must not be attributed to a death drop"
    );

    // Nonzero-drop kill pawn: inside `DropLootOnDeath`:
    // - `Pool_Drop` spawns 2 droppable items -> real live `WillowPickup` actors created for both (dropped = true);
    // - `Pool_NoPickup` spawns 1 surviving `bDropOnDeath = true` item with NO `WillowPickup` (dropped = false);
    // - `Pool_NoDrop` spawns 1 `bDropOnDeath = false` item destroyed (`bDeleteMe = true`, dropped = false).
    let p_drop = fx.alloc(fx.pawn_cls, "Pawn_WithDrop");
    crate::hit::access::set(&mut fx.vm, p_drop, "GameStageForSpawnedInventory", Value::Int(7)).unwrap();
    let pool_drop = fx.make_pool(
        "Pool_Drop",
        fx.init_data(2.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_ok), prob.clone(), true)],
        true,
    );
    let pool_no_pickup = fx.make_pool(
        "Pool_NoPickup",
        fx.init_data(1.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_ok), prob.clone(), true)],
        true,
    );
    let pool_nodrop = fx.make_pool(
        "Pool_NoDrop",
        fx.init_data(1.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_ok), prob, false)],
        true,
    );
    let from_pool_fn = fx.from_pool_fn;
    let pickup_cls = fx.pickup_cls;
    *fx.drop_body.borrow_mut() = Some(Rc::new(move |c: &mut NativeCall<'_>| {
        let me = c.this.unwrap();
        let drop_res = c.vm.call(
            from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool_drop)),
                Value::Int(7),
                Value::Int(0),
                Value::Object(Some(me)),
                Value::array(vec![]),
            ],
        )?;
        for (idx, val) in items(&drop_res.outs[4]).into_iter().enumerate() {
            let item = object_of(&val).unwrap();
            let pickup = c
                .vm
                .space
                .alloc(pickup_cls, &format!("WillowPickup_{idx}"), None, Origin::Runtime)?;
            crate::hit::access::set(c.vm, pickup, "Inventory", Value::Object(Some(item)))?;
        }
        // Spawns a surviving droppable item without creating a WillowPickup for it.
        c.vm.call(
            from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool_no_pickup)),
                Value::Int(7),
                Value::Int(0),
                Value::Object(Some(me)),
                Value::array(vec![]),
            ],
        )?;
        // Spawns a non-droppable item and destroys it.
        let nodrop_res = c.vm.call(
            from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool_nodrop)),
                Value::Int(7),
                Value::Int(0),
                Value::Object(Some(me)),
                Value::array(vec![]),
            ],
        )?;
        let destroyed_item = object_of(&items(&nodrop_res.outs[4])[0]).unwrap();
        crate::hit::access::set(c.vm, destroyed_item, "bDeleteMe", Value::Bool(true))?;
        Ok(Value::None)
    }));
    fx.vm.call(fx.drop_loot_fn, Some(p_drop), vec![]).unwrap();
    *fx.drop_body.borrow_mut() = None;

    let d1 = observe_off_drop(&mut fx.vm, p_drop)
        .unwrap()
        .expect("completed DropLootOnDeath emits LootDrop");
    assert_eq!(d1.pools.len(), 3);
    assert!(d1.pools[0].items.iter().all(|i| i.dropped), "real WillowPickup items count as dropped");
    assert!(!d1.pools[1].items[0].dropped, "surviving item without WillowPickup must NOT count as dropped");
    assert!(!d1.pools[2].items[0].dropped, "destroyed non-droppable item must NOT count as dropped");
    let rows1 = loot_rows(&d1, "Baby.L7.1");
    assert_eq!(
        rows1,
        vec![
            ("loot.Baby.L7.1.Pool_Drop.returned".to_string(), 1.0),
            ("loot.Baby.L7.1.Pool_Drop.items".to_string(), 2.0),
            ("loot.Baby.L7.1.Pool_NoPickup.returned".to_string(), 1.0),
            ("loot.Baby.L7.1.Pool_NoPickup.items".to_string(), 1.0),
            ("loot.Baby.L7.1.Pool_NoDrop.returned".to_string(), 1.0),
            ("loot.Baby.L7.1.Pool_NoDrop.items".to_string(), 1.0),
            ("loot.Baby.L7.1.item_stage".to_string(), 7.0),
            ("loot.Baby.L7.1.pools_tried".to_string(), 3.0),
            ("loot.Baby.L7.1.items_dropped".to_string(), 2.0),
        ]
    );
    let json1 = loot_json(&d1);
    assert!(
        json1.contains("\"chance\":null,\"roll\":null"),
        "Off JSON must emit null for unobserved chance/roll, not 0.0: {json1}"
    );

    // 2. Reference mode: observe_off_drop is always a no-op.
    let mut fx_ref = OffPoolFixture::new(ParityMode::Reference);
    let p_ref = fx_ref.alloc(fx_ref.pawn_cls, "Pawn_Ref");
    crate::hit::access::set(&mut fx_ref.vm, p_ref, "GameStageForSpawnedInventory", Value::Int(6)).unwrap();
    crate::hit::access::set(&mut fx_ref.vm, p_ref, "bIsDead", Value::Bool(true)).unwrap();
    assert!(observe_off_drop(&mut fx_ref.vm, p_ref).unwrap().is_none());
}

#[test]
fn off_spawn_from_pool_rolls_back_earlier_picks_when_later_pick_fails() {
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    // A WillowWeapon subclass absent from DefStore causes pick 2's `spawn_one_pool_off` to error after pick 1 spawns.
    let broken_cls = fx
        .vm
        .space
        .classes
        .define("WillowGame.ToyBrokenWeapon", Some(fx.weapon_cls), vec![])
        .unwrap();

    let (bal_ok, _) = fx.make_balance("Bal_RollbackOk", fx.weapon_cls, false, 1, 50);
    let (bal_fail, _) = fx.make_balance("Bal_RollbackFail", broken_cls, false, 1, 50);
    // Explicitly seed `OFF_STREAM` with 0: draw 1 is 38/32767 (~0.0012 -> picks bal_ok in [0.0, 0.1]),
    // draw 2 is 7719/32767 (~0.2356 -> picks bal_fail in [0.1, 1.0]).
    *fx.vm.rng.crt(OFF_STREAM) = CrtRand::new(0);
    let e_ok = fx.pool_entry(None, Some(bal_ok), fx.init_data(0.1, None, None, 1.0), true);
    let e_fail = fx.pool_entry(None, Some(bal_fail), fx.init_data(0.9, None, None, 1.0), true);
    let pool = fx.make_pool("Pool_Rollback", fx.init_data(2.0, None, None, 1.0), vec![e_ok, e_fail], true);
    let pawn = fx.alloc(fx.pawn_cls, "Pawn_Rollback");

    let live_weapons = |vm: &mut Vm| -> Vec<ObjRef> {
        let all: Vec<ObjRef> = vm.space.heap.live(&vm.space.classes, fx.weapon_cls).collect();
        all.into_iter()
            .filter(|&o| !flag(vm, o, "bDeleteMe").unwrap_or(false))
            .collect()
    };
    assert!(live_weapons(&mut fx.vm).is_empty());

    let err = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap_err();
    assert!(
        matches!(err, VmError::Def(_)),
        "expected pick 2 spawn failure on unregistered subclass, got {err:?}"
    );
    assert_eq!(
        fx.vm.rng.crt(OFF_STREAM).draws(),
        2,
        "pick 1 must have completed (spawning WillowWeapon) and pick 2 must have been drawn before failing"
    );
    assert!(
        live_weapons(&mut fx.vm).is_empty(),
        "pick 1's spawned WillowWeapon must be destroyed on rollback when pick 2 fails"
    );
    assert!(
        observe_off_drop(&mut fx.vm, pawn).unwrap().is_none(),
        "rolled-back call must not record an OffPoolCall"
    );
}

#[test]
fn off_spawn_from_pool_cleans_up_actor_when_spawn_fails_after_insertion() {
    // HIGH 2: `actors::spawn` can fail in `after_insertion` (e.g. `PostBeginPlay`) AFTER pushing the new actor onto
    // `Actors.list`; `spawn_one_pool_off` must destroy the inserted actor before returning the error, and because
    // writes/draws occurred, `NotYet` carries `after_partial_writes`.
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    ow_world::actors::actors_of(&fx.vm).unwrap().borrow_mut().begin_play();

    let (bal_fail, _) = fx.make_balance("Bal_FailPostBegin", fx.fail_post_begin_weapon_cls, false, 1, 50);
    let pool = fx.make_pool(
        "Pool_FailPostBegin",
        fx.init_data(1.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_fail), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let pawn = fx.alloc(fx.pawn_cls, "Pawn_FailPostBegin");

    let live_weapons = |vm: &mut Vm| -> Vec<ObjRef> {
        let all: Vec<ObjRef> = vm.space.heap.live(&vm.space.classes, fx.weapon_cls).collect();
        all.into_iter()
            .filter(|&o| !flag(vm, o, "bDeleteMe").unwrap_or(false))
            .collect()
    };
    assert!(live_weapons(&mut fx.vm).is_empty());

    let err = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap_err();
    assert!(
        matches!(
            err,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotRead
                    && n.what.contains("stopped after partial writes")
                    && !n.what.contains("cleanup also failed")
        ),
        "expected NotRead with partial-writes prefix and clean rollback, got {err:?}"
    );
    assert!(
        live_weapons(&mut fx.vm).is_empty(),
        "actor inserted by actors::spawn before PostBeginPlay failed must be destroyed on rollback"
    );
}

#[test]
fn off_spawn_from_pool_counters_preflight_and_late_out_write_failure() {
    use ow_attr::registry::AttributeSystem;
    use ow_balance::types::{
        AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    };
    use ow_core::ObjectPath;
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::{ObjectSpace, Origin};
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
    use ow_vm::api::NativeCall;
    use std::sync::atomic::{AtomicU32, Ordering};

    // Part A (MED 3): real UnrealScript callers with aliased out-parameters:
    // 1. Preflight `check_out` failure on non-array `Int` out target -> 0 RNG draws, 0 spawns.
    // 2. Late `set_out` failure on `Array<WillowPickup>` out target (passes empty `check_out`, fails writing spawned
    //    `WillowWeapon`) -> spawned actor rolled back, 0 live weapons, nothing recorded in `LootState`.
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow-loot-script-out-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let core = {
        let mut t = ScriptToy::new(&[]);
        t.class("Object", 0);
        t.build()
    };
    let engine_pkg = {
        const NATIVE_FN: u32 = 0x1 | 0x2 | 0x400;
        let mut t = ScriptToy::new(&[
            "Bool", "Byte", "Int", "Float", "Name", "Object", "Array", "Struct",
        ]);
        let core_pkg = t.p.add_import("Core", "Package", 0, "Core");
        let obj = t.p.add_import("Core", "Class", core_pkg, "Object");
        let add_struct = |t: &mut ScriptToy, owner: i32, name: &str| {
            let mut e = ow_package::testkit::Export::new(t.import("ScriptStruct"), name, vec![0u8; 16]);
            e.outer = owner;
            t.p.add_export_with(e)
        };
        let add_array = |t: &mut ScriptToy, owner: i32, name: &str, elem_type: i32| {
            let array_ref = t.p.next_export() + 1;
            let inner = t.prop("Object", array_ref, name, 0, elem_type);
            let arr = t.prop("Array", owner, name, 0, inner);
            assert_eq!(arr, array_ref);
            arr
        };
        let actor = t.class("Actor", obj);
        let vec_s = add_struct(&mut t, actor, "Vector");
        t.prop("Float", vec_s, "X", 0, 0);
        t.prop("Float", vec_s, "Y", 0, 0);
        t.prop("Float", vec_s, "Z", 0, 0);
        let rot_s = add_struct(&mut t, actor, "Rotator");
        t.prop("Int", rot_s, "Pitch", 0, 0);
        t.prop("Int", rot_s, "Yaw", 0, 0);
        t.prop("Int", rot_s, "Roll", 0, 0);
        for b in [
            "bStatic", "bNoDelete", "bDeleteMe", "bPendingDelete", "bBlockActors",
            "bCollideActors", "bCollideWorld", "bCollideWhenPlacing", "bNoEncroachCheck",
            "bShouldBaseAtStartup", "bNetTemporary", "bTearOff", "bNetDirty",
        ] {
            t.prop("Bool", actor, b, 0, 0);
        }
        for by in ["Role", "RemoteRole", "Physics"] {
            t.prop("Byte", actor, by, 0, 0);
        }
        t.prop("Float", actor, "CreationTime", 0, 0);
        for o in ["WorldInfo", "Owner", "Instigator", "Base"] {
            t.prop("Object", actor, o, 0, obj);
        }
        t.prop("Struct", actor, "Location", 0, vec_s);
        t.prop("Struct", actor, "Rotation", 0, rot_s);
        for a in ["Attached", "Components", "AllComponents", "Touching", "GeneratedEvents"] {
            add_array(&mut t, actor, a, obj);
        }
        let inv = t.class("WillowInventory", actor);
        t.prop("Name", inv, "SourceDefinitionName", 0, 0);
        t.prop("Bool", inv, "bDropOnDeath", 0, 0);
        t.prop("Bool", inv, "bShopsHaveInfiniteQuantity", 0, 0);
        t.prop("Int", inv, "GameStage", 0, 0);
        t.prop("Int", inv, "AwesomeLevel", 0, 0);
        t.prop("Int", inv, "ExpLevel", 0, 0);
        t.function(inv, "SetGameStage", &[Param::new("Int", "Stage")], None, &[], &FunctionSpec::new(NATIVE_FN, "SetGameStage"), |_| None);
        t.function(inv, "SetAwesomeLevel", &[Param::new("Int", "Level")], None, &[], &FunctionSpec::new(NATIVE_FN, "SetAwesomeLevel"), |_| None);
        t.function(
            inv,
            "InitializeInventory",
            &[
                Param { type_ref: obj, ..Param::new("Object", "Bal") },
                Param { type_ref: obj, ..Param::new("Object", "Mfr") },
                Param::new("Int", "Grade"),
                Param { type_ref: obj, ..Param::new("Object", "Ctx") },
            ],
            None,
            &[],
            &FunctionSpec::new(NATIVE_FN, "InitializeInventory"),
            |_| None,
        );
        let mut empty = ow_package::testkit::ints(&[0]);
        empty.extend_from_slice(&t.none);
        t.p.add_export(actor, "Default__Actor", empty.clone());
        t.p.add_export(inv, "Default__WillowInventory", empty);
        t.build()
    };
    let wg_pkg = {
        const NATIVE_FN: u32 = 0x1 | 0x2 | 0x400;
        const SCRIPT_FN: u32 = 0x1 | 0x2 | 0x20000;
        const OUT_PARAM: u64 = 0x80 | 0x100;
        let mut t = ScriptToy::new(&["Bool", "Int", "Float", "Object", "Array"]);
        let core_pkg = t.p.add_import("Core", "Package", 0, "Core");
        let obj = t.p.add_import("Core", "Class", core_pkg, "Object");
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let actor = t.p.add_import("Core", "Class", eng, "Actor");
        let inv = t.p.add_import("Core", "Class", eng, "WillowInventory");
        let weapon = t.class("WillowWeapon", inv);
        let pickup = t.class("WillowPickup", actor);
        let item_pool = t.class("ItemPool", obj);
        let arr_inner = t.prop("Object", item_pool, "SpawnedInventory_Inner", 0, obj);
        let from_pool = t.function(
            item_pool,
            "SpawnBalancedInventoryFromPool",
            &[
                Param { type_ref: obj, ..Param::new("Object", "Definition") },
                Param::new("Int", "GameStage"),
                Param::new("Int", "AwesomeLevel"),
                Param { type_ref: obj, ..Param::new("Object", "ContextSource") },
                Param {
                    flags: OUT_PARAM,
                    type_ref: arr_inner,
                    ..Param::new("Array", "SpawnedInventory")
                },
            ],
            Some(("Bool", 0)),
            &[],
            &FunctionSpec::new(NATIVE_FN, "SpawnBalancedInventoryFromPool"),
            |_| None,
        );
        let caller = t.class("ToyOutCaller", actor);
        let bad_int = t.prop("Int", caller, "BadOutInt", 0, 0);
        let arr_ref = t.p.next_export() + 1;
        let inner = t.prop("Object", arr_ref, "OutPickups", 0, pickup);
        let out_pickups = t.prop("Array", caller, "OutPickups", 0, inner);
        assert_eq!(out_pickups, arr_ref);
        t.function(
            caller,
            "CallPreflightBad",
            &[Param { type_ref: obj, ..Param::new("Object", "Pool") }],
            None,
            &[],
            &FunctionSpec::new(SCRIPT_FN, "CallPreflightBad"),
            |f| {
                let mut a = Asm::new();
                a.stmt().class_context(item_pool, |a| {
                    a.final_function(from_pool.function, |a| {
                        a.local(f.get("Pool"));
                        a.int_const(6);
                        a.int_const(0);
                        a.self_();
                        a.instance(bad_int);
                    });
                });
                a.stmt().return_nothing();
                a.end();
                Some(a)
            },
        );
        t.function(
            caller,
            "CallLateWrongElem",
            &[Param { type_ref: obj, ..Param::new("Object", "Pool") }],
            None,
            &[],
            &FunctionSpec::new(SCRIPT_FN, "CallLateWrongElem"),
            |f| {
                let mut a = Asm::new();
                a.stmt().class_context(item_pool, |a| {
                    a.final_function(from_pool.function, |a| {
                        a.local(f.get("Pool"));
                        a.int_const(6);
                        a.int_const(0);
                        a.self_();
                        a.instance(out_pickups);
                    });
                });
                a.stmt().return_nothing();
                a.end();
                Some(a)
            },
        );
        let mut empty = ow_package::testkit::ints(&[0]);
        empty.extend_from_slice(&t.none);
        t.p.add_export(weapon, "Default__WillowWeapon", empty.clone());
        t.p.add_export(pickup, "Default__WillowPickup", empty.clone());
        t.p.add_export(caller, "Default__ToyOutCaller", empty);
        t.build()
    };
    let files: [(&str, &[u8]); 3] = [
        ("Core.upk", core.as_slice()),
        ("Engine.upk", engine_pkg.as_slice()),
        ("WillowGame.upk", wg_pkg.as_slice()),
    ];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let attrs = AttributeSystem::standard().unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), ParityMode::Off);
    let core_obj = vm.find_class("Core.Object").unwrap();
    let d = |vm: &mut Vm, n: &str, k: PropKind| PropertyDecl::new(vm.space.names.intern(n), k);
    let obj_k = PropKind::Object { class: core_obj };
    let cls_k = PropKind::Class { meta: core_obj };
    let init_data_sid = {
        let fields = vec![
            d(&mut vm, "BaseValueConstant", PropKind::Float),
            d(&mut vm, "BaseValueAttribute", obj_k.clone()),
            d(&mut vm, "InitializationDefinition", obj_k.clone()),
            d(&mut vm, "BaseValueScaleConstant", PropKind::Float),
        ];
        vm.space
            .classes
            .define_struct("Engine.AttributeInitializationDefinition.AttributeInitializationData", None, fields)
            .unwrap()
    };
    let bal_entry_sid = {
        let fields = vec![
            d(&mut vm, "ItmPoolDefinition", obj_k.clone()),
            d(&mut vm, "InvBalanceDefinition", obj_k.clone()),
            d(&mut vm, "Probability", PropKind::Struct(init_data_sid)),
            d(&mut vm, "bDropOnDeath", PropKind::Bool),
        ];
        vm.space.classes.define_struct("WillowGame.BalancedInventoryData", None, fields).unwrap()
    };
    let stage_win_sid = {
        let fields = vec![d(&mut vm, "MinGameStage", PropKind::Int), d(&mut vm, "MaxGameStage", PropKind::Int)];
        vm.space.classes.define_struct("WillowGame.StageWindow", None, fields).unwrap()
    };
    let grade_mod_sid = {
        let fields = vec![d(&mut vm, "ExpLevel", PropKind::Int), d(&mut vm, "CustomInventoryDefinition", obj_k.clone())];
        vm.space.classes.define_struct("WillowGame.GradeModifiers", None, fields).unwrap()
    };
    let grade_entry_sid = {
        let fields = vec![
            d(&mut vm, "GameStageRequirement", PropKind::Struct(stage_win_sid)),
            d(&mut vm, "MinSpawnProbabilityModifier", PropKind::Struct(init_data_sid)),
            d(&mut vm, "MaxSpawnProbabilityModifier", PropKind::Struct(init_data_sid)),
            d(&mut vm, "GradeModifiers", PropKind::Struct(grade_mod_sid)),
        ];
        vm.space.classes.define_struct("WillowGame.GradeEntry", None, fields).unwrap()
    };
    let mfr_entry_sid = {
        let fields = vec![
            d(&mut vm, "Manufacturer", obj_k.clone()),
            d(&mut vm, "Grades", PropKind::Array(Box::new(PropKind::Struct(grade_entry_sid)))),
        ];
        vm.space.classes.define_struct("WillowGame.MfrEntry", None, fields).unwrap()
    };
    let def_cls = |vm: &mut Vm, path: &str, base: ClassId, props: &[(&str, PropKind)]| {
        let decls: Vec<_> = props.iter().map(|(n, k)| d(vm, n, k.clone())).collect();
        vm.space.classes.define(path, Some(base), decls).unwrap()
    };
    let pool_cls = def_cls(
        &mut vm,
        "WillowGame.ItemPoolDefinition",
        core_obj,
        &[
            ("BalancedItems", PropKind::Array(Box::new(PropKind::Struct(bal_entry_sid)))),
            ("Quantity", PropKind::Struct(init_data_sid)),
            ("bSupportsGameStageVariance", PropKind::Bool),
            ("bEligibleForUncommonWeightMultiplier", PropKind::Bool),
            ("bShopsHaveInfiniteQuantity", PropKind::Bool),
        ],
    );
    let bal_cls = def_cls(
        &mut vm,
        "WillowGame.InventoryBalanceDefinition",
        core_obj,
        &[
            ("InventoryDefinition", obj_k.clone()),
            ("Manufacturers", PropKind::Array(Box::new(PropKind::Struct(mfr_entry_sid)))),
            ("bInterpolateExpLevel", PropKind::Bool),
            ("BaseDefinition", obj_k.clone()),
        ],
    );
    let inv_def_cls = def_cls(
        &mut vm,
        "WillowGame.InventoryDefinition",
        core_obj,
        &[
            ("InventoryClass", cls_k),
            ("bShopsHaveInfiniteQuantity", PropKind::Bool),
        ],
    );
    let mfr_cls = def_cls(&mut vm, "WillowGame.ManufacturerDefinition", core_obj, &[]);
    let actor_cls = vm.find_class("Engine.Actor").unwrap();
    let wi_cls = def_cls(
        &mut vm,
        "Engine.WorldInfo",
        actor_cls,
        &[("NetMode", PropKind::Byte { enum_: None })],
    );
    let weapon_cls = vm.find_class("WillowGame.WillowWeapon").unwrap();
    let caller_cls = vm.find_class("WillowGame.ToyOutCaller").unwrap();
    for name in ["SetGameStage", "SetAwesomeLevel", "InitializeInventory"] {
        let id = vm.find_function(&format!("Engine.WillowInventory.{name}")).unwrap();
        vm.register_native_for(
            id,
            Rc::new(move |c: &mut NativeCall<'_>| {
                if name == "SetGameStage" {
                    crate::hit::access::set(c.vm, c.this.unwrap(), "Role", Value::Byte(3))?;
                }
                Ok(Value::None)
            }),
        )
        .unwrap();
    }
    let snap = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::new(0).unwrap(),
        PlayerCount::SINGLE,
        ExpLevel::new(8),
        GameStage(6),
        AwesomeLevel::new(0),
        LevelCapUpgrades::NONE,
    )
    .unwrap();
    vm.add_service(BalanceState::new(snap)).unwrap();
    let actors = vm.add_service(ow_world::actors::Actors::new(actor_cls)).unwrap();
    let wi = vm.space.alloc(wi_cls, "WorldInfo_0", None, Origin::Runtime).unwrap();
    crate::hit::access::set(&mut vm, wi, "Role", Value::Byte(3)).unwrap();
    crate::hit::access::set(&mut vm, wi, "WorldInfo", Value::Object(Some(wi))).unwrap();
    actors.borrow_mut().place_world_info(wi).unwrap();
    vm.add_service(crate::hit::CombatState::default()).unwrap();
    enable(&mut vm).unwrap();

    let init_one = Value::structure(init_data_sid, vec![Value::Float(1.0), Value::Object(None), Value::Object(None), Value::Float(1.0)]);
    let def = vm.space.alloc(inv_def_cls, "Def_0", None, Origin::Runtime).unwrap();
    crate::hit::access::set(&mut vm, def, "InventoryClass", Value::Class(Some(weapon_cls))).unwrap();
    let mfr = vm.space.alloc(mfr_cls, "Mfr_0", None, Origin::Runtime).unwrap();
    let grade = Value::structure(
        grade_entry_sid,
        vec![
            Value::structure(stage_win_sid, vec![Value::Int(1), Value::Int(50)]),
            init_one.clone(),
            init_one.clone(),
            Value::structure(grade_mod_sid, vec![Value::Int(1), Value::Object(None)]),
        ],
    );
    let mfr_entry = Value::structure(mfr_entry_sid, vec![Value::Object(Some(mfr)), Value::array(vec![grade])]);
    let bal = vm.space.alloc(bal_cls, "Bal_0", None, Origin::Runtime).unwrap();
    crate::hit::access::set(&mut vm, bal, "InventoryDefinition", Value::Object(Some(def))).unwrap();
    crate::hit::access::set(&mut vm, bal, "Manufacturers", Value::array(vec![mfr_entry])).unwrap();
    crate::hit::access::set(&mut vm, bal, "bInterpolateExpLevel", Value::Bool(true)).unwrap();
    let entry = Value::structure(bal_entry_sid, vec![Value::Object(None), Value::Object(Some(bal)), init_one.clone(), Value::Bool(true)]);
    let pool = vm.space.alloc(pool_cls, "Pool_Out", None, Origin::Runtime).unwrap();
    crate::hit::access::set(&mut vm, pool, "Quantity", init_one).unwrap();
    crate::hit::access::set(&mut vm, pool, "BalancedItems", Value::array(vec![entry])).unwrap();
    let caller = vm.space.alloc(caller_cls, "Caller_0", None, Origin::Runtime).unwrap();

    let live_weapons = |vm: &mut Vm| -> Vec<ObjRef> {
        let all: Vec<ObjRef> = vm.space.heap.live(&vm.space.classes, weapon_cls).collect();
        all.into_iter()
            .filter(|&o| !flag(vm, o, "bDeleteMe").unwrap_or(false))
            .collect()
    };

    // 1. Preflight `check_out` failure: Int out destination fails BEFORE any RNG draw or spawn.
    let f_bad = vm.find_function("WillowGame.ToyOutCaller.CallPreflightBad").unwrap();
    let draws_before = vm.rng.crt(OFF_STREAM).draws();
    let err_pre = vm.call(f_bad, Some(caller), vec![Value::Object(Some(pool))]).unwrap_err();
    assert!(matches!(err_pre, VmError::Heap(_) | VmError::Script { .. }), "{err_pre:?}");
    assert_eq!(vm.rng.crt(OFF_STREAM).draws(), draws_before, "preflight failure draws 0 RNG");
    assert!(live_weapons(&mut vm).is_empty(), "preflight failure spawns 0 actors");

    // 2. Late `set_out` failure: `Array<WillowPickup>` accepts empty `check_out`, fails writing `WillowWeapon` ->
    //    spawned weapon is rolled back and destroyed.
    let f_late = vm.find_function("WillowGame.ToyOutCaller.CallLateWrongElem").unwrap();
    let err_late = vm.call(f_late, Some(caller), vec![Value::Object(Some(pool))]).unwrap_err();
    assert!(matches!(err_late, VmError::Heap(_) | VmError::Script { .. }), "{err_late:?}");
    assert!(live_weapons(&mut vm).is_empty(), "late set_out failure must destroy spawned WillowWeapon");
    let _ = ObjectPath::parse("WillowGame.ItemPool");
    let _ = std::fs::remove_dir_all(&dir);

    // Part B (MED 3): preserve typed `VmError::NotYet` (never flatten into `VmError::Script`) when cleanup also fails,
    // AND apply `after_partial_writes` via `Counters` when writes/draws occurred.
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let (bal_ok, _) = fx.make_balance("Bal_CleanupNotYet", fx.weapon_cls, false, 1, 50);
    let pool_ny = fx.make_pool(
        "Pool_CleanupNotYet",
        fx.init_data(1.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_ok), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let pawn = fx.alloc(fx.pawn_cls, "Pawn_CleanupNotYet");
    // Make `InitializeInventory` set `Role = 0` (so `actors::destroy` refuses cleanup) and return `NotYet::NotRead`.
    *fx.init_inv_hook.borrow_mut() = Some(Rc::new(|c: &mut NativeCall<'_>| {
        crate::hit::access::set(c.vm, c.this.unwrap(), "Role", Value::Byte(0))?;
        Err(NotYet::not_read("InitializeInventory synthetic NotRead", RECORD).into())
    }));
    let err = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool_ny)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap_err();
    *fx.init_inv_hook.borrow_mut() = None;
    assert!(
        matches!(
            err,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotRead
                    && n.what.contains("cleanup also failed")
                    && n.what.contains("stopped after partial writes")
        ),
        "cleanup failure must preserve typed NotYet + partial-writes prefix, got {err:?}"
    );
}

#[test]
fn off_ammo_drops_per_player_multiplier_pt1_pt2_pt3_and_reference_unbound() {
    use ow_balance::types::{
        AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    };

    // MED 4: Off binds `BalanceModifierDefinition.GetAmmoDropsPerPlayerMultiplier` -> 1.0 in PT1/PT2, typed NotRead
    // in PT3 (UVHM); Reference leaves it unbound.
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let pawn = fx.alloc(fx.pawn_cls, "Pawn_AmmoMult");
    let call_mult = |vm: &mut Vm, f| {
        vm.call(f, None, vec![Value::Object(Some(pawn)), Value::Int(6)])
    };

    // PT1 (Normal) -> 1.0
    assert_eq!(call_mult(&mut fx.vm, fx.ammo_mult_fn).unwrap().ret, Value::Float(1.0));

    // PT2 (TVHM) -> 1.0
    {
        let bs = fx.vm.service::<BalanceState>().unwrap();
        bs.borrow_mut().snapshot = BalanceSnapshot::new(
            Playthrough::TVHM,
            OpLevel::new(0).unwrap(),
            PlayerCount::SINGLE,
            ExpLevel::new(35),
            GameStage(35),
            AwesomeLevel::new(0),
            LevelCapUpgrades::NONE,
        )
        .unwrap();
    }
    assert_eq!(call_mult(&mut fx.vm, fx.ammo_mult_fn).unwrap().ret, Value::Float(1.0));

    // PT3 (UVHM) -> typed NotRead
    {
        let bs = fx.vm.service::<BalanceState>().unwrap();
        bs.borrow_mut().snapshot = BalanceSnapshot::new(
            Playthrough::UVHM,
            OpLevel::new(0).unwrap(),
            PlayerCount::SINGLE,
            ExpLevel::new(60),
            GameStage(60),
            AwesomeLevel::new(0),
            LevelCapUpgrades::ALL,
        )
        .unwrap();
    }
    let err = call_mult(&mut fx.vm, fx.ammo_mult_fn).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");

    // Reference mode leaves it unbound.
    let fx_ref = OffPoolFixture::new(ParityMode::Reference);
    assert!(!fx_ref.vm.is_bound(fx_ref.ammo_mult_fn), "Reference must not bind GetAmmoDropsPerPlayerMultiplier");
}

#[test]
fn off_spawn_from_pool_single_precision_multiply_before_divide_boundary() {
    // MED 5: `total * f32::from(rand) / 32_767.0` vs `total * (f32::from(rand) / 32_767.0)` 1-ULP boundary:
    // At seed = 0 (rand = 38) with total = 1.7f32, w1 = (1.7f32 * 38.0) / 32_767.0 and w2 = 1.7f32 - w1:
    // - multiply-before-divide yields r == w1 -> picks candidate 0 (`bal_first`),
    // - divide-before-multiply yields r > w1 -> would wrongly pick candidate 1 (`bal_second`).
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let (bal_first, _) = fx.make_balance("Bal_BoundaryFirst", fx.weapon_cls, false, 1, 50);
    let (bal_second, _) = fx.make_balance("Bal_BoundarySecond", fx.weapon_cls, false, 1, 50);
    let total = 1.7_f32;
    let w1 = (total * 38.0_f32) / 32_767.0_f32;
    let w2 = total - w1;
    assert_eq!(w1 + w2, total);
    assert!(total * (38.0_f32 / 32_767.0_f32) > w1, "boundary must separate the two evaluation orders");

    *fx.vm.rng.crt(OFF_STREAM) = CrtRand::new(0);
    let e0 = fx.pool_entry(None, Some(bal_first), fx.init_data(w1, None, None, 1.0), true);
    let e1 = fx.pool_entry(None, Some(bal_second), fx.init_data(w2, None, None, 1.0), true);
    let pool = fx.make_pool("Pool_Boundary", fx.init_data(1.0, None, None, 1.0), vec![e0, e1], true);
    let pawn = fx.alloc(fx.pawn_cls, "Pawn_Boundary");

    let res = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap();
    assert_eq!(res.ret, Value::Bool(true));
    let item = object_of(&items(&res.outs[4])[0]).unwrap();
    assert_eq!(
        get(&mut fx.vm, item, "InitBalance").unwrap(),
        Some(Value::Object(Some(bal_first))),
        "multiply-before-divide must pick candidate 0 at exact single-precision boundary"
    );
}

#[test]
fn off_spawn_from_pool_root_bounds_once_and_candidate_order() {
    // MED 6:
    // 1. An unusable entry (neither non-empty pool nor balance) must be skipped WITHOUT evaluating `Probability`.
    // 2. `bEligibleForUncommonWeightMultiplier` + `Weight_2_Uncommon` on a nested pool must refuse with `NotRead`
    //    BEFORE evaluating `Probability` (so a broken `Probability.BaseValueAttribute` does not mask the `NotRead`).
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let pawn = fx.alloc(fx.pawn_cls, "Pawn_Order");
    let (bal_ok, _) = fx.make_balance("Bal_OrderOk", fx.weapon_cls, false, 1, 50);

    // Broken attribute (no resolvers -> evaluation errors if ever evaluated).
    let broken_attr = fx.alloc(fx.attr_cls, "BrokenAttr");
    let bad_prob = fx.init_data(0.0, Some(broken_attr), None, 1.0);

    // 1. Unusable entry with broken `Probability` is ignored before evaluating `Probability`.
    let empty_nested = fx.make_pool("Pool_EmptyNested", fx.init_data(1.0, None, None, 1.0), vec![], true);
    let skipped_entry = fx.pool_entry(Some(empty_nested), None, bad_prob.clone(), true);
    let ok_entry = fx.pool_entry(None, Some(bal_ok), fx.init_data(1.0, None, None, 1.0), true);
    let pool_skip = fx.make_pool(
        "Pool_SkipUnusable",
        fx.init_data(1.0, None, None, 1.0),
        vec![skipped_entry, ok_entry],
        true,
    );
    let res = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool_skip)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap();
    assert_eq!(res.ret, Value::Bool(true));
    assert_eq!(items(&res.outs[4]).len(), 1);

    // 2. `bEligibleForUncommonWeightMultiplier` + `Weight_2_Uncommon` refuses BEFORE evaluating `Probability`.
    let w2 = fx.alloc(fx.init_def_cls, "Weight_2_Uncommon");
    let inner_ok = fx.make_pool(
        "Pool_InnerUncommonOrder",
        fx.init_data(1.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_ok), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let unc_entry = fx.pool_entry(Some(inner_ok), None, fx.init_data(0.0, Some(broken_attr), Some(w2), 1.0), true);
    let unc_pool = fx.make_pool("Pool_UncommonOrder", fx.init_data(1.0, None, None, 1.0), vec![unc_entry], true);
    crate::hit::access::set(&mut fx.vm, unc_pool, "bEligibleForUncommonWeightMultiplier", Value::Bool(true)).unwrap();
    let err = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(unc_pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
        "Weight_2_Uncommon refusal must happen before Probability evaluation, got {err:?}"
    );
}

#[test]
fn off_spawn_from_pool_refuses_quantity_above_10000_before_loop() {
    // MED 7: `Quantity > MAX_OFF_QUANTITY (10_000)` is refused before entering the pick loop (0 RNG draws, 0 spawns).
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let (bal_ok, _) = fx.make_balance("Bal_TooMany", fx.weapon_cls, false, 1, 50);
    let pool = fx.make_pool(
        "Pool_TooMany",
        fx.init_data(10_001.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_ok), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let pawn = fx.alloc(fx.pawn_cls, "Pawn_TooMany");
    let before = fx.vm.rng.crt(OFF_STREAM).draws();
    let err = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "expected bound error, got {err:?}");
    assert_eq!(fx.vm.rng.crt(OFF_STREAM).draws(), before, "0 RNG draws when Quantity exceeds bound");
}

#[test]
fn off_spawn_from_pool_uvhm_partial_packs_cap_without_op_and_level_above_63() {
    use ow_balance::types::{
        AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    };
    use ow_vm::api::NativeCall;

    // NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md §2.1: UVHM with partial level-cap packs (`LevelCapUpgrades::NONE`)
    // caps at `max_exp_level(NONE) == 50` with ZERO Overpower bonus (even at OP5), succeeding without `NotRead`.
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let (bal_uvhm, _) = fx.make_balance("Bal_Uvhm", fx.weapon_cls, false, 1, 90);
    let pool = fx.make_pool(
        "Pool_Uvhm",
        fx.init_data(1.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_uvhm), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let pawn = fx.alloc(fx.pawn_cls, "Pawn_Uvhm");
    crate::hit::access::set(&mut fx.vm, pawn, "GameStageForSpawnedInventory", Value::Int(72)).unwrap();

    {
        let bs = fx.vm.service::<BalanceState>().unwrap();
        bs.borrow_mut().snapshot = BalanceSnapshot::new(
            Playthrough::UVHM,
            OpLevel::new(5).unwrap(),
            PlayerCount::SINGLE,
            ExpLevel::new(72),
            GameStage(72),
            AwesomeLevel::new(0),
            LevelCapUpgrades::NONE,
        )
        .unwrap();
    }
    let spawned_stages: Rc<RefCell<Vec<i32>>> = Rc::new(RefCell::new(Vec::new()));
    let stages_ref = Rc::clone(&spawned_stages);
    *fx.init_inv_hook.borrow_mut() = Some(Rc::new(move |c: &mut NativeCall<'_>| {
        let stage = match crate::hit::access::get(c.vm, c.this.unwrap(), "GameStage")? {
            Some(Value::Int(n)) => n,
            other => panic!("expected Int GameStage, got {other:?}"),
        };
        stages_ref.borrow_mut().push(stage);
        Ok(Value::None)
    }));
    let res = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool)),
                Value::Int(72),
                Value::Int(0),
                Value::Object(Some(pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap();
    *fx.init_inv_hook.borrow_mut() = None;
    assert_eq!(res.ret, Value::Bool(true));
    assert_eq!(
        *spawned_stages.borrow(),
        vec![50],
        "UVHM with LevelCapUpgrades::NONE and OP5 must cap spawned stage at 50 with zero OP bonus"
    );

    // LOW 9: UVHM with all packs at stage 72 -> actual item level is NOT clamped to 63, and if `InitializeInventory`
    // sets `ExpLevel = 75`, `LootItem.level` reads `75` directly from the initialized item.
    {
        let bs = fx.vm.service::<BalanceState>().unwrap();
        bs.borrow_mut().snapshot = BalanceSnapshot::new(
            Playthrough::UVHM,
            OpLevel::new(0).unwrap(),
            PlayerCount::SINGLE,
            ExpLevel::new(72),
            GameStage(72),
            AwesomeLevel::new(0),
            LevelCapUpgrades::ALL,
        )
        .unwrap();
    }
    *fx.init_inv_hook.borrow_mut() = Some(Rc::new(|c: &mut NativeCall<'_>| {
        crate::hit::access::set(c.vm, c.this.unwrap(), "ExpLevel", Value::Int(75))?;
        Ok(Value::None)
    }));
    let from_pool_fn = fx.from_pool_fn;
    *fx.drop_body.borrow_mut() = Some(Rc::new(move |c: &mut NativeCall<'_>| {
        let me = c.this.unwrap();
        c.vm.call(
            from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool)),
                Value::Int(72),
                Value::Int(0),
                Value::Object(Some(me)),
                Value::array(vec![]),
            ],
        )?;
        Ok(Value::None)
    }));
    fx.vm.call(fx.drop_loot_fn, Some(pawn), vec![]).unwrap();
    *fx.drop_body.borrow_mut() = None;
    *fx.init_inv_hook.borrow_mut() = None;

    let drop = observe_off_drop(&mut fx.vm, pawn).unwrap().unwrap();
    assert_eq!(
        drop.pools[0].items[0].level, 75,
        "LootItem.level must read actual initialized ExpLevel without the Reference 63 cap"
    );
}

#[test]
fn off_spawn_failure_rolls_back_only_exact_inserted_actor_despite_callback_list_mutations() {
    use ow_vm::api::NativeCall;

    // Sol r2 HIGH 1: if PostBeginPlay destroys an earlier actor (shifting the failed inventory before the pre-spawn
    // Actors.list length) and spawns an unrelated actor before failing, rollback destroys ONLY the exact failed
    // inventory handle — never leaking it and never destroying the unrelated actor.
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    ow_world::actors::actors_of(&fx.vm).unwrap().borrow_mut().begin_play();
    let actor_cls = fx.vm.find_class("Engine.Actor").unwrap();
    let earlier = ow_world::actors::spawn(
        &mut fx.vm,
        fx.world_info,
        &ow_world::actors::SpawnRequest::new(Some(actor_cls)),
    )
    .unwrap()
    .unwrap();
    crate::hit::access::set(&mut fx.vm, earlier, "Role", Value::Byte(3)).unwrap();

    let unrelated: Rc<RefCell<Option<ObjRef>>> = Rc::new(RefCell::new(None));
    let failed_inv: Rc<RefCell<Option<ObjRef>>> = Rc::new(RefCell::new(None));
    let unrelated_ref = unrelated.clone();
    let failed_inv_ref = failed_inv.clone();
    let wi = fx.world_info;
    *fx.post_begin_hook.borrow_mut() = Some(Rc::new(move |c: &mut NativeCall<'_>| {
        let me = c.this.unwrap();
        crate::hit::access::set(c.vm, me, "Role", Value::Byte(3))?;
        *failed_inv_ref.borrow_mut() = Some(me);
        // Destroy the earlier actor so `me` shifts left in `Actors.list` before `actors_before`.
        assert!(ow_world::actors::destroy(c.vm, earlier)?);
        // Spawn an unrelated actor appended after `me`.
        let extra = ow_world::actors::spawn(
            c.vm,
            wi,
            &ow_world::actors::SpawnRequest::new(Some(actor_cls)),
        )?
        .unwrap();
        *unrelated_ref.borrow_mut() = Some(extra);
        Err(NotYet::not_read("PostBeginPlay failure after list shift", RECORD).into())
    }));

    let (bal_fail, _) = fx.make_balance("Bal_ShiftFail", fx.fail_post_begin_weapon_cls, false, 1, 50);
    let pool = fx.make_pool(
        "Pool_ShiftFail",
        fx.init_data(1.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_fail), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let pawn = fx.alloc(fx.pawn_cls, "Pawn_ShiftFail");

    let err = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");

    let failed = failed_inv.borrow().expect("PostBeginPlay must have run on the failed inventory");
    let extra = unrelated.borrow().expect("PostBeginPlay must have spawned the unrelated actor");
    assert!(flag(&mut fx.vm, failed, "bDeleteMe").unwrap(), "exact failed inventory must be destroyed");
    assert!(flag(&mut fx.vm, earlier, "bDeleteMe").unwrap(), "earlier actor destroyed by callback stays destroyed");
    assert!(!flag(&mut fx.vm, extra, "bDeleteMe").unwrap(), "unrelated actor spawned by callback must survive");
    let list = ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().to_vec();
    assert!(!list.contains(&failed), "failed inventory must not remain in Actors.list");
    assert!(list.contains(&extra), "unrelated actor must remain registered in Actors.list");
}

#[test]
fn off_spawn_from_pool_shared_pick_budget_across_nested_pools_rolls_back() {
    use ow_vm::api::NativeCall;

    // Sol r2 MED 2: two nested pools each <= 10,000 picks share a single 10,000-pick budget across the root call and
    // all recursive descendants, and budget exhaustion rolls back previously spawned actors cleanly.
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let (bal, _) = fx.make_balance("Bal_NestedBudget", fx.weapon_cls, false, 1, 50);
    let spawned_count = Rc::new(RefCell::new(0usize));
    let spawned_ref = spawned_count.clone();
    *fx.init_inv_hook.borrow_mut() = Some(Rc::new(move |_c: &mut NativeCall<'_>| {
        *spawned_ref.borrow_mut() += 1;
        Ok(Value::None)
    }));
    let inner_pool = fx.make_pool(
        "Pool_Nested6000",
        fx.init_data(6_000.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let root_pool = fx.make_pool(
        "Pool_Root2",
        fx.init_data(2.0, None, None, 1.0),
        vec![fx.pool_entry(Some(inner_pool), None, fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let pawn = fx.alloc(fx.pawn_cls, "Pawn_NestedBudget");

    let draws_before = fx.vm.rng.crt(OFF_STREAM).draws();
    let err = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(root_pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap_err();
    *fx.init_inv_hook.borrow_mut() = None;

    assert!(
        matches!(err, VmError::Script { ref message, .. } if message.contains("budget")),
        "expected shared pick budget error, got {err:?}"
    );
    // 2 root picks + 9,998 nested picks = 10,000 total picks before exhaustion on pick 10,001.
    assert_eq!(*spawned_count.borrow(), 9_998, "exact nested spawns before 10,000 shared budget exhausted");
    let live_weapons: Vec<ObjRef> = fx
        .vm
        .space
        .heap
        .live(&fx.vm.space.classes, fx.weapon_cls)
        .collect::<Vec<_>>()
        .into_iter()
        .filter(|&o| !flag(&mut fx.vm, o, "bDeleteMe").unwrap_or(false))
        .collect();
    assert!(live_weapons.is_empty(), "budget exhaustion must roll back previously spawned weapons");
    assert!(
        fx.vm.rng.crt(OFF_STREAM).draws() - draws_before <= MAX_OFF_QUANTITY as u64,
        "shared budget must cap total RNG picks at MAX_OFF_QUANTITY"
    );
}

#[test]
fn off_spawn_from_pool_rejects_fixed_array_out_arg_before_loading_pool() {
    use ow_attr::registry::AttributeSystem;
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::{ObjectSpace, Origin};
    use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};

    // Sol r2 MED 3: an addressable element of a fixed-array property (`array_dim == 2`) whose element type matches
    // `array<WillowInventory>` passes `check_out`, so `arg_out_array_dim(4)` must reject it BEFORE loading the pool
    // or starting the roll (0 loads, 0 RNG draws, 0 spawns).
    const EX_ARRAY_ELEMENT: u8 = 0x1A;
    const NATIVE_FN: u32 = 0x1 | 0x2 | 0x400;
    const SCRIPT_FN: u32 = 0x1 | 0x2 | 0x20000;
    const OUT_PARAM: u64 = 0x80 | 0x100;

    let dir = std::env::temp_dir().join(format!("ow-loot-fixed-out-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let core = {
        let mut t = ScriptToy::new(&[]);
        t.class("Object", 0);
        t.build()
    };
    let wg_pkg = {
        let mut t = ScriptToy::new(&["Bool", "Int", "Object", "Array"]);
        let core_pkg = t.p.add_import("Core", "Package", 0, "Core");
        let obj = t.p.add_import("Core", "Class", core_pkg, "Object");
        let item_pool = t.class("ItemPool", obj);
        let pool_def = t.class("ItemPoolDefinition", obj);
        let arr_inner = t.prop("Object", item_pool, "SpawnedInventory_Inner", 0, obj);
        let from_pool = t.function(
            item_pool,
            "SpawnBalancedInventoryFromPool",
            &[
                Param { type_ref: obj, ..Param::new("Object", "Definition") },
                Param::new("Int", "GameStage"),
                Param::new("Int", "AwesomeLevel"),
                Param { type_ref: obj, ..Param::new("Object", "ContextSource") },
                Param {
                    flags: OUT_PARAM,
                    type_ref: arr_inner,
                    ..Param::new("Array", "SpawnedInventory")
                },
            ],
            Some(("Bool", 0)),
            &[],
            &FunctionSpec::new(NATIVE_FN, "SpawnBalancedInventoryFromPool"),
            |_| None,
        );
        let caller = t.class("ToyFixedOutCaller", obj);
        // Fixed-size array of 2 dynamic arrays (`array_dim == 2`): `FixedOut[0]` has matching element type.
        let fixed_ref = t.p.next_export() + 1;
        let inner = t.prop("Object", fixed_ref, "FixedOut", 0, obj);
        let payload = ow_package::testkit::reflect::property_payload(
            &t.none,
            2,
            0,
            &ow_package::testkit::ints(&[inner]),
        );
        let mut exp = ow_package::testkit::Export::new(t.import("ArrayProperty"), "FixedOut", payload);
        exp.outer = caller;
        let fixed_out = t.p.add_export_with(exp);
        assert_eq!(fixed_out, fixed_ref);

        t.function(
            caller,
            "CallFixedOut",
            &[Param { type_ref: obj, ..Param::new("Object", "Pool") }],
            None,
            &[],
            &FunctionSpec::new(SCRIPT_FN, "CallFixedOut"),
            |f| {
                let mut a = Asm::new();
                a.stmt().class_context(item_pool, |a| {
                    a.final_function(from_pool.function, |a| {
                        a.local(f.get("Pool"));
                        a.int_const(6);
                        a.int_const(0);
                        a.self_();
                        a.raw(&[EX_ARRAY_ELEMENT]).int_const(0).instance(fixed_out);
                    });
                });
                a.stmt().return_nothing();
                a.end();
                Some(a)
            },
        );
        // Sol r3 MED 1: local fixed-size array of 2 dynamic arrays (`array_dim == 2`) passed as `LocalFixedOut[0]`.
        let local_fn_ref = t.p.next_export() + 3;
        let pool_param = t.prop("Object", local_fn_ref, "Pool", 0x80, obj);
        let local_fixed_ref = t.p.next_export() + 1;
        let local_inner = t.prop("Object", local_fixed_ref, "LocalFixedOut", 0, obj);
        let local_payload = ow_package::testkit::reflect::property_payload(
            &t.none,
            2,
            0,
            &ow_package::testkit::ints(&[local_inner]),
        );
        let mut local_exp = ow_package::testkit::Export::new(t.import("ArrayProperty"), "LocalFixedOut", local_payload);
        local_exp.outer = local_fn_ref;
        let local_fixed = t.p.add_export_with(local_exp);
        assert_eq!(local_fixed, local_fixed_ref);
        let mut local_body = Asm::new();
        local_body.stmt().class_context(item_pool, |a| {
            a.final_function(from_pool.function, |a| {
                a.local(pool_param);
                a.int_const(6);
                a.int_const(0);
                a.self_();
                a.raw(&[EX_ARRAY_ELEMENT]).int_const(0).local(local_fixed);
            });
        });
        local_body.stmt().return_nothing();
        local_body.end();
        let local_fn_payload = ow_package::testkit::script::function_payload(
            &mut t.p,
            Some(&local_body),
            &FunctionSpec::new(SCRIPT_FN, "CallLocalFixedOut"),
        );
        let mut local_fn_exp =
            ow_package::testkit::Export::new(t.import("Function"), "CallLocalFixedOut", local_fn_payload);
        local_fn_exp.outer = caller;
        let local_fn = t.p.add_export_with(local_fn_exp);
        assert_eq!(local_fn, local_fn_ref);
        let mut empty = ow_package::testkit::ints(&[0]);
        empty.extend_from_slice(&t.none);
        t.p.add_export(pool_def, "ToyUnloadedPool", empty);
        t.build()
    };
    let files: [(&str, &[u8]); 2] = [("Core.upk", core.as_slice()), ("WillowGame.upk", wg_pkg.as_slice())];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    enable(&mut vm).unwrap();

    let caller_cls = vm.find_class("WillowGame.ToyFixedOutCaller").unwrap();
    let caller = vm.space.alloc(caller_cls, "Caller_Fixed", None, Origin::Runtime).unwrap();
    let _pool_cls = vm.find_class("WillowGame.ItemPoolDefinition").unwrap();
    let pkg = vm
        .defs
        .code_mut()
        .1
        .load(&ow_core::PackageName::parse("WillowGame").unwrap())
        .unwrap();
    let pool_idx = vm
        .defs
        .packages()
        .shared(pkg)
        .exports
        .iter()
        .position(|e| e.name == "ToyUnloadedPool")
        .unwrap() as i32
        + 1;
    let unloaded_pool = vm.defs.handle_of_ref(&mut vm.space, pkg, pool_idx).unwrap();
    assert!(vm.defs.is_unloaded(&vm.space, unloaded_pool));

    // Warm Default__ItemPool before measuring writes so `class_context(ItemPool)` does not allocate during the call.
    let _ = vm.defs.class_default(&mut vm.space, "WillowGame.ItemPool").unwrap();
    for fn_path in [
        "WillowGame.ToyFixedOutCaller.CallFixedOut",
        "WillowGame.ToyFixedOutCaller.CallLocalFixedOut",
    ] {
        let f_call = vm.find_function(fn_path).unwrap();
        let loads_before = vm.defs.load_transitions();
        let draws_before = vm.rng.crt(OFF_STREAM).draws();
        let writes_before = vm.space.heap.committed_writes();
        let err = vm
            .call(f_call, Some(caller), vec![Value::Object(Some(unloaded_pool))])
            .unwrap_err();
        assert!(
            matches!(err, VmError::Script { ref message, .. } if message.contains("array_dim == 2")),
            "{fn_path}: expected fixed-array array_dim == 2 script error, got {err:?}"
        );
        assert!(vm.defs.is_unloaded(&vm.space, unloaded_pool), "{fn_path}: pool must remain unloaded");
        assert_eq!(vm.defs.load_transitions(), loads_before, "{fn_path}: 0 loads before rejecting fixed-array out-arg");
        assert_eq!(vm.rng.crt(OFF_STREAM).draws(), draws_before, "{fn_path}: 0 RNG draws before rejecting fixed-array out-arg");
        assert_eq!(vm.space.heap.committed_writes(), writes_before, "{fn_path}: 0 heap writes before rejecting fixed-array out-arg");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn off_spawn_from_pool_budget_rollback_unregisters_actors_when_destroyed_hits_step_limit() {
    use ow_vm::api::NativeCall;

    // Sol r3 MED 2: when pick-budget exhaustion rolls back spawned actors and `Actor.Destroy` aborts inside
    // `Destroyed()` on `VmError::StepLimit`, forced rollback teardown guarantees every rolled-back actor is
    // unregistered from `Actors` and marked destroyed.
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let (bal_weapon, _) = fx.make_balance("Bal_StepLimitDestroyed", fx.step_limit_destroyed_weapon_cls, false, 1, 50);
    let (bal_noop, _) = fx.make_balance("Bal_StepLimitNoOp", fx.non_inv_cls, false, 1, 50);
    // Each pick of `burn_pool` burns 2,000 picks with 0 spawns and 0 VM steps (`non_inv_cls` is not an inventory),
    // while picks of `bal_weapon` spawn real actors (~3 VM steps each) before the 10,000 shared pick budget exhausts.
    let burn_pool = fx.make_pool(
        "Pool_StepLimitBurn",
        fx.init_data(2_000.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_noop), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let root_pool = fx.make_pool(
        "Pool_StepLimitRoot",
        fx.init_data(20.0, None, None, 1.0),
        vec![
            fx.pool_entry(None, Some(bal_weapon), fx.init_data(1.0, None, None, 1.0), true),
            fx.pool_entry(Some(burn_pool), None, fx.init_data(1.0, None, None, 1.0), true),
        ],
        true,
    );
    let pawn = fx.alloc(fx.pawn_cls, "Pawn_StepLimitRollback");

    let spawned_actors: Rc<RefCell<Vec<ObjRef>>> = Rc::new(RefCell::new(Vec::new()));
    let spawned_ref = spawned_actors.clone();
    *fx.init_inv_hook.borrow_mut() = Some(Rc::new(move |c: &mut NativeCall<'_>| {
        spawned_ref.borrow_mut().push(c.this.unwrap());
        Ok(Value::None)
    }));

    // Plenty of steps for the handful of weapon spawns (~15-30 steps), while `Destroyed()` loops past the limit.
    *fx.vm.rng.crt(OFF_STREAM) = CrtRand::new(0);
    fx.vm.limits.step_limit = 1_000;
    let actors_before = ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().to_vec();

    let err = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(root_pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap_err();
    *fx.init_inv_hook.borrow_mut() = None;

    let spawned = spawned_actors.borrow().clone();
    assert!(!spawned.is_empty(), "at least one weapon must have spawned before pick budget exhaustion");
    assert!(
        matches!(
            err,
            VmError::Script { ref message, .. }
                if message.contains("budget")
                    && message.contains("cleanup also failed")
                    && message.contains("step limit")
        ),
        "expected budget exhaustion with step-limit cleanup-failure diagnostic when Destroyed hits StepLimit, got {err:?}"
    );
    let actors_after = ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().to_vec();
    assert_eq!(actors_after, actors_before, "every rolled-back actor must be unregistered from Actors");
    for actor in spawned {
        assert!(!actors_after.contains(&actor), "rolled-back actor {actor:?} must not remain in Actors");
        assert!(flag(&mut fx.vm, actor, "bDeleteMe").unwrap(), "rolled-back actor {actor:?} must be bDeleteMe");
        assert!(fx.vm.space.heap.get(actor).unwrap().destroyed, "rolled-back actor {actor:?} must be heap-destroyed");
    }
}

#[test]
fn off_spawn_from_pool_rejects_borrowed_loot_state_at_entry_with_zero_effects() {
    // Sol r2 MED 4: a LootState borrow already held at entry fails immediately with ServiceBorrowed("LootState")
    // before any RNG draws, loads, or actor spawns.
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let (bal_ok, _) = fx.make_balance("Bal_Borrowed", fx.weapon_cls, false, 1, 50);
    let pool = fx.make_pool(
        "Pool_Borrowed",
        fx.init_data(1.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_ok), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let pawn = fx.alloc(fx.pawn_cls, "Pawn_Borrowed");

    let draws_before = fx.vm.rng.crt(OFF_STREAM).draws();
    let writes_before = fx.vm.space.heap.committed_writes();
    let actors_before = ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().len();

    let loot_svc = fx.vm.service::<LootState>().unwrap().clone();
    let _held = loot_svc.borrow_mut();
    let err = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap_err();
    drop(_held);

    assert!(
        matches!(err, VmError::ServiceBorrowed(name) if name.ends_with("LootState")),
        "expected ServiceBorrowed ending in LootState at entry, got {err:?}"
    );
    assert_eq!(fx.vm.rng.crt(OFF_STREAM).draws(), draws_before, "0 RNG draws when LootState is borrowed at entry");
    assert_eq!(fx.vm.space.heap.committed_writes(), writes_before, "0 heap writes when LootState is borrowed at entry");
    assert_eq!(
        ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().len(),
        actors_before,
        "0 actors spawned when LootState is borrowed at entry"
    );
}

#[test]
fn observe_off_drop_preserves_completed_scopes_on_borrowed_combat_state_for_retry() {
    use ow_vm::api::NativeCall;

    // Sol r2 LOW 5: if CombatState is temporarily borrowed when `observe_off_drop` runs, completed drop scopes are NOT
    // drained prematurely and a subsequent retry succeeds and records the drop.
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let (bal_ok, _) = fx.make_balance("Bal_Retry", fx.weapon_cls, false, 1, 50);
    let pool = fx.make_pool(
        "Pool_Retry",
        fx.init_data(1.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_ok), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let pawn = fx.alloc(fx.pawn_cls, "Pawn_Retry");
    let from_pool_fn = fx.from_pool_fn;
    *fx.drop_body.borrow_mut() = Some(Rc::new(move |c: &mut NativeCall<'_>| {
        let me = c.this.unwrap();
        c.vm.call(
            from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(me)),
                Value::array(vec![]),
            ],
        )?;
        Ok(Value::None)
    }));
    fx.vm.call(fx.drop_loot_fn, Some(pawn), vec![]).unwrap();
    *fx.drop_body.borrow_mut() = None;

    // Hold a mutable borrow on CombatState so `observe_off_drop`'s `with_state` fails.
    let combat_svc = fx.vm.service::<crate::hit::CombatState>().unwrap().clone();
    let held = combat_svc.borrow_mut();
    let err = observe_off_drop(&mut fx.vm, pawn).unwrap_err();
    assert!(
        matches!(err, VmError::ServiceBorrowed("CombatState")),
        "expected ServiceBorrowed(\"CombatState\"), got {err:?}"
    );
    drop(held);

    // Retry after releasing CombatState must still find and report the completed drop.
    let drop = observe_off_drop(&mut fx.vm, pawn)
        .unwrap()
        .expect("retry after CombatState release must report the preserved drop");
    assert_eq!(drop.pawn, pawn);
    assert_eq!(drop.pools.len(), 1);
    assert_eq!(drop.pools[0].items.len(), 1);
    assert_eq!(fx.vm.service::<LootState>().unwrap().borrow().drops.len(), 1);
    assert!(
        observe_off_drop(&mut fx.vm, pawn).unwrap().is_none(),
        "second observation after successful drain returns None"
    );
}

#[test]
fn off_spawn_from_pool_rollback_cleans_base_and_attached_links_on_surviving_actors() {
    use ow_vm::api::NativeCall;

    // Sol r4 MED 1: if `InitializeInventory` bases a spawned item on a surviving live actor (and/or attaches a
    // surviving child actor to the item) and pick-budget exhaustion rolls it back, `Actor.Destroy` refuses on `Base`
    // and `teardown_for_rollback` must clean BOTH sides of the `Base`/`Attached` links before destroying the item.
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let (bal_weapon, _) = fx.make_balance("Bal_BasedRollback", fx.weapon_cls, false, 1, 50);
    let (bal_noop, _) = fx.make_balance("Bal_BasedNoOp", fx.non_inv_cls, false, 1, 50);
    let burn_pool = fx.make_pool(
        "Pool_BasedBurn",
        fx.init_data(2_000.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_noop), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let root_pool = fx.make_pool(
        "Pool_BasedRoot",
        fx.init_data(20.0, None, None, 1.0),
        vec![
            fx.pool_entry(None, Some(bal_weapon), fx.init_data(1.0, None, None, 1.0), true),
            fx.pool_entry(Some(burn_pool), None, fx.init_data(1.0, None, None, 1.0), true),
        ],
        true,
    );
    let base_pawn = fx.alloc(fx.pawn_cls, "Pawn_LiveBase");
    let attached_child = fx.alloc(fx.pawn_cls, "Pawn_AttachedChild");
    let skel_comp = fx.alloc(fx.pawn_cls, "SkelComp_Stub");
    let bone_name = fx.vm.space.names.intern("R_Weapon_Socket");

    let spawned_actors: Rc<RefCell<Vec<ObjRef>>> = Rc::new(RefCell::new(Vec::new()));
    let spawned_ref = spawned_actors.clone();
    *fx.init_inv_hook.borrow_mut() = Some(Rc::new(move |c: &mut NativeCall<'_>| {
        let item = c.this.unwrap();
        let first = spawned_ref.borrow().is_empty();
        spawned_ref.borrow_mut().push(item);
        // Base `item` on `base_pawn` (mirroring `SetBase`: `item.Base = base_pawn`, `base_pawn.Attached.push(item)`).
        crate::hit::access::set(c.vm, item, "Base", Value::Object(Some(base_pawn)))?;
        crate::hit::access::set(c.vm, item, "BaseSkelComponent", Value::Object(Some(skel_comp)))?;
        crate::hit::access::set(c.vm, item, "BaseBoneName", Value::Name(bone_name))?;
        let mut att = match get(c.vm, base_pawn, "Attached")? {
            Some(Value::Array(a)) => (*a).clone(),
            _ => Vec::new(),
        };
        att.push(Value::Object(Some(item)));
        crate::hit::access::set(c.vm, base_pawn, "Attached", Value::array(att))?;
        // On the first spawned item, also attach `attached_child` to `item` with skeletal base fields populated.
        if first {
            crate::hit::access::set(c.vm, attached_child, "Base", Value::Object(Some(item)))?;
            crate::hit::access::set(c.vm, attached_child, "BaseSkelComponent", Value::Object(Some(skel_comp)))?;
            crate::hit::access::set(c.vm, attached_child, "BaseBoneName", Value::Name(bone_name))?;
            crate::hit::access::set(c.vm, item, "Attached", Value::array(vec![Value::Object(Some(attached_child))]))?;
        }
        Ok(Value::None)
    }));

    *fx.vm.rng.crt(OFF_STREAM) = CrtRand::new(0);
    let actors_before = ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().to_vec();
    let err = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(root_pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(base_pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap_err();
    *fx.init_inv_hook.borrow_mut() = None;

    let spawned = spawned_actors.borrow().clone();
    assert!(!spawned.is_empty(), "at least one weapon must have spawned before pick budget exhaustion");
    assert!(
        matches!(err, VmError::Script { ref message, .. } if message.contains("budget") && message.contains("cleanup also failed")),
        "expected budget exhaustion with cleanup failure when Base blocked Actor.Destroy, got {err:?}"
    );
    let actors_after = ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().to_vec();
    assert_eq!(actors_after, actors_before, "every rolled-back actor must be unregistered from Actors");
    assert_eq!(
        get(&mut fx.vm, base_pawn, "Attached").unwrap(),
        Some(Value::array(vec![])),
        "surviving base's Attached array must be empty after rollback teardown"
    );
    assert_eq!(
        get(&mut fx.vm, attached_child, "Base").unwrap(),
        Some(Value::Object(None)),
        "surviving child's Base must be cleared after rollback teardown"
    );
    assert_eq!(
        get(&mut fx.vm, attached_child, "BaseSkelComponent").unwrap(),
        Some(Value::Object(None)),
        "surviving child's BaseSkelComponent must be cleared after rollback teardown"
    );
    assert_eq!(
        get(&mut fx.vm, attached_child, "BaseBoneName").unwrap(),
        Some(Value::Name(ow_object::ids::NameId::NONE)),
        "surviving child's BaseBoneName must be cleared after rollback teardown"
    );
    for actor in spawned {
        assert!(!ow_world::actors::needs_rollback_teardown(&fx.vm, actor).unwrap());
        assert_eq!(get(&mut fx.vm, actor, "Base").unwrap(), Some(Value::Object(None)));
        assert_eq!(get(&mut fx.vm, actor, "BaseSkelComponent").unwrap(), Some(Value::Object(None)));
        assert_eq!(get(&mut fx.vm, actor, "BaseBoneName").unwrap(), Some(Value::Name(ow_object::ids::NameId::NONE)));
        assert_eq!(get(&mut fx.vm, actor, "Attached").unwrap(), Some(Value::array(vec![])));
        assert!(flag(&mut fx.vm, actor, "bDeleteMe").unwrap());
        assert!(fx.vm.space.heap.get(actor).unwrap().destroyed);
    }
}

#[test]
fn off_spawn_from_pool_b_delete_me_only_cannot_bypass_rollback_teardown() {
    use ow_vm::api::NativeCall;

    // Sol r4 MED 2 (path 1 — destroy_spawned after InitializeInventory sets bDeleteMe = true without Actor.Destroy,
    // and path 2 — failed spawn after PostBeginPlay sets bDeleteMe = true without Actor.Destroy).
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let pawn = fx.alloc(fx.pawn_cls, "Pawn_DeleteMeBypass");

    // Path 1: `InitializeInventory` sets `bDeleteMe = true` (without destroying/unregistering) and fails.
    let (bal_weapon, _) = fx.make_balance("Bal_InitDeleteMe", fx.weapon_cls, false, 1, 50);
    let pool1 = fx.make_pool(
        "Pool_InitDeleteMe",
        fx.init_data(1.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_weapon), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let init_spawned: Rc<RefCell<Option<ObjRef>>> = Rc::new(RefCell::new(None));
    let init_spawned_ref = init_spawned.clone();
    *fx.init_inv_hook.borrow_mut() = Some(Rc::new(move |c: &mut NativeCall<'_>| {
        let item = c.this.unwrap();
        *init_spawned_ref.borrow_mut() = Some(item);
        crate::hit::access::set(c.vm, item, "bDeleteMe", Value::Bool(true))?;
        Err(error("synthetic InitializeInventory failure after setting bDeleteMe"))
    }));
    let actors_before = ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().to_vec();
    let err1 = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool1)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap_err();
    *fx.init_inv_hook.borrow_mut() = None;

    let item1 = init_spawned.borrow().expect("weapon spawned before InitializeInventory failed");
    assert!(
        matches!(err1, VmError::Script { ref message, .. } if message.contains("bDeleteMe")),
        "expected InitializeInventory failure with bDeleteMe teardown diagnostic, got {err1:?}"
    );
    let actors_after1 = ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().to_vec();
    assert_eq!(actors_after1, actors_before, "path 1: actor must be unregistered from Actors");
    assert!(fx.vm.space.heap.get(item1).unwrap().destroyed, "path 1: actor must be heap-destroyed");
    assert!(!ow_world::actors::needs_rollback_teardown(&fx.vm, item1).unwrap());

    // Path 2: `PostBeginPlay` sets `bDeleteMe = true` (without destroying/unregistering) and fails during spawn.
    ow_world::actors::actors_of(&fx.vm).unwrap().borrow_mut().begin_play();
    let (bal_fail_pbp, _) = fx.make_balance("Bal_PbpDeleteMe", fx.fail_post_begin_weapon_cls, false, 1, 50);
    let pool2 = fx.make_pool(
        "Pool_PbpDeleteMe",
        fx.init_data(1.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_fail_pbp), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let pbp_spawned: Rc<RefCell<Option<ObjRef>>> = Rc::new(RefCell::new(None));
    let pbp_spawned_ref = pbp_spawned.clone();
    *fx.post_begin_hook.borrow_mut() = Some(Rc::new(move |c: &mut NativeCall<'_>| {
        let actor = c.this.unwrap();
        *pbp_spawned_ref.borrow_mut() = Some(actor);
        crate::hit::access::set(c.vm, actor, "Role", Value::Byte(3))?;
        crate::hit::access::set(c.vm, actor, "bDeleteMe", Value::Bool(true))?;
        Err(error("synthetic PostBeginPlay failure after setting bDeleteMe"))
    }));
    let err2 = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool2)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap_err();
    *fx.post_begin_hook.borrow_mut() = None;

    let item2 = pbp_spawned.borrow().expect("weapon inserted before PostBeginPlay failed");
    assert!(
        matches!(err2, VmError::Script { ref message, .. } if message.contains("bDeleteMe")),
        "expected PostBeginPlay failure with bDeleteMe teardown diagnostic, got {err2:?}"
    );
    let actors_after2 = ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().to_vec();
    assert_eq!(actors_after2, actors_before, "path 2: failed-spawn actor must be unregistered from Actors");
    assert!(fx.vm.space.heap.get(item2).unwrap().destroyed, "path 2: failed-spawn actor must be heap-destroyed");
    assert!(!ow_world::actors::needs_rollback_teardown(&fx.vm, item2).unwrap());
}

#[test]
fn off_spawn_from_pool_succeeding_post_begin_play_b_delete_me_still_tears_down() {
    use ow_vm::api::NativeCall;

    // Sol r5 MED 1: if `PostBeginPlay` sets `bDeleteMe = true` (without completing `Actor.Destroy`) and returns
    // `Ok(())`, `after_insertion` returns `Ok(None)`; `spawn_tracking_inserted` preserves the inserted handle as
    // `SpawnTracked::DestroyedDuringBeginPlay(actor)` so `spawn_one_pool_off` runs `teardown_for_rollback` before
    // returning `Ok(None)`.
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    ow_world::actors::actors_of(&fx.vm).unwrap().borrow_mut().begin_play();
    let pawn = fx.alloc(fx.pawn_cls, "Pawn_SucceedingPbpDeleteMe");
    let (bal_pbp, _) = fx.make_balance("Bal_SucceedingPbpDeleteMe", fx.fail_post_begin_weapon_cls, false, 1, 50);
    let pool = fx.make_pool(
        "Pool_SucceedingPbpDeleteMe",
        fx.init_data(1.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_pbp), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );

    let pbp_spawned: Rc<RefCell<Option<ObjRef>>> = Rc::new(RefCell::new(None));
    let pbp_spawned_ref = pbp_spawned.clone();
    *fx.post_begin_hook.borrow_mut() = Some(Rc::new(move |c: &mut NativeCall<'_>| {
        let actor = c.this.unwrap();
        *pbp_spawned_ref.borrow_mut() = Some(actor);
        crate::hit::access::set(c.vm, actor, "bDeleteMe", Value::Bool(true))?;
        Ok(Value::None)
    }));

    let actors_before = ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().to_vec();
    let res = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap();
    *fx.post_begin_hook.borrow_mut() = None;

    let item = pbp_spawned.borrow().expect("weapon must have been inserted before PostBeginPlay ran");
    assert_eq!(res.outs.get(4), Some(&Value::array(vec![])), "destroyed-during-begin-play item is not returned");
    let actors_after = ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().to_vec();
    assert_eq!(actors_after, actors_before, "actor must be unregistered from Actors");
    assert!(fx.vm.space.heap.get(item).unwrap().destroyed, "actor must be marked destroyed in the heap");
    assert!(!ow_world::actors::needs_rollback_teardown(&fx.vm, item).unwrap());
}

#[test]
fn off_spawn_from_pool_rollback_cleans_base_and_attached_created_inside_destroyed() {
    use ow_vm::api::NativeCall;

    // Sol r5 MED 2 (with #899's post-Destroyed unbase landed): if a succeeding `LostChild()` callback (fired by
    // `SetOwner(None)` AFTER #899's unbase pass) creates a `Base`/`Attached` link to a surviving actor and returns
    // `Ok(())`, `Actor.Destroy` completes and marks the item destroyed (`needs_rollback_teardown == false`), yet
    // `destroy_spawned` must still invoke `unlink_base_and_attached_for_rollback` so the surviving actor's `Attached`
    // array and child's `Base` are clean.
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let (bal_weapon, _) = fx.make_balance("Bal_DestroyedLinks", fx.weapon_cls, false, 1, 50);
    let (bal_noop, _) = fx.make_balance("Bal_DestroyedLinksNoOp", fx.non_inv_cls, false, 1, 50);
    let burn_pool = fx.make_pool(
        "Pool_DestroyedLinksBurn",
        fx.init_data(2_000.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_noop), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let root_pool = fx.make_pool(
        "Pool_DestroyedLinksRoot",
        fx.init_data(20.0, None, None, 1.0),
        vec![
            fx.pool_entry(None, Some(bal_weapon), fx.init_data(1.0, None, None, 1.0), true),
            fx.pool_entry(Some(burn_pool), None, fx.init_data(1.0, None, None, 1.0), true),
        ],
        true,
    );
    let base_pawn = fx.alloc(fx.pawn_cls, "Pawn_SurvivingBase");
    let attached_child = fx.alloc(fx.pawn_cls, "Pawn_SurvivingChild");
    let skel_comp = fx.alloc(fx.pawn_cls, "SkelComp_LostChildStub");
    let bone_name = fx.vm.space.names.intern("L_Weapon_Socket");

    // Set `item.Owner = base_pawn` during `InitializeInventory` so `Actor.Destroy`'s `SetOwner(None)` calls
    // `base_pawn.LostChild(item)` AFTER `Destroyed()` and after #899's unbase pass.
    *fx.init_inv_hook.borrow_mut() = Some(Rc::new(move |c: &mut NativeCall<'_>| {
        let item = c.this.unwrap();
        crate::hit::access::set(c.vm, item, "Owner", Value::Object(Some(base_pawn)))?;
        Ok(Value::None)
    }));

    let destroyed_actors: Rc<RefCell<Vec<ObjRef>>> = Rc::new(RefCell::new(Vec::new()));
    let destroyed_ref = destroyed_actors.clone();
    fx.vm
        .override_script(
            "Engine.Actor.LostChild",
            Rc::new(move |c: &mut NativeCall<'_>| {
                let &Value::Object(Some(item)) = c.arg(0)? else {
                    return Ok(Value::None);
                };
                let first = destroyed_ref.borrow().is_empty();
                destroyed_ref.borrow_mut().push(item);
                // Create Base/Attached/BaseSkelComponent/BaseBoneName AND Touching links AFTER #899's post-Destroyed
                // unbase & check_no_live_touching pass, then return Ok(()).
                crate::hit::access::set(c.vm, item, "Base", Value::Object(Some(base_pawn)))?;
                crate::hit::access::set(c.vm, item, "BaseSkelComponent", Value::Object(Some(skel_comp)))?;
                crate::hit::access::set(c.vm, item, "BaseBoneName", Value::Name(bone_name))?;
                let mut att = match get(c.vm, base_pawn, "Attached")? {
                    Some(Value::Array(a)) => (*a).clone(),
                    _ => Vec::new(),
                };
                att.push(Value::Object(Some(item)));
                crate::hit::access::set(c.vm, base_pawn, "Attached", Value::array(att))?;
                let mut touch = match get(c.vm, base_pawn, "Touching")? {
                    Some(Value::Array(a)) => (*a).clone(),
                    _ => Vec::new(),
                };
                touch.push(Value::Object(Some(item)));
                crate::hit::access::set(c.vm, base_pawn, "Touching", Value::array(touch))?;
                crate::hit::access::set(c.vm, item, "Touching", Value::array(vec![Value::Object(Some(base_pawn))]))?;
                if first {
                    crate::hit::access::set(c.vm, attached_child, "Base", Value::Object(Some(item)))?;
                    crate::hit::access::set(c.vm, attached_child, "BaseSkelComponent", Value::Object(Some(skel_comp)))?;
                    crate::hit::access::set(c.vm, attached_child, "BaseBoneName", Value::Name(bone_name))?;
                    crate::hit::access::set(
                        c.vm,
                        item,
                        "Attached",
                        Value::array(vec![Value::Object(Some(attached_child))]),
                    )?;
                }
                Ok(Value::None)
            }),
        )
        .unwrap();

    *fx.vm.rng.crt(OFF_STREAM) = CrtRand::new(0);
    let actors_before = ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().to_vec();
    let err = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(root_pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(base_pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap_err();
    *fx.init_inv_hook.borrow_mut() = None;

    let destroyed = destroyed_actors.borrow().clone();
    assert!(!destroyed.is_empty(), "LostChild() must have run during rollback");
    assert!(
        matches!(err, VmError::Script { ref message, .. } if message.contains("budget") && !message.contains("cleanup also failed")),
        "expected clean budget exhaustion rollback after succeeding LostChild(), got {err:?}"
    );
    let actors_after = ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().to_vec();
    assert_eq!(actors_after, actors_before, "every rolled-back actor must be unregistered from Actors");
    assert_eq!(
        get(&mut fx.vm, base_pawn, "Attached").unwrap(),
        Some(Value::array(vec![])),
        "surviving base's Attached array must be empty after rollback even when LostChild() succeeded"
    );
    assert_eq!(
        get(&mut fx.vm, base_pawn, "Touching").unwrap(),
        Some(Value::array(vec![])),
        "surviving neighbor's Touching array must be empty after rollback even when LostChild() succeeded"
    );
    assert_eq!(
        get(&mut fx.vm, attached_child, "Base").unwrap(),
        Some(Value::Object(None)),
        "surviving child's Base must be cleared after rollback even when LostChild() succeeded"
    );
    assert_eq!(
        get(&mut fx.vm, attached_child, "BaseSkelComponent").unwrap(),
        Some(Value::Object(None)),
        "surviving child's BaseSkelComponent must be cleared after rollback even when LostChild() succeeded"
    );
    assert_eq!(
        get(&mut fx.vm, attached_child, "BaseBoneName").unwrap(),
        Some(Value::Name(ow_object::ids::NameId::NONE)),
        "surviving child's BaseBoneName must be cleared after rollback even when LostChild() succeeded"
    );
    for actor in destroyed {
        assert!(!ow_world::actors::needs_rollback_teardown(&fx.vm, actor).unwrap());
        assert_eq!(get(&mut fx.vm, actor, "Base").unwrap(), Some(Value::Object(None)));
        assert_eq!(get(&mut fx.vm, actor, "BaseSkelComponent").unwrap(), Some(Value::Object(None)));
        assert_eq!(get(&mut fx.vm, actor, "BaseBoneName").unwrap(), Some(Value::Name(ow_object::ids::NameId::NONE)));
        assert_eq!(get(&mut fx.vm, actor, "Attached").unwrap(), Some(Value::array(vec![])));
        assert_eq!(get(&mut fx.vm, actor, "Touching").unwrap(), Some(Value::array(vec![])));
        assert!(flag(&mut fx.vm, actor, "bDeleteMe").unwrap());
        assert!(fx.vm.space.heap.get(actor).unwrap().destroyed);
    }
}

#[test]
fn off_spawn_from_pool_rollback_cleans_touching_added_by_base_change() {
    use ow_vm::api::NativeCall;

    // Sol r6 MED 1 (forced-rollback path): when `BaseChange()` during `#899`'s unbase adds a reciprocal `Touching`
    // contact with a surviving neighbor, `check_no_live_touching` rejects `Actor.Destroy` and `destroy_spawned` falls
    // back to `teardown_for_rollback`, which must clear `Touching` on both the surviving neighbor and rolled-back item.
    let mut fx = OffPoolFixture::new(ParityMode::Off);
    let (bal_weapon, _) = fx.make_balance("Bal_BaseChangeTouch", fx.weapon_cls, false, 1, 50);
    let (bal_noop, _) = fx.make_balance("Bal_BaseChangeTouchNoOp", fx.non_inv_cls, false, 1, 50);
    let burn_pool = fx.make_pool(
        "Pool_BaseChangeTouchBurn",
        fx.init_data(2_000.0, None, None, 1.0),
        vec![fx.pool_entry(None, Some(bal_noop), fx.init_data(1.0, None, None, 1.0), true)],
        true,
    );
    let root_pool = fx.make_pool(
        "Pool_BaseChangeTouchRoot",
        fx.init_data(20.0, None, None, 1.0),
        vec![
            fx.pool_entry(None, Some(bal_weapon), fx.init_data(1.0, None, None, 1.0), true),
            fx.pool_entry(Some(burn_pool), None, fx.init_data(1.0, None, None, 1.0), true),
        ],
        true,
    );
    let base_pawn = fx.alloc(fx.pawn_cls, "Pawn_BaseChangeNeighbor");

    let spawned_actors: Rc<RefCell<Vec<ObjRef>>> = Rc::new(RefCell::new(Vec::new()));
    let spawned_ref = spawned_actors.clone();
    *fx.init_inv_hook.borrow_mut() = Some(Rc::new(move |c: &mut NativeCall<'_>| {
        let item = c.this.unwrap();
        spawned_ref.borrow_mut().push(item);
        crate::hit::access::set(c.vm, item, "Role", Value::Byte(3))?;
        crate::hit::access::set(c.vm, item, "Base", Value::Object(Some(base_pawn)))?;
        let mut att = match get(c.vm, base_pawn, "Attached")? {
            Some(Value::Array(a)) => (*a).clone(),
            _ => Vec::new(),
        };
        att.push(Value::Object(Some(item)));
        crate::hit::access::set(c.vm, base_pawn, "Attached", Value::array(att))?;
        Ok(Value::None)
    }));

    let base_change_ran: Rc<RefCell<usize>> = Rc::new(RefCell::new(0));
    let bc_ref = base_change_ran.clone();
    fx.vm
        .override_script(
            "Engine.Actor.BaseChange",
            Rc::new(move |c: &mut NativeCall<'_>| {
                let item = c.this.unwrap();
                *bc_ref.borrow_mut() += 1;
                let mut touch = match get(c.vm, base_pawn, "Touching")? {
                    Some(Value::Array(a)) => (*a).clone(),
                    _ => Vec::new(),
                };
                touch.push(Value::Object(Some(item)));
                crate::hit::access::set(c.vm, base_pawn, "Touching", Value::array(touch))?;
                crate::hit::access::set(c.vm, item, "Touching", Value::array(vec![Value::Object(Some(base_pawn))]))?;
                Ok(Value::None)
            }),
        )
        .unwrap();

    *fx.vm.rng.crt(OFF_STREAM) = CrtRand::new(0);
    let actors_before = ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().to_vec();
    let err = fx
        .vm
        .call(
            fx.from_pool_fn,
            None,
            vec![
                Value::Object(Some(root_pool)),
                Value::Int(6),
                Value::Int(0),
                Value::Object(Some(base_pawn)),
                Value::array(vec![]),
            ],
        )
        .unwrap_err();
    *fx.init_inv_hook.borrow_mut() = None;

    let spawned = spawned_actors.borrow().clone();
    assert!(!spawned.is_empty(), "at least one weapon must have spawned before pick budget exhaustion");
    assert!(*base_change_ran.borrow() > 0, "BaseChange() must have run during Actor.Destroy unbase");
    assert!(
        matches!(err, VmError::Script { ref message, .. } if message.contains("budget") && message.contains("untouch routine")),
        "expected budget exhaustion with untouch refusal triggering forced rollback, got {err:?}"
    );
    let actors_after = ow_world::actors::actors_of(&fx.vm).unwrap().borrow().list().to_vec();
    assert_eq!(actors_after, actors_before, "every rolled-back actor must be unregistered from Actors");
    assert_eq!(
        get(&mut fx.vm, base_pawn, "Attached").unwrap(),
        Some(Value::array(vec![])),
        "surviving neighbor's Attached array must be empty after forced rollback"
    );
    assert_eq!(
        get(&mut fx.vm, base_pawn, "Touching").unwrap(),
        Some(Value::array(vec![])),
        "surviving neighbor's Touching array must be empty after forced rollback"
    );
    for actor in spawned {
        assert!(!ow_world::actors::needs_rollback_teardown(&fx.vm, actor).unwrap());
        assert_eq!(get(&mut fx.vm, actor, "Touching").unwrap(), Some(Value::array(vec![])));
        assert!(flag(&mut fx.vm, actor, "bDeleteMe").unwrap());
        assert!(fx.vm.space.heap.get(actor).unwrap().destroyed);
    }
}
