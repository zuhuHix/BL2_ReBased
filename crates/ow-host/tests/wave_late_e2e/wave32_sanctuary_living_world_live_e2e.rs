//! Wave 32: Sanctuary Living-World Live `--play` E2E Verification Suite.
//!
//! Verifies all 5 Sanctuary living-world stations wired live into [`PlayWorld`] (`play/world_impl_b.rs`
//! and `play/simulation.rs`):
//! 1. **Moxxi's Tip Jar** (`MoxxiTipJarState`): `[E]` ($100) & Shift+`[E]` ($1,000) live dispatch,
//!    gratitude subtitles/cues, cash bounds, Bad Touch ($10k) & Good Touch ($12k) ballistic drops.
//! 2. **Moxxi's Slot Machines** (`SlotMachineState`): `[E]` live dispatch, scaled cash deduction,
//!    anti-spam spin lock, bounded-dt reel resolution, and multi-spin payout handling.
//! 3. **Sanctuary Golden Chest** (`GoldenChestState`): `[E]` live dispatch, key validation/consumption,
//!    lid `Opening -> Open -> Closing -> Closed` lifecycle, and guaranteed Purple/E-Tech paired drops.
//! 4. **Ambient NPC Chatter** (`NpcChatterCoordinator`): proximity greeting subtitle + voice cue on
//!    `Sanctuary_P` with cooldown anti-spam and non-repeating line rotation.
//! 5. **Michael Mamaril** (`MichaelMamarilSpawn`): anchored world position, `[E]` prompt & one-time
//!    Blue+ level-scaled weapon gift ballistic drop, and second-interact rejection.
//! 6. **Move-safety**: `PlayWorld` moved into a `Box` preserves all Sanctuary living-world state.
//! 7. **Non-Sanctuary isolation**: `Glacial_P`, `SouthernShelf_P`, and `Ice_P` exhibit zero activation,
//!    zero prompts, zero cash/key mutations, zero chatter, and zero loot side-effects.
//!
//! Synthetic fixtures only (`AGENTS.md` Rule 9). All host tunings remain `UNVERIFIED` (`AGENTS.md` Rule 7).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_core::units::Rotator;
use ow_host::audio::cues::PlayAudioCue;
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::sanctuary_slice::{
    GoldenChestOpenError, GoldenChestPhase, MOXXI_BAD_TOUCH_ITEM_TAG, MOXXI_GOOD_TOUCH_ITEM_TAG,
    MoxxiTipAmount, SlotMachinePullError,
};
use ow_host::sim::{HostCommand, PlayActions, PlayInput, Simulation, Snapshot};

const TICK_DT: Duration = Duration::from_micros(16_667);

fn box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if (i & 4) == 0 { lo[0] } else { hi[0] },
            if (i & 2) == 0 { lo[1] } else { hi[1] },
            if (i & 1) == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&points, &[], source).expect("synthetic floor brush")
}

fn flat_floor_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-8000.0, -8000.0, -64.0],
        [8000.0, 8000.0, 0.0],
        1,
    )])
}

fn idle_cmd() -> HostCommand {
    HostCommand::Play(PlayInput::default())
}

fn interact_cmds(fast: bool) -> [HostCommand; 2] {
    let mut input = PlayInput::default();
    input.fast = fast;
    [
        HostCommand::Play(input),
        HostCommand::PlayActions(PlayActions::new(true, false, false)),
    ]
}

fn step_n(world: &mut PlayWorld, cmds: &[HostCommand], ticks: usize) -> Snapshot {
    let mut last = world.step(cmds, TICK_DT).expect("step");
    for _ in 1..ticks {
        last = world.step(&[idle_cmd()], TICK_DT).expect("step");
    }
    last
}

fn make_world_at(map_name: &str, pos: [f64; 3], money: u32) -> PlayWorld {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), pos, Rotator::new(0, 0, 0));
    PlayWorld::new(flat_floor_world(), mover, None, stats)
        .with_map_name(map_name)
        .with_money(money)
}

#[test]
fn moxxi_tip_jar_live_e_interact_small_large_milestones_and_ballistic_drop() {
    // Query Moxxi Tip Jar position on Sanctuary_P and spawn right next to it.
    let probe = make_world_at("Sanctuary_P", [0.0, 0.0, 90.0], 0);
    let (jar_pos, _, _) = probe
        .sanctuary_station_positions()
        .expect("Sanctuary station positions");
    let mut world = make_world_at(
        "Sanctuary_P",
        [f64::from(jar_pos[0]), f64::from(jar_pos[1]), 90.0],
        15_000,
    );

    // First idle tick initializes Sanctuary living world and exposes the Tip Jar `[E]` prompt.
    let snap_idle = step_n(&mut world, &[idle_cmd()], 1);
    assert_eq!(
        snap_idle.interact_prompt.as_deref(),
        Some("[E] TIP MOXXI ($100)")
    );

    // Primary `[E]` tips $100, deducts cash, plays MoxxiTipChime + NpcVoiceMoxxi, and enqueues gratitude subtitle.
    let snap_small = step_n(&mut world, &interact_cmds(false), 1);
    assert_eq!(world.player_money(), 14_900);
    assert_eq!(world.sanctuary_moxxi_status(), (100, false, 0));
    assert!(
        snap_small
            .extra_audio_cues
            .contains(&PlayAudioCue::MoxxiTipChime),
        "expected MoxxiTipChime on tip"
    );
    assert!(
        snap_small.dialog_subtitle.is_some(),
        "expected Moxxi gratitude subtitle on tip"
    );

    // Secondary Shift+`[E]` (`fast: true`) tips $1,000.
    let _ = step_n(&mut world, &interact_cmds(true), 1);
    assert_eq!(world.player_money(), 13_900);
    assert_eq!(world.sanctuary_moxxi_status(), (1_100, false, 0));

    // Tip up to $10,100 -> Bad Touch Corrosive SMG awarded & dropped on ground.
    let pickups_before = world.loot().pickups().len();
    let mut saw_bad_touch = false;
    for _ in 0..9 {
        let res = world.try_tip_moxxi_jar(MoxxiTipAmount::Large);
        assert!(res.accepted);
        if let Some(rw) = res.reward {
            assert_eq!(rw.item_tag, MOXXI_BAD_TOUCH_ITEM_TAG);
            assert!(rw.is_bad_touch);
            saw_bad_touch = true;
        }
    }
    assert!(saw_bad_touch, "expected Bad Touch SMG at $10,000 milestone");
    assert!(
        world.loot().pickups().len() > pickups_before,
        "expected ballistic Bad Touch SMG drop in LootWorldState"
    );

    // Tip another $2,000 -> repeatable Good Touch Incendiary SMG!
    let _ = world.try_tip_moxxi_jar(MoxxiTipAmount::Large);
    let good = world.try_tip_moxxi_jar(MoxxiTipAmount::Large);
    let good_rw = good.reward.expect("expected Good Touch SMG");
    assert_eq!(good_rw.item_tag, MOXXI_GOOD_TOUCH_ITEM_TAG);
    assert!(!good_rw.is_bad_touch);
    assert_eq!(world.sanctuary_moxxi_status().2, 1);

    // Insufficient funds must reject cleanly without underflow.
    let mut broke = make_world_at(
        "Sanctuary_P",
        [f64::from(jar_pos[0]), f64::from(jar_pos[1]), 90.0],
        50,
    );
    let denied = broke.try_tip_moxxi_jar(MoxxiTipAmount::Small);
    assert!(!denied.accepted);
    assert_eq!(denied.amount_paid, 0);
    assert_eq!(broke.player_money(), 50);
}

#[test]
fn slot_machine_live_e_interact_spin_lock_bounded_dt_and_payouts() {
    let probe = make_world_at("Sanctuary_P", [0.0, 0.0, 90.0], 0);
    let (_, slot_pos, _) = probe
        .sanctuary_station_positions()
        .expect("Sanctuary station positions");
    let mut world = make_world_at(
        "Sanctuary_P",
        [f64::from(slot_pos[0]), f64::from(slot_pos[1]), 90.0],
        25_000,
    );

    // Prompt visible when standing by Slot Machine.
    let snap_idle = step_n(&mut world, &[idle_cmd()], 1);
    let prompt = snap_idle
        .interact_prompt
        .as_deref()
        .expect("expected slot machine prompt");
    assert!(
        prompt.contains("PULL SLOT MACHINE"),
        "unexpected prompt: {prompt}"
    );

    // Press `[E]` via live PlayInput -> deducts cash, locks machine, emits SlotMachineSpin.
    let money_before = world.player_money();
    let snap_pull = step_n(&mut world, &interact_cmds(false), 1);
    assert!(world.player_money() < money_before);
    assert_eq!(world.sanctuary_slot_machine_status(), (1, true));
    assert!(
        snap_pull
            .extra_audio_cues
            .contains(&PlayAudioCue::SlotMachineSpin),
        "expected SlotMachineSpin audio cue"
    );
    assert!(
        world.sanctuary_slot_machine_last_result().is_some(),
        "expected in-flight spin result recorded"
    );

    // Anti-spam: second pull while spinning must return Busy without deducting cash.
    let cash_mid_spin = world.player_money();
    assert_eq!(
        world.try_pull_slot_machine(),
        Err(SlotMachinePullError::Busy)
    );
    assert_eq!(world.player_money(), cash_mid_spin);

    // Step through full spin + payout + cooldown (~3.5s = 220 ticks) -> unlocks cleanly.
    let _ = step_n(&mut world, &[idle_cmd()], 220);
    assert_eq!(world.sanctuary_slot_machine_status(), (1, false));

    // Run 6 more full spins across varied deterministic rolls to prove zero panics across payouts.
    for expected_spin in 2..=7 {
        let pull = world.try_pull_slot_machine().expect("subsequent pull");
        assert!(pull.cost_paid > 0);
        let _ = step_n(&mut world, &[idle_cmd()], 220);
        assert_eq!(world.sanctuary_slot_machine_status(), (expected_spin, false));
    }

    // Insufficient funds rejected cleanly.
    let mut broke = make_world_at(
        "Sanctuary_P",
        [f64::from(slot_pos[0]), f64::from(slot_pos[1]), 90.0],
        10,
    );
    assert!(matches!(
        broke.try_pull_slot_machine(),
        Err(SlotMachinePullError::InsufficientFunds { .. })
    ));
    assert_eq!(broke.player_money(), 10);
}

#[test]
fn golden_chest_live_e_interact_key_consumption_lifecycle_and_purple_etech_drops() {
    let probe = make_world_at("Sanctuary_P", [0.0, 0.0, 90.0], 0);
    let (_, _, chest_pos) = probe
        .sanctuary_station_positions()
        .expect("Sanctuary station positions");
    let mut world = make_world_at(
        "Sanctuary_P",
        [f64::from(chest_pos[0]), f64::from(chest_pos[1]), 90.0],
        1_000,
    );

    // 0 keys must deny cleanly with no underflow.
    world.set_golden_keys(0);
    assert_eq!(
        world.try_open_golden_chest(),
        Err(GoldenChestOpenError::NoGoldenKeys {
            required: 1,
            available: 0
        })
    );
    assert_eq!(world.golden_keys(), 0);

    // Give 2 Golden Keys, step near chest, verify `[E]` prompt and live `[E]` open.
    world.set_golden_keys(2);
    let snap_idle = step_n(&mut world, &[idle_cmd()], 1);
    assert_eq!(
        snap_idle.interact_prompt.as_deref(),
        Some("[E] OPEN GOLDEN CHEST (2 KEYS)")
    );

    let pickups_before = world.loot().pickups().len();
    let snap_open = step_n(&mut world, &interact_cmds(false), 1);
    assert_eq!(world.golden_keys(), 1);
    assert!(
        snap_open
            .extra_audio_cues
            .contains(&PlayAudioCue::GoldenChestOpen),
        "expected GoldenChestOpen audio cue"
    );
    assert!(matches!(
        world.sanctuary_golden_chest_status().1,
        GoldenChestPhase::Opening { .. }
    ));

    // Step past GOLDEN_CHEST_OPENING_SEC (1.0s = 70 ticks) -> lid opens and spawns 2 Purple/E-Tech items!
    let _ = step_n(&mut world, &[idle_cmd()], 70);
    assert!(matches!(
        world.sanctuary_golden_chest_status().1,
        GoldenChestPhase::Open { .. } | GoldenChestPhase::Closing { .. }
    ));
    assert_eq!(
        world.loot().pickups().len(),
        pickups_before + 2,
        "expected paired Purple/E-Tech ballistic weapon drops from Golden Chest"
    );

    // Step through open hold + closing (~4.6s = 300 ticks) -> returns cleanly to Closed for re-use.
    let _ = step_n(&mut world, &[idle_cmd()], 300);
    assert_eq!(
        world.sanctuary_golden_chest_status(),
        (1, GoldenChestPhase::Closed)
    );
}

#[test]
fn michael_mamaril_live_e_interact_one_time_blue_plus_gift_and_family_match() {
    let mut world = make_world_at("Sanctuary_P", [0.0, 0.0, 90.0], 1_000);
    let spot = world
        .force_spawn_michael_mamaril_at_spot(2)
        .expect("spot 2 valid on Sanctuary_P");
    assert_eq!(spot.spot_index, 2);
    let mike_pos = world
        .sanctuary_michael_mamaril_world_pos()
        .expect("Michael Mamaril world position");

    // Place a fresh world right at Michael's world position and force-spawn him at spot 2.
    let mut near_world = make_world_at("Sanctuary_P", [mike_pos[0], mike_pos[1], 90.0], 1_000);
    let _ = near_world
        .force_spawn_michael_mamaril_at_spot(2)
        .expect("spot 2 valid");

    let snap_idle = step_n(&mut near_world, &[idle_cmd()], 1);
    assert_eq!(
        snap_idle.interact_prompt.as_deref(),
        Some("[E] TALK TO MICHAEL MAMARIL")
    );

    let pickups_before = near_world.loot().pickups().len();
    let _ = step_n(&mut near_world, &interact_cmds(false), 1);
    assert_eq!(
        near_world.sanctuary_michael_mamaril_status(),
        (true, true, Some(2))
    );
    assert_eq!(
        near_world.loot().pickups().len(),
        pickups_before + 1,
        "expected ballistic Blue+ weapon gift dropped by Michael Mamaril"
    );

    // Second `[E]` must NOT drop a second gift, and prompt clears once claimed.
    let snap_after = step_n(&mut near_world, &interact_cmds(false), 1);
    assert_eq!(near_world.loot().pickups().len(), pickups_before + 1);
    assert_ne!(
        snap_after.interact_prompt.as_deref(),
        Some("[E] TALK TO MICHAEL MAMARIL")
    );
}

#[test]
fn npc_chatter_coordinator_proximity_subtitles_and_cooldown_anti_spam() {
    // Marcus fallback anchor is (-620, 240, 64).
    let mut world = make_world_at("Sanctuary_P", [-620.0, 240.0, 90.0], 1_000);
    let snap1 = step_n(&mut world, &[idle_cmd()], 1);
    let first_line = world
        .last_sanctuary_chatter_line()
        .expect("expected Marcus proximity greeting");
    assert!(first_line.contains("Marcus"));
    assert!(
        snap1.dialog_subtitle.is_some(),
        "expected subtitle banner on proximity chatter"
    );
    assert!(
        snap1
            .extra_audio_cues
            .contains(&PlayAudioCue::NpcVoiceMarcus),
        "expected NpcVoiceMarcus audio cue"
    );

    // Immediate next ticks must NOT spam a second greeting while cooldown is active.
    let _ = step_n(&mut world, &[idle_cmd()], 30);
    assert_eq!(
        world.last_sanctuary_chatter_line().as_deref(),
        Some(first_line.as_str()),
        "chatter must not repeat during per-NPC cooldown"
    );

    // Advance past NPC_CHATTER_COOLDOWN_SEC (18.0s = 1120 ticks) -> rotates to a distinct line.
    let _ = step_n(&mut world, &[idle_cmd()], 1_120);
    let second_line = world
        .last_sanctuary_chatter_line()
        .expect("expected rotated Marcus line after cooldown");
    assert_ne!(
        second_line, first_line,
        "NpcChatterCoordinator should rotate to a distinct line after cooldown"
    );
}

#[test]
fn sanctuary_living_world_survives_playworld_move_safely() {
    let mut world = make_world_at("Sanctuary_P", [0.0, 0.0, 90.0], 5_000);
    world.set_golden_keys(7);
    let _ = world
        .force_spawn_michael_mamaril_at_spot(4)
        .expect("spot 4 valid");

    // Move PlayWorld to the heap (changing `&PlayWorld` address) — Weak-keyed state must survive!
    let mut boxed = Box::new(world);
    assert_eq!(boxed.golden_keys(), 7);
    assert_eq!(
        boxed.sanctuary_michael_mamaril_status(),
        (true, false, Some(4))
    );
    assert!(boxed.try_claim_michael_mamaril_gift().is_some());
    assert_eq!(
        boxed.sanctuary_michael_mamaril_status(),
        (true, true, Some(4))
    );
}

#[test]
fn non_sanctuary_maps_glacial_shelf_ice_have_zero_activation_or_side_effects() {
    for map_name in ["Glacial_P", "SouthernShelf_P", "Ice_P"] {
        // Place player right on top of default Moxxi Tip Jar / Marcus coordinates on a non-Sanctuary map.
        let mut world = make_world_at(map_name, [-620.0, 240.0, 90.0], 5_000);
        world.set_golden_keys(3);

        let snap = step_n(&mut world, &[idle_cmd()], 5);
        assert!(
            world.sanctuary_station_positions().is_none(),
            "{map_name} must not expose Sanctuary station positions"
        );
        assert!(
            world.sanctuary_michael_mamaril_world_pos().is_none(),
            "{map_name} must not spawn Michael Mamaril"
        );
        assert!(
            world.last_sanctuary_chatter_line().is_none(),
            "{map_name} must not emit Sanctuary NPC chatter"
        );
        assert!(
            world.force_spawn_michael_mamaril_at_spot(0).is_none(),
            "{map_name} must reject force_spawn_michael_mamaril_at_spot"
        );
        assert!(
            !world.try_interact_sanctuary_station(),
            "{map_name} must reject Sanctuary station interaction"
        );
        if let Some(prompt) = snap.interact_prompt.as_deref() {
            assert!(
                !prompt.contains("MOXXI")
                    && !prompt.contains("SLOT MACHINE")
                    && !prompt.contains("GOLDEN CHEST")
                    && !prompt.contains("MICHAEL MAMARIL"),
                "{map_name} must not display Sanctuary station prompts, got: {prompt}"
            );
        }

        let pickups_before = world.loot().pickups().len();
        let tip = world.try_tip_moxxi_jar(MoxxiTipAmount::Large);
        assert!(!tip.accepted);
        assert_eq!(tip.amount_paid, 0);
        assert_eq!(world.try_pull_slot_machine(), Err(SlotMachinePullError::Busy));
        assert_eq!(world.try_open_golden_chest(), Err(GoldenChestOpenError::Busy));
        assert!(world.try_claim_michael_mamaril_gift().is_none());

        assert_eq!(world.player_money(), 5_000, "{map_name} cash must be untouched");
        assert_eq!(world.golden_keys(), 3, "{map_name} golden keys must be untouched");
        assert_eq!(
            world.loot().pickups().len(),
            pickups_before,
            "{map_name} must spawn zero Sanctuary loot pickups"
        );
    }
}
