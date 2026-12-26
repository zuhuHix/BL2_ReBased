//! Wave 25 #4 E2E tests: Sanctuary pillar choreography, Story Kismet sequencing, and Loadout
//! builder hardening (`sanctuary_pillar.rs`, `story_kismet.rs`, `loadout.rs`).
//!
//! AI-assisted (Antigravity / remote zuhuPC worker). Synthetic clean-room fixtures only
//! (`AGENTS.md` rule 9); all host choreography/fallback rules remain `UNVERIFIED` in game.

use ow_host::inventory::{GearItem, GearSlotKind, GearStatRow};
use ow_host::loadout::{
    BadassRankProfile, BadassStatTokens, EridiumSduState, EquippedGearCombatStats, GestaltParts,
    LoadoutSlot, LoadoutSwapError, MAX_LOADOUT_SLOTS, MayaCampaignLoadoutBundle, PlayLoadout,
    WeaponFamily, build_maya_liars_berg_loadout, build_maya_windshear_loadout,
    try_swap_gear_with_backpack, try_swap_weapon_with_backpack, try_unequip_gear_to_backpack,
    try_unequip_weapon_to_backpack,
};
use ow_host::sanctuary_pillar::{
    MAX_PILLAR_EVENTS, MAX_PILLAR_STEP_DT_SEC, PillarChoreography, PillarEvent, PillarStage,
    SanctuaryPillar, SanctuarySkeletalProps,
};
use ow_host::story_kismet::{
    DELAY_INPUT_START, KismetNode, KismetNodeKind, KismetOutputEdge, KismetToggleTargetKind,
    MAX_KISMET_CHAIN_DEPTH, MapKismetGraph, StoryKismetCommand, StoryKismetRunner,
    StoryKismetSignal, TOGGLE_INPUT_ON,
};
use ow_host::weapon::WeaponStats;

fn assert_send_sync<T: Send + Sync>() {}

fn synthetic_weapon(name: &str, family: WeaponFamily) -> LoadoutSlot {
    let mut stats = WeaponStats::new(25.0, 0.2, Some(1.0), Some(3000.0));
    stats.clip_size = Some(12);
    stats.reload_time = Some(1.5);
    LoadoutSlot::new(
        name,
        "Dahl",
        family,
        "Common",
        5,
        stats,
        GestaltParts::default(),
    )
}

fn synthetic_gear(id: u64, slot: GearSlotKind, title: &str, stats: Vec<GearStatRow>) -> GearItem {
    GearItem::new(id, slot, title, "Anshin", "Uncommon", 6, 40, stats, None)
}

// ------------------------------------------------------------------------------------------------
// Send + Sync bounds
// ------------------------------------------------------------------------------------------------

#[test]
fn wave25_types_are_send_and_sync() {
    assert_send_sync::<SanctuaryPillar>();
    assert_send_sync::<SanctuarySkeletalProps>();
    assert_send_sync::<PillarChoreography>();
    assert_send_sync::<PillarStage>();
    assert_send_sync::<PillarEvent>();
    assert_send_sync::<MapKismetGraph>();
    assert_send_sync::<StoryKismetRunner>();
    assert_send_sync::<StoryKismetCommand>();
    assert_send_sync::<StoryKismetSignal>();
    assert_send_sync::<LoadoutSlot>();
    assert_send_sync::<PlayLoadout>();
    assert_send_sync::<MayaCampaignLoadoutBundle>();
    assert_send_sync::<EquippedGearCombatStats>();
    assert_send_sync::<LoadoutSwapError>();
    assert_send_sync::<EridiumSduState>();
}

// ------------------------------------------------------------------------------------------------
// 1. Sanctuary pillar choreography hardening
// ------------------------------------------------------------------------------------------------

#[test]
fn sanctuary_pillar_choreography_monotonic_reload_idempotent_timers_and_bounded_events() {
    let mut choreo = PillarChoreography::new();
    assert_eq!(choreo.stage(), PillarStage::Landed);
    assert_eq!(choreo.stage_elapsed_sec(), 0.0);

    // Non-finite and negative deltas sanitize to 0.0; huge deltas clamp to MAX_PILLAR_STEP_DT_SEC.
    choreo.step(f32::NAN);
    choreo.step(f32::INFINITY);
    choreo.step(f32::NEG_INFINITY);
    choreo.step(-5.0);
    assert_eq!(choreo.stage_elapsed_sec(), 0.0);
    assert_eq!(choreo.total_elapsed_sec(), 0.0);

    choreo.step(999.0);
    assert!((choreo.stage_elapsed_sec() - MAX_PILLAR_STEP_DT_SEC).abs() < 1e-4);
    assert!((choreo.total_elapsed_sec() - MAX_PILLAR_STEP_DT_SEC).abs() < 1e-4);

    // Duplicate same-stage and backward transitions are rejected without resetting timers.
    assert!(!choreo.try_advance(PillarStage::Landed));
    assert!((choreo.stage_elapsed_sec() - MAX_PILLAR_STEP_DT_SEC).abs() < 1e-4);

    // Strictly monotonic forward progression.
    assert!(choreo.try_advance(PillarStage::PoweringUp));
    assert_eq!(choreo.stage(), PillarStage::PoweringUp);
    assert_eq!(choreo.stage_elapsed_sec(), 0.0);
    choreo.step(1.25);
    assert!(!choreo.try_advance(PillarStage::Landed));
    assert!(!choreo.try_advance(PillarStage::PoweringUp));
    assert_eq!(choreo.stage(), PillarStage::PoweringUp);

    // Reload idempotency: same epoch is a no-op; distinct epoch records once and keeps stage intact.
    assert!(choreo.apply_reload_epoch(7));
    assert!(!choreo.apply_reload_epoch(7));
    assert_eq!(choreo.reload_count(), 1);
    assert_eq!(choreo.last_reload_epoch(), Some(7));
    assert_eq!(choreo.stage(), PillarStage::PoweringUp);
    assert!((choreo.stage_elapsed_sec() - 1.25).abs() < 1e-4);
    assert!(choreo.apply_reload_epoch(8));
    assert_eq!(choreo.reload_count(), 2);

    assert!(choreo.try_advance(PillarStage::Takeoff));
    assert!(choreo.try_advance(PillarStage::Airborne));
    assert!(!choreo.try_advance(PillarStage::Takeoff));
    assert!(!choreo.try_advance(PillarStage::Airborne));

    // Bounded queue cap: overflowing MAX_PILLAR_EVENTS drops oldest events cleanly.
    let _ = choreo.drain_events();
    for _ in 0..(MAX_PILLAR_EVENTS + 25) {
        assert!(!choreo.try_advance(PillarStage::Landed));
    }
    assert_eq!(choreo.pending_events(), MAX_PILLAR_EVENTS);
    assert_eq!(choreo.dropped_events(), 25);

    choreo.reset();
    assert_eq!(choreo.stage(), PillarStage::Landed);
    assert_eq!(choreo.reload_count(), 0);
    assert_eq!(choreo.pending_events(), 0);
    assert_eq!(choreo.dropped_events(), 0);

    // Empty skeletal-prop collection stays safe.
    let empty_props = SanctuarySkeletalProps::empty();
    assert!(empty_props.is_empty());
    assert!(empty_props.collision_brushes(1).is_empty());
}

// ------------------------------------------------------------------------------------------------
// 2. Story Kismet sequencing hardening
// ------------------------------------------------------------------------------------------------

#[test]
fn story_kismet_chain_depth_cap_halts_cycle_cleanly() {
    // 1 (LevelLoaded) -> 2 (PassThrough) -> 3 (PassThrough) -> 2 (cycle)
    let mut graph = MapKismetGraph::default();
    graph.map_stem = "SynthChainDepth_P".to_string();
    graph.is_stand_in = true;
    graph.nodes = vec![
        KismetNode::new(1, "Start", "Engine.SeqEvent_LevelLoaded", KismetNodeKind::LevelLoaded)
            .with_outputs(vec![KismetOutputEdge::to(2)]),
        KismetNode::new(2, "A", "Engine.Sequence", KismetNodeKind::PassThrough)
            .with_outputs(vec![KismetOutputEdge::to(3)]),
        KismetNode::new(3, "B", "Engine.Sequence", KismetNodeKind::PassThrough)
            .with_outputs(vec![KismetOutputEdge::to(2)]),
    ];

    let mut runner = StoryKismetRunner::new(graph).with_default_chain_depth_cap();
    assert_eq!(runner.max_chain_depth(), MAX_KISMET_CHAIN_DEPTH);
    let cmds = runner.step(0.016, [0.0, 0.0, 0.0], &[]);
    assert!(cmds.is_empty());
    assert_eq!(runner.chain_depth_exceeded_count(), 1);
    assert_eq!(
        runner.total_steps_executed(),
        (MAX_KISMET_CHAIN_DEPTH + 1) as u64
    );
}

#[test]
fn story_kismet_duplicate_missing_actor_and_non_finite_delay_guards() {
    let mut graph = MapKismetGraph::default();
    graph.map_stem = "SynthGuards_P".to_string();
    graph.is_stand_in = true;
    graph.nodes = vec![
        KismetNode::new(1, "Start", "Engine.SeqEvent_LevelLoaded", KismetNodeKind::LevelLoaded)
            .with_outputs(vec![
                KismetOutputEdge::new(0, 2, 0, f32::NAN),
                KismetOutputEdge::new(0, 3, DELAY_INPUT_START, f32::INFINITY),
                KismetOutputEdge::to(4),
                KismetOutputEdge::to(5),
            ]),
        KismetNode::new(
            2,
            "ValidDoor",
            "WillowGame.WillowSeqAct_UnlockDoor",
            KismetNodeKind::OneShotCommand(StoryKismetCommand::UnlockDoor {
                tag: "known_door".to_string(),
            }),
        ),
        KismetNode::new(
            3,
            "InfDelay",
            "Engine.SeqAct_Delay",
            KismetNodeKind::Delay {
                duration_sec: f32::NAN,
            },
        )
        .with_outputs(vec![KismetOutputEdge::to(6)]),
        KismetNode::new(
            4,
            "EmptyDoor",
            "Engine.SeqAct_Toggle",
            KismetNodeKind::ToggleAction {
                target_tag: "   ".to_string(),
                target_kind: KismetToggleTargetKind::Door,
                initial_state: false,
            },
        ),
        KismetNode::new(
            5,
            "UnknownActor",
            "Engine.SeqAct_ToggleHidden",
            KismetNodeKind::ToggleHidden {
                target_tag: "ghost_actor".to_string(),
                hidden: true,
            },
        ),
        KismetNode::new(
            6,
            "FlagAfterInfDelay",
            "Engine.SeqAct_SetBool",
            KismetNodeKind::EmitCommand(StoryKismetCommand::SetFlag {
                flag: "nan_delay_recovered".to_string(),
                value: true,
            }),
        ),
        KismetNode::new(
            7,
            "OnceRemote",
            "Engine.SeqEvent_RemoteEvent",
            KismetNodeKind::RemoteEvent {
                event_name: "ping_once".to_string(),
                once_only: true,
            },
        )
        .with_outputs(vec![KismetOutputEdge::to(2)]),
        KismetNode::new(
            8,
            "KnownPortal",
            "Engine.SeqAct_Toggle",
            KismetNodeKind::ToggleAction {
                target_tag: "portal_north".to_string(),
                target_kind: KismetToggleTargetKind::Portal,
                initial_state: false,
            },
        ),
    ];

    let mut runner = StoryKismetRunner::new(graph);
    runner.set_known_actors(["known_door", "portal_north"]);

    let cmds = runner.step(f32::NEG_INFINITY, [0.0, 0.0, 0.0], &[]);
    assert!(cmds.iter().any(|c| matches!(c, StoryKismetCommand::UnlockDoor { tag } if tag == "known_door")));
    assert_eq!(runner.flag_value("nan_delay_recovered"), Some(true));
    assert!(!cmds.iter().any(|c| matches!(c, StoryKismetCommand::SetActorHidden { .. })));
    assert!(!cmds.iter().any(|c| matches!(c, StoryKismetCommand::OpenDoor { .. } | StoryKismetCommand::CloseDoor { .. })));
    assert!(runner.missing_actor_refs_dropped_count() >= 2);
    assert!(runner.non_finite_timers_sanitized_count() >= 3);

    // Duplicate LevelLoaded, OneShotCommand, and once_only RemoteEvent are dropped and counted.
    let _ = runner.step(
        0.016,
        [0.0, 0.0, 0.0],
        &[
            StoryKismetSignal::PulseNode {
                node_id: 1,
                input_idx: 0,
            },
            StoryKismetSignal::PulseNode {
                node_id: 2,
                input_idx: 0,
            },
            StoryKismetSignal::RemoteEvent("ping_once".to_string()),
            StoryKismetSignal::RemoteEvent("ping_once".to_string()),
            StoryKismetSignal::PulseNode {
                node_id: 8,
                input_idx: TOGGLE_INPUT_ON,
            },
        ],
    );
    assert_eq!(runner.is_portal_enabled("portal_north"), Some(true));
    assert!(runner.duplicate_events_dropped_count() >= 3);
}

// ------------------------------------------------------------------------------------------------
// 3. Loadout builder: 2->3->4 unlocks, active bounds, full-backpack atomicity, finite stats
// ------------------------------------------------------------------------------------------------

#[test]
fn loadout_unlock_progression_active_bounds_and_full_backpack_atomicity() {
    let mut bundle = build_maya_windshear_loadout();
    assert_eq!(bundle.unlocked_weapon_slots, 2);
    assert!(bundle.can_equip_weapon_slot(0));
    assert!(bundle.can_equip_weapon_slot(1));
    assert!(!bundle.can_equip_weapon_slot(2));
    assert!(!bundle.can_equip_weapon_slot(3));

    // Monotonic 2 -> 3 -> 4 progression (never downgrades, clamps out-of-range).
    assert_eq!(bundle.unlock_weapon_slots(1), 2);
    assert_eq!(bundle.unlock_weapon_slots(3), 3);
    assert!(bundle.can_equip_weapon_slot(2));
    assert!(!bundle.can_equip_weapon_slot(3));
    assert_eq!(bundle.unlock_weapon_slots(2), 3);
    assert_eq!(bundle.unlock_weapon_slots(99), MAX_LOADOUT_SLOTS);
    assert!(bundle.can_equip_weapon_slot(3));

    // Active index stays strictly in bounds across corrupt active values, swap, replace, and remove.
    let mut loadout = PlayLoadout::new(vec![
        synthetic_weapon("Alpha", WeaponFamily::Pistol),
        synthetic_weapon("Beta", WeaponFamily::Smg),
        synthetic_weapon("Gamma", WeaponFamily::Shotgun),
    ]);
    loadout.active = 99;
    assert_eq!(loadout.validate_active(), 2);
    assert!(loadout.swap_slots(0, 2));
    assert_eq!(loadout.active_index(), 0);
    assert_eq!(loadout.active_slot().unwrap().display_name, "Gamma");

    let extra = synthetic_weapon("Delta", WeaponFamily::AssaultRifle);
    assert!(loadout.replace_slot(99, extra.clone()).is_err());
    let replaced = loadout.replace_slot(0, extra).expect("replace slot 0");
    assert_eq!(replaced.display_name, "Gamma");
    assert_eq!(loadout.active_slot().unwrap().display_name, "Delta");

    let removed = loadout.remove_slot(0).expect("remove slot 0");
    assert_eq!(removed.display_name, "Delta");
    assert!(loadout.active_index() < loadout.len());

    // Weapon backpack transactions: locked slot rejected, full-backpack unequip atomic, in-place swap succeeds.
    let mut weapon_backpack = vec![synthetic_weapon("BackupA", WeaponFamily::Pistol)];
    let weapon_cap = 1usize;

    let locked_err = try_swap_weapon_with_backpack(&mut loadout, 2, 2, &mut weapon_backpack, 0, weapon_cap);
    assert_eq!(
        locked_err,
        Err(LoadoutSwapError::SlotLocked {
            index: 2,
            unlocked: 2
        })
    );
    assert_eq!(weapon_backpack[0].display_name, "BackupA");

    let full_err = try_unequip_weapon_to_backpack(&mut loadout, 0, &mut weapon_backpack, weapon_cap);
    assert_eq!(
        full_err,
        Err(LoadoutSwapError::BackpackFull {
            capacity: 1,
            occupied: 1
        })
    );
    assert_eq!(loadout.len(), 2);
    assert_eq!(weapon_backpack.len(), 1);

    try_swap_weapon_with_backpack(&mut loadout, 2, 0, &mut weapon_backpack, 0, weapon_cap)
        .expect("in-place weapon swap succeeds when backpack is full");
    assert_eq!(loadout.slots[0].display_name, "BackupA");
    assert_eq!(weapon_backpack[0].display_name, "Beta");

    // Non-weapon gear (Shield/COM/Grenade/Relic) swap & unequip atomicity.
    let mut gear_bundle = build_maya_liars_berg_loadout(3);
    let mut gear_backpack = vec![
        synthetic_gear(
            9001,
            GearSlotKind::Shield,
            "Spare Shield",
            vec![GearStatRow::new("capacity", "Capacity", 120.0, "120", 0, Some(true))],
        ),
        synthetic_gear(
            9002,
            GearSlotKind::ClassMod,
            "Siren Mod",
            vec![GearStatRow::new("cooldownrate", "Action Skill Cooldown", 18.0, "+18%", 0, Some(true))],
        ),
    ];
    let gear_cap = 2usize;

    // Kind mismatch leaves state untouched.
    assert_eq!(
        try_swap_gear_with_backpack(&mut gear_bundle.equipped_gear, GearSlotKind::Shield, &mut gear_backpack, 1, gear_cap),
        Err(LoadoutSwapError::WrongGearSlotKind {
            expected: GearSlotKind::Shield,
            actual: GearSlotKind::ClassMod
        })
    );
    // Unequip with full backpack fails atomically.
    assert_eq!(
        try_unequip_gear_to_backpack(&mut gear_bundle.equipped_gear, GearSlotKind::Shield, &mut gear_backpack, gear_cap),
        Err(LoadoutSwapError::BackpackFull {
            capacity: 2,
            occupied: 2
        })
    );
    assert_eq!(gear_backpack.len(), 2);
    // In-place shield swap succeeds even when backpack is full.
    let stats_after = try_swap_gear_with_backpack(
        &mut gear_bundle.equipped_gear,
        GearSlotKind::Shield,
        &mut gear_backpack,
        0,
        gear_cap,
    )
    .expect("in-place shield swap");
    assert!(stats_after.is_finite());
    assert!((stats_after.shield.capacity - 120.0).abs() < 1e-3);
    assert_eq!(gear_bundle.equipped_gear[GearSlotKind::Shield.index()].as_ref().unwrap().title, "Spare Shield");

    // Empty slot equip frees a backpack slot, allowing subsequent unequip.
    let stats_com = try_swap_gear_with_backpack(
        &mut gear_bundle.equipped_gear,
        GearSlotKind::ClassMod,
        &mut gear_backpack,
        1,
        gear_cap,
    )
    .expect("equip class mod");
    assert!(stats_com.is_finite());
    assert_eq!(gear_backpack.len(), 1);
    let stats_unequip = try_unequip_gear_to_backpack(
        &mut gear_bundle.equipped_gear,
        GearSlotKind::ClassMod,
        &mut gear_backpack,
        gear_cap,
    )
    .expect("unequip class mod now that space exists");
    assert!(stats_unequip.is_finite());
    assert_eq!(gear_backpack.len(), 2);
}

#[test]
fn loadout_gear_stat_aggregation_stays_finite_under_adversarial_values() {
    let shield = synthetic_gear(
        1,
        GearSlotKind::Shield,
        "Adversarial Amp Nova Shield",
        vec![
            GearStatRow::new("capacity", "Capacity", f32::INFINITY, "INF", 0, Some(true)),
            GearStatRow::new("rechargerate", "Recharge Rate", f32::NAN, "NaN", 0, Some(true)),
            GearStatRow::new("rechargedelay", "Recharge Delay", f32::NEG_INFINITY, "-INF", 1, Some(false)),
            GearStatRow::new("maxhealth", "Max Health", f32::MAX, "+MAX", 0, Some(true)),
            GearStatRow::new("maxhealth", "Max Health", f32::MIN, "-MAX", 0, Some(true)),
        ],
    );
    let grenade = synthetic_gear(
        2,
        GearSlotKind::GrenadeMod,
        "Adversarial Grenade",
        vec![
            GearStatRow::new("damage", "Grenade Damage", f32::INFINITY, "INF", 0, Some(true)),
            GearStatRow::new("blastradius", "Blast Radius", f32::NAN, "NaN", 0, Some(true)),
            GearStatRow::new("fusetime", "Fuse Time", f32::NEG_INFINITY, "-INF", 1, Some(false)),
        ],
    );
    let com = synthetic_gear(
        3,
        GearSlotKind::ClassMod,
        "Adversarial Mod",
        vec![
            GearStatRow::new("cooldownrate", "Action Skill Cooldown", f32::MAX, "+999%", 0, Some(true)),
            GearStatRow::new("firerate", "Fire Rate", f32::MIN, "-999%", 0, Some(true)),
            GearStatRow::new("weapondamage", "Gun Damage", f32::NAN, "NaN%", 0, Some(true)),
            GearStatRow::new("elementaldamage", "Elemental Damage", f32::INFINITY, "INF%", 0, Some(true)),
        ],
    );
    let relic = synthetic_gear(
        4,
        GearSlotKind::Relic,
        "Adversarial Relic",
        vec![
            GearStatRow::new("maxhealth", "Max Health", f32::MAX, "+MAX%", 0, Some(true)),
            GearStatRow::new("maxhealth", "Max Health", f32::MIN, "-MAX%", 0, Some(true)),
            GearStatRow::new("reload", "Reload Speed", f32::NEG_INFINITY, "-INF%", 0, Some(true)),
            GearStatRow::new("crit", "Critical Damage", f32::INFINITY, "INF%", 0, Some(true)),
        ],
    );

    let equipped = [Some(shield), Some(grenade), Some(com), Some(relic)];
    let agg = EquippedGearCombatStats::from_equipped_cards(&equipped);
    assert!(agg.is_finite());
    assert!(agg.effective_max_health(f32::NAN).is_finite());
    assert!(agg.effective_max_health(f32::INFINITY).is_finite());
    assert!(agg.effective_max_health(120.0).is_finite());

    let mut tokens = BadassStatTokens::default();
    tokens.gun_damage_pct = f32::INFINITY;
    tokens.shield_capacity_pct = f32::NAN;
    let bar = BadassRankProfile::new(true, u32::MAX, tokens);
    let combined = agg.with_badass_rank(&bar);
    assert!(combined.is_finite());
}
