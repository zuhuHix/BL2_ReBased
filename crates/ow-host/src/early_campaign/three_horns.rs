//! Chapter 3 (`Ice_P` / Three Horns Divide) cooked anchors, initializer & Reiss/Power Core helpers.
//! Split from `early_campaign.rs` (AI-assisted (Antigravity / Gemini Helium)).

use super::*;
/// Dynamically discovered runtime world-space coordinates (`[x, y, z]` uu) for Chapter 3
/// (`Ice_P` / Three Horns Divide) story landmarks read from the loaded [`Scene`]'s `.upk`
/// packages (lane PERF-4, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host anchor
/// mapping; zero hardcoded map coordinates).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CookedChapter3Anchors {
    /// Placed `VehicleSpawnStationTerminal` (or `WillowInteractiveObject` matching
    /// `CatchARideTerminal`).
    pub catch_a_ride_terminal: Option<[f32; 3]>,
    /// Placed `PopulationOpportunityDen` or `WillowAIPawn` whose references match the Reiss
    /// ambush bandit camp (`PopDef_ReissAttackers` / `Ep3_BanditBeatingReiss`).
    pub reiss_camp: Option<[f32; 3]>,
    /// Placed `WillowInteractiveObject` matching `MO_Ep3_OuterGateComm` (or `LevelTravelStation`
    /// / `PopulationOpportunityDen` matching the Sanctuary outer gate).
    pub sanctuary_gate: Option<[f32; 3]>,
}

impl CookedChapter3Anchors {
    /// Returns a copy with any non-finite coordinate cleared to `None`.
    pub fn sanitized(self) -> Self {
        Self {
            catch_a_ride_terminal: self.catch_a_ride_terminal.filter(|p| is_finite_vec3(*p)),
            reiss_camp: self.reiss_camp.filter(|p| is_finite_vec3(*p)),
            sanctuary_gate: self.sanctuary_gate.filter(|p| is_finite_vec3(*p)),
        }
    }

    /// Returns `true` when at least one finite Chapter 3 anchor coordinate is populated.
    pub fn has_any(&self) -> bool {
        self.catch_a_ride_terminal.is_some_and(is_finite_vec3)
            || self.reiss_camp.is_some_and(is_finite_vec3)
            || self.sanctuary_gate.is_some_and(is_finite_vec3)
    }
}

#[derive(Default)]
pub(super) struct Chapter3AnchorCandidates {
    pub(super) catch_a_ride_primary: Vec<(String, [f32; 3])>,
    pub(super) catch_a_ride_fallback: Vec<(String, [f32; 3])>,
    pub(super) reiss_camp: Vec<(String, [f32; 3])>,
    pub(super) sanctuary_gate_primary: Vec<(String, [f32; 3])>,
    pub(super) sanctuary_gate_fallback: Vec<(String, [f32; 3])>,
}

impl Chapter3AnchorCandidates {
    pub(super) fn finalize(mut self) -> CookedChapter3Anchors {
        let pick = |list: &mut Vec<(String, [f32; 3])>| -> Option<[f32; 3]> {
            list.sort_by(|a, b| a.0.cmp(&b.0));
            list.first().map(|(_, pos)| *pos)
        };
        let catch_a_ride_terminal = pick(&mut self.catch_a_ride_primary)
            .or_else(|| pick(&mut self.catch_a_ride_fallback));
        let sanctuary_gate = pick(&mut self.sanctuary_gate_primary)
            .or_else(|| pick(&mut self.sanctuary_gate_fallback));
        CookedChapter3Anchors {
            catch_a_ride_terminal,
            reiss_camp: pick(&mut self.reiss_camp),
            sanctuary_gate,
        }
        .sanitized()
    }
}

pub(super) fn scan_package_for_chapter3_anchors(pkg: &Package, out: &mut Chapter3AnchorCandidates) {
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
        let is_vehicle_terminal = class_short.eq_ignore_ascii_case("VehicleSpawnStationTerminal");
        let is_interactive = class_short.eq_ignore_ascii_case("WillowInteractiveObject");
        let is_level_travel = class_short.eq_ignore_ascii_case("LevelTravelStation");
        let is_ai_pawn = class_short.eq_ignore_ascii_case("WillowAIPawn");
        let is_pop_den = matches!(
            class_short,
            "PopulationOpportunityDen"
                | "WillowPopulationOpportunityDen"
                | "WillowPopulationPoint"
                | "PopulationPoint"
        );
        if !is_vehicle_terminal
            && !is_interactive
            && !is_level_travel
            && !is_ai_pawn
            && !is_pop_den
        {
            continue;
        }

        let Some(entries) = read_placed_actor_props(pkg, idx) else {
            continue;
        };
        let Some(location) = anchor_prop_vec3(&entries, "Location") else {
            continue;
        };
        let sort_key = format!("{pkg_key}:{}", obj_path.to_ascii_lowercase());

        if is_vehicle_terminal {
            out.catch_a_ride_primary.push((sort_key, location));
            continue;
        }

        if is_interactive {
            if let Some(def_ref) = anchor_prop_object(&entries, "InteractiveObjectDefinition")
                && let Ok(def_path) = pkg.path_of(def_ref)
            {
                let def_lower = def_path.to_ascii_lowercase();
                if def_lower.contains("catcharideterminal") || def_lower.contains("catcharide") {
                    out.catch_a_ride_fallback.push((sort_key.clone(), location));
                }
                if def_lower.contains("mo_ep3_outergatecomm")
                    || def_lower.contains("outergatecomm")
                    || def_lower.contains("sanctuarygate")
                {
                    out.sanctuary_gate_primary.push((sort_key, location));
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

        if is_level_travel {
            if matches_any("icetosanctuary") || matches_any("sanctuary") {
                out.sanctuary_gate_primary.push((sort_key, location));
            }
            continue;
        }

        if (is_pop_den || is_ai_pawn)
            && (matches_any("popdef_reiss")
                || matches_any("reissattackers")
                || matches_any("beatingreiss")
                || matches_any("pawn_reiss"))
        {
            out.reiss_camp.push((sort_key.clone(), location));
        }
        if (is_pop_den || is_ai_pawn) && matches_any("sanctuarygate") {
            out.sanctuary_gate_fallback.push((sort_key, location));
        }
    }
}

/// Dynamically scans the loaded [`Scene`]'s persistent and streamed level `.upk` packages
/// read-only at runtime for Chapter 3 (`Ice_P` / Three Horns Divide) landmark anchors:
/// - `VehicleSpawnStationTerminal` (or `WillowInteractiveObject` matching `CatchARideTerminal`) (`catch_a_ride_terminal`)
/// - `PopulationOpportunityDen` / `WillowAIPawn` matching `PopDef_ReissAttackers` / `Ep3_BanditBeatingReiss` (`reiss_camp`)
/// - `WillowInteractiveObject` matching `MO_Ep3_OuterGateComm` (or `LevelTravelStation` /
///   `PopulationOpportunityDen` matching the Sanctuary outer gate) (`sanctuary_gate`)
///
/// Skips `Default__` exports, rejects non-finite coordinates, and resolves duplicates via
/// deterministic first-sorted-path selection (lane PERF-4, AI-assisted (Antigravity / Gemini 4
/// Neon); **UNVERIFIED** host extraction; zero hardcoded map coordinates).
pub fn discover_cooked_chapter3_anchors(scene: &Scene) -> CookedChapter3Anchors {
    let mut candidates = Chapter3AnchorCandidates::default();
    visit_scene_level_packages(scene, |pkg| {
        scan_package_for_chapter3_anchors(pkg, &mut candidates);
    });
    candidates.finalize()
}


pub(super) fn init_chapter3_three_horns(
    origin: [f32; 3],
    spawn_yaw_rad: f32,
    save: &mut CampaignSaveState,
    actors: &mut Vec<ManagedStoryActor>,
    interactables: &mut StoryInteractablesState,
) {
    let face_player_yaw = spawn_yaw_rad + std::f32::consts::PI;
    if save.mission_status(MISSION_ROAD_TO_SANCTUARY) == MissionSaveStatus::NotStarted {
        save.start_mission(MISSION_ROAD_TO_SANCTUARY, true);
    }

    let catch_a_ride_done = save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED);
    let gate_powered = save.has_story_flag(FLAG_SANCTUARY_GATE_POWERED)
        || save.has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
        || save.has_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED)
        || save.mission_status(MISSION_ROAD_TO_SANCTUARY) == MissionSaveStatus::Completed;
    let core_collected = gate_powered
        || save.has_story_flag(FLAG_POWER_CORE_COLLECTED)
        || save.has_story_flag(FLAG_POWER_CORE_RECOVERED);
    let bandits_done = core_collected || save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED);
    if bandits_done {
        save.mark_story_flag(FLAG_REISS_BANDITS_DEFEATED);
    }
    if core_collected {
        save.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
        save.mark_story_flag(FLAG_POWER_CORE_RECOVERED);
    }
    if gate_powered {
        save.mark_story_flag(FLAG_SANCTUARY_GATE_POWERED);
        save.mark_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED);
        save.mark_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED);
        save.complete_mission(MISSION_ROAD_TO_SANCTUARY);
    }

    // Three Horns Catch-A-Ride station (`PowerSwitch` interactable).
    let mut catch_a_ride = StoryInteractable::power_switch(
        INTERACTABLE_THREE_HORNS_CATCH_A_RIDE,
        "Catch-A-Ride Station",
        anchor_yaw(origin, spawn_yaw_rad, [420.0, -110.0, 50.0]),
        None,
    )
    .with_prompt("[E] Activate Catch-A-Ride");
    if catch_a_ride_done {
        catch_a_ride.state = StoryInteractableState::Activated;
    }
    interactables.push(catch_a_ride);

    // Sanctuary Outer Gate Power Core socket (`PowerSwitch` driving `DOOR_TAG_SANCTUARY_OUTER_GATE`;
    // gated in `pick_best_interact_candidate` until `FLAG_POWER_CORE_COLLECTED`; `UNVERIFIED`).
    let mut power_socket = StoryInteractable::power_switch(
        INTERACTABLE_SANCTUARY_POWER_SOCKET,
        "Sanctuary Gate Power Socket",
        anchor_yaw(origin, spawn_yaw_rad, [2390.0, -140.0, 50.0]),
        Some(DOOR_TAG_SANCTUARY_OUTER_GATE.to_string()),
    )
    .with_prompt("[E] Install Sanctuary Power Core")
    .with_auto_open_door(true);
    if gate_powered {
        power_socket.state = StoryInteractableState::Activated;
    }
    interactables.push(power_socket);

    let camp_pos = anchor_yaw(origin, spawn_yaw_rad, [1650.0, 0.0, 0.0]);
    let mut reiss = ManagedStoryActor::friendly(
        "corporal_reiss",
        StoryActorArchetype::ResistanceFighter,
        anchor_yaw(origin, spawn_yaw_rad, [1710.0, 55.0, 0.0]),
        face_player_yaw,
        7u32,
    );
    reiss.display_name = "Corporal Reiss".to_string();
    actors.push(reiss);

    for (id, arch, pos, level, max_health, max_shield, wave_tag, active) in [
        ("three_horns_skag_pup_1", StoryActorArchetype::SkagPup, anchor_yaw(origin, spawn_yaw_rad, [900.0, -240.0, 0.0]), 6u32, 90.0, 0.0, "three_horns_wildlife", true),
        ("three_horns_skag_pup_2", StoryActorArchetype::SkagPup, anchor_yaw(origin, spawn_yaw_rad, [980.0, 220.0, 0.0]), 6, 90.0, 0.0, "three_horns_wildlife", true),
        ("reiss_bandit_psycho", StoryActorArchetype::BanditPsycho, anchor_yaw(origin, spawn_yaw_rad, [1600.0, -110.0, 0.0]), 7, 140.0, 0.0, "reiss_bandit_wave", !bandits_done),
        ("reiss_bandit_marauder", StoryActorArchetype::BanditMarauder, camp_pos, 7, 160.0, 40.0, "reiss_bandit_wave", !bandits_done),
    ] {
        actors.push(ManagedStoryActor::hostile(
            id,
            arch,
            pos,
            face_player_yaw,
            ActorVitals { level, max_health, max_shield },
            None,
            Some(wave_tag),
            active,
            active,
        ));
    }

    // Reiss Power Core pickup (available once bandits are defeated or already collected).
    if bandits_done || core_collected {
        let mut core = StoryInteractable::story_pickup(
            INTERACTABLE_REISS_POWER_CORE,
            "Power Core",
            [camp_pos[0], camp_pos[1], camp_pos[2] + 25.0],
            Some("reiss_power_core".to_string()),
        )
        .with_prompt("[E] Pick Up Power Core");
        if core_collected {
            core.state = StoryInteractableState::Collected;
        }
        interactables.push(core);
    }
}


impl EarlyCampaignController {
    /// Overrides Chapter 3 (`Ice_P` / Three Horns Divide) landmark placements with dynamically
    /// discovered runtime [`CookedChapter3Anchors`] (`catch_a_ride_terminal`, `reiss_camp`, and
    /// `sanctuary_gate`), preserving spawn-relative fallbacks for any `None` or non-finite anchor
    /// (lane PERF-4, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host placement).
    pub fn with_cooked_chapter3_anchors(mut self, anchors: CookedChapter3Anchors) -> Self {
        let sanitized = anchors.sanitized();
        self.cooked_ch3_anchors = sanitized;
        if self.mode != MapMode::Chapter3ThreeHornsDivide {
            return self;
        }

        if let Some(pos) = sanitized.catch_a_ride_terminal {
            self.set_interactable_pos(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE, pos);
        }

        if let Some(pos) = sanitized.reiss_camp {
            self.set_actor_feet("reiss_bandit_marauder", pos);
            self.set_actor_feet("reiss_bandit_psycho", anchor_yaw(pos, self.spawn_yaw_rad, [-50.0, -110.0, 0.0]));
            self.set_actor_feet("corporal_reiss", anchor_yaw(pos, self.spawn_yaw_rad, [60.0, 55.0, 0.0]));
            self.set_interactable_pos(INTERACTABLE_REISS_POWER_CORE, [pos[0], pos[1], pos[2] + 25.0]);
        }

        if let Some(pos) = sanitized.sanctuary_gate {
            if let Some(socket) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_SANCTUARY_POWER_SOCKET))
            {
                socket.position_uu = anchor_yaw(pos, self.spawn_yaw_rad, [-210.0, -140.0, 0.0]);
            }
            let mut updated_portals: Vec<LevelTravelPortal> = self.portals.portals().to_vec();
            let mut moved = false;
            for portal in &mut updated_portals {
                if portal.destination_map.eq_ignore_ascii_case("Sanctuary_P")
                    || portal.id.eq_ignore_ascii_case("IceToSanctuary")
                {
                    portal.position = pos;
                    moved = true;
                }
            }
            if moved {
                self.portals = LevelTravelPortalSet::new(updated_portals);
                self.portals.mark_arrived_at(self.spawn_origin_uu, 0.0);
            }
        }

        self
    }

    /// Returns the active Chapter 3 cooked landmark anchors attached to this controller.
    pub fn cooked_chapter3_anchors(&self) -> CookedChapter3Anchors {
        self.cooked_ch3_anchors
    }

    pub(super) fn has_chapter3_power_core_collected(&self) -> bool {
        self.is_chapter3_gate_powered()
            || self.save.has_story_flag(FLAG_POWER_CORE_COLLECTED)
            || self.save.has_story_flag(FLAG_POWER_CORE_RECOVERED)
    }

    pub(super) fn is_chapter3_gate_powered(&self) -> bool {
        self.save.has_story_flag(FLAG_SANCTUARY_GATE_POWERED)
            || self.save.has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
            || self.save.has_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED)
            || self.save.mission_status(MISSION_ROAD_TO_SANCTUARY) == MissionSaveStatus::Completed
    }

    pub(super) fn ensure_reiss_power_core_spawned(&mut self, pos_uu: [f32; 3]) {
        if self.interactables.get_by_id(INTERACTABLE_REISS_POWER_CORE).is_some() {
            return;
        }
        let mut core = StoryInteractable::story_pickup(
            INTERACTABLE_REISS_POWER_CORE,
            "Power Core",
            [pos_uu[0], pos_uu[1], pos_uu[2] + 25.0],
            Some("reiss_power_core".to_string()),
        )
        .with_prompt("[E] Pick Up Power Core");
        if self.has_chapter3_power_core_collected() {
            core.state = StoryInteractableState::Collected;
        }
        self.interactables.push(core);
    }

    pub(super) fn complete_catch_a_ride_objective(&mut self) {
        let newly_flag = self.save.mark_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED);
        let newly_obj =
            self.complete_single_objective(MISSION_ROAD_TO_SANCTUARY, "activate_catch_a_ride");
        if let Some(item) = self
            .interactables
            .items_mut()
            .iter_mut()
            .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE))
        {
            item.state = StoryInteractableState::Activated;
        }
        if newly_flag || newly_obj {
            self.trigger_mission_fanfare(
                MissionFanfareKind::ObjectiveComplete,
                "THE ROAD TO SANCTUARY",
                Some("Activate Catch-A-Ride station"),
            );
            self.queue_dialog_with_event(
                "Scooter",
                "Echo-Scooter",
                "[UNVERIFIED] Scooter confirms the Catch-A-Ride station is online in Three Horns Divide.",
                DialogDelivery { is_echo: true, priority: 84, duration_sec: 3.0 },
                Some(VO_EP3_CATCH_A_RIDE_ONLINE),
            );
            self.pending_kismet_signals
                .push(StoryKismetSignal::MissionObjectiveCompleted {
                    mission_id: MISSION_ROAD_TO_SANCTUARY.to_string(),
                    objective_id: "activate_catch_a_ride".to_string(),
                });
        }
    }

}
