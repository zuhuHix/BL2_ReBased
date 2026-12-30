//! Wave 14 #2 E2E tests for Sanctuary living-world interactive stations & named NPC parity.
//!
//! AI-assisted (Antigravity / Gemini Helium). Clean-room synthetic tests only (`AGENTS.md` rule 9).

use ow_host::sanctuary_pillar::{SanctuarySkeletalPropKind, SanctuarySkeletalProps};
use ow_host::sanctuary_slice::{
    COOKED_GOLDEN_CHEST_NAME, COOKED_MICHAEL_MAMARIL_POP_NAME, COOKED_MOXXI_TIP_JAR_NAME,
    COOKED_SLOT_MACHINE_POP_NAME, GLOBAL_CHATTER_COOLDOWN_SEC, GOLDEN_CHEST_CLOSING_SEC,
    GOLDEN_CHEST_KEY_COST, GOLDEN_CHEST_OPENING_SEC, GOLDEN_CHEST_OPEN_HOLD_SEC,
    GoldenChestEvent, GoldenChestOpenError, GoldenChestPhase, GoldenChestRarityRoll,
    GoldenChestState, MICHAEL_MAMARIL_SPOTS, MOXXI_BAD_TOUCH_ITEM_TAG, MOXXI_GOOD_TOUCH_ITEM_TAG,
    MOXXI_REPEAT_MILESTONE_STEP, MOXXI_TIP_GRATITUDE_COOLDOWN_SEC, MOXXI_TIP_MILESTONE_PRIMARY,
    MichaelMamarilSpawn, MoxxiGratitudeKind, MoxxiTipAmount, MoxxiTipJarState,
    NPC_CHATTER_COOLDOWN_SEC, NPC_CHATTER_RADIUS_UU, NpcChatterCoordinator, NpcChatterEvent,
    NpcChatterKind, SLOT_MACHINE_BASE_COST, SLOT_MACHINE_COOLDOWN_SEC,
    SLOT_MACHINE_PAYOUT_DURATION_SEC, SLOT_MACHINE_SPIN_DURATION_SEC, SanctuaryHubNpcAnchor,
    SanctuaryHubNpcKind, SlotMachineEvent, SlotMachinePhase, SlotMachinePullError,
    SlotMachineState, SlotPayoutKind,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn wave14_cooked_object_names_and_send_sync_bounds() {
    assert_eq!(COOKED_MOXXI_TIP_JAR_NAME, "MO_Ep5_MoxxiTipJar");
    assert_eq!(COOKED_SLOT_MACHINE_POP_NAME, "Pop_SlotMachine");
    assert_eq!(COOKED_GOLDEN_CHEST_NAME, "EpicChest_Golden");
    assert_eq!(COOKED_MICHAEL_MAMARIL_POP_NAME, "Pop_JohnMamaril");
    assert!((GOLDEN_CHEST_OPEN_HOLD_SEC - 3.6086).abs() < 1e-4);

    assert_send_sync::<MoxxiTipJarState>();
    assert_send_sync::<SlotMachineState>();
    assert_send_sync::<SlotMachineEvent>();
    assert_send_sync::<GoldenChestState>();
    assert_send_sync::<GoldenChestEvent>();
    assert_send_sync::<NpcChatterCoordinator>();
    assert_send_sync::<NpcChatterEvent>();
    assert_send_sync::<MichaelMamarilSpawn>();
}

#[test]
fn moxxi_tip_jar_milestones_cooldown_and_snapshot_roundtrip() {
    let mut jar = MoxxiTipJarState::new();
    let mut cash = 50u32;

    // Insufficient funds rejected without modifying cumulative total.
    let fail = jar.tip(MoxxiTipAmount::Small, &mut cash, 12);
    assert!(!fail.accepted);
    assert_eq!(fail.amount_paid, 0);
    assert_eq!(cash, 50);
    assert_eq!(fail.gratitude, Some(MoxxiGratitudeKind::InsufficientFunds));

    // Cooldown gates repeated non-milestone gratitude events.
    let fail2 = jar.tip(MoxxiTipAmount::Small, &mut cash, 12);
    assert!(!fail2.accepted);
    assert!(fail2.gratitude.is_none());

    jar.step(MOXXI_TIP_GRATITUDE_COOLDOWN_SEC + 0.1);
    assert_eq!(jar.gratitude_cooldown_remaining_sec(), 0.0);

    // Tip up to Bad Touch milestone ($10,000).
    cash = 25_000;
    for _ in 0..9 {
        let r = jar.tip(MoxxiTipAmount::Large, &mut cash, 12);
        assert!(r.accepted);
        assert!(r.reward.is_none());
    }
    assert_eq!(jar.cumulative_tipped(), 9_000);
    assert!(!jar.bad_touch_awarded());

    // $1,000 tip crosses $10,000 -> Bad Touch corrosive SMG once.
    let bad = jar.tip(MoxxiTipAmount::Large, &mut cash, 12);
    assert!(bad.accepted);
    assert_eq!(jar.cumulative_tipped(), MOXXI_TIP_MILESTONE_PRIMARY);
    assert!(jar.bad_touch_awarded());
    assert_eq!(bad.gratitude, Some(MoxxiGratitudeKind::WeaponPresentedBadTouch));
    let bad_spec = bad.reward.expect("expected Bad Touch reward");
    assert_eq!(bad_spec.item_tag, MOXXI_BAD_TOUCH_ITEM_TAG);
    assert_eq!(bad_spec.element_name, "Corrosive");
    assert!(bad_spec.is_bad_touch);
    assert_eq!(bad_spec.level, 12);

    // Snapshot roundtrip preserves awarded flags and next threshold.
    let snap = jar.to_snapshot();
    let mut restored = MoxxiTipJarState::from_snapshot(snap);
    assert!(restored.bad_touch_awarded());
    assert_eq!(restored.cumulative_tipped(), MOXXI_TIP_MILESTONE_PRIMARY);
    assert_eq!(restored.good_touch_count(), 0);

    // Next milestone grants repeatable Good Touch incendiary SMG.
    let _ = restored.tip(MoxxiTipAmount::Large, &mut cash, 14);
    let good1 = restored.tip(MoxxiTipAmount::Large, &mut cash, 14);
    let good1_spec = good1.reward.expect("expected first Good Touch reward");
    assert_eq!(good1_spec.item_tag, MOXXI_GOOD_TOUCH_ITEM_TAG);
    assert_eq!(good1_spec.element_name, "Incendiary");
    assert!(!good1_spec.is_bad_touch);
    assert_eq!(good1_spec.level, 14);
    assert_eq!(restored.good_touch_count(), 1);

    // Tipping another step grants a second Good Touch (never repeats Bad Touch).
    assert_eq!(
        restored.next_reward_threshold(),
        restored.cumulative_tipped() + MOXXI_REPEAT_MILESTONE_STEP
    );
    let _ = restored.tip(MoxxiTipAmount::Large, &mut cash, 15);
    let good2 = restored.tip(MoxxiTipAmount::Large, &mut cash, 15);
    let good2_spec = good2.reward.expect("expected second Good Touch reward");
    assert_eq!(good2_spec.item_tag, MOXXI_GOOD_TOUCH_ITEM_TAG);
    assert!(!good2_spec.is_bad_touch);
    assert_eq!(restored.good_touch_count(), 2);
}

#[test]
fn slot_machine_spin_lock_phases_and_payout_variety() {
    let mut sm = SlotMachineState::new(0x1234_5678_9ABC_DEF0);
    let mut cash = 100u32;

    assert_eq!(SlotMachineState::cost_for_level(8), SLOT_MACHINE_BASE_COST);
    assert!(SlotMachineState::cost_for_level(20) > SlotMachineState::cost_for_level(8));

    // Insufficient funds fails cleanly without locking.
    assert_eq!(
        sm.pull(&mut cash, 8),
        Err(SlotMachinePullError::InsufficientFunds {
            required: SLOT_MACHINE_BASE_COST,
            available: 100,
        })
    );
    assert!(!sm.is_locked());

    // Pull locks machine through Spinning -> Payout -> Cooldown -> Idle.
    cash = 1_000_000;
    let res = sm.pull(&mut cash, 8).expect("first pull should succeed");
    assert_eq!(res.cost_paid, SLOT_MACHINE_BASE_COST);
    assert!(sm.is_locked());
    assert!(matches!(sm.phase(), SlotMachinePhase::Spinning { .. }));
    assert_eq!(sm.pull(&mut cash, 8), Err(SlotMachinePullError::Busy));

    let ev_payout = sm.step(SLOT_MACHINE_SPIN_DURATION_SEC + 0.01);
    assert_eq!(ev_payout.len(), 1);
    assert!(matches!(ev_payout[0], SlotMachineEvent::PayoutTriggered(_)));
    assert!(matches!(sm.phase(), SlotMachinePhase::Payout { .. }));
    assert_eq!(sm.pull(&mut cash, 8), Err(SlotMachinePullError::Busy));

    let _ = sm.step(SLOT_MACHINE_PAYOUT_DURATION_SEC + 0.01);
    assert!(matches!(sm.phase(), SlotMachinePhase::Cooldown { .. }));
    assert_eq!(sm.pull(&mut cash, 8), Err(SlotMachinePullError::Busy));

    let ev_idle = sm.step(SLOT_MACHINE_COOLDOWN_SEC + 0.01);
    assert_eq!(ev_idle, vec![SlotMachineEvent::ReturnedToIdle]);
    assert!(!sm.is_locked());

    // Across many deterministic pulls we see Cash, Eridium, Gear, and Triple Psycho hazard.
    let mut saw_cash = false;
    let mut saw_eridium = false;
    let mut saw_gear = false;
    let mut saw_grenade = false;
    let mut sim = SlotMachineState::new(42);
    for _ in 0..400 {
        let out = sim.pull(&mut cash, 10).expect("pull should succeed");
        match out.payout {
            SlotPayoutKind::CashSmall { .. }
            | SlotPayoutKind::CashMedium { .. }
            | SlotPayoutKind::CashJackpot { .. } => saw_cash = true,
            SlotPayoutKind::EridiumSingle { .. }
            | SlotPayoutKind::EridiumDouble { .. }
            | SlotPayoutKind::EridiumTriple { .. } => saw_eridium = true,
            SlotPayoutKind::GearWhite { .. }
            | SlotPayoutKind::GearGreen { .. }
            | SlotPayoutKind::GearBlue { .. }
            | SlotPayoutKind::GearPurple { .. }
            | SlotPayoutKind::GearLegendary { .. } => saw_gear = true,
            SlotPayoutKind::LiveGrenadeHazard { fuse_sec, .. } => {
                assert!(fuse_sec > 0.0);
                saw_grenade = true;
            }
            SlotPayoutKind::Miss | _ => {}
        }
        let _ = sim.step(10.0);
    }
    assert!(saw_cash && saw_eridium && saw_gear && saw_grenade);
}

#[test]
fn golden_chest_spends_key_rolls_purple_or_etech_and_cycles_closed() {
    let mut chest = GoldenChestState::new(0xCAFE_BABE_1337_0001);
    let mut keys = 0u32;

    assert_eq!(
        chest.try_open(&mut keys, 15),
        Err(GoldenChestOpenError::NoGoldenKeys {
            required: GOLDEN_CHEST_KEY_COST,
            available: 0,
        })
    );
    assert_eq!(chest.phase(), GoldenChestPhase::Closed);

    keys = 2;
    let pair1 = chest.try_open(&mut keys, 15).expect("open 1 should succeed");
    assert_eq!(keys, 1);
    assert_eq!(pair1.level, 15);
    assert!(matches!(
        pair1.slot_a.rarity,
        GoldenChestRarityRoll::Purple | GoldenChestRarityRoll::ETech
    ));
    assert!(matches!(
        pair1.slot_b.rarity,
        GoldenChestRarityRoll::Purple | GoldenChestRarityRoll::ETech
    ));
    assert_eq!(chest.try_open(&mut keys, 15), Err(GoldenChestOpenError::Busy));

    let ev_open = chest.step(GOLDEN_CHEST_OPENING_SEC + 0.01);
    assert_eq!(ev_open.len(), 1);
    assert!(matches!(ev_open[0], GoldenChestEvent::LidOpened { .. }));
    assert!(matches!(chest.phase(), GoldenChestPhase::Open { .. }));

    let _ = chest.step(GOLDEN_CHEST_OPEN_HOLD_SEC + 0.01);
    assert!(matches!(chest.phase(), GoldenChestPhase::Closing { .. }));

    let ev_close = chest.step(GOLDEN_CHEST_CLOSING_SEC + 0.01);
    assert_eq!(ev_close, vec![GoldenChestEvent::LidClosed]);
    assert_eq!(chest.phase(), GoldenChestPhase::Closed);

    // Can open again immediately once closed and keys remain.
    let pair2 = chest.try_open(&mut keys, 22).expect("open 2 should succeed");
    assert_eq!(keys, 0);
    assert_eq!(pair2.level, 22);
    assert_eq!(chest.open_count(), 2);
}

#[test]
fn npc_chatter_non_repeating_and_michael_mamaril_10_spots() {
    let mut chatter = NpcChatterCoordinator::new();
    let anchors = [
        SanctuaryHubNpcAnchor {
            kind: SanctuaryHubNpcKind::Marcus,
            actor_id: "Marcus_0".to_string(),
            location_uu: [100.0, 0.0, 0.0],
        },
        SanctuaryHubNpcAnchor {
            kind: SanctuaryHubNpcKind::Moxxi,
            actor_id: "Moxxi_0".to_string(),
            location_uu: [900.0, 0.0, 0.0],
        },
    ];

    // Out of radius does not fire.
    assert!(
        chatter
            .try_trigger_proximity(SanctuaryHubNpcKind::Marcus, NPC_CHATTER_RADIUS_UU + 10.0)
            .is_none()
    );

    let first = chatter
        .poll_nearest_proximity([0.0, 0.0, 0.0], &anchors)
        .expect("Marcus greeting should fire");
    assert_eq!(first.npc, SanctuaryHubNpcKind::Marcus);
    assert_eq!(first.kind, NpcChatterKind::ProximityGreeting);

    // Global cooldown blocks another NPC immediately.
    assert!(
        chatter
            .try_trigger_proximity(SanctuaryHubNpcKind::Moxxi, 50.0)
            .is_none()
    );

    // After global cooldown, Moxxi can speak, Marcus is still on per-NPC cooldown.
    chatter.step(GLOBAL_CHATTER_COOLDOWN_SEC + 0.1);
    assert!(
        chatter
            .try_trigger_proximity(SanctuaryHubNpcKind::Marcus, 50.0)
            .is_none()
    );
    let moxxi = chatter
        .try_trigger_proximity(SanctuaryHubNpcKind::Moxxi, 50.0)
        .expect("Moxxi should fire after global cooldown");
    assert_eq!(moxxi.npc, SanctuaryHubNpcKind::Moxxi);

    // After per-NPC cooldown, Marcus emits a DIFFERENT line (non-repeating).
    chatter.step(NPC_CHATTER_COOLDOWN_SEC + 0.1);
    let second = chatter
        .try_trigger_proximity(SanctuaryHubNpcKind::Marcus, 50.0)
        .expect("second Marcus greeting should fire");
    assert_ne!(second.line_key, first.line_key);
    assert_ne!(second.display_line, first.display_line);

    // Michael Mamaril has 10 spots and once-per-visit Blue+ gift cooldown.
    assert_eq!(MICHAEL_MAMARIL_SPOTS.len(), 10);
    let mut michael = MichaelMamarilSpawn::new(77);
    assert!(michael.claim_gift(12).is_none());

    let spot = michael.force_spawn_at_spot(3).expect("spot 3 valid");
    assert_eq!(spot.spot_index, 3);
    assert!(michael.is_present());
    let gift = michael.claim_gift(12).expect("first gift should succeed");
    assert!(gift.rarity_tier >= 3);
    assert_eq!(gift.level, 12);
    assert!(michael.gift_claimed());
    assert!(michael.claim_gift(12).is_none());

    // Across many visit rolls, Michael appears occasionally and picks valid spot indices.
    let mut appearances = 0u32;
    for _ in 0..200 {
        if let Some(s) = michael.roll_visit() {
            assert!((s.spot_index as usize) < MICHAEL_MAMARIL_SPOTS.len());
            appearances += 1;
        }
    }
    assert!(appearances > 0 && appearances < 200);
}

#[test]
fn sanctuary_pillar_skeletal_prop_interact_metadata() {
    assert_eq!(
        SanctuarySkeletalPropKind::SlotMachine.interact_radius_uu(),
        Some(240.0)
    );
    assert_eq!(
        SanctuarySkeletalPropKind::SlotMachine.interact_label(),
        Some("Slot Machine")
    );
    assert_eq!(
        SanctuarySkeletalPropKind::ClothBanner.interact_radius_uu(),
        None
    );
    assert_eq!(
        SanctuarySkeletalPropKind::ClothBanner.interact_label(),
        None
    );
    assert!(SanctuarySkeletalProps::empty().slot_machine_anchors().is_empty());
}
