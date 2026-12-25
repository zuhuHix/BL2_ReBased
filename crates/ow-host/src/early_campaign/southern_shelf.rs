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

    /// Returns `true` when at least one finite Chapter 2 anchor coordinate is populated.
    pub fn has_any(&self) -> bool {
        self.hammerlock.is_some_and(is_finite_vec3)
            || self.claptrap_ep2.is_some_and(is_finite_vec3)
            || self.boom_bewm_arena.is_some_and(is_finite_vec3)
            || self.bewm_arena.is_some_and(is_finite_vec3)
            || self.big_bertha_turret.is_some_and(is_finite_vec3)
            || self.captain_flynt_arena.is_some_and(is_finite_vec3)
            || self.liars_berg_switch.is_some_and(is_finite_vec3)
            || self.flynt_elevator_lever.is_some_and(is_finite_vec3)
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
        let liars_berg_switch =
            pick(&mut self.liars_berg_fuse_box).or_else(|| pick(&mut self.liars_berg_switch_fallback));
        CookedChapter2Anchors {
            hammerlock: pick(&mut self.hammerlock),
            claptrap_ep2,
            boom_bewm_arena,
            bewm_arena,
            big_bertha_turret: pick(&mut self.big_bertha_turret),
            captain_flynt_arena: pick(&mut self.captain_flynt_arena),
            liars_berg_switch,
            flynt_elevator_lever: pick(&mut self.flynt_elevator_lever),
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

    let berg_cleared = matches!(
        save.mission_status(MISSION_CLEANING_UP_THE_BERG),
        MissionSaveStatus::ReadyToTurnIn | MissionSaveStatus::Completed
    ) || save.has_story_flag(FLAG_LIARS_BERG_CLEARED);
    if berg_cleared {
        save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
    }
    let fuse_destroyed = save.has_story_flag(FLAG_LIARS_BERG_POWER_ON);
    if save.mission_status(MISSION_CLEANING_UP_THE_BERG) == MissionSaveStatus::Completed
        || fuse_destroyed
    {
        save.record_boss_intro_shown(BOSS_ID_SIR_HAMMERLOCK);
        save.mark_story_flag(FLAG_HAMMERLOCK_MET);
    }
    let boom_bewm_defeated = save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
        || save.has_story_flag(FLAG_BOOM_BEWM_DEFEATED);
    if boom_bewm_defeated {
        save.record_boss_defeated(BOSS_ID_BOOM_BEWM);
        save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
    }
    let flynt_defeated = save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT)
        || save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED)
        || save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS)
        || save.mission_status(MISSION_BEST_MINION_EVER) == MissionSaveStatus::Completed;
    if flynt_defeated {
        save.record_boss_defeated(BOSS_ID_CAPTAIN_FLYNT);
        save.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED);
        save.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS);
        save.mark_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED);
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

        if let Some(pos) = sanitized.hammerlock {
            self.set_actor_feet("sir_hammerlock", pos);
            let berg_yaw = yaw_toward_f32(pos, self.spawn_origin_uu, self.spawn_yaw_rad);
            self.set_actor_feet("liars_berg_bandit_1", anchor_yaw(pos, berg_yaw, [420.0, -170.0, 0.0]));
            self.set_actor_feet("liars_berg_bandit_2", anchor_yaw(pos, berg_yaw, [460.0, 175.0, 0.0]));
            self.set_actor_feet("liars_berg_bandit_3", anchor_yaw(pos, berg_yaw, [600.0, 0.0, 0.0]));
            let ct_target = if flynt_done {
                self.portal_position_for_destination("Ice_P")
                    .map(|p| anchor_yaw(p, self.spawn_yaw_rad, [-110.0, -70.0, 0.0]))
                    .unwrap_or_else(|| anchor_yaw(pos, berg_yaw, [110.0, 95.0, 0.0]))
            } else {
                anchor_yaw(pos, berg_yaw, [110.0, 95.0, 0.0])
            };
            self.set_actor_feet("claptrap", ct_target);
        }

        if let Some(pos) = sanitized.claptrap_ep2
            && !flynt_done
        {
            self.set_actor_feet("claptrap", pos);
        }

        if let Some(pos) = sanitized.liars_berg_switch {
            self.set_interactable_pos(INTERACTABLE_LIARS_BERG_FUSE_BOX, pos);
        }

        if let Some(pos) = sanitized.boom_bewm_arena {
            self.set_actor_feet("boom", pos);
            if sanitized.bewm_arena.is_none() {
                self.set_actor_feet("bewm", anchor_yaw(pos, self.spawn_yaw_rad, [100.0, 180.0, 0.0]));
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
        }

        self
    }

    /// Returns the active Chapter 2 cooked landmark anchors attached to this controller.
    pub fn cooked_chapter2_anchors(&self) -> CookedChapter2Anchors {
        self.cooked_ch2_anchors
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
    /// [`FLAG_HAMMERLOCK_MET`], and emits [`WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX`] once
    /// (`UNVERIFIED` host stand-in).
    pub(super) fn trigger_hammerlock_eye_repair(&mut self, pos_uu: [f32; 3]) -> bool {
        let newly_met = self.save.mark_story_flag(FLAG_HAMMERLOCK_MET);
        let was_blind = self.claptrap_blinded;
        self.claptrap_blinded = false;
        if newly_met || was_blind {
            self.pending_world_sfx.push(StoryWorldSfxEvent {
                event_name: WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX,
                position_uu: pos_uu,
                gain: 0.88,
                max_distance_uu: 3_000.0,
            });
            return true;
        }
        false
    }

}
