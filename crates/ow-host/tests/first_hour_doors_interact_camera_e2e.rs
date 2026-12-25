//! Synthetic end-to-end tests for First-Hour Doors, Elevators, Switches, Overlapping Crosshair
//! Interactions & Camera Feel Stability (`Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / Gemini Helium Medium).
//! All synthetic fixtures use invented coordinates/values (`AGENTS.md` Rule 9). Host door, elevator,
//! interaction arbitration, and camera feel tunings verified here remain **UNVERIFIED** in the running game.

use ow_assets::movement::collide::{CollisionWorld, Shape};
use ow_assets::scene::ExportKey;
use ow_core::units::{ROTATOR_UNITS_PER_DEGREE, Rotator};
use ow_host::camera::{
    BIG_BERTHA_SHAKE_INTENSITY, BIG_BERTHA_SHAKE_RADIUS_UU, BONUS_PACKAGE_MIRV_SHAKE_INTENSITY,
    BONUS_PACKAGE_MIRV_SHAKE_RADIUS_UU, BossCameraPose, BossCardCameraBlend, CAMERA_FOV_MAX_DEG,
    CAMERA_FOV_MIN_DEG, CameraFeelInput, CameraFeelState, CameraImpulseSample, CombatCameraFeel,
    FLYNT_LEAP_SHAKE_INTENSITY, FLYNT_LEAP_SHAKE_RADIUS_UU, FlyCamera, PITCH_LIMIT,
    SPRINT_FOV_KICK_DEG, blend_boss_card_pose, compute_explosion_shake_trauma, damp_ads_fov_deg,
};
use ow_host::doors::{
    COLLISION_OPEN_THRESHOLD, Door, DoorAudioCue, DoorInteractivityClass, DoorLockState, DoorPhase,
    DoorToggleOutcome, DoorsState, MAX_DOOR_STEP_DT_SEC, StoryInteractEvent,
    apply_events_to_doors, classify_door_interactivity, seed_early_game_story_interactables,
};
use ow_host::interact::{
    InteractActionability, InteractArbiterConfig, InteractCandidate, InteractCandidateKind,
    InteractPromptArbiter, InteractTargetCandidate, LootContainerOpenState,
    pick_best_interact_target,
};

fn key(id: u32) -> ExportKey {
    ExportKey {
        level: 0,
        export: id as i32,
    }
}

fn player_shape() -> Shape {
    Shape::Cylinder {
        radius: 34.0,
        half_height: 82.0,
    }
}

// =================================================================================================
// 1. First-Hour Doors, Gates, Switches & Elevators (Glacial -> Southern Shelf -> Ice -> Sanctuary)
// =================================================================================================

#[test]
fn glacial_claptrap_doors_security_gate_and_no_relock_invariant() {
    let front_door = Door::synthetic_sliding(
        key(1),
        "Glacial_Dynamic.TheWorld:PersistentLevel.InterpActor_Front",
        [200.0, 0.0, 0.0],
        [0.0, 0.0, 180.0],
        0.85,
        DoorLockState::LockedByStory {
            reason: "Wait for Claptrap".to_string(),
        },
        Some("claptrap_place_gate".to_string()),
        Some(1),
    );
    let mut doors = DoorsState::from_doors(vec![front_door]);
    let world = CollisionWorld::new(Vec::new());
    let shape = player_shape();

    // Locked initially: player sees [LOCKED] and cannot open it.
    let prompt = doors.update_aim(&world, [0.0, 0.0, 90.0], Rotator::new(0, 0, 0));
    assert_eq!(prompt.as_deref(), Some("[LOCKED] Wait for Claptrap"));
    assert_eq!(doors.try_toggle_aimed(), Some(DoorToggleOutcome::Locked));
    assert!(doors.doors()[0].collision_enabled);

    // Seeded Glacial_P switch unlocks and opens Claptrap's Place gate.
    let mut story = seed_early_game_story_interactables("Glacial_P");
    assert!(story.get_by_id("pistol_cabinet").is_some());
    assert!(story.get_by_id("claptrap_eye").is_some());
    let ev = story
        .interact_by_id("claptrap_place_switch")
        .expect("claptrap_place_switch must activate");
    let cues = apply_events_to_doors(&[ev], &mut doors);
    assert_eq!(cues, vec![DoorAudioCue::Open]);
    assert!(matches!(doors.doors()[0].phase, DoorPhase::Opening(_)));

    // Step across collision threshold -> collision disables cleanly.
    for _ in 0..10 {
        doors.step(0.1, [0.0, 0.0, 82.0], &shape);
    }
    assert_eq!(doors.doors()[0].phase, DoorPhase::Open);
    assert!(!doors.doors()[0].collision_enabled);
    assert!(doors.doors()[0].progress >= COLLISION_OPEN_THRESHOLD);

    // Once opened, a late story lock_by_tag MUST NEVER re-lock an already-opened door.
    let relocked = doors.lock_by_tag(
        "claptrap_place_gate",
        DoorLockState::LockedByStory {
            reason: "Late trigger".to_string(),
        },
    );
    assert_eq!(relocked, 0);
    assert!(!doors.doors()[0].is_locked());
    assert_eq!(doors.doors()[0].phase, DoorPhase::Open);

    // Two-step Gun Cabinet: step 1 opens cabinet, step 2 does not re-open/duplicate.
    let cab_ev = story
        .interact_by_id("pistol_cabinet")
        .expect("pistol_cabinet must open once");
    assert!(matches!(cab_ev, StoryInteractEvent::Collected { .. }));
    assert_eq!(story.interact_by_id("pistol_cabinet"), None);
}

#[test]
fn southern_shelf_boom_bewm_gate_and_flynt_elevator_292_uu_rider_carry() {
    let boom_bewm_gate = Door::synthetic_sliding(
        key(10),
        "SouthernShelf_Dynamic.TheWorld:PersistentLevel.CorrugatedGate_Boom",
        [600.0, 0.0, 0.0],
        [0.0, 0.0, 260.0],
        0.9,
        DoorLockState::LockedByStory {
            reason: "Defeat Boom Bewm".to_string(),
        },
        Some("boom_bewm_gate".to_string()),
        Some(10),
    );
    let flynt_lift = Door::synthetic_elevator(
        key(11),
        "SouthernShelf_Dynamic.TheWorld:PersistentLevel.PanelHousePlatform_Flynt",
        [1000.0, 0.0, 100.0],
        [120.0, 120.0],
        24.0,
        292.0,
        1.2,
        Some("flynt_ship_lift".to_string()),
        Some(11),
    );
    let mut doors = DoorsState::from_doors(vec![boom_bewm_gate, flynt_lift]);
    assert_eq!(
        doors.door_interactivity_class(1),
        Some(DoorInteractivityClass::Elevator)
    );
    // Player cannot directly [E]-toggle the elevator platform itself; only the lever controls it.
    assert!(!doors.is_player_interactive(1));
    assert_eq!(doors.try_toggle_index(1), None);

    // Unlock and open Boom/Bewm gate.
    assert_eq!(doors.unlock_by_tag("boom_bewm_gate"), 1);
    assert_eq!(doors.set_open_by_tag("boom_bewm_gate", true), vec![DoorAudioCue::Open]);

    // Trigger Flynt's elevator lift switch (+292 uu Z travel).
    let mut shelf_story = seed_early_game_story_interactables("SouthernShelf_P");
    let lift_ev = shelf_story
        .interact_by_id("flynt_ship_lift_switch")
        .expect("flynt_ship_lift_switch must activate");
    let cues = apply_events_to_doors(&[lift_ev], &mut doors);
    assert_eq!(cues, vec![DoorAudioCue::Open]);

    // Player stands atop the elevator deck at z_top = 100.0 (feet at 100.0, center at 182.0).
    let shape = player_shape();
    let mut player_pos = [1000.0, 0.0, 182.0];
    let mut total_carry_z = 0.0_f64;

    for _ in 0..40 {
        let step = doors.step_with_rider_carry(0.05, player_pos, &shape);
        assert!(
            doors.doors()[1].collision_enabled,
            "elevator collision must remain permanently enabled across travel"
        );
        assert!(step.rider_carry_delta.iter().all(|c| c.is_finite()));
        if step.carried_door_index == Some(1) {
            player_pos[0] += step.rider_carry_delta[0];
            player_pos[1] += step.rider_carry_delta[1];
            player_pos[2] += step.rider_carry_delta[2];
            total_carry_z += step.rider_carry_delta[2];
            // Verify zero Z-clipping: feet stay flush with elevator top surface.
            let feet_z = player_pos[2] - 82.0;
            let deck_top = f64::from(doors.doors()[1].world_max[2]);
            assert!(
                (feet_z - deck_top).abs() < 1e-3,
                "rider Z drift detected: feet={feet_z} deck_top={deck_top}"
            );
        }
    }

    assert_eq!(doors.doors()[1].phase, DoorPhase::Open);
    assert!(
        (total_carry_z - 292.0).abs() < 1e-2,
        "expected full +292 uu rider carry, got {total_carry_z}"
    );
    assert!(doors.doors()[1].collision_enabled);
}

#[test]
fn doors_step_clamps_stall_dt_and_guards_non_finite_player_location() {
    let lift = Door::synthetic_elevator(
        key(20),
        "SouthernShelf_Dynamic.TheWorld:PersistentLevel.PanelHousePlatform_Stall",
        [0.0, 0.0, 0.0],
        [100.0, 100.0],
        20.0,
        292.0,
        1.0,
        Some("stall_lift".to_string()),
        Some(20),
    );
    let mut doors = DoorsState::from_doors(vec![lift]);
    let shape = player_shape();
    doors.set_open_by_tag("stall_lift", true);

    // Non-finite player location must return zero carry and leave state finite.
    let bad = doors.step_with_rider_carry(0.05, [f64::NAN, 0.0, 82.0], &shape);
    assert_eq!(bad.rider_carry_delta, [0.0, 0.0, 0.0]);
    assert_eq!(bad.carried_door_index, None);
    assert_eq!(doors.doors()[0].progress, 0.0);

    // Huge frame stall (dt = 10.0 s) is clamped to MAX_DOOR_STEP_DT_SEC (0.25 s).
    let stalled = doors.step_with_rider_carry(10.0, [0.0, 0.0, 82.0], &shape);
    assert!(stalled.rider_carry_delta.iter().all(|c| c.is_finite()));
    assert!(
        (doors.doors()[0].progress - MAX_DOOR_STEP_DT_SEC).abs() < 1e-5,
        "progress should advance by clamped dt={MAX_DOOR_STEP_DT_SEC}, got {}",
        doors.doors()[0].progress
    );
    assert!(doors.doors()[0].progress < 1.0);
    assert!(doors.doors()[0].collision_enabled);

    // Non-finite/negative dt are ignored safely.
    for dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0] {
        let r = doors.step_with_rider_carry(dt, [0.0, 0.0, 82.0], &shape);
        assert!(r.updates.is_empty());
        assert_eq!(r.rider_carry_delta, [0.0, 0.0, 0.0]);
    }
}

#[test]
fn three_horns_and_sanctuary_gates_and_garage_doors_classify_and_unlock() {
    let ice_gate = Door::synthetic_sliding(
        key(30),
        "Ice_Dynamic.TheWorld:PersistentLevel.SanctuaryGate_Main",
        [500.0, 0.0, 0.0],
        [0.0, 0.0, 320.0],
        1.0,
        DoorLockState::LockedByStory {
            reason: "Buzz Sanctuary Gate".to_string(),
        },
        Some("sanctuary_main_gate".to_string()),
        Some(30),
    );
    let mut ice_doors = DoorsState::from_doors(vec![ice_gate]);
    let mut ice_story = seed_early_game_story_interactables("Ice_P");
    let buzz = ice_story
        .interact_by_id("sanctuary_main_gate_buzzer")
        .expect("Ice_P buzzer must activate");
    let cues = apply_events_to_doors(&[buzz], &mut ice_doors);
    assert_eq!(cues, vec![DoorAudioCue::Open]);
    assert!(!ice_doors.doors()[0].is_locked());

    // Sanctuary Power Core socket + gate switch.
    let sanc_gate = Door::synthetic_sliding(
        key(40),
        "Sanctuary_Dynamic.TheWorld:PersistentLevel.SanctuaryGate_Inner",
        [800.0, 0.0, 0.0],
        [0.0, 0.0, 300.0],
        1.0,
        DoorLockState::LockedByStory {
            reason: "Power Required".to_string(),
        },
        Some("sanctuary_main_gate".to_string()),
        Some(40),
    );
    let mut garage_42 = Door::synthetic_sliding(
        key(42),
        "Sanctuary_Dynamic.TheWorld:PersistentLevel.InterpActor_42",
        [900.0, 100.0, 0.0],
        [0.0, 0.0, 220.0],
        0.85,
        DoorLockState::Unlocked,
        Some("sanctuary_garage_davis".to_string()),
        Some(42),
    );
    garage_42.mesh = "Prop_Town.Meshes.GarageDoor_Davis".to_string();
    let mut garage_43 = Door::synthetic_sliding(
        key(43),
        "Sanctuary_Dynamic.TheWorld:PersistentLevel.InterpActor_43",
        [1000.0, 100.0, 0.0],
        [0.0, 0.0, 220.0],
        0.85,
        DoorLockState::Unlocked,
        Some("sanctuary_garage_scooter".to_string()),
        Some(43),
    );
    garage_43.mesh = "Prop_Town.Meshes.GarageDoor_Scooter".to_string();
    assert_eq!(
        classify_door_interactivity(&garage_42),
        DoorInteractivityClass::PlayerUsable
    );
    assert_eq!(
        classify_door_interactivity(&garage_43),
        DoorInteractivityClass::PlayerUsable
    );

    let mut sanc_doors = DoorsState::from_doors(vec![sanc_gate, garage_42, garage_43]);
    let mut sanc_story = seed_early_game_story_interactables("Sanctuary_P");
    let socket_ev = sanc_story
        .interact_by_id("sanctuary_power_core_socket")
        .expect("Power Core socket must accept core");
    apply_events_to_doors(&[socket_ev], &mut sanc_doors);
    assert!(!sanc_doors.doors()[0].is_locked());

    // Open garage doors and verify late lock_by_tag does not re-lock them.
    assert_eq!(sanc_doors.set_open_by_tag("sanctuary_garage_davis", true), vec![DoorAudioCue::Open]);
    assert_eq!(sanc_doors.set_open_by_tag("sanctuary_garage_scooter", true), vec![DoorAudioCue::Open]);
    assert_eq!(
        sanc_doors.lock_by_tag(
            "sanctuary_garage_scooter",
            DoorLockState::LockedByStory {
                reason: "Blocked".to_string()
            }
        ),
        0
    );
}

// =================================================================================================
// 2. Overlapping Crosshair Interact Disambiguation
// =================================================================================================

#[test]
fn overlapping_cabinet_vs_pistol_and_open_container_disambiguation() {
    let cfg = InteractArbiterConfig::default();
    let eye = [0.0, 0.0, 64.0];
    let fwd = [1.0, 0.0, 0.0];

    // Step 1: Closed gun cabinet door is actionable; pistol not yet perched/accessible.
    let closed_cabinet = InteractTargetCandidate::new(
        100,
        InteractCandidateKind::LootContainer,
        [120.0, 0.0, 64.0],
    )
    .with_container_open_state(LootContainerOpenState::Closed);
    let pick1 = pick_best_interact_target(eye, fwd, &[closed_cabinet], &cfg, None)
        .expect("closed cabinet must be selectable");
    assert_eq!(pick1.scored.id, 100);

    // Step 2: Once cabinet is Open, the container is hard-rejected and the perched pistol inside wins.
    let open_cabinet = InteractTargetCandidate::new(
        100,
        InteractCandidateKind::LootContainer,
        [120.0, 0.0, 64.0],
    )
    .with_container_open_state(LootContainerOpenState::Open);
    let pistol_inside = InteractTargetCandidate::new(
        101,
        InteractCandidateKind::LootPickup,
        [124.0, 0.0, 64.0],
    )
    .with_perched_in_container(true)
    .with_equippable_gear(true)
    .with_actionability(InteractActionability::High);

    let pick2 = pick_best_interact_target(eye, fwd, &[open_cabinet, pistol_inside], &cfg, Some(100))
        .expect("perched pistol must win once cabinet is open");
    assert_eq!(pick2.scored.id, 101);
    assert_eq!(pick2.scored.kind, InteractCandidateKind::LootPickup);
}

#[test]
fn overlapping_claptrap_vs_door_hoist_vs_loot_power_core_vs_car_vendor_vs_door() {
    let mut arbiter = InteractPromptArbiter::new();
    let eye = [0.0, 0.0, 64.0];
    let fwd = [1.0, 0.0, 0.0];

    // Claptrap Talk vs nearby Door at identical aim & distance -> NPC Talk wins tie-bias cleanly.
    let claptrap = InteractCandidate::new(1, InteractCandidateKind::NpcTalk, [140.0, 0.0, 64.0])
        .with_subject_label("Claptrap");
    let door = InteractCandidate::new(2, InteractCandidateKind::Door, [140.0, 0.0, 64.0]);
    let r1 = arbiter
        .select(eye, fwd, &[door, claptrap])
        .expect("NPC or Door must be picked");
    assert_eq!(r1.id, 1);
    assert_eq!(r1.kind, InteractCandidateKind::NpcTalk);

    // Hoist lever vs nearby ground loot -> Switch/ElevatorSwitch wins tie-bias.
    arbiter.reset();
    let lever =
        InteractCandidate::new(10, InteractCandidateKind::ElevatorSwitch, [150.0, 0.0, 64.0]);
    let ammo = InteractCandidate::new(11, InteractCandidateKind::LootPickup, [150.0, 0.0, 64.0]);
    let r2 = arbiter
        .select(eye, fwd, &[ammo, lever])
        .expect("lever must beat overlapping ground loot on tie");
    assert_eq!(r2.id, 10);

    // Power Core socket vs Catch-A-Ride terminal: direct crosshair aim picks whichever is centered.
    arbiter.reset();
    let socket =
        InteractCandidate::new(20, InteractCandidateKind::PowerCoreSocket, [160.0, 0.0, 64.0]);
    let car = InteractCandidate::new(21, InteractCandidateKind::CatchARide, [160.0, 22.0, 64.0]);
    let r3 = arbiter
        .select(eye, fwd, &[car, socket])
        .expect("centered Power Core socket must win");
    assert_eq!(r3.id, 20);

    // Vending machine vs Door at identical aim & distance -> Vending machine wins tie-bias.
    arbiter.reset();
    let vendor =
        InteractCandidate::new(30, InteractCandidateKind::VendingMachine, [170.0, 0.0, 64.0]);
    let shop_door = InteractCandidate::new(31, InteractCandidateKind::Door, [170.0, 0.0, 64.0]);
    let r4 = arbiter
        .select(eye, fwd, &[shop_door, vendor])
        .expect("vendor must beat overlapping door on tie");
    assert_eq!(r4.id, 30);

    // Non-finite aim ray strictly returns None and clears active focus.
    assert!(arbiter.select([f32::NAN, 0.0, 0.0], fwd, &[InteractCandidate::new(99, InteractCandidateKind::Door, [100.0, 0.0, 0.0])]).is_none());
    assert_eq!(arbiter.active_id(), None);
}

// =================================================================================================
// 3. Camera Feel: ADS Blend, Sprint FOV Kick, Quadratic Explosion Shake, Pitch Clamp & NaN Guards
// =================================================================================================

#[test]
fn camera_ads_blend_sprint_kick_explosion_shake_and_pitch_clamping_are_stable() {
    let dt = 1.0_f32 / 60.0;
    let mut feel = CameraFeelState::new(90.0);

    // Sprint widens FOV smoothly by +5.0 deg.
    let sprint = CameraFeelInput {
        base_fov_deg: 90.0,
        is_sprinting: true,
        is_ads: false,
        ads_zoom_fov_deg: 45.0,
    };
    for _ in 0..90 {
        let s = feel.tick(&sprint, dt);
        assert!(s.is_finite());
    }
    assert!((feel.sample().effective_fov_deg - (90.0 + SPRINT_FOV_KICK_DEG)).abs() < 1e-2);

    // Entering ADS smoothly blends down to zoom FOV without snapping and clears sprint kick.
    let ads = CameraFeelInput {
        base_fov_deg: 90.0,
        is_sprinting: true,
        is_ads: true,
        ads_zoom_fov_deg: 45.0,
    };
    let first_ads = feel.tick(&ads, dt);
    assert!(first_ads.effective_fov_deg < 95.0 && first_ads.effective_fov_deg > 45.0);
    for _ in 0..90 {
        feel.tick(&ads, dt);
    }
    assert!((feel.sample().effective_fov_deg - 45.0).abs() < 1e-2);
    assert!(damp_ads_fov_deg(90.0, 45.0, 16.0, f32::NAN).is_finite());

    // Quadratic explosion shake falloff for Boom / Bewm / Flynt.
    let half_bertha = compute_explosion_shake_trauma(
        BIG_BERTHA_SHAKE_RADIUS_UU * 0.5,
        BIG_BERTHA_SHAKE_RADIUS_UU,
        BIG_BERTHA_SHAKE_INTENSITY,
    );
    assert!((half_bertha - BIG_BERTHA_SHAKE_INTENSITY * 0.25).abs() < 1e-5);
    assert!(
        feel.add_explosion_shake(
            100.0,
            BONUS_PACKAGE_MIRV_SHAKE_RADIUS_UU,
            BONUS_PACKAGE_MIRV_SHAKE_INTENSITY,
        ) > 0.0
    );
    assert!(
        feel.add_explosion_shake(
            200.0,
            FLYNT_LEAP_SHAKE_RADIUS_UU,
            FLYNT_LEAP_SHAKE_INTENSITY,
        ) > 0.0
    );
    assert_eq!(feel.add_explosion_shake(f32::NAN, 500.0, 0.8), 0.0);
    assert_eq!(feel.add_explosion_shake(600.0, 500.0, 0.8), 0.0);
    assert!(feel.explosion_trauma() > 0.0 && feel.explosion_trauma() <= 1.0);
    for _ in 0..120 {
        let s = feel.tick(&ads, dt);
        assert!(s.is_finite());
    }
    assert_eq!(feel.explosion_trauma(), 0.0);

    // Pitch clamp stays strictly inside [-89 deg, +89 deg] across FlyCamera, impulses, and boss blends.
    let max_pitch_deg = PITCH_LIMIT as f64 / ROTATOR_UNITS_PER_DEGREE;
    assert!(max_pitch_deg < 89.0 && max_pitch_deg > 87.0);

    let cam = FlyCamera::at([0.0, 0.0, 64.0], Rotator::new(25000, 0, 0));
    assert_eq!(cam.pitch, PITCH_LIMIT);
    let impulse = CameraImpulseSample {
        fov_offset_deg: 500.0,
        pitch_offset_deg: 180.0,
        yaw_offset_deg: 0.0,
        roll_offset_deg: 90.0,
        eye_height_offset_uu: 0.0,
    };
    let posed = cam.apply_impulse(&impulse, 90.0);
    assert!(posed.is_finite());
    assert_eq!(posed.pitch, PITCH_LIMIT);
    assert!(posed.fov_deg >= CAMERA_FOV_MIN_DEG && posed.fov_deg <= CAMERA_FOV_MAX_DEG);

    // CombatCameraFeel + BossCardCameraBlend NaN/Inf resilience.
    let mut combat = CombatCameraFeel::new();
    combat.trigger_phaselock_pulse();
    assert!(combat.tick(f32::NAN).is_finite());
    let poisoned = BossCameraPose {
        position: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
        pitch: f32::INFINITY,
        yaw: f32::NAN,
        roll: f32::INFINITY,
        fov_deg: f32::NAN,
    };
    let safe_base = BossCameraPose::from_fly_camera(&cam, 90.0);
    let blended = blend_boss_card_pose(safe_base, poisoned, 0.5);
    assert!(blended.is_finite());
    let mut card = BossCardCameraBlend::start(safe_base, poisoned, 0.1, 0.1, 0.1);
    assert!(card.advance(f32::NAN, safe_base).is_finite());
    assert!(card.advance(1.0, safe_base).is_finite());
    assert!(!card.is_active());
}
