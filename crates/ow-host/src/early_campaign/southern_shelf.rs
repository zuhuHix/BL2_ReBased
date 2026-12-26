//! Chapter 2 (`SouthernShelf_P`) cooked anchors, initializer & Hammerlock/Boom Bewm/Flynt helpers.
//! Split from `early_campaign.rs` (AI-assisted (Antigravity / Gemini Helium)).

use super::*;
/// Dynamically discovered runtime world-space coordinates (`[x, y, z]` uu) for Chapter 2
/// (`SouthernShelf_P` / Southern Shelf) story landmarks read from the loaded [`Scene`]'s `.upk`
/// packages (lane PERF-4, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host anchor
/// mapping; zero hardcoded map coordinates).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CookedChapter2Anchors {
    /// Placed `WillowAIPawn` whose class, archetype, or path matches `Hammerlock` (`Pawn_Hammerlock`).
    pub hammerlock: Option<[f32; 3]>,
    /// Placed `WillowAIPawn` whose class, archetype, or path matches `Pawn_ClapTrap_Ep2`
    /// (falling back to generic `Pawn_ClapTrap` if absent).
    pub claptrap_ep2: Option<[f32; 3]>,
    /// Placed `PopulationOpportunityDen` or `WillowAIPawn` whose references match Boom
    /// (`PopDef_Boom`, falling back to `PopDef_BoomBoom` when no distinct `PopDef_Boom` exists).
    pub boom_bewm_arena: Option<[f32; 3]>,
    /// Placed `PopulationOpportunityDen` or `WillowAIPawn` whose references match Bewm
    /// (`PopDef_BoomBoom`, distinct from `PopDef_Boom`).
    pub bewm_arena: Option<[f32; 3]>,
    /// Placed `PopulationOpportunityPoint` / `PopulationOpportunityDen` / `WillowAIPawn` whose
    /// references match Big Bertha (`PopDef_CannonTurret`).
    pub big_bertha_turret: Option<[f32; 3]>,
    /// Placed `PopulationOpportunityDen` or `WillowAIPawn` whose references match Captain Flynt
    /// (`PopDef_Flynt`).
    pub captain_flynt_arena: Option<[f32; 3]>,
    /// Placed `WillowInteractiveObject` whose `InteractiveObjectDefinition` matches Liar's Berg's
    /// fuse box / power switch (`MO_Ep2_FuseBox`, `MO_Ep2b_ElectricalFuse`, or fallback
    /// `GenericSwitch` / `GenericFloorLever`).
    pub liars_berg_switch: Option<[f32; 3]>,
    /// Placed `WillowInteractiveObject` whose `InteractiveObjectDefinition` matches Captain Flynt's
    /// ship elevator lever (`GenericFloorLever`).
    pub flynt_elevator_lever: Option<[f32; 3]>,
}

impl CookedChapter2Anchors {
    /// Cooked `GATE_SEQUENCE.SeqAct_Interp_14` duration (s) for Liar's Berg gate (`InterpActor_19`,
    /// `CorrugatedGateHoles`; host animation timing **UNVERIFIED** live).
    pub const LIARS_BERG_GATE_INTERP_SEC: f32 = 5.71;
    /// Cooked `SeqAct_Interp_5` duration (s) for Hammerlock's Liar's Berg gate (`InterpActor_195`;
    /// host animation timing **UNVERIFIED** live).
    pub const HAMMERLOCK_GATE_INTERP_SEC: f32 = 6.0;
    /// Cooked `SeqAct_Interp_2` duration (s) for the Boom & Bewm drawbridge (`InterpActor_115` /
    /// `InterpActor_66`; host animation timing **UNVERIFIED** live).
    pub const BOOM_DRAWBRIDGE_INTERP_SEC: f32 = 12.05;
    /// Cooked `SeqAct_Interp_6` duration (s) for the destroyed Boom & Bewm arena gate
    /// (`InterpActor_182` / `InterpActor_183` `FlyntMainGateDestroyed`; **UNVERIFIED** live).
    pub const BOOM_ARENA_GATE_INTERP_SEC: f32 = 10.48;
    /// Cooked `SeqAct_Interp_15` / `InterpData_7` duration (s) for Captain Flynt's ship hoist
    /// (`WillowInteractiveObject_4` `GenericFloorLever`; **UNVERIFIED** live).
    pub const FLYNT_HOIST_INTERP_SEC: f32 = 7.46;
    /// Cooked `SeqAct_Interp_8` / `InterpData_15` duration (s) for `WillowElevator_1` ascent
    /// (**UNVERIFIED** live).
    pub const FLYNT_ELEVATOR_INTERP_SEC: f32 = 2.01;
    /// Cooked `WillowElevator_1` vertical Z-travel distance (uu, `InterpData_15` `+292 uu` ascent;
    /// **UNVERIFIED** live).
    pub const FLYNT_ELEVATOR_Z_TRAVEL_UU: f32 = 292.0;

    /// Returns a copy with any non-finite coordinate cleared to `None`.
    pub fn sanitized(self) -> Self {
        Self {
            hammerlock: self.hammerlock.filter(|p| is_finite_vec3(*p)),
            claptrap_ep2: self.claptrap_ep2.filter(|p| is_finite_vec3(*p)),
            boom_bewm_arena: self.boom_bewm_arena.filter(|p| is_finite_vec3(*p)),
            bewm_arena: self.bewm_arena.filter(|p| is_finite_vec3(*p)),
            big_bertha_turret: self.big_bertha_turret.filter(|p| is_finite_vec3(*p)),
            captain_flynt_arena: self.captain_flynt_arena.filter(|p| is_finite_vec3(*p)),
            liars_berg_switch: self.liars_berg_switch.filter(|p| is_finite_vec3(*p)),
            flynt_elevator_lever: self.flynt_elevator_lever.filter(|p| is_finite_vec3(*p)),
        }
    }

    /// Returns the number of populated finite Chapter 2 anchors (`0..=8`).
    pub fn anchor_count(&self) -> usize {
        [
            self.hammerlock,
            self.claptrap_ep2,
            self.boom_bewm_arena,
            self.bewm_arena,
            self.big_bertha_turret,
            self.captain_flynt_arena,
            self.liars_berg_switch,
            self.flynt_elevator_lever,
        ]
        .into_iter()
        .filter(|slot| slot.is_some_and(is_finite_vec3))
        .count()
    }

    /// Returns `true` when all 8 cooked Chapter 2 landmark anchors are populated and finite.
    pub fn is_complete(&self) -> bool {
        self.anchor_count() == 8
    }

    /// Returns `true` when at least one finite Chapter 2 anchor coordinate is populated.
    pub fn has_any(&self) -> bool {
        self.anchor_count() > 0
    }
}

#[derive(Default)]
pub(super) struct Chapter2AnchorCandidates {
    pub(super) hammerlock: Vec<(String, [f32; 3])>,
    pub(super) claptrap_ep2_primary: Vec<(String, [f32; 3])>,
    pub(super) claptrap_ep2_fallback: Vec<(String, [f32; 3])>,
    pub(super) boom_primary: Vec<(String, [f32; 3])>,
    pub(super) bewm_arena: Vec<(String, [f32; 3])>,
    pub(super) big_bertha_turret: Vec<(String, [f32; 3])>,
    pub(super) captain_flynt_arena: Vec<(String, [f32; 3])>,
    pub(super) liars_berg_fuse_box: Vec<(String, [f32; 3])>,
    pub(super) liars_berg_electrical_box: Vec<(String, [f32; 3])>,
    pub(super) liars_berg_switch_fallback: Vec<(String, [f32; 3])>,
    pub(super) flynt_elevator_lever: Vec<(String, [f32; 3])>,
}

impl Chapter2AnchorCandidates {
    pub(super) fn finalize(mut self) -> CookedChapter2Anchors {
        let pick = |list: &mut Vec<(String, [f32; 3])>| -> Option<[f32; 3]> {
            list.sort_by(|a, b| a.0.cmp(&b.0));
            list.first().map(|(_, pos)| *pos)
        };
        let claptrap_ep2 = pick(&mut self.claptrap_ep2_primary)
            .or_else(|| pick(&mut self.claptrap_ep2_fallback));
        let bewm_arena = pick(&mut self.bewm_arena);
        let boom_bewm_arena = pick(&mut self.boom_primary).or(bewm_arena);
        let captain_flynt_arena = pick(&mut self.captain_flynt_arena);
        let liars_berg_switch = pick(&mut self.liars_berg_fuse_box)
            .or_else(|| pick(&mut self.liars_berg_electrical_box))
            .or_else(|| pick(&mut self.liars_berg_switch_fallback));
        // When multiple `GenericFloorLever` actors exist (e.g. Captain Flynt's ship hoist lever
        // vs Matchstick's side-quest lever), prefer the one closest to Captain Flynt's arena so
        // export numbering never hijacks the ship hoist (`UNVERIFIED` host disambiguation).
        let flynt_elevator_lever = if let Some(flynt_pos) = captain_flynt_arena
            && self.flynt_elevator_lever.len() > 1
        {
            self.flynt_elevator_lever.sort_by(|a, b| {
                let da = dist_sq_f64(a.1, flynt_pos).unwrap_or(f64::INFINITY);
                let db = dist_sq_f64(b.1, flynt_pos).unwrap_or(f64::INFINITY);
                da.total_cmp(&db).then_with(|| a.0.cmp(&b.0))
            });
            self.flynt_elevator_lever.first().map(|(_, pos)| *pos)
        } else {
            pick(&mut self.flynt_elevator_lever)
        };
        CookedChapter2Anchors {
            hammerlock: pick(&mut self.hammerlock),
            claptrap_ep2,
            boom_bewm_arena,
            bewm_arena,
            big_bertha_turret: pick(&mut self.big_bertha_turret),
            captain_flynt_arena,
            liars_berg_switch,
            flynt_elevator_lever,
        }
        .sanitized()
    }
}

pub(super) fn scan_package_for_chapter2_anchors(pkg: &Package, out: &mut Chapter2AnchorCandidates) {
    let pkg_key = pkg.name.to_ascii_lowercase();
    let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    for idx in 1..=count {
        let Ok(exp) = pkg.object(idx) else {
            continue;
        };
        if exp.class == 0 {
            continue;
        }
        let Ok(obj_path) = pkg.path_of(idx) else {
            continue;
        };
        if is_default_subobject_path(&obj_path) {
            continue;
        }
        let Ok(class_path) = pkg.path_of(exp.class) else {
            continue;
        };
        let class_short = class_path.rsplit('.').next().unwrap_or(&class_path);
        let is_interactive = class_short.eq_ignore_ascii_case("WillowInteractiveObject");
        let is_ai_pawn = class_short.eq_ignore_ascii_case("WillowAIPawn");
        let is_pop_den = matches!(
            class_short,
            "PopulationOpportunityDen"
                | "WillowPopulationOpportunityDen"
                | "PopulationOpportunityPoint"
                | "WillowPopulationOpportunityPoint"
                | "WillowPopulationPoint"
                | "PopulationPoint"
        );
        if !is_interactive && !is_ai_pawn && !is_pop_den {
            continue;
        }

        let Some(entries) = read_placed_actor_props(pkg, idx) else {
            continue;
        };
        let Some(location) = anchor_prop_vec3(&entries, "Location") else {
            continue;
        };
        if !is_finite_vec3(location) {
            continue;
        }
        let sort_key = format!("{pkg_key}:{}", obj_path.to_ascii_lowercase());

        if is_interactive {
            if let Some(def_ref) = anchor_prop_object(&entries, "InteractiveObjectDefinition")
                && let Ok(def_path) = pkg.path_of(def_ref)
            {
                let def_lower = def_path.to_ascii_lowercase();
                if def_lower.contains("mo_ep2_fusebox")
                    || def_lower.contains("mo_ep2b_electricalfuse")
                    || def_lower.contains("fusebox")
                    || def_lower.contains("electricalfuse")
                {
                    out.liars_berg_fuse_box.push((sort_key.clone(), location));
                } else if def_lower.contains("genericswitch")
                    || def_lower.contains("genericfloorlever")
                    || def_lower.contains("genericbutton")
                {
                    out.liars_berg_switch_fallback
                        .push((sort_key.clone(), location));
                }
                if def_lower.contains("genericfloorlever") {
                    out.flynt_elevator_lever.push((sort_key, location));
                }
            }
            continue;
        }

        let mut hints = vec![obj_path.clone(), class_path.clone()];
        if exp.archetype != 0
            && let Ok(arch_path) = pkg.path_of(exp.archetype)
        {
            hints.push(arch_path);
        }
        collect_object_ref_paths(pkg, idx, &entries, &mut hints);

        let hints_lower: Vec<String> = hints.iter().map(|h| h.to_ascii_lowercase()).collect();
        let matches_any = |needle: &str| hints_lower.iter().any(|h| h.contains(needle));

        if is_ai_pawn && matches_any("hammerlock") {
            out.hammerlock.push((sort_key.clone(), location));
        }
        if is_ai_pawn {
            if matches_any("pawn_claptrap_ep2") || matches_any("claptrap_ep2") {
                out.claptrap_ep2_primary.push((sort_key.clone(), location));
            } else if matches_any("pawn_claptrap") || matches_any("claptrap") {
                out.claptrap_ep2_fallback.push((sort_key.clone(), location));
            }
        }
        if is_pop_den || is_ai_pawn {
            let is_bewm = matches_any("popdef_boomboom")
                || matches_any("pawn_boomboom")
                || matches_any("boom_bewm")
                || matches_any("boombewm")
                || matches_any("bewm");
            if is_bewm {
                out.bewm_arena.push((sort_key.clone(), location));
            } else if matches_any("popdef_boom") || matches_any("pawn_boom") {
                out.boom_primary.push((sort_key.clone(), location));
            }
            if matches_any("popdef_cannonturret")
                || matches_any("pawn_cannonturret")
                || matches_any("cannonturret")
            {
                out.big_bertha_turret.push((sort_key.clone(), location));
            }
            if matches_any("pop_electricalbox") || matches_any("electricalbox") {
                out.liars_berg_electrical_box.push((sort_key.clone(), location));
            }
            if matches_any("popdef_flynt")
                || matches_any("pawn_flynt")
                || matches_any("captainflynt")
                || matches_any("captain_flynt")
            {
                out.captain_flynt_arena.push((sort_key, location));
            }
        }
    }
}

/// Scans an explicit slice of already-loaded `.upk` packages read-only for Chapter 2 landmark
/// anchors (`Pawn_Hammerlock`, `PopDef_Boom`/`PopDef_BoomBoom`, `PopDef_Flynt`, `MO_Ep2_FuseBox`)
/// using deterministic first-sorted-path selection (lane PERF-4; **UNVERIFIED** host extraction).
pub fn discover_cooked_chapter2_anchors_in_packages(packages: &[&Package]) -> CookedChapter2Anchors {
    let mut candidates = Chapter2AnchorCandidates::default();
    for pkg in packages {
        scan_package_for_chapter2_anchors(pkg, &mut candidates);
    }
    candidates.finalize()
}

/// Dynamically scans the loaded [`Scene`]'s persistent and streamed level `.upk` packages
/// read-only at runtime for Chapter 2 (`SouthernShelf_P` / Southern Shelf) landmark anchors:
/// - `WillowAIPawn` matching `Pawn_Hammerlock` (`hammerlock`)
/// - `PopulationOpportunityDen` / `WillowAIPawn` matching `PopDef_BoomBoom` / `PopDef_Boom` (`boom_bewm_arena`)
/// - `PopulationOpportunityDen` / `WillowAIPawn` matching `PopDef_Flynt` (`captain_flynt_arena`)
/// - `WillowInteractiveObject` -> `InteractiveObjectDefinition` matching `MO_Ep2_FuseBox` /
///   `MO_Ep2b_ElectricalFuse` (with fallback to `GenericSwitch` / `GenericFloorLever`) (`liars_berg_switch`)
///
/// Skips `Default__` exports, rejects non-finite coordinates, and resolves duplicates via
/// deterministic first-sorted-path selection (lane PERF-4, AI-assisted (Antigravity / Gemini 4
/// Neon); **UNVERIFIED** host extraction; zero hardcoded map coordinates).
pub fn discover_cooked_chapter2_anchors(scene: &Scene) -> CookedChapter2Anchors {
    let mut candidates = Chapter2AnchorCandidates::default();
    visit_scene_level_packages(scene, |pkg| {
        scan_package_for_chapter2_anchors(pkg, &mut candidates);
    });
    candidates.finalize()
}


pub(super) fn init_chapter2_southern_shelf(
    origin: [f32; 3],
    spawn_yaw_rad: f32,
    save: &mut CampaignSaveState,
    actors: &mut Vec<ManagedStoryActor>,
    interactables: &mut StoryInteractablesState,
) {
    let face_player_yaw = spawn_yaw_rad + std::f32::consts::PI;
    let berg_status = save.mission_status(MISSION_CLEANING_UP_THE_BERG);
    if berg_status == MissionSaveStatus::NotStarted {
        save.start_mission(MISSION_CLEANING_UP_THE_BERG, true);
    } else if berg_status == MissionSaveStatus::Active
        && save
            .mission_progress
            .get(MISSION_CLEANING_UP_THE_BERG)
            .is_some_and(|r| r.completed_objectives.iter().any(|o| o == "clear_liars_berg"))
    {
        save.mark_mission_ready_to_turn_in(MISSION_CLEANING_UP_THE_BERG);
    }

    let flynt_defeated = save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT)
        || save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED)
        || save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS)
        || save.mission_status(MISSION_BEST_MINION_EVER) == MissionSaveStatus::Completed;
    if flynt_defeated {
        save.record_boss_defeated(BOSS_ID_CAPTAIN_FLYNT);
        save.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED);
        save.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS);
        save.mark_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED);
        save.mark_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED);
    }

    // Monotonic Chapter 2 save-state consistency: defeating a later boss implies all earlier
    // mandatory gates (Liar's Berg raid, Hammerlock eye repair, fuse box, Boom & Bewm) are cleared
    // so reloading a mid/late Chapter 2 save never leaves stale blockers or respawns (`UNVERIFIED`).
    let boom_bewm_defeated = save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
        || save.has_story_flag(FLAG_BOOM_BEWM_DEFEATED)
        || flynt_defeated;
    if boom_bewm_defeated {
        save.record_boss_defeated(BOSS_ID_BOOM_BEWM);
        save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
    }

    let fuse_destroyed = save.has_story_flag(FLAG_LIARS_BERG_POWER_ON) || boom_bewm_defeated;
    if fuse_destroyed {
        save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
    }

    let berg_cleared = matches!(
        save.mission_status(MISSION_CLEANING_UP_THE_BERG),
        MissionSaveStatus::ReadyToTurnIn | MissionSaveStatus::Completed
    ) || save.has_story_flag(FLAG_LIARS_BERG_CLEARED)
        || fuse_destroyed;
    if berg_cleared {
        save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
    }
    if save.mission_status(MISSION_CLEANING_UP_THE_BERG) == MissionSaveStatus::Completed
        || fuse_destroyed
    {
        save.record_boss_intro_shown(BOSS_ID_SIR_HAMMERLOCK);
        save.mark_story_flag(FLAG_HAMMERLOCK_MET);
        save.unlock_fast_travel("Station_LiarsBerg");
    }

    // Friendly Sir Hammerlock & Claptrap at Liar's Berg cleanly ahead-left of spawn, clear of
    // the right-hand weapon viewmodel (`UNVERIFIED` host stand-in).
    actors.push(ManagedStoryActor::friendly(
        "sir_hammerlock",
        StoryActorArchetype::SirHammerlock,
        anchor_yaw(origin, spawn_yaw_rad, [340.0, -90.0, 0.0]),
        face_player_yaw,
        4u32,
    ));
    actors.push(ManagedStoryActor::friendly(
        "claptrap",
        StoryActorArchetype::Claptrap,
        anchor_yaw(origin, spawn_yaw_rad, [280.0, -25.0, 0.0]),
        face_player_yaw,
        3u32,
    ));

    let wave_alive = !berg_cleared;
    for (id, arch, off, level, hp_mult, max_shield) in [
        ("liars_berg_bandit_1", StoryActorArchetype::BanditPsycho, [740.0, -140.0, 0.0], 2u32, BANDIT_PSYCHO_HEALTH_MULT, 0.0),
        ("liars_berg_bandit_2", StoryActorArchetype::BanditMarauder, [780.0, 150.0, 0.0], 2, BANDIT_MARAUDER_HEALTH_MULT, 0.0),
        ("liars_berg_bandit_3", StoryActorArchetype::BanditMarauder, [920.0, 0.0, 0.0], 3, BANDIT_MARAUDER_HEALTH_MULT, 20.0),
    ] {
        actors.push(ManagedStoryActor::hostile(
            id,
            arch,
            anchor_yaw(origin, spawn_yaw_rad, off),
            face_player_yaw,
            ActorVitals { level, max_health: bl2_p1_enemy_max_health(level, hp_mult), max_shield },
            None,
            Some("liars_berg_wave"),
            wave_alive,
            wave_alive,
        ));
    }

    // Liar's Berg electric fence fuse box (`DestructibleFuseBox`, auto-opens `DOOR_TAG_LIARS_BERG_BARRIER`).
    let mut fuse_box = StoryInteractable::destructible_fuse_box(
        INTERACTABLE_LIARS_BERG_FUSE_BOX,
        "Electric Fence Fuse Box",
        anchor_yaw(origin, spawn_yaw_rad, [1280.0, 140.0, 60.0]),
        LIARS_BERG_FUSE_BOX_HP,
        Some(DOOR_TAG_LIARS_BERG_BARRIER.to_string()),
    )
    .with_auto_open_door(true);
    if fuse_destroyed {
        fuse_box.health = 0.0;
        fuse_box.state = StoryInteractableState::Destroyed;
    }
    interactables.push(fuse_box);

    // Captain Flynt's ship elevator lever (`PowerSwitch` driving `DOOR_TAG_FLYNT_ELEVATOR`;
    // overridden by cooked `GenericFloorLever` anchor when available; `UNVERIFIED` stand-in).
    let mut elevator_lever = StoryInteractable::power_switch(
        INTERACTABLE_FLYNT_ELEVATOR_LEVER,
        "Elevator Lever",
        anchor_yaw(origin, spawn_yaw_rad, [2680.0, 120.0, 60.0]),
        Some(DOOR_TAG_FLYNT_ELEVATOR.to_string()),
    )
    .with_prompt("[E] Operate Elevator Lever")
    .with_auto_open_door(true);
    if save.has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED) {
        elevator_lever.state = StoryInteractableState::Activated;
    }
    interactables.push(elevator_lever);

    // Hostile `"big_bertha_turret"` (`CannonTurret`, `player_operable = false`, 360-deg swivel
    // arc aligned with `BOSS_INTRO_TRIGGER_RANGE_UU` so it never shells the player before Boom &
    // Bewm introduce/aggro; no door unlock tag so destroying the turret never prematurely unlocks
    // `"boom_bewm_gate"`).
    let mut big_bertha = StoryInteractable::cannon_turret(
        INTERACTABLE_BIG_BERTHA_TURRET,
        "Big Bertha",
        anchor_yaw(origin, spawn_yaw_rad, [2280.0, 260.0, 60.0]),
        BIG_BERTHA_TURRET_HP,
        TurretState::new(180.0, 360.0, BOSS_INTRO_TRIGGER_RANGE_UU, 2.5, false),
    );
    if boom_bewm_defeated {
        big_bertha.health = 0.0;
        big_bertha.state = StoryInteractableState::Destroyed;
    }
    interactables.push(big_bertha);

    let bb_visible = fuse_destroyed && !boom_bewm_defeated;
    let flynt_visible = boom_bewm_defeated && !flynt_defeated;
    for (id, arch, off, level, hp_mult, max_shield, boss_key, wave_tag, visible, alive) in [
        ("boom", StoryActorArchetype::BossBoom, [2100.0, -90.0, 0.0], 4u32, BOSS_BOOM_HEALTH_MULT, 40.0, Some(BOSS_ID_BOOM_BEWM), "boom_bewm_wave", bb_visible, !boom_bewm_defeated),
        ("bewm", StoryActorArchetype::BossBewm, [2200.0, 90.0, 0.0], 4, BOSS_BEWM_HEALTH_MULT, 50.0, Some(BOSS_ID_BOOM_BEWM), "boom_bewm_wave", bb_visible, !boom_bewm_defeated),
        ("captain_flynt", StoryActorArchetype::BossCaptainFlynt, [3050.0, 0.0, 0.0], 5, BOSS_CAPTAIN_FLYNT_HEALTH_MULT, 120.0, Some(BOSS_ID_CAPTAIN_FLYNT), "captain_flynt_wave", flynt_visible, !flynt_defeated),
        ("flynt_psycho_1", StoryActorArchetype::BanditPsycho, [2920.0, -140.0, 0.0], 4, BANDIT_PSYCHO_HEALTH_MULT, 0.0, None, "captain_flynt_wave", flynt_visible, !flynt_defeated),
        ("flynt_marauder_1", StoryActorArchetype::BanditMarauder, [2920.0, 140.0, 0.0], 4, BANDIT_MARAUDER_HEALTH_MULT, 30.0, None, "captain_flynt_wave", flynt_visible, !flynt_defeated),
    ] {
        actors.push(ManagedStoryActor::hostile(
            id,
            arch,
            anchor_yaw(origin, spawn_yaw_rad, off),
            face_player_yaw,
            ActorVitals { level, max_health: bl2_p1_enemy_max_health(level, hp_mult), max_shield },
            boss_key,
            Some(wave_tag),
            visible,
            alive,
        ));
    }
    // Normalize any partial optional side-quest flags already present on reload (0 writes on clean saves).
    let opt = SouthernShelfOptionalQuestState::from_save(save);
    let _ = opt.sync_into_save(save);
}


impl EarlyCampaignController {
    /// Overrides Chapter 2 (`SouthernShelf_P` / Southern Shelf) landmark placements with
    /// dynamically discovered runtime [`CookedChapter2Anchors`] (`hammerlock`,
    /// `boom_bewm_arena`, `captain_flynt_arena`, and `liars_berg_switch`), preserving
    /// spawn-relative fallbacks for any `None` or non-finite anchor (lane PERF-4, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host placement).
    pub fn with_cooked_chapter2_anchors(mut self, anchors: CookedChapter2Anchors) -> Self {
        let sanitized = anchors.sanitized();
        self.cooked_ch2_anchors = sanitized;
        if self.mode != MapMode::Chapter2SouthernShelf {
            return self;
        }

        let flynt_done = self.save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT)
            || self.save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED);

        let set_actor_yaw = |actors: &mut [ManagedStoryActor], id: &str, yaw: f32| {
            if yaw.is_finite()
                && let Some(actor) = actors.iter_mut().find(|a| a.id == id)
            {
                actor.yaw_rad = yaw;
            }
        };

        if let Some(pos) = sanitized.hammerlock {
            self.set_actor_feet("sir_hammerlock", pos);
            let berg_yaw = yaw_toward_f32(pos, self.spawn_origin_uu, self.spawn_yaw_rad);
            set_actor_yaw(&mut self.actors, "sir_hammerlock", berg_yaw);
            self.set_actor_feet("liars_berg_bandit_1", anchor_yaw(pos, berg_yaw, [420.0, -170.0, 0.0]));
            self.set_actor_feet("liars_berg_bandit_2", anchor_yaw(pos, berg_yaw, [460.0, 175.0, 0.0]));
            self.set_actor_feet("liars_berg_bandit_3", anchor_yaw(pos, berg_yaw, [600.0, 0.0, 0.0]));
            set_actor_yaw(&mut self.actors, "liars_berg_bandit_1", berg_yaw);
            set_actor_yaw(&mut self.actors, "liars_berg_bandit_2", berg_yaw);
            set_actor_yaw(&mut self.actors, "liars_berg_bandit_3", berg_yaw);
            let ct_target = if flynt_done {
                self.portal_position_for_destination("Ice_P")
                    .map(|p| anchor_yaw(p, self.spawn_yaw_rad, [-110.0, -70.0, 0.0]))
                    .unwrap_or_else(|| anchor_yaw(pos, berg_yaw, [110.0, 95.0, 0.0]))
            } else {
                anchor_yaw(pos, berg_yaw, [110.0, 95.0, 0.0])
            };
            self.set_actor_feet("claptrap", ct_target);
            set_actor_yaw(&mut self.actors, "claptrap", berg_yaw);
        }

        if let Some(pos) = sanitized.claptrap_ep2
            && !flynt_done
        {
            self.set_actor_feet("claptrap", pos);
            let ct_yaw = yaw_toward_f32(
                pos,
                self.spawn_origin_uu,
                self.spawn_yaw_rad + std::f32::consts::PI,
            );
            set_actor_yaw(&mut self.actors, "claptrap", ct_yaw);
        }

        if let Some(pos) = sanitized.liars_berg_switch {
            self.set_interactable_pos(INTERACTABLE_LIARS_BERG_FUSE_BOX, pos);
        }

        let bb_approach_ref = sanitized
            .liars_berg_switch
            .or(sanitized.hammerlock)
            .unwrap_or(self.spawn_origin_uu);
        if let Some(pos) = sanitized.boom_bewm_arena {
            self.set_actor_feet("boom", pos);
            let boom_yaw = yaw_toward_f32(pos, bb_approach_ref, self.spawn_yaw_rad + std::f32::consts::PI);
            set_actor_yaw(&mut self.actors, "boom", boom_yaw);
            if sanitized.bewm_arena.is_none() {
                self.set_actor_feet("bewm", anchor_yaw(pos, self.spawn_yaw_rad, [100.0, 180.0, 0.0]));
                set_actor_yaw(&mut self.actors, "bewm", boom_yaw);
            }
            if sanitized.big_bertha_turret.is_none() {
                self.set_interactable_pos(
                    INTERACTABLE_BIG_BERTHA_TURRET,
                    anchor_yaw(pos, self.spawn_yaw_rad, [180.0, 350.0, 60.0]),
                );
            }
        }

        if let Some(pos) = sanitized.bewm_arena {
            self.set_actor_feet("bewm", pos);
            let bewm_yaw = yaw_toward_f32(pos, bb_approach_ref, self.spawn_yaw_rad + std::f32::consts::PI);
            set_actor_yaw(&mut self.actors, "bewm", bewm_yaw);
        }

        if let Some(pos) = sanitized.big_bertha_turret {
            self.set_interactable_pos(INTERACTABLE_BIG_BERTHA_TURRET, pos);
        }

        if let Some(pos) = sanitized.flynt_elevator_lever {
            if let Some(lever) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_FLYNT_ELEVATOR_LEVER))
            {
                lever.position_uu = pos;
                lever.target_door_tag = Some(DOOR_TAG_FLYNT_ELEVATOR.to_string());
                lever.auto_open_door = true;
            } else {
                let mut lever = StoryInteractable::power_switch(
                    INTERACTABLE_FLYNT_ELEVATOR_LEVER,
                    "Elevator Lever",
                    pos,
                    Some(DOOR_TAG_FLYNT_ELEVATOR.to_string()),
                )
                .with_prompt("[E] Operate Elevator Lever")
                .with_auto_open_door(true);
                if self.save.has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED) {
                    lever.state = StoryInteractableState::Activated;
                }
                self.interactables.push(lever);
            }
        }

        if let Some(pos) = sanitized.captain_flynt_arena {
            self.set_actor_feet("captain_flynt", pos);
            self.set_actor_feet("flynt_psycho_1", anchor_yaw(pos, self.spawn_yaw_rad, [-130.0, -140.0, 0.0]));
            self.set_actor_feet("flynt_marauder_1", anchor_yaw(pos, self.spawn_yaw_rad, [-130.0, 140.0, 0.0]));
            let flynt_approach_ref = sanitized
                .flynt_elevator_lever
                .or(sanitized.boom_bewm_arena)
                .unwrap_or(self.spawn_origin_uu);
            let flynt_yaw = yaw_toward_f32(
                pos,
                flynt_approach_ref,
                self.spawn_yaw_rad + std::f32::consts::PI,
            );
            set_actor_yaw(&mut self.actors, "captain_flynt", flynt_yaw);
            set_actor_yaw(&mut self.actors, "flynt_psycho_1", flynt_yaw);
            set_actor_yaw(&mut self.actors, "flynt_marauder_1", flynt_yaw);
        }

        self
    }

    /// Returns the active Chapter 2 cooked landmark anchors attached to this controller.
    pub fn cooked_chapter2_anchors(&self) -> CookedChapter2Anchors {
        self.cooked_ch2_anchors
    }

    /// Returns the active Chapter 2 (`SouthernShelf_P`) story beat (`1..=5`), or `0` when not in
    /// Chapter 2 (`UNVERIFIED` host progression index):
    /// - `1`: Arrival from `Glacial_P` (`WaterfrontToGlacial`) -> clear Liar's Berg bandits
    /// - `2`: Meet Sir Hammerlock (title card, eye repair, starter shield, Liar's Berg vendors) ->
    ///   accept *Best Minion Ever* -> destroy electric fence fuse box
    /// - `3`: Southern Shelf tundra -> Boom & Bewm + Big Bertha dual-boss arena
    /// - `4`: Ascend to Flynt's ship (hoist/elevator lever) -> defeat Captain Flynt
    /// - `5`: Board Claptrap's ship -> travel to `Ice_P` (`WaterfrontToIce`)
    pub fn chapter2_beat_index(&self) -> u8 {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return 0;
        }
        let berg = self.save.mission_status(MISSION_CLEANING_UP_THE_BERG);
        let berg_cleared = matches!(
            berg,
            MissionSaveStatus::ReadyToTurnIn | MissionSaveStatus::Completed
        ) || self.save.has_story_flag(FLAG_LIARS_BERG_CLEARED);
        let power_on = self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON);
        let boom_done = self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
            || self.save.has_story_flag(FLAG_BOOM_BEWM_DEFEATED);
        let ship_exit = self.chapter2_ship_exit_unlocked();

        // Enforce strict live monotonicity (matching `sanitize_chapter2_for_reload`) so an
        // out-of-order boss flag cannot skip ahead while an earlier mandatory gate is still unset.
        if !berg_cleared {
            return 1;
        }
        if !power_on {
            return 2;
        }
        if !boom_done {
            return 3;
        }
        if !ship_exit {
            return 4;
        }
        5
    }

    /// Returns `true` once Beat 2's Sir Hammerlock eye-repair / Liar's Berg clear unlocks the
    /// Liar's Berg vending machines (`VendingMachine_HealthItems`, `VendingMachine_Weapons`,
    /// `VendingMachine_GrenadesAndAmmo`; **UNVERIFIED** host progression flag).
    pub fn chapter2_liars_berg_vendors_unlocked(&self) -> bool {
        self.mode == MapMode::Chapter2SouthernShelf
            && (self.save.has_story_flag(FLAG_HAMMERLOCK_MET)
                || self.save.mission_status(MISSION_CLEANING_UP_THE_BERG)
                    == MissionSaveStatus::Completed)
    }

    /// Returns `true` once Beat 4's Captain Flynt ship hoist / elevator lever
    /// (`INTERACTABLE_FLYNT_ELEVATOR_LEVER`) has been activated (**UNVERIFIED**).
    pub fn chapter2_flynt_elevator_activated(&self) -> bool {
        self.mode == MapMode::Chapter2SouthernShelf
            && self.save.has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED)
    }

    /// Returns `true` once Beat 4's Captain Flynt boss encounter is defeated and Beat 5's
    /// `WaterfrontToIce` ship travel station is unlocked (**UNVERIFIED**).
    pub fn chapter2_ship_exit_unlocked(&self) -> bool {
        self.mode == MapMode::Chapter2SouthernShelf
            && (self.save.has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED)
                || self.save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT)
                || self.save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED))
    }

    pub(super) fn is_big_bertha_intact_above_dismount(&self) -> bool {
        self.interactables
            .get_by_id(INTERACTABLE_BIG_BERTHA_TURRET)
            .is_some_and(|it| {
                it.state != StoryInteractableState::Destroyed
                    && it.max_health > 0.0
                    && it.health / it.max_health >= BOOM_DISMOUNT_HP_FRAC
            })
    }

    /// One-shot Chapter 2 Sir Hammerlock eye-repair beat: unblinds Claptrap, marks
    /// [`FLAG_HAMMERLOCK_MET`], emits [`WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX`], and queues
    /// Claptrap's cooked eye-repair VO cue once (`UNVERIFIED` host stand-in).
    pub(super) fn trigger_hammerlock_eye_repair(&mut self, pos_uu: [f32; 3]) -> bool {
        let newly_met = self.save.mark_story_flag(FLAG_HAMMERLOCK_MET);
        let was_blind = self.claptrap_blinded;
        self.claptrap_blinded = false;
        if newly_met || was_blind {
            self.pending_world_sfx.push(StoryWorldSfxEvent {
                event_name: WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX,
                position_uu: sanitize_pos(pos_uu),
                gain: 0.88,
                max_distance_uu: 3_000.0,
            });
            if self.save.mark_story_flag("ep2_vo_claptrap_eye_repaired") {
                // UNVERIFIED: Claptrap reacts to Hammerlock's optic repair in Liar's Berg.
                self.queue_dialog_with_event(
                    "Claptrap",
                    "Echo-Claptrap",
                    "",
                    DialogDelivery {
                        is_echo: false,
                        priority: 85,
                        duration_sec: constants::VO_EP2_CLAPTRAP_EYE_REPAIRED_DURATION_SEC,
                    },
                    Some(constants::VO_EP2_CLAPTRAP_EYE_REPAIRED),
                );
            }
            return true;
        }
        false
    }

    /// Returns the canonical slice of verified cooked Wwise VO event names wired for Chapter 2
    /// (`SouthernShelf_P`; host trigger timings remain **UNVERIFIED** against the running game).
    pub const fn chapter2_cooked_vo_events() -> &'static [&'static str] {
        constants::CHAPTER2_COOKED_VO_EVENTS
    }

    /// Looks up the measured Wwise WEM fallback duration in seconds (bounded finite `1.5..=25.0 s`)
    /// for a wired early-campaign VO event name (ASCII case-insensitive, with or without `Ak_`
    /// prefix), or `None` when unknown.
    ///
    /// Provenance: `measured from local Audio_Banks.pck WEM headers; host subtitle hold pacing
    /// UNVERIFIED` (AI-assisted (Antigravity / remote zuhuPC worker)).
    pub fn cooked_vo_fallback_duration_sec(event_name: &str) -> Option<f32> {
        constants::cooked_vo_fallback_duration_sec(event_name)
    }

    /// Triggers a one-shot Chapter 2 (`SouthernShelf_P`) story beat VO cue idempotently via
    /// persistent story flags so repeated ticks or save/reloads never spam duplicate lines
    /// (**UNVERIFIED** host trigger timing).
    ///
    /// Supported beat tags:
    /// - `"liars_berg_welcome"` (Claptrap Liar's Berg arrival / Flynt & boat overview)
    /// - `"eye_repair"` (Claptrap optics repair reaction)
    /// - `"berg_cleared"` (Sir Hammerlock after clearing Liar's Berg)
    /// - `"shield_gift"` (Sir Hammerlock starter shield reward)
    /// - `"fuse_box"` (Claptrap electric fence fuse box cue)
    /// - `"boom_bewm_defeat"` (Claptrap post Boom & Bewm defeat cue)
    /// - `"flynt_elevator"` (Claptrap Captain Flynt ship hoist / elevator cue)
    /// - `"board_boat"` (Claptrap boarding boat to Three Horns Divide)
    pub fn trigger_chapter2_story_beat_vo(&mut self, beat_tag: &str) -> bool {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return false;
        }
        let norm = beat_tag.trim().to_ascii_lowercase();
        let (flag, speaker, portrait, subtitle, delivery, event_name) = match norm.as_str() {
            "liars_berg_welcome" | "welcome" => (
                "ep2_vo_liars_berg_welcome",
                "Claptrap",
                "Echo-Claptrap",
                "", // UNVERIFIED: Ch2 Southern Shelf arrival cue.
                DialogDelivery {
                    is_echo: true,
                    priority: 82,
                    duration_sec: constants::VO_EP2_CLAPTRAP_LIARS_BERG_WELCOME_DURATION_SEC,
                },
                constants::VO_EP2_CLAPTRAP_LIARS_BERG_WELCOME,
            ),
            "eye_repair" | "claptrap_eye_repaired" => (
                "ep2_vo_claptrap_eye_repaired",
                "Claptrap",
                "Echo-Claptrap",
                "", // UNVERIFIED: Ch2 Claptrap optic repair cue.
                DialogDelivery {
                    is_echo: false,
                    priority: 85,
                    duration_sec: constants::VO_EP2_CLAPTRAP_EYE_REPAIRED_DURATION_SEC,
                },
                constants::VO_EP2_CLAPTRAP_EYE_REPAIRED,
            ),
            "berg_cleared" | "cleaning_up_the_berg" => (
                "ep2_vo_hammerlock_berg_cleared",
                "Sir Hammerlock",
                "Echo-SirHammerlock",
                "", // UNVERIFIED: Ch2 Liar's Berg cleared objective cue.
                DialogDelivery {
                    is_echo: true,
                    priority: 84,
                    duration_sec: constants::VO_EP2_HAMMERLOCK_BERG_CLEARED_DURATION_SEC,
                },
                constants::VO_EP2_HAMMERLOCK_BERG_CLEARED,
            ),
            "shield_gift" | "starter_shield" => (
                "ep2_vo_hammerlock_shield_gift",
                "Sir Hammerlock",
                "Echo-SirHammerlock",
                "", // UNVERIFIED: Ch2 Hammerlock starter shield reward cue.
                DialogDelivery {
                    is_echo: true,
                    priority: 83,
                    duration_sec: constants::VO_EP2_HAMMERLOCK_SHIELD_GIFT_DURATION_SEC,
                },
                constants::VO_EP2_HAMMERLOCK_SHIELD_GIFT,
            ),
            "fuse_box" | "electric_fence" => (
                "ep2_vo_claptrap_fuse_box",
                "Claptrap",
                "Echo-Claptrap",
                "", // UNVERIFIED: Ch2 Liar's Berg fuse box objective cue.
                DialogDelivery {
                    is_echo: true,
                    priority: 84,
                    duration_sec: constants::VO_EP2_CLAPTRAP_FUSE_BOX_DURATION_SEC,
                },
                constants::VO_EP2_CLAPTRAP_FUSE_BOX,
            ),
            "boom_bewm_defeat" | "boom_bewm_cleared" => (
                "ep2_vo_boom_bewm_defeat",
                "Claptrap",
                "Echo-Claptrap",
                "", // UNVERIFIED: Ch2 Boom & Bewm defeat objective cue.
                DialogDelivery {
                    is_echo: true,
                    priority: 88,
                    duration_sec: constants::VO_EP2_BOOM_BEWM_DEFEAT_DURATION_SEC,
                },
                constants::VO_EP2_BOOM_BEWM_DEFEAT,
            ),
            "flynt_elevator" | "ship_elevator" | "flynt_ship" => (
                "ep2_vo_flynt_ship_elevator",
                "Claptrap",
                "Echo-Claptrap",
                "", // UNVERIFIED: Ch2 Flynt ship hoist objective cue.
                DialogDelivery {
                    is_echo: true,
                    priority: 86,
                    duration_sec: constants::VO_EP2_FLYNT_SHIP_ELEVATOR_DURATION_SEC,
                },
                constants::VO_EP2_FLYNT_SHIP_ELEVATOR,
            ),
            "board_boat" | "claptrap_boat" | "board_ship" => (
                "ep2_vo_board_claptrap_boat",
                "Claptrap",
                "Echo-Claptrap",
                "", // UNVERIFIED: Ch2 Claptrap boat departure objective cue.
                DialogDelivery {
                    is_echo: true,
                    priority: 90,
                    duration_sec: constants::VO_EP2_BOARD_CLAPTRAP_BOAT_DURATION_SEC,
                },
                constants::VO_EP2_BOARD_CLAPTRAP_BOAT,
            ),
            _ => return false,
        };
        if !self.save.mark_story_flag(flag) {
            return false;
        }
        self.queue_dialog_with_event(speaker, portrait, subtitle, delivery, Some(event_name));
        true
    }

    /// Creates a fresh [`FlyntDeckGrateHazardState`] anchored to Captain Flynt's current arena
    /// position (or `spawn_origin_uu` if not yet spawned; `UNVERIFIED` host bounds and DPS).
    pub fn new_flynt_deck_grate_hazard_state(&self) -> FlyntDeckGrateHazardState {
        let center_uu = self
            .actors
            .iter()
            .find(|a| a.id == "captain_flynt")
            .map(|a| a.feet_pos_uu)
            .or(self.cooked_ch2_anchors.captain_flynt_arena)
            .unwrap_or(self.spawn_origin_uu);
        FlyntDeckGrateHazardState::new(center_uu)
    }

    /// Evaluates Captain Flynt's burning deck-grate floor hazard for one tick against
    /// `player_pos_uu`, syncing phase state from the live `"captain_flynt"` boss actor
    /// (`FlyntDeckBurstTelegraph` -> `FlyntFlameCloakEnraged` -> `FlyntFlameCloakCooldown`) and
    /// emitting throttled Fire DoT hazard damage only while burning and the player stands grounded
    /// inside the grate bounds (`UNVERIFIED` host bounds, DPS, and tick interval).
    pub fn evaluate_flynt_deck_grate_hazard(
        &self,
        hazard: &mut FlyntDeckGrateHazardState,
        player_pos_uu: [f32; 3],
        dt_sec: f32,
    ) -> FlyntDeckGrateHazardEval {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return evaluate_flynt_deck_grate_hazard(
                hazard,
                BossSignaturePhase::Standard,
                false,
                player_pos_uu,
                dt_sec,
            );
        }
        let Some(flynt) = self.actors.iter().find(|a| a.id == "captain_flynt") else {
            return evaluate_flynt_deck_grate_hazard(
                hazard,
                BossSignaturePhase::Standard,
                false,
                player_pos_uu,
                dt_sec,
            );
        };
        if is_finite_vec3(flynt.feet_pos_uu) {
            hazard.grate_center_uu = flynt.feet_pos_uu;
        }
        evaluate_flynt_deck_grate_hazard(
            hazard,
            flynt.boss_signature_phase,
            flynt.alive && flynt.visible,
            player_pos_uu,
            dt_sec,
        )
    }

    /// Exports bounded 3D floating mission marker descriptors for Chapter 2 (`SouthernShelf_P`)
    /// matching Wave 14's [`crate::overlay::WorldMissionMarker`] contract (**UNVERIFIED** host
    /// HUD anchors; zero verbatim Gearbox dialogue).
    pub fn chapter2_world_mission_markers(
        &self,
        player_pos_uu: [f32; 3],
        bob_phase_sec: f32,
    ) -> Vec<crate::overlay::WorldMissionMarker> {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return Vec::new();
        }
        let origin = if is_finite_vec3(player_pos_uu) {
            player_pos_uu
        } else {
            self.spawn_origin_uu
        };
        let phase = if bob_phase_sec.is_finite() {
            bob_phase_sec
        } else {
            0.0
        };
        let mut out = Vec::new();
        let mut push_marker = |pos: [f32; 3],
                               kind: crate::overlay::WorldMissionMarkerKind,
                               label: &str| {
            if out.len() >= crate::overlay::MAX_WORLD_MISSION_MARKERS || !is_finite_vec3(pos) {
                return;
            }
            let dist = dist_sq_f64(origin, pos).map(sqrt_f64).unwrap_or(0.0) as f32;
            let safe_dist = if dist.is_finite() && dist >= 0.0 {
                dist
            } else {
                0.0
            };
            out.push(crate::overlay::WorldMissionMarker::new(
                [pos[0], pos[1], pos[2] + 95.0],
                kind,
                safe_dist,
                Some(label.to_string()),
                phase,
            ));
        };

        let beat = self.chapter2_beat_index();
        let berg_status = self.save.mission_status(MISSION_CLEANING_UP_THE_BERG);
        let boom_done = self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
            || self.save.has_story_flag(FLAG_BOOM_BEWM_DEFEATED);
        let flynt_done = self.chapter2_ship_exit_unlocked();

        // Prefer a cooked/resolved Bounty Board interactable or actor position before falling
        // back to the UNVERIFIED relative offset near Hammerlock.
        let cooked_board_pos = self
            .interactables
            .items()
            .iter()
            .find(|it| {
                let id_low = it.id.to_ascii_lowercase();
                let name_low = it.display_name.to_ascii_lowercase();
                (id_low.contains("bounty_board")
                    || id_low.contains("bountyboard")
                    || name_low.contains("bounty board"))
                    && is_finite_vec3(it.position_uu)
            })
            .map(|it| it.position_uu)
            .or_else(|| {
                self.actors
                    .iter()
                    .find(|a| {
                        let id_low = a.id.to_ascii_lowercase();
                        let name_low = a.display_name.to_ascii_lowercase();
                        (id_low.contains("bounty_board")
                            || id_low.contains("bountyboard")
                            || name_low.contains("bounty board"))
                            && is_finite_vec3(a.feet_pos_uu)
                    })
                    .map(|a| a.feet_pos_uu)
            });
        let board_kind = if self.save.has_story_flag(FLAG_HAMMERLOCK_MET) {
            crate::overlay::WorldMissionMarkerKind::AvailableGiver
        } else {
            crate::overlay::WorldMissionMarkerKind::OptionalObjective
        };

        // Sir Hammerlock (`!` / `?` / hub marker).
        let mut board_emitted = false;
        if let Some(hl) = self.actors.iter().find(|a| a.id == "sir_hammerlock") {
            let kind = if berg_status == MissionSaveStatus::ReadyToTurnIn {
                crate::overlay::WorldMissionMarkerKind::ReadyTurnIn
            } else if berg_status == MissionSaveStatus::NotStarted
                || !self.save.has_story_flag(FLAG_HAMMERLOCK_MET)
            {
                crate::overlay::WorldMissionMarkerKind::AvailableGiver
            } else {
                crate::overlay::WorldMissionMarkerKind::OptionalObjective
            };
            push_marker(hl.feet_pos_uu, kind, "Sir Hammerlock");

            let board_pos = cooked_board_pos
                .unwrap_or_else(|| anchor_yaw(hl.feet_pos_uu, self.spawn_yaw_rad, [90.0, 120.0, 0.0]));
            push_marker(board_pos, board_kind, "Liar's Berg Bounty Board");
            board_emitted = true;
        }
        if !board_emitted
            && let Some(board_pos) = cooked_board_pos
        {
            push_marker(board_pos, board_kind, "Liar's Berg Bounty Board");
        }

        // Claptrap anchor.
        if let Some(ct) = self.actors.iter().find(|a| a.id == "claptrap") {
            let kind = if flynt_done {
                crate::overlay::WorldMissionMarkerKind::ActiveObjective
            } else {
                crate::overlay::WorldMissionMarkerKind::OptionalObjective
            };
            push_marker(ct.feet_pos_uu, kind, "Claptrap");
        }

        // Liar's Berg fuse box objective when cleared and power still off.
        if beat == 2
            && !self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON)
            && let Some(fb) = self
                .interactables
                .get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX)
                .filter(|it| it.state != StoryInteractableState::Destroyed)
        {
            push_marker(
                fb.position_uu,
                crate::overlay::WorldMissionMarkerKind::ActiveObjective,
                "Electric Fence Fuse Box",
            );
        }

        // Boom & Bewm arena marker.
        if !boom_done
            && let Some(boom) = self
                .actors
                .iter()
                .find(|a| a.id == "boom" || a.id == "bewm")
        {
            let kind = if beat == 3 {
                crate::overlay::WorldMissionMarkerKind::ActiveObjective
            } else {
                crate::overlay::WorldMissionMarkerKind::OptionalObjective
            };
            push_marker(boom.feet_pos_uu, kind, "Boom Bewm");
        }

        // Captain Flynt boss marker.
        if !flynt_done
            && let Some(flynt) = self.actors.iter().find(|a| a.id == "captain_flynt")
        {
            let kind = if beat == 4 {
                crate::overlay::WorldMissionMarkerKind::ActiveObjective
            } else {
                crate::overlay::WorldMissionMarkerKind::OptionalObjective
            };
            push_marker(flynt.feet_pos_uu, kind, "Captain Flynt");
        }

        // Claptrap's barge / exit to Three Horns Divide (`Ice_P`).
        let barge_pos = self
            .portal_position_for_destination("Ice_P")
            .filter(|p| is_finite_vec3(*p))
            .unwrap_or_else(|| anchor_yaw(self.spawn_origin_uu, self.spawn_yaw_rad, [3400.0, 0.0, 0.0]));
        let barge_kind = if flynt_done {
            crate::overlay::WorldMissionMarkerKind::ActiveObjective
        } else {
            crate::overlay::WorldMissionMarkerKind::OptionalObjective
        };
        push_marker(barge_pos, barge_kind, "Claptrap's Barge");

        out
    }

    /// Idempotent Chapter 2 (`SouthernShelf_P`) reload & anti-softlock invariant repair.
    /// Ensures monotonic progression from Captain Flynt -> Boom & Bewm -> Fuse Box -> Liar's Berg,
    /// unlocks matching doors, hides/kills defeated bosses, and sanitizes non-finite coordinates.
    /// Returns the number of repairs applied (`0` when already consistent; **UNVERIFIED**).
    pub fn sanitize_chapter2_for_reload(&mut self, doors: &mut DoorsState) -> usize {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return 0;
        }
        let mut repairs = 0usize;
        let fallback_origin = if is_finite_vec3(self.spawn_origin_uu) {
            self.spawn_origin_uu
        } else {
            [0.0, 0.0, 0.0]
        };

        for actor in &mut self.actors {
            if !is_finite_vec3(actor.feet_pos_uu) {
                actor.feet_pos_uu = fallback_origin;
                repairs += 1;
            }
        }

        if self.save.mission_status(MISSION_CLEANING_UP_THE_BERG) == MissionSaveStatus::NotStarted {
            self.save.start_mission(MISSION_CLEANING_UP_THE_BERG, true);
            repairs += 1;
        }

        let flynt_done = self.save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT)
            || self.save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED)
            || self.save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS)
            || self.save.has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED)
            || self.save.mission_status(MISSION_BEST_MINION_EVER) == MissionSaveStatus::Completed;
        let boom_done = flynt_done
            || self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
            || self.save.has_story_flag(FLAG_BOOM_BEWM_DEFEATED);
        let fuse_destroyed = boom_done || self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON);
        let berg_cleared = fuse_destroyed
            || self.save.has_story_flag(FLAG_LIARS_BERG_CLEARED)
            || matches!(
                self.save.mission_status(MISSION_CLEANING_UP_THE_BERG),
                MissionSaveStatus::ReadyToTurnIn | MissionSaveStatus::Completed
            );

        if berg_cleared && self.save.mark_story_flag(FLAG_LIARS_BERG_CLEARED) {
            repairs += 1;
        }
        let hammerlock_met = fuse_destroyed
            || self.save.has_story_flag(FLAG_HAMMERLOCK_MET)
            || self.save.mission_status(MISSION_CLEANING_UP_THE_BERG)
                == MissionSaveStatus::Completed;
        if berg_cleared || hammerlock_met {
            self.save.unlock_fast_travel("Station_LiarsBerg");
        }
        if hammerlock_met {
            if self.save.mark_story_flag(FLAG_HAMMERLOCK_MET) {
                repairs += 1;
            }
            self.save.record_boss_intro_shown(BOSS_ID_SIR_HAMMERLOCK);
        }
        if fuse_destroyed {
            if self.save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON) {
                repairs += 1;
            }
            if let Some(fb) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_LIARS_BERG_FUSE_BOX))
                && fb.state != StoryInteractableState::Destroyed
            {
                fb.health = 0.0;
                fb.state = StoryInteractableState::Destroyed;
                repairs += 1;
            }
            doors.unlock_by_tag(DOOR_TAG_LIARS_BERG_BARRIER);
            let _ = doors.set_open_by_tag(DOOR_TAG_LIARS_BERG_BARRIER, true);
            for actor in &mut self.actors {
                if matches!(
                    actor.id.as_str(),
                    "liars_berg_bandit_1" | "liars_berg_bandit_2" | "liars_berg_bandit_3"
                ) && (actor.alive || actor.visible)
                {
                    actor.alive = false;
                    actor.visible = false;
                    actor.health = 0.0;
                    actor.shield = 0.0;
                    repairs += 1;
                }
            }
        }
        if boom_done {
            self.save.record_boss_defeated(BOSS_ID_BOOM_BEWM);
            if self.save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED) {
                repairs += 1;
            }
            if let Some(turret) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_BIG_BERTHA_TURRET))
                && turret.state != StoryInteractableState::Destroyed
            {
                turret.health = 0.0;
                turret.state = StoryInteractableState::Destroyed;
                repairs += 1;
            }
            doors.unlock_by_tag(DOOR_TAG_BOOM_BEWM_GATE);
            let _ = doors.set_open_by_tag(DOOR_TAG_BOOM_BEWM_GATE, true);
            for actor in &mut self.actors {
                if matches!(actor.id.as_str(), "boom" | "bewm") && (actor.alive || actor.visible) {
                    actor.alive = false;
                    actor.visible = false;
                    actor.health = 0.0;
                    actor.shield = 0.0;
                    repairs += 1;
                }
            }
        }
        if self.save.has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED) || flynt_done {
            if self.save.mark_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED) {
                repairs += 1;
            }
            if let Some(lever) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_FLYNT_ELEVATOR_LEVER))
                && lever.state != StoryInteractableState::Activated
            {
                lever.state = StoryInteractableState::Activated;
                repairs += 1;
            }
            doors.unlock_by_tag(DOOR_TAG_FLYNT_ELEVATOR);
            let _ = doors.set_open_by_tag(DOOR_TAG_FLYNT_ELEVATOR, true);
        }
        if flynt_done {
            self.save.record_boss_defeated(BOSS_ID_CAPTAIN_FLYNT);
            if self.save.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED) {
                repairs += 1;
            }
            if self.save.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS) {
                repairs += 1;
            }
            if self.save.mark_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED) {
                repairs += 1;
            }
            if self.save.mission_status(MISSION_BEST_MINION_EVER) != MissionSaveStatus::Completed {
                self.save.complete_mission(MISSION_BEST_MINION_EVER);
                repairs += 1;
            }
            for actor in &mut self.actors {
                if matches!(
                    actor.id.as_str(),
                    "captain_flynt" | "flynt_psycho_1" | "flynt_marauder_1"
                ) && (actor.alive || actor.visible)
                {
                    actor.alive = false;
                    actor.visible = false;
                    actor.health = 0.0;
                    actor.shield = 0.0;
                    repairs += 1;
                }
            }
        }

        // Backfill prior ship-ascent checkpoints only when a ship-ascent flag is already set so
        // legacy saves without Wave 23 checkpoint data see zero unexpected repair churn.
        if let Some(cp) = SouthernShelfShipAscentCheckpoint::from_explicit_flags(&self.save) {
            repairs += cp.sync_into_save(&mut self.save);
        }
        let opt = SouthernShelfOptionalQuestState::from_save(&self.save);
        if opt.midgemong_defeated && self.save.record_boss_defeated(BOSS_ID_OPT_MIDGEMONG) {
            repairs += 1;
        }
        if opt.fur_turn_in_choice.is_some()
            && self.save.mark_story_flag(FLAG_CH2_OPT_FUR_ACCEPTED)
        {
            repairs += 1;
        }
        repairs += opt.sync_into_save(&mut self.save);

        repairs
    }

    /// Returns the active Chapter 2 ship-ascent checkpoint slug (`"gate_breach"` ..
    /// `"claptrap_boat_exit"`), or `None` outside Chapter 2 or before `GateBreach` is reached
    /// (**UNVERIFIED** host checkpoint progression).
    pub fn chapter2_ship_ascent_checkpoint(&self) -> Option<&'static str> {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return None;
        }
        SouthernShelfShipAscentCheckpoint::from_save(&self.save).map(|cp| cp.as_str())
    }

    /// Returns the 0-indexed Chapter 2 ship-ascent checkpoint step (`0..=4`), or `None` outside
    /// Chapter 2 or before `GateBreach` is reached (**UNVERIFIED**).
    pub fn chapter2_ship_ascent_step_index(&self) -> Option<u8> {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return None;
        }
        SouthernShelfShipAscentCheckpoint::from_save(&self.save).map(|cp| cp.step_index())
    }

    /// Monotonically advances the Chapter 2 ship-ascent checkpoint to `checkpoint` (accepting
    /// snake_case or PascalCase tokens). Returns `true` only when progression strictly advances;
    /// repeating or attempting to regress returns `false` (**UNVERIFIED**).
    pub fn advance_chapter2_ship_ascent(&mut self, checkpoint: &str) -> bool {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return false;
        }
        let Some(target) = SouthernShelfShipAscentCheckpoint::parse(checkpoint) else {
            return false;
        };
        let mut current = SouthernShelfShipAscentCheckpoint::from_save(&self.save);
        let advanced = match &mut current {
            Some(existing) => existing.advance_idempotent(target),
            None => {
                current = Some(target);
                true
            }
        };
        if let Some(cp) = current {
            let synced = cp.sync_into_save(&mut self.save);
            if cp == SouthernShelfShipAscentCheckpoint::ClaptrapBoatExit {
                self.save.record_boss_defeated(BOSS_ID_CAPTAIN_FLYNT);
                self.save.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED);
                self.save.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS);
                self.save.mark_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED);
            }
            if cp.step_index() >= SouthernShelfShipAscentCheckpoint::LowerDeck.step_index() {
                self.save.mark_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED);
            }
            return advanced || synced > 0;
        }
        false
    }

    /// Looks up the finite world-space respawn anchor (`[x, y, z]` uu) associated with the
    /// highest reached Chapter 2 ship-ascent checkpoint, falling back to `spawn_origin_uu` when
    /// no checkpoint is active (**UNVERIFIED** host coordinates).
    pub fn chapter2_ship_ascent_respawn_anchor(&self) -> Option<[f32; 3]> {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return None;
        }
        let cp = SouthernShelfShipAscentCheckpoint::from_save(&self.save)?;
        let boat_portal = self.portal_position_for_destination("Ice_P");
        Some(cp.respawn_anchor(
            self.spawn_origin_uu,
            self.spawn_yaw_rad,
            &self.cooked_ch2_anchors,
            boat_portal,
        ))
    }

    /// Returns the ordered `(checkpoint_slug, reached)` checklist for Chapter 2's ship ascent
    /// (**UNVERIFIED**).
    pub fn chapter2_ship_ascent_summary(&self) -> Vec<(&'static str, bool)> {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return Vec::new();
        }
        let active = SouthernShelfShipAscentCheckpoint::from_save(&self.save);
        SouthernShelfShipAscentCheckpoint::ALL
            .into_iter()
            .map(|cp| {
                let reached = active.is_some_and(|cur| cur.step_index() >= cp.step_index());
                (cp.as_str(), reached)
            })
            .collect()
    }

    /// Accepts Hammerlock's optional fur-collection branch in Southern Shelf idempotently
    /// (**UNVERIFIED** stand-in).
    pub fn chapter2_accept_fur_collection(&mut self) -> bool {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return false;
        }
        let mut opt = SouthernShelfOptionalQuestState::from_save(&self.save);
        if !opt.accept_fur_quest() {
            return false;
        }
        opt.sync_into_save(&mut self.save);
        true
    }

    /// Records one collected fur sample (capped at [`SOUTHERN_SHELF_FUR_SAMPLE_TARGET`]) and
    /// returns the current total count (**UNVERIFIED** stand-in).
    pub fn chapter2_collect_fur_sample(&mut self) -> u8 {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return 0;
        }
        let mut opt = SouthernShelfOptionalQuestState::from_save(&self.save);
        let _ = opt.record_fur_sample();
        opt.sync_into_save(&mut self.save);
        opt.fur_samples_collected
    }

    /// Returns `true` once all required fur samples are collected and no turn-in choice has
    /// been finalized yet (**UNVERIFIED**).
    pub fn chapter2_fur_collection_ready(&self) -> bool {
        self.mode == MapMode::Chapter2SouthernShelf
            && SouthernShelfOptionalQuestState::from_save(&self.save).is_fur_ready_to_turn_in()
    }

    /// Turns in Hammerlock's optional fur-collection branch to either `"hammerlock"` or
    /// `"claptrap"`. The choice is locked once completed and returns a clean-room reward tag
    /// (**UNVERIFIED**).
    pub fn chapter2_turn_in_fur_collection(
        &mut self,
        target: &str,
    ) -> Result<&'static str, &'static str> {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return Err("not_in_chapter2");
        }
        let Some(parsed) = SouthernShelfFurTurnInTarget::parse(target) else {
            return Err("invalid_turn_in_target");
        };
        let mut opt = SouthernShelfOptionalQuestState::from_save(&self.save);
        let reward_tag = opt.turn_in_fur_quest(parsed)?;
        opt.sync_into_save(&mut self.save);
        Ok(reward_tag)
    }

    /// Returns the locked turn-in choice (`"hammerlock"` or `"claptrap"`) if finalized, else `None`.
    pub fn chapter2_fur_turn_in_choice(&self) -> Option<&'static str> {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return None;
        }
        SouthernShelfOptionalQuestState::from_save(&self.save)
            .fur_turn_in_choice
            .map(|t| t.as_str())
    }

    /// Records defeating the optional cove miniboss Midgemong idempotently, returning `true`
    /// only on the first clear (**UNVERIFIED**).
    pub fn chapter2_record_midgemong_defeat(&mut self) -> bool {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return false;
        }
        let mut opt = SouthernShelfOptionalQuestState::from_save(&self.save);
        if !opt.record_midgemong_defeat() {
            return false;
        }
        opt.sync_into_save(&mut self.save);
        true
    }

    /// Returns `true` once Midgemong's optional cove encounter is marked defeated (**UNVERIFIED**).
    pub fn chapter2_midgemong_defeated(&self) -> bool {
        self.mode == MapMode::Chapter2SouthernShelf
            && SouthernShelfOptionalQuestState::from_save(&self.save).midgemong_defeated
    }

    /// Returns an ordered `(key, done)` summary of Chapter 2's optional side-quest objectives
    /// (**UNVERIFIED**).
    pub fn chapter2_optional_quest_summary(&self) -> Vec<(&'static str, bool)> {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return Vec::new();
        }
        SouthernShelfOptionalQuestState::from_save(&self.save).objective_summary()
    }

    /// Returns `true` when Hammerlock's optional fur-collection branch has been accepted in
    /// Chapter 2 (`SouthernShelf_P`; always `false` outside Chapter 2; **UNVERIFIED**).
    pub fn chapter2_fur_quest_accepted(&self) -> bool {
        self.mode == MapMode::Chapter2SouthernShelf
            && SouthernShelfOptionalQuestState::from_save(&self.save).fur_quest_accepted
    }

    /// Returns the number of collected fur samples in Chapter 2 (`0..=4`; `0` outside Chapter 2;
    /// **UNVERIFIED**).
    pub fn chapter2_fur_samples_collected(&self) -> u8 {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return 0;
        }
        SouthernShelfOptionalQuestState::from_save(&self.save).fur_samples_collected
    }

    /// Returns the target fur sample count in Chapter 2 (`0` outside Chapter 2; **UNVERIFIED**).
    pub fn chapter2_fur_sample_target(&self) -> u8 {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return 0;
        }
        SouthernShelfOptionalQuestState::from_save(&self.save).fur_sample_target
    }

    /// Returns a read-only snapshot `(accepted, samples_collected, sample_target, turn_in_choice,
    /// midgemong_defeated)` of [`SouthernShelfOptionalQuestState`] while in Chapter 2, or `None`
    /// on all other maps (**UNVERIFIED** host stand-in).
    pub fn chapter2_optional_quest_snapshot(
        &self,
    ) -> Option<(bool, u8, u8, Option<&'static str>, bool)> {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return None;
        }
        let opt = SouthernShelfOptionalQuestState::from_save(&self.save);
        Some((
            opt.fur_quest_accepted,
            opt.fur_samples_collected,
            opt.fur_sample_target,
            opt.fur_turn_in_choice.map(|t| t.as_str()),
            opt.midgemong_defeated,
        ))
    }

    /// Per-tick Chapter 2 optional side-quest invariant sync (strict no-op outside Chapter 2;
    /// zero writes on clean saves; **UNVERIFIED** host stand-in).
    pub(super) fn tick_chapter2_optional_quest(&mut self) {
        if self.mode != MapMode::Chapter2SouthernShelf {
            return;
        }
        let opt = SouthernShelfOptionalQuestState::from_save(&self.save);
        let _ = opt.sync_into_save(&mut self.save);
    }
}

/// Host stand-in half-extents `[dx, dy]` (uu) of Captain Flynt's ship deck-grate fire hazard
/// (`UNVERIFIED` against running `Borderlands2.exe`).
pub const FLYNT_DECK_GRATE_HALF_EXTENTS_XY_UU: [f32; 2] = [260.0, 220.0];

/// Host stand-in vertical floor band `[min_dz, max_dz]` (uu relative to grate center Z) where a
/// grounded player takes burning-grate Fire DoT; jumping clear above `+56 uu` avoids the fire
/// (`UNVERIFIED` against running `Borderlands2.exe`).
pub const FLYNT_DECK_GRATE_FLOOR_BAND_Z_UU: [f32; 2] = [-24.0, 56.0];

/// Host stand-in Fire DoT DPS for Captain Flynt's active burning deck grates (`UNVERIFIED`).
pub const FLYNT_DECK_GRATE_FIRE_DPS: f32 = 18.0;

/// Host stand-in tick throttle interval (seconds) for burning deck-grate Fire DoT (`UNVERIFIED`).
pub const FLYNT_DECK_GRATE_TICK_INTERVAL_SEC: f32 = 0.50;

/// Deterministic phase state for Captain Flynt's burning deck-grate floor hazard (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlyntDeckGratePhase {
    #[default]
    Inactive,
    TelegraphWindup,
    ActiveBurning,
    Cooldown,
}

/// Stateful evaluator data for Captain Flynt's burning deck-grate floor hazard (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct FlyntDeckGrateHazardState {
    pub grate_center_uu: [f32; 3],
    pub half_extents_xy_uu: [f32; 2],
    pub floor_band_z_uu: [f32; 2],
    pub fire_dps: f32,
    pub tick_interval_sec: f32,
    pub tick_accum_sec: f32,
    pub phase: FlyntDeckGratePhase,
    pub total_ticks_emitted: u64,
}

impl FlyntDeckGrateHazardState {
    /// Creates a new deck-grate hazard state centered at `grate_center_uu` (sanitizing non-finite
    /// coordinates to origin; `UNVERIFIED` defaults).
    pub fn new(grate_center_uu: [f32; 3]) -> Self {
        Self {
            grate_center_uu: sanitize_pos(grate_center_uu),
            half_extents_xy_uu: FLYNT_DECK_GRATE_HALF_EXTENTS_XY_UU,
            floor_band_z_uu: FLYNT_DECK_GRATE_FLOOR_BAND_Z_UU,
            fire_dps: FLYNT_DECK_GRATE_FIRE_DPS,
            tick_interval_sec: FLYNT_DECK_GRATE_TICK_INTERVAL_SEC,
            tick_accum_sec: 0.0,
            phase: FlyntDeckGratePhase::Inactive,
            total_ticks_emitted: 0,
        }
    }
}

/// Per-tick evaluation output from [`evaluate_flynt_deck_grate_hazard`] with visual/audio hook
/// flags for live HUD/VFX integration (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct FlyntDeckGrateHazardEval {
    pub phase: FlyntDeckGratePhase,
    pub is_telegraphing: bool,
    pub is_burning: bool,
    pub player_in_grate_bounds: bool,
    pub fire_damage_this_tick: f32,
    pub cue_tag: Option<&'static str>,
    pub vfx_flame_active: bool,
    pub audio_fire_loop_active: bool,
}

/// Advances and evaluates Captain Flynt's burning deck-grate floor hazard deterministically for
/// one frame (`UNVERIFIED` host stand-in).
///
/// - Rejects NaN/Inf/non-positive `dt_sec` and non-finite `player_pos_uu` cleanly (0 damage).
/// - Suppresses all hazard damage and VFX/audio immediately when `boss_alive == false`, during
///   telegraph windup or cooldown, or when the player jumps above `floor_band_z_uu[1]` or steps
///   outside `half_extents_xy_uu`.
/// - Throttles active Fire DoT into discrete ticks of `fire_dps * tick_interval_sec` every
///   `tick_interval_sec` seconds.
pub fn evaluate_flynt_deck_grate_hazard(
    hazard: &mut FlyntDeckGrateHazardState,
    boss_phase: BossSignaturePhase,
    boss_alive: bool,
    player_pos_uu: [f32; 3],
    dt_sec: f32,
) -> FlyntDeckGrateHazardEval {
    let (is_telegraphing, is_burning, is_cooldown) =
        helpers::classify_flynt_deck_grate_phase(boss_phase, boss_alive);
    let phase = if is_telegraphing {
        FlyntDeckGratePhase::TelegraphWindup
    } else if is_burning {
        FlyntDeckGratePhase::ActiveBurning
    } else if is_cooldown {
        FlyntDeckGratePhase::Cooldown
    } else {
        FlyntDeckGratePhase::Inactive
    };
    hazard.phase = phase;

    let cue_tag = match phase {
        FlyntDeckGratePhase::TelegraphWindup => Some("flynt_deck_grate_telegraph"),
        FlyntDeckGratePhase::ActiveBurning => Some("flynt_deck_grate_burning"),
        FlyntDeckGratePhase::Cooldown => Some("flynt_deck_grate_cooldown"),
        FlyntDeckGratePhase::Inactive => None,
    };

    let player_in_grate_bounds = helpers::is_point_inside_deck_grate_bounds(
        player_pos_uu,
        hazard.grate_center_uu,
        hazard.half_extents_xy_uu,
        hazard.floor_band_z_uu,
    );

    let dt = sanitize_dt(dt_sec);
    let mut fire_damage_this_tick = 0.0f32;
    let valid_tuning = hazard.fire_dps.is_finite()
        && hazard.fire_dps > 0.0
        && hazard.tick_interval_sec.is_finite()
        && hazard.tick_interval_sec > 0.0;

    if is_burning && player_in_grate_bounds && dt > 0.0 && valid_tuning {
        if !hazard.tick_accum_sec.is_finite() || hazard.tick_accum_sec < 0.0 {
            hazard.tick_accum_sec = 0.0;
        }
        hazard.tick_accum_sec += dt;
        let interval = hazard.tick_interval_sec;
        if hazard.tick_accum_sec + 1e-5 >= interval {
            let ticks = ((hazard.tick_accum_sec + 1e-5) / interval).floor().clamp(1.0, 10.0);
            hazard.tick_accum_sec = (hazard.tick_accum_sec - ticks * interval).max(0.0);
            fire_damage_this_tick = hazard.fire_dps * interval * ticks;
            hazard.total_ticks_emitted = hazard.total_ticks_emitted.saturating_add(ticks as u64);
        }
    } else if !is_burning {
        hazard.tick_accum_sec = 0.0;
    }

    FlyntDeckGrateHazardEval {
        phase,
        is_telegraphing,
        is_burning,
        player_in_grate_bounds,
        fire_damage_this_tick,
        cue_tag,
        vfx_flame_active: is_burning,
        audio_fire_loop_active: is_telegraphing || is_burning,
    }
}

// ------------------------------------------------------------------------------------------------
// Wave 23B: Ship-Ascent Checkpoints & Optional Side-Quest State (`UNVERIFIED` stand-ins)
// ------------------------------------------------------------------------------------------------

const FLAG_CH2_SHIP_GATE_BREACH: &str = "ep2_ship_gate_breach";
const FLAG_CH2_SHIP_LOWER_DECK: &str = "ep2_ship_lower_deck";
const FLAG_CH2_SHIP_UPPER_DECK: &str = "ep2_ship_upper_deck";
const FLAG_CH2_SHIP_FLYNT_ARENA: &str = "ep2_ship_flynt_arena";
const FLAG_CH2_SHIP_CLAPTRAP_BOAT_EXIT: &str = "ep2_ship_claptrap_boat_exit";

const FLAG_CH2_OPT_FUR_ACCEPTED: &str = "ep2_opt_fur_accepted";
const FLAG_CH2_OPT_FUR_TURNIN_HAMMERLOCK: &str = "ep2_opt_fur_turnin_hammerlock";
const FLAG_CH2_OPT_FUR_TURNIN_CLAPTRAP: &str = "ep2_opt_fur_turnin_claptrap";
const FLAG_CH2_OPT_MIDGEMONG_DEFEATED: &str = "ep2_opt_midgemong_defeated";
pub(super) const BOSS_ID_OPT_MIDGEMONG: &str = "midgemong";

/// Returns `true` when an interactable prop ID represents a Chapter 2 optional fur-sample pickup
/// (ASCII case-insensitive; **UNVERIFIED** host stand-in).
pub(super) fn is_fur_sample_interactable_id(id: &str) -> bool {
    let lower = id.trim().to_ascii_lowercase();
    lower.starts_with("fur_sample")
        || lower.starts_with("ch2_fur_sample")
        || lower.starts_with("southern_shelf_fur_sample")
        || lower.starts_with("ep2_opt_fur_sample")
}

const FUR_SAMPLE_FLAGS: [&str; 4] = [
    "ep2_opt_fur_sample_1",
    "ep2_opt_fur_sample_2",
    "ep2_opt_fur_sample_3",
    "ep2_opt_fur_sample_4",
];

/// Stand-in count of creature fur samples required for the optional Hammerlock branch
/// (`UNVERIFIED` against running `Borderlands2.exe`).
pub const SOUTHERN_SHELF_FUR_SAMPLE_TARGET: u8 = 4;

/// Monotonic checkpoint sequence for ascending Captain Flynt's ship in `SouthernShelf_P`
/// (clean-room own-words progression; **`UNVERIFIED`** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SouthernShelfShipAscentCheckpoint {
    GateBreach,
    LowerDeck,
    UpperDeck,
    FlyntArena,
    ClaptrapBoatExit,
}

impl SouthernShelfShipAscentCheckpoint {
    /// Canonical ordered list of all five ship-ascent checkpoints.
    pub const ALL: [Self; 5] = [
        Self::GateBreach,
        Self::LowerDeck,
        Self::UpperDeck,
        Self::FlyntArena,
        Self::ClaptrapBoatExit,
    ];

    /// Returns the 0-indexed progression step (`0..=4`).
    pub const fn step_index(self) -> u8 {
        match self {
            Self::GateBreach => 0,
            Self::LowerDeck => 1,
            Self::UpperDeck => 2,
            Self::FlyntArena => 3,
            Self::ClaptrapBoatExit => 4,
        }
    }

    /// Returns the canonical snake_case identifier for this checkpoint.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GateBreach => "gate_breach",
            Self::LowerDeck => "lower_deck",
            Self::UpperDeck => "upper_deck",
            Self::FlyntArena => "flynt_arena",
            Self::ClaptrapBoatExit => "claptrap_boat_exit",
        }
    }

    /// Returns a clean-room own-words display label (**UNVERIFIED**).
    #[allow(dead_code)]
    pub const fn label(self) -> &'static str {
        match self {
            Self::GateBreach => "Outer Gate Breach",
            Self::LowerDeck => "Lower Ship Deck",
            Self::UpperDeck => "Upper Ship Deck",
            Self::FlyntArena => "Captain Arena",
            Self::ClaptrapBoatExit => "Boat Departure Dock",
        }
    }

    /// Returns the persistent story flag key backing this checkpoint.
    pub const fn story_flag(self) -> &'static str {
        match self {
            Self::GateBreach => FLAG_CH2_SHIP_GATE_BREACH,
            Self::LowerDeck => FLAG_CH2_SHIP_LOWER_DECK,
            Self::UpperDeck => FLAG_CH2_SHIP_UPPER_DECK,
            Self::FlyntArena => FLAG_CH2_SHIP_FLYNT_ARENA,
            Self::ClaptrapBoatExit => FLAG_CH2_SHIP_CLAPTRAP_BOAT_EXIT,
        }
    }

    /// Returns the next checkpoint in the ship-ascent sequence, or `None` at the boat exit.
    #[allow(dead_code)]
    pub const fn next(self) -> Option<Self> {
        match self {
            Self::GateBreach => Some(Self::LowerDeck),
            Self::LowerDeck => Some(Self::UpperDeck),
            Self::UpperDeck => Some(Self::FlyntArena),
            Self::FlyntArena => Some(Self::ClaptrapBoatExit),
            Self::ClaptrapBoatExit => None,
        }
    }

    /// Parses a checkpoint token (snake_case or PascalCase, case-insensitive).
    pub fn parse(token: &str) -> Option<Self> {
        let norm: String = token
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect();
        match norm.as_str() {
            "gatebreach" => Some(Self::GateBreach),
            "lowerdeck" => Some(Self::LowerDeck),
            "upperdeck" => Some(Self::UpperDeck),
            "flyntarena" => Some(Self::FlyntArena),
            "claptrapboatexit" | "boatexit" => Some(Self::ClaptrapBoatExit),
            _ => None,
        }
    }

    /// Advances `self` monotonically forward to `target`. Returns `true` only if `self` moved
    /// strictly forward; equal or earlier targets are no-ops returning `false`.
    pub fn advance_idempotent(&mut self, target: Self) -> bool {
        if target.step_index() > self.step_index() {
            *self = target;
            true
        } else {
            false
        }
    }

    /// Computes a finite world-space respawn anchor (`[x, y, z]` uu) for this checkpoint using
    /// cooked anchors where available and spawn-relative fallbacks otherwise (**UNVERIFIED**).
    pub fn respawn_anchor(
        self,
        spawn_origin_uu: [f32; 3],
        spawn_yaw_rad: f32,
        cooked: &CookedChapter2Anchors,
        boat_portal_uu: Option<[f32; 3]>,
    ) -> [f32; 3] {
        let origin = sanitize_pos(spawn_origin_uu);
        let yaw = if spawn_yaw_rad.is_finite() {
            spawn_yaw_rad
        } else {
            0.0
        };
        let pos = match self {
            Self::GateBreach => cooked
                .boom_bewm_arena
                .filter(|p| is_finite_vec3(*p))
                .unwrap_or_else(|| anchor_yaw(origin, yaw, [2050.0, 0.0, 0.0])),
            Self::LowerDeck => cooked
                .flynt_elevator_lever
                .filter(|p| is_finite_vec3(*p))
                .map(|p| anchor_yaw(p, yaw, [-120.0, 0.0, 0.0]))
                .unwrap_or_else(|| anchor_yaw(origin, yaw, [2520.0, 0.0, 0.0])),
            Self::UpperDeck => cooked
                .flynt_elevator_lever
                .filter(|p| is_finite_vec3(*p))
                .map(|p| anchor_yaw(p, yaw, [140.0, 0.0, CookedChapter2Anchors::FLYNT_ELEVATOR_Z_TRAVEL_UU]))
                .unwrap_or_else(|| {
                    anchor_yaw(
                        origin,
                        yaw,
                        [2820.0, 0.0, CookedChapter2Anchors::FLYNT_ELEVATOR_Z_TRAVEL_UU],
                    )
                }),
            Self::FlyntArena => cooked
                .captain_flynt_arena
                .filter(|p| is_finite_vec3(*p))
                .map(|p| anchor_yaw(p, yaw, [-140.0, 0.0, 0.0]))
                .unwrap_or_else(|| {
                    anchor_yaw(
                        origin,
                        yaw,
                        [2940.0, 0.0, CookedChapter2Anchors::FLYNT_ELEVATOR_Z_TRAVEL_UU],
                    )
                }),
            Self::ClaptrapBoatExit => boat_portal_uu
                .filter(|p| is_finite_vec3(*p))
                .unwrap_or_else(|| anchor_yaw(origin, yaw, [3320.0, 0.0, 0.0])),
        };
        sanitize_pos(pos)
    }

    /// Reads the highest explicit `ep2_ship_*` checkpoint flag recorded on `save`, if any.
    pub fn from_explicit_flags(save: &CampaignSaveState) -> Option<Self> {
        Self::ALL
            .into_iter()
            .rev()
            .find(|cp| save.has_story_flag(cp.story_flag()))
    }

    /// Reconstructs the highest reached checkpoint from explicit flags plus implied mandatory
    /// Chapter 2 story milestones (**UNVERIFIED**).
    pub fn from_save(save: &CampaignSaveState) -> Option<Self> {
        let mut best = Self::from_explicit_flags(save);
        let promote = |cur: &mut Option<Self>, candidate: Self| {
            if cur.is_none_or(|c| candidate.step_index() > c.step_index()) {
                *cur = Some(candidate);
            }
        };
        if save.has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED)
            || save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT)
            || save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED)
            || save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS)
        {
            promote(&mut best, Self::ClaptrapBoatExit);
        } else if save.has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED) {
            promote(&mut best, Self::LowerDeck);
        } else if save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
            || save.has_story_flag(FLAG_BOOM_BEWM_DEFEATED)
        {
            promote(&mut best, Self::GateBreach);
        }
        best
    }

    /// Marks this checkpoint and every preceding checkpoint idempotently in `save`, returning the
    /// number of newly added flags.
    pub fn sync_into_save(self, save: &mut CampaignSaveState) -> usize {
        let mut added = 0usize;
        for cp in Self::ALL {
            if cp.step_index() <= self.step_index() && save.mark_story_flag(cp.story_flag()) {
                added += 1;
            }
        }
        added
    }
}

/// Optional turn-in recipient choice for Southern Shelf's fur-collection side branch
/// (clean-room own-words choice; **`UNVERIFIED`**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SouthernShelfFurTurnInTarget {
    Hammerlock,
    Claptrap,
}

impl SouthernShelfFurTurnInTarget {
    /// Returns the canonical snake_case recipient ID.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hammerlock => "hammerlock",
            Self::Claptrap => "claptrap",
        }
    }

    /// Returns a clean-room display label (**UNVERIFIED**).
    #[allow(dead_code)]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Hammerlock => "Sir Hammerlock",
            Self::Claptrap => "Claptrap",
        }
    }

    /// Returns the clean-room reward descriptor tag locked by this choice (**UNVERIFIED**).
    pub const fn reward_tag(self) -> &'static str {
        match self {
            Self::Hammerlock => "hammerlock_precision_reward",
            Self::Claptrap => "claptrap_novelty_reward",
        }
    }

    /// Returns the persistent story flag key recording this turn-in choice.
    pub const fn story_flag(self) -> &'static str {
        match self {
            Self::Hammerlock => FLAG_CH2_OPT_FUR_TURNIN_HAMMERLOCK,
            Self::Claptrap => FLAG_CH2_OPT_FUR_TURNIN_CLAPTRAP,
        }
    }

    /// Parses a turn-in target token (case-insensitive).
    pub fn parse(token: &str) -> Option<Self> {
        let norm = token.trim().to_ascii_lowercase();
        match norm.as_str() {
            "hammerlock" | "sir_hammerlock" | "sirhammerlock" => Some(Self::Hammerlock),
            "claptrap" => Some(Self::Claptrap),
            _ => None,
        }
    }
}

/// State machine for Southern Shelf's optional First-Hour branches: Hammerlock's fur-collection
/// quest (with mutually exclusive `Hammerlock` vs `Claptrap` turn-in) and the Midgemong cove
/// miniboss encounter (clean-room own-words state; **`UNVERIFIED`**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SouthernShelfOptionalQuestState {
    pub fur_quest_accepted: bool,
    pub fur_samples_collected: u8,
    pub fur_sample_target: u8,
    pub fur_turn_in_choice: Option<SouthernShelfFurTurnInTarget>,
    pub midgemong_defeated: bool,
}

impl Default for SouthernShelfOptionalQuestState {
    fn default() -> Self {
        Self::new()
    }
}

impl SouthernShelfOptionalQuestState {
    /// Creates an initial unstarted optional quest state.
    pub const fn new() -> Self {
        Self {
            fur_quest_accepted: false,
            fur_samples_collected: 0,
            fur_sample_target: SOUTHERN_SHELF_FUR_SAMPLE_TARGET,
            fur_turn_in_choice: None,
            midgemong_defeated: false,
        }
    }

    /// Accepts the fur-collection optional branch idempotently.
    pub fn accept_fur_quest(&mut self) -> bool {
        if self.fur_quest_accepted || self.fur_turn_in_choice.is_some() {
            return false;
        }
        self.fur_quest_accepted = true;
        true
    }

    /// Records one collected fur sample (auto-accepting if needed), capped at `fur_sample_target`.
    /// Returns `true` only when the counter strictly increased.
    pub fn record_fur_sample(&mut self) -> bool {
        if self.fur_turn_in_choice.is_some()
            || self.fur_samples_collected >= self.fur_sample_target
        {
            return false;
        }
        self.fur_quest_accepted = true;
        self.fur_samples_collected = self.fur_samples_collected.saturating_add(1);
        true
    }

    /// Returns `true` when all required fur samples are gathered and turn-in is still open.
    pub const fn is_fur_ready_to_turn_in(&self) -> bool {
        self.fur_quest_accepted
            && self.fur_samples_collected >= self.fur_sample_target
            && self.fur_turn_in_choice.is_none()
    }

    /// Locks the optional turn-in choice to `target`, returning the clean-room reward tag.
    /// Rejects premature turn-ins and refuses to overwrite an already finalized choice.
    pub fn turn_in_fur_quest(
        &mut self,
        target: SouthernShelfFurTurnInTarget,
    ) -> Result<&'static str, &'static str> {
        if self.fur_turn_in_choice.is_some() {
            return Err("fur_quest_already_turned_in");
        }
        if self.fur_samples_collected < self.fur_sample_target {
            return Err("fur_samples_incomplete");
        }
        self.fur_quest_accepted = true;
        self.fur_turn_in_choice = Some(target);
        Ok(target.reward_tag())
    }

    /// Marks the optional Midgemong cove miniboss defeated idempotently.
    pub fn record_midgemong_defeat(&mut self) -> bool {
        if self.midgemong_defeated {
            return false;
        }
        self.midgemong_defeated = true;
        true
    }

    /// Reconstructs optional quest state from persistent `CampaignSaveState` story flags.
    pub fn from_save(save: &CampaignSaveState) -> Self {
        let mut samples = 0u8;
        for (idx, flag) in FUR_SAMPLE_FLAGS.iter().enumerate() {
            if save.has_story_flag(flag) {
                samples = (idx + 1) as u8;
            }
        }
        let choice = if save.has_story_flag(FLAG_CH2_OPT_FUR_TURNIN_HAMMERLOCK) {
            Some(SouthernShelfFurTurnInTarget::Hammerlock)
        } else if save.has_story_flag(FLAG_CH2_OPT_FUR_TURNIN_CLAPTRAP) {
            Some(SouthernShelfFurTurnInTarget::Claptrap)
        } else {
            None
        };
        if choice.is_some() {
            samples = SOUTHERN_SHELF_FUR_SAMPLE_TARGET;
        }
        let accepted =
            save.has_story_flag(FLAG_CH2_OPT_FUR_ACCEPTED) || samples > 0 || choice.is_some();
        let midgemong = save.has_story_flag(FLAG_CH2_OPT_MIDGEMONG_DEFEATED)
            || save.is_boss_defeated(BOSS_ID_OPT_MIDGEMONG);
        Self {
            fur_quest_accepted: accepted,
            fur_samples_collected: samples,
            fur_sample_target: SOUTHERN_SHELF_FUR_SAMPLE_TARGET,
            fur_turn_in_choice: choice,
            midgemong_defeated: midgemong,
        }
    }

    /// Persists optional quest flags idempotently into `save`, returning count of newly set flags.
    pub fn sync_into_save(&self, save: &mut CampaignSaveState) -> usize {
        let mut added = 0usize;
        if self.fur_quest_accepted && save.mark_story_flag(FLAG_CH2_OPT_FUR_ACCEPTED) {
            added += 1;
        }
        let capped = (self.fur_samples_collected as usize).min(FUR_SAMPLE_FLAGS.len());
        for flag in &FUR_SAMPLE_FLAGS[..capped] {
            if save.mark_story_flag(flag) {
                added += 1;
            }
        }
        if let Some(target) = self.fur_turn_in_choice
            && save.mark_story_flag(target.story_flag())
        {
            added += 1;
        }
        if self.midgemong_defeated {
            if save.mark_story_flag(FLAG_CH2_OPT_MIDGEMONG_DEFEATED) {
                added += 1;
            }
            if save.record_boss_defeated(BOSS_ID_OPT_MIDGEMONG) {
                added += 1;
            }
        }
        added
    }

    /// Returns a deterministic `(objective_key, completed)` summary.
    pub fn objective_summary(&self) -> Vec<(&'static str, bool)> {
        vec![
            ("fur_quest_accepted", self.fur_quest_accepted),
            (
                "fur_samples_complete",
                self.fur_samples_collected >= self.fur_sample_target,
            ),
            ("fur_quest_turned_in", self.fur_turn_in_choice.is_some()),
            (
                "fur_turned_in_to_hammerlock",
                self.fur_turn_in_choice == Some(SouthernShelfFurTurnInTarget::Hammerlock),
            ),
            (
                "fur_turned_in_to_claptrap",
                self.fur_turn_in_choice == Some(SouthernShelfFurTurnInTarget::Claptrap),
            ),
            ("midgemong_defeated", self.midgemong_defeated),
        ]
    }
}

#[cfg(test)]
mod wave23_southern_shelf_unit_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn ship_ascent_and_optional_quests_are_send_sync_and_monotonic() {
        assert_send_sync::<SouthernShelfShipAscentCheckpoint>();
        assert_send_sync::<SouthernShelfFurTurnInTarget>();
        assert_send_sync::<SouthernShelfOptionalQuestState>();

        let mut cp = SouthernShelfShipAscentCheckpoint::GateBreach;
        assert!(!cp.advance_idempotent(SouthernShelfShipAscentCheckpoint::GateBreach));
        assert!(cp.advance_idempotent(SouthernShelfShipAscentCheckpoint::UpperDeck));
        assert!(!cp.advance_idempotent(SouthernShelfShipAscentCheckpoint::LowerDeck));
        assert_eq!(cp, SouthernShelfShipAscentCheckpoint::UpperDeck);
        assert_eq!(cp.next(), Some(SouthernShelfShipAscentCheckpoint::FlyntArena));
        assert!(cp.advance_idempotent(SouthernShelfShipAscentCheckpoint::ClaptrapBoatExit));
        assert_eq!(cp.next(), None);

        let cooked = CookedChapter2Anchors {
            captain_flynt_arena: Some([1000.0, 200.0, 300.0]),
            ..CookedChapter2Anchors::default()
        };
        let arena_anchor = SouthernShelfShipAscentCheckpoint::FlyntArena.respawn_anchor(
            [0.0, 0.0, 0.0],
            0.0,
            &cooked,
            Some([2000.0, 0.0, 0.0]),
        );
        assert!(arena_anchor.iter().all(|v| v.is_finite()));
        assert!((arena_anchor[0] - 860.0).abs() < 1e-3);

        let mut opt = SouthernShelfOptionalQuestState::new();
        assert_eq!(
            opt.turn_in_fur_quest(SouthernShelfFurTurnInTarget::Hammerlock),
            Err("fur_samples_incomplete")
        );
        for _ in 0..4 {
            assert!(opt.record_fur_sample());
        }
        assert!(!opt.record_fur_sample());
        assert!(opt.is_fur_ready_to_turn_in());
        assert_eq!(
            opt.turn_in_fur_quest(SouthernShelfFurTurnInTarget::Claptrap),
            Ok("claptrap_novelty_reward")
        );
        assert_eq!(
            opt.turn_in_fur_quest(SouthernShelfFurTurnInTarget::Hammerlock),
            Err("fur_quest_already_turned_in")
        );
        assert!(opt.record_midgemong_defeat());
        assert!(!opt.record_midgemong_defeat());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave42_chapter2_bounty_board_prefers_resolved_interactable_and_actor_over_fallback() {
        let origin = [100.0_f32, 200.0, 50.0];
        let mut ctrl = EarlyCampaignController::for_map_with_yaw(
            "SouthernShelf_P",
            origin,
            0.0,
            CampaignSaveState::default(),
            LevelTravelPortalSet::empty(),
        );
        let hl_pos = ctrl
            .actor_position("sir_hammerlock")
            .expect("Sir Hammerlock spawned");
        let fallback_expected = [hl_pos[0] + 90.0, hl_pos[1] + 120.0, hl_pos[2] + 95.0];
        let fallback_markers = ctrl.chapter2_world_mission_markers(origin, 0.0);
        let fallback_board = fallback_markers
            .iter()
            .find(|m| m.label.as_deref() == Some("Liar's Berg Bounty Board"))
            .expect("fallback Bounty Board marker");
        assert_eq!(fallback_board.world_pos, fallback_expected);

        // Non-finite Bounty Board interactable is ignored cleanly in favor of fallback.
        ctrl.interactables.push(StoryInteractable::power_switch(
            "liars_berg_bounty_board_nan",
            "Liar's Berg Bounty Board",
            [f32::NAN, 0.0, 0.0],
            None,
        ));
        let after_nan = ctrl.chapter2_world_mission_markers(origin, 0.0);
        assert_eq!(
            after_nan
                .iter()
                .find(|m| m.label.as_deref() == Some("Liar's Berg Bounty Board"))
                .unwrap()
                .world_pos,
            fallback_expected
        );

        // Finite resolved Bounty Board interactable wins over the UNVERIFIED offset.
        let cooked_pos = [1234.0_f32, -567.0, 89.0];
        ctrl.interactables.push(StoryInteractable::power_switch(
            "liars_berg_bounty_board",
            "Liar's Berg Bounty Board",
            cooked_pos,
            None,
        ));
        let with_cooked = ctrl.chapter2_world_mission_markers(origin, 0.0);
        let cooked_board = with_cooked
            .iter()
            .find(|m| m.label.as_deref() == Some("Liar's Berg Bounty Board"))
            .expect("cooked Bounty Board marker");
        assert_eq!(
            cooked_board.world_pos,
            [cooked_pos[0], cooked_pos[1], cooked_pos[2] + 95.0]
        );

        // Cooked Bounty Board marker is emitted even if Sir Hammerlock is absent.
        ctrl.actors.retain(|a| a.id != "sir_hammerlock");
        let without_hl = ctrl.chapter2_world_mission_markers(origin, 0.0);
        let orphan_board = without_hl
            .iter()
            .find(|m| m.label.as_deref() == Some("Liar's Berg Bounty Board"))
            .expect("cooked Bounty Board marker emitted without Hammerlock");
        assert_eq!(
            orphan_board.world_pos,
            [cooked_pos[0], cooked_pos[1], cooked_pos[2] + 95.0]
        );
    }

    #[test]
    fn wave42_chapter2_beat_index_stays_monotonic_on_live_out_of_order_flags() {
        let origin = [0.0_f32, 0.0, 0.0];
        let mut ctrl = EarlyCampaignController::for_map_with_yaw(
            "SouthernShelf_P",
            origin,
            0.0,
            CampaignSaveState::default(),
            LevelTravelPortalSet::empty(),
        );
        assert_eq!(ctrl.chapter2_beat_index(), 1);

        // Even if `FLAG_BOOM_BEWM_DEFEATED` is set live before Liar's Berg is cleared or power is
        // on, `chapter2_beat_index()` must NOT skip ahead to beat 4 until earlier gates are set.
        ctrl.save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
        assert_eq!(ctrl.chapter2_beat_index(), 1);

        ctrl.save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
        assert_eq!(ctrl.chapter2_beat_index(), 2);

        ctrl.save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
        assert_eq!(ctrl.chapter2_beat_index(), 4);

        // Running reload sanitization on an out-of-order save backfills earlier flags cleanly.
        ctrl.save
            .story_flags
            .retain(|f| !f.eq_ignore_ascii_case(FLAG_LIARS_BERG_POWER_ON));
        assert_eq!(ctrl.chapter2_beat_index(), 2);
        let mut doors = DoorsState::from_doors(Vec::new());
        let _ = ctrl.sanitize_chapter2_for_reload(&mut doors);
        assert_eq!(ctrl.chapter2_beat_index(), 4);
        assert!(ctrl.save.is_fast_travel_unlocked("Station_LiarsBerg"));
    }
}
