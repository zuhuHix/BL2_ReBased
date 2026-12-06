//! Tests of the down state's natives and the currency on the invented packages of `crate::run::fixture` (AGENTS.md
//! rule 9).

use ow_core::ParityMode;
use ow_object::value::Value;

use super::*;
use crate::run::tests::{fresh, make};

fn native(vm: &mut Vm, path: &str, this: Option<ObjRef>, args: Vec<Value>) -> Value {
    let f = vm.find_function(path).unwrap();
    vm.call(f, Some(this.unwrap()), args).unwrap().ret
}

#[test]
fn off_mode_keeps_the_first_reason_of_an_injury_and_drops_one_for_a_healthy_pawn() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let pawn = make(vm, "WillowGame.WillowAIPawn");
    let set_reason = |vm: &mut Vm, r: u8| {
        native(
            vm,
            "WillowGame.WillowPawn.SetSecondWindReason",
            Some(pawn),
            vec![Value::Byte(r)],
        )
    };
    set_reason(vm, 2);
    assert_eq!(
        get(vm, pawn, "SecondWindReason").unwrap(),
        Some(Value::Byte(0)),
        "a healthy pawn: lost"
    );
    set(vm, pawn, "bIsInjured", Value::Bool(true)).unwrap();
    set_reason(vm, 1);
    set_reason(vm, 3);
    assert_eq!(
        get(vm, pawn, "SecondWindReason").unwrap(),
        Some(Value::Byte(1)),
        "the first reason wins"
    );
    native(
        vm,
        "WillowGame.WillowPawn.ClearSecondWindReason",
        Some(pawn),
        Vec::new(),
    );
    assert_eq!(
        get(vm, pawn, "SecondWindReason").unwrap(),
        Some(Value::Byte(0))
    );
    let events = crate::hit::with_state(vm, |s| s.events.clone()).unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| e.starts_with("SetSecondWindReason"))
            .count(),
        3,
        "each call is logged"
    );
}

#[test]
fn reference_mode_stores_the_reason_as_the_cxx_does() {
    let (mut run, _dir) = fresh(ParityMode::Reference);
    let vm = &mut run.world().vm;
    let pawn = make(vm, "WillowGame.WillowAIPawn");
    native(
        vm,
        "WillowGame.WillowPawn.SetSecondWindReason",
        Some(pawn),
        vec![Value::Byte(2)],
    );
    native(
        vm,
        "WillowGame.WillowPawn.SetSecondWindReason",
        Some(pawn),
        vec![Value::Byte(4)],
    );
    assert_eq!(
        get(vm, pawn, "SecondWindReason").unwrap(),
        Some(Value::Byte(4))
    );
}

#[test]
fn an_ai_pawn_is_injured_by_its_own_byte_in_off_mode() {
    for (mode, expected) in [(ParityMode::Off, true), (ParityMode::Reference, false)] {
        let (mut run, _dir) = fresh(mode);
        let vm = &mut run.world().vm;
        let pawn = make(vm, "WillowGame.WillowAIPawn");
        assert!(!is_injured(vm, pawn).unwrap());
        set(vm, pawn, "bInjured", Value::Byte(1)).unwrap();
        assert_eq!(is_injured(vm, pawn).unwrap(), expected, "{mode:?}");
        let player = make(vm, "WillowGame.WillowPlayerPawn");
        set(vm, player, "bIsInjured", Value::Bool(true)).unwrap();
        assert_eq!(
            native(vm, "Engine.Pawn.IsInjured", Some(player), Vec::new()),
            Value::Bool(true)
        );
    }
}

#[test]
fn a_pawn_is_dead_by_its_deletion_or_dead_flag_in_off_and_unbound_in_reference() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let pawn = make(vm, "WillowGame.WillowPlayerPawn");
    let dead = |vm: &mut Vm| native(vm, "Engine.Pawn.IsDead", Some(pawn), Vec::new());
    assert_eq!(dead(vm), Value::Bool(false));
    set(vm, pawn, "bIsInjured", Value::Bool(true)).unwrap();
    assert_eq!(dead(vm), Value::Bool(false), "a downed pawn is not dead");
    set(vm, pawn, "bIsDead", Value::Bool(true)).unwrap();
    assert_eq!(dead(vm), Value::Bool(true));
    set(vm, pawn, "bIsDead", Value::Bool(false)).unwrap();
    set(vm, pawn, "bDeleteMe", Value::Bool(true)).unwrap();
    assert_eq!(dead(vm), Value::Bool(true), "a deleted actor is dead");
    // Reference: the C++ binds no IsDead, so the stub policy answers (R3).
    let (mut run, _dir) = fresh(ParityMode::Reference);
    let vm = &mut run.world().vm;
    let f = vm.find_function("Engine.Pawn.IsDead").unwrap();
    let key = vm.function(f).and_then(|d| d.native_key.clone()).unwrap();
    assert!(!vm.has_native(&key), "Reference binds none");
}

#[test]
fn the_currency_is_added_within_its_caps_and_never_below_zero() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let info = make(vm, "WillowGame.WillowPlayerReplicationInfo");
    let add = |vm: &mut Vm, ty: u8, delta: i32| {
        native(
            vm,
            "WillowGame.WillowPlayerReplicationInfo.AddCurrencyOnHand",
            Some(info),
            vec![Value::Byte(ty), Value::Int(delta)],
        );
    };
    let on_hand = |vm: &mut Vm, ty: u8| {
        native(
            vm,
            "WillowGame.WillowPlayerReplicationInfo.GetCurrencyOnHand",
            Some(info),
            vec![Value::Byte(ty)],
        )
    };
    add(vm, 0, 3000);
    add(vm, 0, -500);
    assert_eq!(on_hand(vm, 0), Value::Int(2500));
    add(vm, 0, -9000);
    assert_eq!(on_hand(vm, 0), Value::Int(0), "never below 0");
    add(vm, 1, 900);
    assert_eq!(
        on_hand(vm, 1),
        Value::Int(ERIDIUM_CAP as i32),
        "Eridium caps at 500"
    );
    add(vm, 5, 5000);
    assert_eq!(on_hand(vm, 5), Value::Int(OTHER_CAP as i32));
    add(vm, 3, 7);
    assert_eq!(
        on_hand(vm, 3),
        Value::Int(0),
        "golden keys are not counted here"
    );
    set_currency_on_hand(vm, info, 0, CREDITS_CAP - 1).unwrap();
    add(vm, 0, 10);
    assert_eq!(currency_on_hand(vm, info, 0).unwrap(), CREDITS_CAP);
    assert!(
        set_currency_on_hand(vm, info, 13, 1).is_err(),
        "outside the table"
    );
    assert_eq!(currency_on_hand(vm, info, 13).unwrap(), 0);
}

#[test]
fn can_target_and_the_revive_percentage() {
    // Reference keeps down.rs's lenient stand-ins unchanged.
    {
        let (mut run, _dir) = fresh(ParityMode::Reference);
        let vm = &mut run.world().vm;
        let pawn = make(vm, "WillowGame.WillowAIPawn");
        native(
            vm,
            "Engine.Actor.SetCanTarget",
            Some(pawn),
            vec![Value::Bool(true)],
        );
        assert_eq!(
            native(vm, "Engine.Actor.CanTarget", Some(pawn), Vec::new()),
            Value::Bool(true)
        );
        let player = make(vm, "WillowGame.WillowPlayerPawn");
        native(
            vm,
            "WillowGame.WillowPawn.SetRevivePct",
            Some(player),
            vec![Value::Float(0.5)],
        );
        assert_eq!(
            native(
                vm,
                "WillowGame.WillowPawn.GetRevivePct",
                Some(player),
                Vec::new()
            ),
            Value::Float(0.0),
            "no info: dropped"
        );
        let info = make(vm, "WillowGame.WillowPlayerReplicationInfo");
        set(
            vm,
            player,
            "PlayerReplicationInfo",
            Value::Object(Some(info)),
        )
        .unwrap();
        native(
            vm,
            "WillowGame.WillowPawn.SetRevivePct",
            Some(player),
            vec![Value::Float(0.5)],
        );
        assert_eq!(
            native(
                vm,
                "WillowGame.WillowPawn.GetRevivePct",
                Some(player),
                Vec::new()
            ),
            Value::Float(0.5)
        );
    }

    // Off binds crate::second_wind's strict rules via go_down::register: SetCanTarget writes bCanTarget cleanly,
    // SetRevivePct(-1.0) on Second Wind exit commits without headless opt-in, and non-authority upward write commits.
    {
        let (mut run, _dir) = fresh(ParityMode::Off);
        let vm = &mut run.world().vm;
        let pawn = make(vm, "WillowGame.WillowAIPawn");
        native(
            vm,
            "Engine.Actor.SetCanTarget",
            Some(pawn),
            vec![Value::Bool(true)],
        );
        assert_eq!(
            native(vm, "Engine.Actor.CanTarget", Some(pawn), Vec::new()),
            Value::Bool(true)
        );
        // Strict Off SetCanTarget rejects a non-bool argument (unlike Reference's lenient arg_truth).
        let f_ct = vm.find_function("Engine.Actor.SetCanTarget").unwrap();
        assert!(matches!(
            vm.call(f_ct, Some(pawn), vec![Value::Int(1)]),
            Err(ow_vm::error::VmError::Script { .. })
        ));

        let player = make(vm, "WillowGame.WillowPlayerPawn");
        native(
            vm,
            "WillowGame.WillowPawn.SetRevivePct",
            Some(player),
            vec![Value::Float(0.5)],
        );
        assert_eq!(
            native(
                vm,
                "WillowGame.WillowPawn.GetRevivePct",
                Some(player),
                Vec::new()
            ),
            Value::Float(0.0),
            "no info: dropped"
        );
        let info = make(vm, "WillowGame.WillowPlayerReplicationInfo");
        set(
            vm,
            player,
            "PlayerReplicationInfo",
            Value::Object(Some(info)),
        )
        .unwrap();
        native(
            vm,
            "WillowGame.WillowPawn.SetRevivePct",
            Some(player),
            vec![Value::Float(-1.0)],
        );
        assert_eq!(
            native(
                vm,
                "WillowGame.WillowPawn.GetRevivePct",
                Some(player),
                Vec::new()
            ),
            Value::Float(-1.0)
        );
        // Non-authority (default Role = 0) upward write commits; authority upward write requires headless opt-in.
        native(
            vm,
            "WillowGame.WillowPawn.SetRevivePct",
            Some(player),
            vec![Value::Float(0.5)],
        );
        assert_eq!(
            native(
                vm,
                "WillowGame.WillowPawn.GetRevivePct",
                Some(player),
                Vec::new()
            ),
            Value::Float(0.5)
        );
    }
}

#[test]
fn a_player_pawn_prepared_for_the_down_state_has_the_world_and_its_info() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    run.apply("player:8");
    let player = run.player(0).unwrap();
    let vm = &mut run.world().vm;
    set(vm, player.pawn, "WorldInfo", Value::Object(None)).unwrap();
    prepare_player_pawn(vm, player.pawn).unwrap();
    let world = crate::hit::with_state(vm, |s| s.world).unwrap();
    assert_eq!(object(vm, player.pawn, "WorldInfo").unwrap(), world);
    let info = object(vm, player.controller, "PlayerReplicationInfo").unwrap();
    assert_eq!(
        object(vm, player.pawn, "PlayerReplicationInfo").unwrap(),
        info
    );
}

#[test]
fn attribute_currency_bridge_refuses_unrepresented_keys_only_in_off_mode() {
    use ow_attr::api::{AttrError, AttrWorld};
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut run, _dir) = fresh(mode);
        let vm = &mut run.world().vm;
        let info = make(vm, "WillowGame.WillowPlayerReplicationInfo");
        // The Reference stand-in remains zero even if the synthetic currency slot is nonzero.
        set_currency_on_hand(vm, info, 3, 17).unwrap();
        assert_eq!(currency_on_hand(vm, info, 3).unwrap(), 0);
        let got = AttrWorld::currency_on_hand(vm, info, 3);
        if mode == ParityMode::Off {
            assert!(matches!(got, Err(AttrError::NotYet(n)) if n.missing == ow_core::Missing::NotRead));
        } else {
            assert_eq!(got.unwrap(), 0);
        }
        set_currency_on_hand(vm, info, 0, 29).unwrap();
        assert_eq!(AttrWorld::currency_on_hand(vm, info, 0).unwrap(), 29);
        assert_eq!(AttrWorld::currency_on_hand(vm, info, 13).unwrap(), 0);
    }
}

#[test]
fn set_currency_on_hand_caps_above_keeps_negatives_and_is_off_only() {
    use ow_attr::api::AttrWorld;
    // Off mode: bound; caps above without clamping negative up to 0; ignores golden keys (3) and >12.
    {
        let (mut run, _dir) = fresh(ParityMode::Off);
        let vm = &mut run.world().vm;
        let info = make(vm, "WillowGame.WillowPlayerReplicationInfo");
        let set_c = |vm: &mut Vm, ty: u8, amount: i32| {
            native(
                vm,
                "WillowGame.WillowPlayerReplicationInfo.SetCurrencyOnHand",
                Some(info),
                vec![Value::Byte(ty), Value::Int(amount)],
            );
        };
        set_c(vm, 0, 123_456_789);
        assert_eq!(currency_on_hand(vm, info, 0).unwrap(), CREDITS_CAP);
        set_c(vm, 1, 900);
        assert_eq!(currency_on_hand(vm, info, 1).unwrap(), ERIDIUM_CAP);
        set_c(vm, 4, 2_000);
        assert_eq!(currency_on_hand(vm, info, 4).unwrap(), OTHER_CAP);
        set_c(vm, 0, -25);
        assert_eq!(currency_on_hand(vm, info, 0).unwrap(), -25, "SetCurrencyOnHand preserves negative amounts");
        set_c(vm, 3, 77);
        assert_eq!(currency_on_hand(vm, info, 3).unwrap(), 0, "golden keys ignored");
        set_c(vm, 13, 77);
        assert_eq!(currency_on_hand(vm, info, 13).unwrap(), 0, "out-of-range ignored");
        AttrWorld::check_currency_write(vm, info, 0, true).unwrap();
        AttrWorld::check_currency_write(vm, info, 3, false).unwrap();
        assert!(matches!(
            AttrWorld::check_currency_write(vm, info, 3, true),
            Err(ow_attr::api::AttrError::NotYet(n)) if n.missing == ow_core::Missing::NotPorted
        ));
        AttrWorld::set_currency_on_hand(vm, info, 0, 500).unwrap();
        assert_eq!(currency_on_hand(vm, info, 0).unwrap(), 500);
    }
    // Reference mode: SetCurrencyOnHand is not bound (Reference parity unchanged).
    {
        let (mut run, _dir) = fresh(ParityMode::Reference);
        let vm = &mut run.world().vm;
        let f = vm
            .find_function("WillowGame.WillowPlayerReplicationInfo.SetCurrencyOnHand")
            .unwrap();
        let key = vm.function(f).and_then(|d| d.native_key.clone()).unwrap();
        assert!(!vm.has_native(&key), "Reference leaves SetCurrencyOnHand unbound");
    }
}
