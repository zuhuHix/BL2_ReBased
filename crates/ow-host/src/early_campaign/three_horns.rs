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

    /// Returns `true` when all three Chapter 3 landmark anchors (`catch_a_ride_terminal`,
    /// `reiss_camp`, and `sanctuary_gate`) are populated with finite coordinates.
    pub fn is_complete(&self) -> bool {
        self.catch_a_ride_terminal.is_some_and(is_finite_vec3)
            && self.reiss_camp.is_some_and(is_finite_vec3)
            && self.sanctuary_gate.is_some_and(is_finite_vec3)
    }
}

#[derive(Default)]
pub(super) struct Chapter3AnchorCandidates {
    pub(super) catch_a_ride_primary: Vec<(String, [f32; 3])>,
    pub(super) catch_a_ride_fallback: Vec<(String, [f32; 3])>,
    pub(super) reiss_camp: Vec<(String, [f32; 3])>,
    pub(super) reiss_camp_fallback: Vec<(String, [f32; 3])>,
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
        let reiss_camp =
            pick(&mut self.reiss_camp).or_else(|| pick(&mut self.reiss_camp_fallback));
        let sanctuary_gate = pick(&mut self.sanctuary_gate_primary)
            .or_else(|| pick(&mut self.sanctuary_gate_fallback));
        CookedChapter3Anchors {
            catch_a_ride_terminal,
            reiss_camp,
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
        let is_interp_actor = class_short.eq_ignore_ascii_case("InterpActor");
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
            && !is_interp_actor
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
                if def_lower.contains("catcharideterminal")
                    || def_lower.contains("catcharide")
                    || def_lower.contains("mo_ep3_networkinterfaceinstall")
                    || def_lower.contains("networkinterfaceinstall")
                {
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
            if matches_any("icetosanctuaryhole") {
                out.sanctuary_gate_fallback.push((sort_key, location));
            } else if matches_any("icetosanctuary") || matches_any("sanctuary") {
                out.sanctuary_gate_primary.push((sort_key, location));
            }
            continue;
        }

        if is_interp_actor {
            if matches_any("transitionwallbase") || matches_any("sanctuarygate") {
                out.sanctuary_gate_fallback.push((sort_key, location));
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
        } else if is_ai_pawn
            && (matches_any("pawn_rolandsoldier") || matches_any("gd_rolandsoldier"))
        {
            // Cooked Corporal Reiss `WillowAIPawn` uses `GD_RolandSoldier.Character.Pawn_RolandSoldier`.
            out.reiss_camp_fallback.push((sort_key.clone(), location));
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
                DialogDelivery {
                    is_echo: true,
                    priority: 84,
                    duration_sec: constants::VO_EP3_CATCH_A_RIDE_ONLINE_DURATION_SEC,
                },
                Some(VO_EP3_CATCH_A_RIDE_ONLINE),
            );
            self.pending_kismet_signals
                .push(StoryKismetSignal::MissionObjectiveCompleted {
                    mission_id: MISSION_ROAD_TO_SANCTUARY.to_string(),
                    objective_id: "activate_catch_a_ride".to_string(),
                });
        }
    }

    /// Returns the active 1-indexed Chapter 3 (*The Road to Sanctuary* / `Ice_P`) story beat
    /// (`1..=4`, or `0` outside Chapter 3; **UNVERIFIED** host progression classification):
    /// - `1`: Arrival at Three Horns dock -> inspect offline Catch-A-Ride station.
    /// - `2`: Respond to Corporal Reiss's distress call -> defeat ambush bandits (`Den_60`) ->
    ///   recover Sanctuary Power Core (`INTERACTABLE_REISS_POWER_CORE`).
    /// - `3`: Socket Power Core into Catch-A-Ride (`MO_Ep3_NetworkInterfaceInstall`) -> deploy
    ///   Outrunner & cross Three Horns Divide (bridge collapse beat) -> reach Sanctuary outer gate.
    /// - `4`: Sanctuary outer gate powered & unlocked (`InterpActor_68`/`_60`) -> travel to
    ///   `Sanctuary_P` (`IceToSanctuary`).
    pub fn chapter3_story_beat(&self) -> u8 {
        if self.mode != MapMode::Chapter3ThreeHornsDivide {
            return 0;
        }
        if self.is_chapter3_gate_powered() {
            4
        } else if self.has_chapter3_power_core_collected() {
            3
        } else if self.save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED)
            || self.save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED)
            || self
                .emitted_one_shot_vo_events
                .contains(VO_EP3_REISS_DISTRESS)
        {
            2
        } else {
            1
        }
    }

    /// Synchronizes `vehicles`' Catch-A-Ride station locks with Chapter 3's Power Core state
    /// (**UNVERIFIED** host integration):
    /// - Before Catch-A-Ride is activated and before the Sanctuary gate is powered, locks all
    ///   Catch-A-Ride stations as requiring Corporal Reiss's Power Core.
    /// - Once Catch-A-Ride is activated (or the Sanctuary gate is powered), unlocks every station
    ///   waiting on the Power Core via [`crate::vehicles::VehicleWorldManager::socket_power_core`]
    ///   and returns the number of newly unlocked stations.
    pub fn sync_chapter3_catch_a_ride_lock(
        &self,
        vehicles: &mut crate::vehicles::VehicleWorldManager,
    ) -> usize {
        if self.mode != MapMode::Chapter3ThreeHornsDivide {
            return 0;
        }
        if self.save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED) || self.is_chapter3_gate_powered() {
            vehicles.socket_power_core()
        } else {
            vehicles.lock_stations_for_power_core(
                "Catch-A-Ride offline: recover Power Core from Corporal Reiss",
            );
            0
        }
    }

    /// Sockets the recovered Sanctuary Power Core (`INTERACTABLE_REISS_POWER_CORE`) into the
    /// Three Horns Catch-A-Ride Power Core socket (`MO_Ep3_NetworkInterfaceInstall`), unlocking
    /// Catch-A-Ride vehicle deployment (`socket_power_core`) and completing the Catch-A-Ride
    /// mission objective (**UNVERIFIED** host Beat 3 choreography).
    ///
    /// Returns the number of Catch-A-Ride stations unlocked (or `0` if called outside Chapter 3
    /// or before the Power Core has been collected from Corporal Reiss).
    pub fn socket_chapter3_power_core_into_catch_a_ride(
        &mut self,
        vehicles: &mut crate::vehicles::VehicleWorldManager,
    ) -> usize {
        if self.mode != MapMode::Chapter3ThreeHornsDivide {
            return 0;
        }
        if !self.has_chapter3_power_core_collected() {
            vehicles.lock_stations_for_power_core(
                "Catch-A-Ride offline: recover Power Core from Corporal Reiss",
            );
            self.queue_dialog_with_event(
                "Scooter",
                "Echo-Scooter",
                "[UNVERIFIED] Scooter reports the Catch-A-Ride is missing a Power Core and points toward Corporal Reiss's distress signal.",
                DialogDelivery {
                    is_echo: true,
                    priority: 86,
                    duration_sec: constants::VO_EP3_ARRIVAL_SCOOTER_DURATION_SEC,
                },
                Some(VO_EP3_ARRIVAL_SCOOTER),
            );
            return 0;
        }

        let unlocked = vehicles.socket_power_core();
        let was_active = self.save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED);
        self.complete_catch_a_ride_objective();
        if let Some(car_pos) = self
            .interactables
            .get_by_id(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE)
            .map(|it| it.position_uu)
            .filter(|p| is_finite_vec3(*p))
        {
            self.pending_world_sfx.push(StoryWorldSfxEvent {
                event_name: POWER_SWITCH_CONFIRM_SFX,
                position_uu: car_pos,
                gain: 0.88,
                max_distance_uu: 2_200.0,
            });
        }
        if !was_active {
            self.pending_kismet_signals
                .push(StoryKismetSignal::RemoteEvent(
                    "ep3_catch_a_ride_power_core_socketed".to_string(),
                ));
            self.pending_kismet_signals
                .push(StoryKismetSignal::RemoteEvent(
                    "ep3_bridge_collapse_ready".to_string(),
                ));
        }
        unlocked
    }

    /// Triggers Chapter 3's one-shot bridge-collapse story beat (`Episode03.SeqAct_Interp_0`,
    /// `10.0 s`, `InterpActor_19` `bHidden=True`) once the Catch-A-Ride is online (**UNVERIFIED**
    /// host Beat 3 choreography). Persists via story flag `"ep3_bridge_collapse_triggered"` so
    /// reloads never replay the collapse.
    pub fn trigger_chapter3_bridge_collapse_beat(&mut self) -> bool {
        if self.mode != MapMode::Chapter3ThreeHornsDivide
            || !self.save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED)
        {
            return false;
        }
        if !self.save.mark_story_flag("ep3_bridge_collapse_triggered") {
            return false;
        }
        let sfx_pos = self.last_player_pos_uu.unwrap_or(self.spawn_origin_uu);
        self.pending_world_sfx.push(StoryWorldSfxEvent {
            event_name: METAL_GATE_OPEN_SFX,
            position_uu: sfx_pos,
            gain: 0.90,
            max_distance_uu: 6_000.0,
        });
        if self.save.mark_story_flag("ep3_vo_bridge_collapse") {
            self.queue_dialog_with_event(
                "Angel",
                "Echo-Angel",
                "[UNVERIFIED] Angel instructs the Vault Hunter to use a Catch-A-Ride vehicle to clear the collapsed bridge.",
                DialogDelivery {
                    is_echo: true,
                    priority: 90,
                    duration_sec: constants::VO_EP3_BRIDGE_COLLAPSE_DURATION_SEC,
                },
                Some(constants::VO_EP3_BRIDGE_COLLAPSE),
            );
        }
        self.pending_kismet_signals
            .push(StoryKismetSignal::RemoteEvent(
                "ep3_bridge_collapse".to_string(),
            ));
        true
    }

    /// Returns the canonical slice of verified cooked Wwise VO event names wired for Chapter 3
    /// (`Ice_P` / Three Horns Divide; host trigger timings remain **UNVERIFIED** against the
    /// running game).
    pub const fn chapter3_cooked_vo_events() -> &'static [&'static str] {
        constants::CHAPTER3_COOKED_VO_EVENTS
    }

    /// Triggers a one-shot Chapter 3 (`Ice_P` / Three Horns Divide) story beat VO cue idempotently
    /// via persistent story flags so repeated ticks or save/reloads never spam duplicate lines
    /// (**UNVERIFIED** host trigger timing).
    ///
    /// Supported beat tags:
    /// - `"arrival_angel"` (Angel arrival briefing on Three Horns Divide & Catch-A-Ride)
    /// - `"bridge_collapse"` (Angel Catch-A-Ride bridge-jump cue)
    /// - `"sanctuary_gate_davis"` (Lt. Davis outer gate Power Core confirmation)
    pub fn trigger_chapter3_story_beat_vo(&mut self, beat_tag: &str) -> bool {
        if self.mode != MapMode::Chapter3ThreeHornsDivide {
            return false;
        }
        let norm = beat_tag.trim().to_ascii_lowercase();
        let (flag, speaker, portrait, subtitle, delivery, event_name) = match norm.as_str() {
            "arrival_angel" | "three_horns_arrival" => (
                "ep3_vo_arrival_angel",
                "Angel",
                "Echo-Angel",
                "[UNVERIFIED] Angel briefs the Vault Hunter on reaching Sanctuary via Three Horns Divide.",
                DialogDelivery {
                    is_echo: true,
                    priority: 86,
                    duration_sec: constants::VO_EP3_ARRIVAL_ANGEL_DURATION_SEC,
                },
                constants::VO_EP3_ARRIVAL_ANGEL,
            ),
            "bridge_collapse" | "bridge_jump" => (
                "ep3_vo_bridge_collapse",
                "Angel",
                "Echo-Angel",
                "[UNVERIFIED] Angel instructs the Vault Hunter to use a Catch-A-Ride vehicle to clear the collapsed bridge.",
                DialogDelivery {
                    is_echo: true,
                    priority: 90,
                    duration_sec: constants::VO_EP3_BRIDGE_COLLAPSE_DURATION_SEC,
                },
                constants::VO_EP3_BRIDGE_COLLAPSE,
            ),
            "sanctuary_gate_davis" | "outer_gate_davis" => (
                "ep3_vo_sanctuary_gate_davis",
                "Lt. Davis",
                "Echo-Generic",
                "[UNVERIFIED] Lt. Davis hails from Sanctuary's outer gate requesting the replacement Power Core.",
                DialogDelivery {
                    is_echo: true,
                    priority: 88,
                    duration_sec: constants::VO_EP3_SANCTUARY_GATE_DAVIS_DURATION_SEC,
                },
                constants::VO_EP3_SANCTUARY_GATE_DAVIS,
            ),
            _ => return false,
        };
        if !self.save.mark_story_flag(flag) {
            return false;
        }
        self.queue_dialog_with_event(speaker, portrait, subtitle, delivery, Some(event_name));
        true
    }

    /// Powers and opens Sanctuary's main outer gate (`Episode03.SeqAct_Interp_5`, `6.0 s`,
    /// `InterpActor_68`/`_60`) once the Sanctuary Power Core has been recovered, unlocking the
    /// `IceToSanctuary` travel portal to `Sanctuary_P` (**UNVERIFIED** host Beat 4 choreography).
    ///
    /// Returns `true` when the gate newly transitioned from locked to unlocked & opening.
    pub fn open_chapter3_sanctuary_main_gate(&mut self, doors: &mut DoorsState) -> bool {
        if self.mode != MapMode::Chapter3ThreeHornsDivide
            || !self.has_chapter3_power_core_collected()
        {
            return false;
        }
        let already_powered = self.is_chapter3_gate_powered();
        self.complete_single_objective(MISSION_ROAD_TO_SANCTUARY, "install_power_core");
        self.save.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
        self.save.mark_story_flag(FLAG_POWER_CORE_RECOVERED);
        self.save.mark_story_flag(FLAG_SANCTUARY_GATE_POWERED);
        self.save.mark_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED);
        self.save.mark_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED);
        self.save.complete_mission(MISSION_ROAD_TO_SANCTUARY);
        self.save.unlock_fast_travel("Station_ThreeHornsDivide");

        if let Some(socket) = self
            .interactables
            .items_mut()
            .iter_mut()
            .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_SANCTUARY_POWER_SOCKET))
        {
            socket.state = StoryInteractableState::Activated;
        }

        doors.unlock_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE);
        let _ = doors.set_open_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE, true);

        if !already_powered {
            if let Some(socket_pos) = self
                .interactables
                .get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET)
                .map(|it| it.position_uu)
                .filter(|p| is_finite_vec3(*p))
            {
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: POWER_SWITCH_CONFIRM_SFX,
                    position_uu: socket_pos,
                    gain: 0.88,
                    max_distance_uu: 2_000.0,
                });
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: METAL_GATE_OPEN_SFX,
                    position_uu: socket_pos,
                    gain: 0.90,
                    max_distance_uu: 4_500.0,
                });
            }
            self.trigger_mission_fanfare(
                MissionFanfareKind::Completed,
                "THE ROAD TO SANCTUARY",
                Some("Travel to Sanctuary"),
            );
            self.queue_dialog_with_event(
                "Roland",
                "Echo-Roland",
                "[UNVERIFIED] Roland confirms Sanctuary's power core is online and opens the outer gate.",
                DialogDelivery {
                    is_echo: true,
                    priority: 94,
                    duration_sec: constants::VO_EP3_SANCTUARY_GATE_POWERED_DURATION_SEC,
                },
                Some(VO_EP3_SANCTUARY_GATE_POWERED),
            );
            self.pending_kismet_signals
                .push(StoryKismetSignal::InteractableActivated {
                    tag: INTERACTABLE_SANCTUARY_POWER_SOCKET.to_string(),
                });
            self.pending_kismet_signals
                .push(StoryKismetSignal::RemoteEvent(
                    "sanctuary_outer_gate_open".to_string(),
                ));
            true
        } else {
            false
        }
    }

    /// Exports bounded 3D floating mission marker descriptors for Chapter 3 (`Ice_P` / Three Horns
    /// Divide) matching Wave 14's [`crate::overlay::WorldMissionMarker`] contract (**UNVERIFIED**
    /// host HUD anchors; zero verbatim Gearbox dialogue).
    pub fn chapter3_world_mission_markers(
        &self,
        player_pos_uu: [f32; 3],
        bob_phase_sec: f32,
    ) -> Vec<crate::overlay::WorldMissionMarker> {
        if self.mode != MapMode::Chapter3ThreeHornsDivide {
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

        let car_done = self.save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED);
        let bandits_done = self.save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED);
        let core_done = self.has_chapter3_power_core_collected();
        let gate_powered = self.is_chapter3_gate_powered();

        // Catch-A-Ride terminal anchor.
        if let Some(car) = self
            .interactables
            .get_by_id(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE)
        {
            let kind = if !car_done {
                crate::overlay::WorldMissionMarkerKind::ActiveObjective
            } else {
                crate::overlay::WorldMissionMarkerKind::OptionalObjective
            };
            push_marker(car.position_uu, kind, "Catch-A-Ride Terminal");
        }

        // Corporal Reiss anchor.
        if let Some(reiss) = self.actors.iter().find(|a| a.id == "corporal_reiss") {
            let kind = if bandits_done && !core_done {
                crate::overlay::WorldMissionMarkerKind::ReadyTurnIn
            } else if !bandits_done && car_done {
                crate::overlay::WorldMissionMarkerKind::ActiveObjective
            } else {
                crate::overlay::WorldMissionMarkerKind::OptionalObjective
            };
            push_marker(reiss.feet_pos_uu, kind, "Corporal Reiss");
        }

        // Power Core objective anchor.
        if !core_done {
            let core_pos = self
                .interactables
                .get_by_id(INTERACTABLE_REISS_POWER_CORE)
                .map(|it| it.position_uu)
                .or(self.cooked_ch3_anchors.reiss_camp)
                .or_else(|| {
                    self.actors
                        .iter()
                        .find(|a| a.id == "corporal_reiss")
                        .map(|a| a.feet_pos_uu)
                });
            if let Some(pos) = core_pos {
                push_marker(
                    pos,
                    crate::overlay::WorldMissionMarkerKind::ActiveObjective,
                    "Power Core",
                );
            }
        }

        // Sanctuary outer gate speaker / power socket.
        if let Some(socket) = self
            .interactables
            .get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET)
        {
            let kind = if core_done && !gate_powered {
                crate::overlay::WorldMissionMarkerKind::ActiveObjective
            } else {
                crate::overlay::WorldMissionMarkerKind::OptionalObjective
            };
            push_marker(socket.position_uu, kind, "Sanctuary Gate Speaker");
        }

        // Sanctuary travel portal exit.
        if let Some(portal_pos) = self
            .portal_position_for_destination("Sanctuary_P")
            .filter(|p| is_finite_vec3(*p))
        {
            let kind = if gate_powered {
                crate::overlay::WorldMissionMarkerKind::ActiveObjective
            } else {
                crate::overlay::WorldMissionMarkerKind::OptionalObjective
            };
            push_marker(portal_pos, kind, "Sanctuary Entrance");
        }

        out
    }

    /// Idempotent Chapter 3 (`Ice_P` / Three Horns Divide) reload & anti-softlock invariant repair.
    /// Ensures monotonic progression from Sanctuary gate powered -> Power Core collected -> ambush
    /// bandits cleared, unlocks outer gate doors, and sanitizes non-finite actor positions.
    /// Returns the number of repairs applied (`0` when already consistent; **UNVERIFIED**).
    pub fn sanitize_chapter3_for_reload(&mut self, doors: &mut DoorsState) -> usize {
        if self.mode != MapMode::Chapter3ThreeHornsDivide {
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

        if self.save.mission_status(MISSION_ROAD_TO_SANCTUARY) == MissionSaveStatus::NotStarted {
            self.save.start_mission(MISSION_ROAD_TO_SANCTUARY, true);
            repairs += 1;
        }

        let gate_powered = self.is_chapter3_gate_powered();
        let core_collected = self.has_chapter3_power_core_collected();
        let bandits_done = core_collected || self.save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED);

        if self.save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED)
            && let Some(car) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE))
            && car.state != StoryInteractableState::Activated
        {
            car.state = StoryInteractableState::Activated;
            repairs += 1;
        }

        if bandits_done {
            if self.save.mark_story_flag(FLAG_REISS_BANDITS_DEFEATED) {
                repairs += 1;
            }
            let mut camp_pos = self
                .cooked_ch3_anchors
                .reiss_camp
                .filter(|p| is_finite_vec3(*p))
                .unwrap_or_else(|| anchor_yaw(fallback_origin, self.spawn_yaw_rad, [1650.0, 0.0, 0.0]));
            for actor in &mut self.actors {
                if actor.id == "reiss_bandit_marauder" {
                    camp_pos = actor.feet_pos_uu;
                }
                if matches!(
                    actor.id.as_str(),
                    "reiss_bandit_psycho" | "reiss_bandit_marauder"
                ) && (actor.alive || actor.visible)
                {
                    actor.alive = false;
                    actor.visible = false;
                    actor.health = 0.0;
                    actor.shield = 0.0;
                    repairs += 1;
                }
            }
            if self.interactables.get_by_id(INTERACTABLE_REISS_POWER_CORE).is_none() {
                self.ensure_reiss_power_core_spawned(camp_pos);
                repairs += 1;
            }
        }

        if core_collected {
            if self.save.mark_story_flag(FLAG_POWER_CORE_COLLECTED) {
                repairs += 1;
            }
            if self.save.mark_story_flag(FLAG_POWER_CORE_RECOVERED) {
                repairs += 1;
            }
            if let Some(core) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_REISS_POWER_CORE))
                && core.state != StoryInteractableState::Collected
            {
                core.state = StoryInteractableState::Collected;
                repairs += 1;
            }
        }

        if gate_powered {
            if self.save.mark_story_flag(FLAG_SANCTUARY_GATE_POWERED) {
                repairs += 1;
            }
            if self.save.mark_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED) {
                repairs += 1;
            }
            if self.save.mark_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED) {
                repairs += 1;
            }
            if self.save.mission_status(MISSION_ROAD_TO_SANCTUARY) != MissionSaveStatus::Completed {
                self.save.complete_mission(MISSION_ROAD_TO_SANCTUARY);
                repairs += 1;
            }
            self.save.unlock_fast_travel("Station_ThreeHornsDivide");
            if let Some(socket) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_SANCTUARY_POWER_SOCKET))
                && socket.state != StoryInteractableState::Activated
            {
                socket.state = StoryInteractableState::Activated;
                repairs += 1;
            }
            doors.unlock_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE);
            let _ = doors.set_open_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE, true);
        }

        repairs
    }

}
