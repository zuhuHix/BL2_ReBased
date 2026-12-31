//! Core `EarlyCampaignController` runtime state machine, interaction, combat & HUD/query logic.
//! Split from `early_campaign.rs` (AI-assisted (Antigravity / Gemini Helium)).

use super::*;
impl EarlyCampaignController {
    /// Constructs a campaign controller for `map_name`, anchoring NPCs, enemies, bosses, and
    /// story interactables relative to `spawn_origin_uu` facing `+X` (`spawn_yaw_rad = 0.0`)
    /// while restoring exact mid-campaign state from `save` and preserving cooked or
    /// caller-provided `portals`.
    pub fn for_map(
        map_name: &str,
        spawn_origin_uu: [f32; 3],
        save: CampaignSaveState,
        portals: LevelTravelPortalSet,
    ) -> Self {
        Self::for_map_with_yaw(map_name, spawn_origin_uu, 0.0, save, portals)
    }

    /// Constructs a campaign controller for `map_name`, anchoring NPCs, enemies, bosses, and
    /// story interactables relative to `spawn_origin_uu` rotated by `spawn_yaw_rad` around `+Z`
    /// (matching UE3's `PlayerStart` yaw in left-handed Z-up coordinates) while restoring exact
    /// mid-campaign state from `save` and preserving cooked or caller-provided `portals`
    /// (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in placement).
    pub fn for_map_with_yaw(
        map_name: &str,
        spawn_origin_uu: [f32; 3],
        spawn_yaw_rad: f32,
        mut save: CampaignSaveState,
        portals: LevelTravelPortalSet,
    ) -> Self {
        let origin = sanitize_pos(spawn_origin_uu);
        let spawn_yaw = if spawn_yaw_rad.is_finite() { spawn_yaw_rad } else { 0.0 };
        let mode = MapMode::from_map_name(map_name);
        let clean_map_name = sanitize_map_label(map_name);

        save.sanitize();

        // Advance campaign chapter monotonically and record current map stem.
        if let Some(target_chapter) = mode.canonical_chapter() {
            let next_chapter = if save.chapter < target_chapter {
                target_chapter
            } else {
                save.chapter
            };
            let existing_spawn = save.last_spawn_tag.clone();
            save.set_chapter_and_map(next_chapter, &clean_map_name, existing_spawn.as_deref());
        } else if !clean_map_name.is_empty() {
            let existing_spawn = save.last_spawn_tag.clone();
            let chapter = save.chapter;
            save.set_chapter_and_map(chapter, &clean_map_name, existing_spawn.as_deref());
        }

        // Preserve caller-supplied / cooked portals when present; otherwise seed spawn-anchored
        // stand-in portals for known opening-campaign maps so transitions remain reachable.
        // For Chapter 1 (`Glacial_P`), enforce that any forward portal to `SouthernShelf_P` stays
        // strictly gated on `FLAG_CLAPTRAP_EYE_RETURNED` (or `FLAG_GLACIAL_EXIT_UNLOCKED`), never
        // unlocking prematurely on `FLAG_KNUCKLE_DRAGGER_DEFEATED` before returning Claptrap's eye.
        let portals = if portals.portals().is_empty() {
            build_spawn_anchored_portals(mode, origin, spawn_yaw)
        } else if mode == MapMode::Chapter1Glacial {
            let normalized: Vec<LevelTravelPortal> = portals
                .portals()
                .iter()
                .cloned()
                .map(|mut p| {
                    if p.destination_map.eq_ignore_ascii_case("SouthernShelf_P") {
                        let already_exit_gated = p
                            .locked_by_story_flag
                            .as_deref()
                            .is_some_and(|f| f.eq_ignore_ascii_case(FLAG_GLACIAL_EXIT_UNLOCKED));
                        if !already_exit_gated {
                            p.locked_by_story_flag = Some(FLAG_GLACIAL_EXIT_UNLOCKED.to_string());
                            p.locked_hint = Some("Wait for Claptrap to open the barge gate".to_string());
                        }
                    }
                    p
                })
                .collect();
            LevelTravelPortalSet::new(normalized)
        } else if mode == MapMode::Chapter2SouthernShelf {
            let normalized: Vec<LevelTravelPortal> = portals
                .portals()
                .iter()
                .cloned()
                .map(|mut p| {
                    if p.destination_map.eq_ignore_ascii_case("Ice_P") {
                        let already_flynt_gated = p.locked_by_story_flag.as_deref().is_some_and(|f| {
                            f.eq_ignore_ascii_case(FLAG_CAPTAIN_FLYNT_DEFEATED)
                                || f.eq_ignore_ascii_case(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS)
                                || f.eq_ignore_ascii_case(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED)
                        });
                        if !already_flynt_gated {
                            p.locked_by_story_flag = Some(FLAG_CAPTAIN_FLYNT_DEFEATED.to_string());
                            p.locked_hint = Some("Defeat Captain Flynt".to_string());
                        }
                    }
                    p
                })
                .collect();
            LevelTravelPortalSet::new(normalized)
        } else if mode == MapMode::Chapter3ThreeHornsDivide {
            let normalized: Vec<LevelTravelPortal> = portals
                .portals()
                .iter()
                .cloned()
                .map(|mut p| {
                    if p.destination_map.eq_ignore_ascii_case("Sanctuary_P") {
                        let already_core_gated = p.locked_by_story_flag.as_deref().is_some_and(|f| {
                            f.eq_ignore_ascii_case(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
                                || f.eq_ignore_ascii_case(FLAG_SANCTUARY_GATE_POWERED)
                                || f.eq_ignore_ascii_case(FLAG_ICE_SANCTUARY_GATE_UNLOCKED)
                        });
                        if !already_core_gated {
                            p.locked_by_story_flag =
                                Some(FLAG_SANCTUARY_POWER_CORE_INSTALLED.to_string());
                            p.locked_hint = Some("Install Sanctuary Power Core".to_string());
                        }
                    }
                    p
                })
                .collect();
            LevelTravelPortalSet::new(normalized)
        } else {
            portals
        };

        let kismet = StoryKismetRunner::for_early_game_map(&clean_map_name);
        let mut interactables = StoryInteractablesState::empty();
        let mut actors = Vec::new();

        match mode {
            MapMode::Chapter1Glacial => {
                init_chapter1_glacial(origin, spawn_yaw, &mut save, &mut actors, &mut interactables);
            }
            MapMode::Chapter2SouthernShelf => {
                init_chapter2_southern_shelf(
                    origin,
                    spawn_yaw,
                    &mut save,
                    &mut actors,
                    &mut interactables,
                );
            }
            MapMode::Chapter3ThreeHornsDivide => {
                init_chapter3_three_horns(
                    origin,
                    spawn_yaw,
                    &mut save,
                    &mut actors,
                    &mut interactables,
                );
                if let Some(sanc_portal_pos) = portals
                    .portals()
                    .iter()
                    .find(|p| p.destination_map.eq_ignore_ascii_case("Sanctuary_P"))
                    .map(|p| p.position)
                    .filter(|p| is_finite_vec3(*p))
                    && let Some(socket) = interactables
                        .items_mut()
                        .iter_mut()
                        .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_SANCTUARY_POWER_SOCKET))
                {
                    socket.position_uu =
                        anchor_yaw(sanc_portal_pos, spawn_yaw, [-210.0, -140.0, 10.0]);
                }
            }
            MapMode::SanctuaryHub => {
                init_sanctuary_hub(origin, spawn_yaw, &mut save, &mut actors, None);
            }
            MapMode::Unknown => {}
        }

        save.sanitize();

        let initial_cabinet_open = if mode == MapMode::Chapter1Glacial
            && (save.has_story_flag(FLAG_GOT_FIRST_GUN)
                || save.has_story_flag(FLAG_FIRST_GUN_LOOTED))
        {
            1.0
        } else {
            0.0
        };
        let eye_rip_done = save.has_story_flag(FLAG_EYE_RIP_COMPLETED)
            || save.has_story_flag(FLAG_GOT_FIRST_GUN)
            || save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
        let eye_returned = save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
            || save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED)
            || save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::Completed;
        // Mid-Chapter-1 saves that already progressed past the opening/shelter (e.g., gun looted,
        // gate unlocked, Knuckle Dragger defeated, or eye picked up/returned) cannot be in the
        // fresh pre-ECHO snow-wake opening (`UNVERIFIED` host reload consistency).
        let past_opening_ch1 = mode == MapMode::Chapter1Glacial
            && (eye_rip_done
                || eye_returned
                || save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED)
                || save.has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED)
                || save.has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP)
                || save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER));
        if past_opening_ch1 {
            save.mark_story_flag(FLAG_HUD_BOOTED);
        }
        let fresh_glacial_opening =
            mode == MapMode::Chapter1Glacial && !save.has_story_flag(FLAG_HUD_BOOTED);
        let opening_phase = if fresh_glacial_opening {
            OpeningCinematicPhase::Act1SnowWake { elapsed_sec: 0.0 }
        } else {
            OpeningCinematicPhase::Complete
        };
        // Prevent save/reload deadlock if the player saved right after returning Claptrap's eye
        // before the 5.5 s barge gate hack finished (`UNVERIFIED` host reload consistency).
        if mode == MapMode::Chapter1Glacial && eye_returned {
            save.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
            save.mark_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED);
        }
        // Prevent skipped Sanctuary arrival triggers from re-firing after free-roam unlock
        // (`UNVERIFIED` host reload consistency).
        if mode == MapMode::SanctuaryHub
            && save.has_story_flag("sanctuary_arrival_free_roam_ready")
        {
            for flag in [
                "sanctuary_arrival_trigger_12",
                "sanctuary_arrival_davis_moonshots",
                "sanctuary_arrival_open_gate",
                "sanctuary_arrival_welcome",
                "sanctuary_arrival_jack_broadcast",
                "sanctuary_arrival_over_here",
                "sanctuary_arrival_hq_entered",
                "sanctuary_arrival_scooter_doors_open",
                FLAG_SANCTUARY_ARRIVAL_VO_PLAYED,
            ] {
                save.mark_story_flag(flag);
            }
        }
        let got_gun = save.has_story_flag(FLAG_GOT_FIRST_GUN)
            || save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
        let kd_defeated = eye_returned
            || save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER)
            || save.has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED)
            || save.has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP);
        let gate_flipped = kd_defeated || save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
        let followed_ch1 = save
            .mission_progress
            .get(MISSION_MY_FIRST_GUN)
            .is_some_and(|r| {
                r.completed_objectives
                    .iter()
                    .any(|o| o.eq_ignore_ascii_case("follow_claptrap"))
            });
        let past_shelter_ch1 = eye_rip_done || followed_ch1 || gate_flipped;

        if mode == MapMode::Chapter1Glacial && (eye_rip_done || got_gun) {
            save.unlock_fast_travel("GlacialIgloo");
            let stale_tag = save.last_spawn_tag.as_deref().is_none_or(|t| {
                let low = t.trim().to_ascii_lowercase();
                low.is_empty()
                    || low == "station_sanctuary"
                    || low == "sanctuary"
                    || low == "glacial_p"
                    || low == "glacial"
                    || low == "glacialintro_p"
            });
            if stale_tag {
                save.last_spawn_tag = Some("GlacialIgloo".to_string());
            }
        }

        let mut emitted_one_shot_vo_events: DetSet<&'static str> = DetSet::new();
        if save.has_story_flag(FLAG_HUD_BOOTED) || past_opening_ch1 {
            for ev in [
                VO_EP1_INTRO_DIG,
                VO_EP1_INTRO_ALIVE,
                VO_EP1_INTRO_ECHO,
                VO_EP1_ECHO_HANDOVER,
                VO_EP1_FOLLOW_GO,
                VO_EP1_ANGEL_ECHO,
            ] {
                emitted_one_shot_vo_events.insert(ev);
            }
        }
        if followed_ch1 || eye_rip_done || past_shelter_ch1 {
            for ev in [
                VO_EP1_YOU_MADE_IT,
                VO_EP1_ADDED_SECURITY,
                VO_EP1_EYE_RIP_ECHO,
                VO_EP1_EYE_RIP_BLIND,
            ] {
                emitted_one_shot_vo_events.insert(ev);
            }
        }
        if got_gun {
            emitted_one_shot_vo_events.insert(VO_EP1_IGLOO_CABINET);
        }
        if gate_flipped {
            emitted_one_shot_vo_events.insert(VO_EP1_POWER_SWITCH);
        }
        if kd_defeated {
            emitted_one_shot_vo_events.insert(VO_EP1_KNUCKLE_DRAGGER);
            emitted_one_shot_vo_events.insert(VO_EP1_EYE_RECOVERED);
        }
        if eye_returned {
            emitted_one_shot_vo_events.insert(VO_EP1_EYE_RETURNED);
        }
        if save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED) {
            for ev in [
                VO_EP1_BARGE_APPROACH,
                VO_EP1_BARGE_LOCKED,
                VO_EP1_BARGE_HACKING,
                VO_EP1_BARGE_ANGEL_HELP,
                VO_EP1_BARGE_GRANTED,
                VO_EP1_BARGE_OPENED,
            ] {
                emitted_one_shot_vo_events.insert(ev);
            }
        }
        let flynt_done_ch2 = save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT)
            || save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED)
            || save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS)
            || save.has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED);
        let boom_done_ch2 = flynt_done_ch2
            || save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
            || save.has_story_flag(FLAG_BOOM_BEWM_DEFEATED);
        let berg_done_ch2 = boom_done_ch2
            || save.has_story_flag(FLAG_HAMMERLOCK_MET)
            || save.has_story_flag(FLAG_LIARS_BERG_CLEARED)
            || save.has_story_flag(FLAG_LIARS_BERG_POWER_ON);
        if save.has_story_flag("ep2_arrival_vo_played") || berg_done_ch2 {
            emitted_one_shot_vo_events.insert(VO_EP2_LIARS_BERG_ARRIVAL);
            emitted_one_shot_vo_events.insert(constants::VO_EP2_CLAPTRAP_LIARS_BERG_WELCOME);
        }
        if berg_done_ch2 {
            for ev in [
                VO_EP2_HAMMERLOCK_GREETING,
                VO_EP2_HAMMERLOCK_EYE_REPAIR,
                constants::VO_EP2_CLAPTRAP_EYE_REPAIRED,
                constants::VO_EP2_HAMMERLOCK_BERG_CLEARED,
                constants::VO_EP2_HAMMERLOCK_SHIELD_GIFT,
                VO_EP2_HAMMERLOCK_BEST_MINION,
            ] {
                emitted_one_shot_vo_events.insert(ev);
            }
        }
        if save.has_story_flag(FLAG_LIARS_BERG_POWER_ON) || boom_done_ch2 {
            emitted_one_shot_vo_events.insert(constants::VO_EP2_CLAPTRAP_FUSE_BOX);
        }
        if boom_done_ch2 {
            emitted_one_shot_vo_events.insert(VO_EP2_BOOM_BEWM_ENCOUNTER);
            emitted_one_shot_vo_events.insert(VO_EP2_BOOM_BEWM_TAUNT);
            emitted_one_shot_vo_events.insert(constants::VO_EP2_BOOM_BEWM_DEFEAT);
        }
        if save.has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED) || flynt_done_ch2 {
            emitted_one_shot_vo_events.insert(constants::VO_EP2_FLYNT_SHIP_ELEVATOR);
        }
        if flynt_done_ch2 {
            emitted_one_shot_vo_events.insert(VO_EP2_FLYNT_TAUNT);
            emitted_one_shot_vo_events.insert(VO_EP2_FLYNT_FLAME_TAUNT);
            emitted_one_shot_vo_events.insert(VO_EP2_FLYNT_DEFEAT);
        }
        let ch3_gate_powered = save.has_story_flag(FLAG_SANCTUARY_GATE_POWERED)
            || save.has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
            || save.has_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED);
        let ch3_core_collected = ch3_gate_powered
            || save.has_story_flag(FLAG_POWER_CORE_COLLECTED)
            || save.has_story_flag(FLAG_POWER_CORE_RECOVERED);
        let ch3_bandits_cleared =
            ch3_core_collected || save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED);
        if save.has_story_flag("ep3_arrival_vo_played")
            || save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED)
            || ch3_bandits_cleared
        {
            emitted_one_shot_vo_events.insert(constants::VO_EP3_ARRIVAL_ANGEL);
            emitted_one_shot_vo_events.insert(VO_EP3_ARRIVAL_SCOOTER);
        }
        if save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED) || ch3_gate_powered {
            emitted_one_shot_vo_events.insert(VO_EP3_CATCH_A_RIDE_ONLINE);
        }
        if save.has_story_flag("ep3_reiss_distress_vo_played") || ch3_bandits_cleared {
            emitted_one_shot_vo_events.insert(VO_EP3_REISS_DISTRESS);
        }
        if ch3_bandits_cleared {
            emitted_one_shot_vo_events.insert(VO_EP3_REISS_BANDITS_CLEARED);
            emitted_one_shot_vo_events.insert(VO_EP3_REISS_BANDITS_CLEARED_SCOOTER);
        }
        if ch3_core_collected {
            emitted_one_shot_vo_events.insert(VO_EP3_POWER_CORE_PICKUP);
        }
        if ch3_gate_powered {
            emitted_one_shot_vo_events.insert(constants::VO_EP3_SANCTUARY_GATE_DAVIS);
            emitted_one_shot_vo_events.insert(VO_EP3_SANCTUARY_GATE_POWERED);
        }
        if save.has_story_flag(FLAG_SANCTUARY_ARRIVAL_VO_PLAYED)
            || save.has_story_flag("sanctuary_arrival_free_roam_ready")
        {
            emitted_one_shot_vo_events.insert(constants::VO_SANCTUARY_ARRIVAL_ANGEL);
            emitted_one_shot_vo_events.insert(VO_SANCTUARY_FIRST_ARRIVAL);
            emitted_one_shot_vo_events.insert(constants::VO_SANCTUARY_DAVIS_MOONSHOTS);
            emitted_one_shot_vo_events.insert(constants::VO_SANCTUARY_DAVIS_OPEN_GATE);
            emitted_one_shot_vo_events.insert(constants::VO_SANCTUARY_JACK_BROADCAST);
        }
        let claptrap_blinded = match mode {
            MapMode::Chapter1Glacial => eye_rip_done,
            MapMode::Chapter2SouthernShelf => !save.has_story_flag(FLAG_HAMMERLOCK_MET),
            _ => false,
        };
        if claptrap_blinded {
            stamp_claptrap_blind_idle(&mut actors);
        }
        let pistol_cabinet_unlocked = mode != MapMode::Chapter1Glacial || eye_rip_done;

        let glacial_escort_stage = if mode != MapMode::Chapter1Glacial || past_shelter_ch1 {
            GlacialEscortStage::Completed
        } else if fresh_glacial_opening {
            GlacialEscortStage::Opening
        } else {
            GlacialEscortStage::FrontDoor
        };

        Self {
            map_name: clean_map_name,
            mode,
            spawn_origin_uu: origin,
            spawn_yaw_rad: spawn_yaw,
            cooked_ch1_anchors: CookedChapter1Anchors::default(),
            cooked_eye_rip_matinee: None,
            cooked_ch2_anchors: CookedChapter2Anchors::default(),
            cooked_ch3_anchors: CookedChapter3Anchors::default(),
            cooked_sanctuary_anchors: CookedSanctuaryAnchors::default(),
            text_catalog: GameTextCatalog::default(),
            discovered_area_names: Vec::new(),
            pistol_cabinet_open_frac: initial_cabinet_open,
            pistol_cabinet_doors_opened: initial_cabinet_open > 0.0,
            wake_elapsed_sec: fresh_glacial_opening.then_some(0.0),
            opening_phase,
            opening_cue_flags: 0,
            claptrap_intro_stage_yaw_rad: None,
            front_door_anim_elapsed_sec: None,
            front_door_cue_flags: 0,
            claptrap_shelter_route_started: false,
            glacial_escort_stage,
            glacial_escort_leg_routed: false,
            glacial_escort_vo_started: false,
            glacial_player_latched_ridge1: false,
            glacial_player_latched_ridge2: false,
            glacial_player_entered_shelter_trigger: false,
            glacial_front_door_action_stepped: false,
            glacial_shelter_action_stepped: false,
            glacial_waiting_at_rendezvous: false,
            claptrap_exit_route_started: false,
            blind_exit_waiting_for_player: false,
            blind_exit_stage: BlindExitStage::Inactive,
            crevasse_container_hack_elapsed_sec: None,
            barge_gate_hack_state: if eye_returned
                && save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED)
            {
                BargeGateHackState::Opened
            } else {
                BargeGateHackState::Inactive
            },
            claptrap_blinded,
            pistol_cabinet_unlocked,
            eye_rip_cutscene: None,
            eye_rip_cue_flags: 0,
            rotating_fan_hidden: false,
            claptrap_wait_beckon_timer_sec: 0.0,
            claptrap_wait_beckon_count: 0,
            claptrap_obstacle_avoid_sign: 1.0,
            save,
            kismet,
            interactables,
            portals,
            boss_intro: BossIntroCardRuntime::new(),
            actors,
            entry_events_emitted: false,
            world_discovery: None,
            world_discovery_remaining_sec: 0.0,
            mission_fanfare: None,
            mission_fanfare_remaining_sec: 0.0,
            hud_bootup: None,
            hud_bootup_remaining_sec: 0.0,
            deferred_glacial_discovery: None,
            deferred_glacial_mission_accepted: false,
            deferred_post_bootup_dialogs: Vec::new(),
            active_echo: None,
            pending_echo_queue: VecDeque::new(),
            dialog_queue_tail_sec: 0.0,
            pending_dialogs: Vec::new(),
            pending_world_sfx: Vec::new(),
            pending_boss_cues: Vec::new(),
            pending_kismet_signals: Vec::new(),
            pending_level_travel: None,
            pending_grant_starter_pistol: false,
            claptrap_greeted_player: false,
            claptrap_opened_front_door: false,
            emitted_one_shot_vo_events,
            prev_boss_progress: 0.0,
            active_boss_intro_key: None,
            boss_flavortext_sfx_emitted: false,
            last_player_pos_uu: None,
            hostiles_delegated_to_world_director: false,
            kismet_live_authority: false,
            live_kismet_fired_vo_events: DetSet::new(),
            vo_short_id_to_event: DetMap::new(),
            vo_event_to_short_id: DetMap::new(),
            opening_intro_dig_grace_sec: 0.0,
            deferred_intro_dig_pending: false,
            suppressed_opening_vo_count: 0,
            next_dialog_line_id: 1,
            next_discovery_seq: 1,
            next_fanfare_seq: 1,
            next_bootup_seq: 1,
        }
    }

    /// Overrides Chapter 1 (`Glacial_P` / Windshear Waste) landmark placements with dynamically
    /// discovered runtime [`CookedChapter1Anchors`] (`pistol_cabinet`, `power_switch`,
    /// `knuckle_dragger`, and post-follow `claptrap_hub`), preserving spawn-relative fallbacks for
    /// any `None` or non-finite anchor and keeping Claptrap near spawn at fresh Chapter 1 start so
    /// the opening `follow_claptrap` framing stays intact (**UNVERIFIED** host placement).
    pub(super) fn set_actor_feet(&mut self, id: &str, pos: [f32; 3]) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.id == id) {
            a.feet_pos_uu = pos;
        }
    }

    pub(super) fn set_interactable_pos(&mut self, id: &str, pos: [f32; 3]) {
        if let Some(it) = self
            .interactables
            .items_mut()
            .iter_mut()
            .find(|it| it.id.eq_ignore_ascii_case(id))
        {
            it.position_uu = pos;
        }
    }

    /// Attaches a runtime [`GameTextCatalog`] extracted from the user's installed Borderlands 2
    /// `.int` and `.upk` files so subtitles, mission titles/objectives, world discovery areas, and
    /// `[E]` prompts match the installed game verbatim without embedding game text in the repo.
    pub fn with_text_catalog(mut self, catalog: GameTextCatalog) -> Self {
        self.text_catalog = catalog;
        self.refresh_localized_interactable_prompts();
        self
    }

    /// Borrows the runtime [`GameTextCatalog`] attached to this controller.
    pub fn text_catalog(&self) -> &GameTextCatalog {
        &self.text_catalog
    }

    pub(super) fn refresh_localized_interactable_prompts(&mut self) {
        let locker_verb = self
            .text_catalog
            .map_text
            .interaction_prompt("Icon_Ep2_OpenLocker")
            .map(|s| format!("[E] {s}"));
        let use_verb = self
            .text_catalog
            .map_text
            .interaction_prompt("Icon_DefaultUse")
            .map(|s| format!("[E] {s}"));
        let eye_name = self
            .text_catalog
            .map_text
            .mission_item_name("ID_ClaptrapsEye")
            .map(str::to_string);
        let pickup_verb = self
            .text_catalog
            .map_text
            .interaction_prompt("Icon_DefaultPickUp")
            .or_else(|| {
                self.text_catalog
                    .map_text
                    .interaction_prompt("Icon_PickUp")
            })
            .map(str::to_string);

        for item in self.interactables.items_mut() {
            if item.id.eq_ignore_ascii_case(INTERACTABLE_PISTOL_CABINET)
                && let Some(ref prompt) = locker_verb
            {
                item.prompt_override = Some(prompt.clone());
            } else if item.id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_POWER_SWITCH)
                && let Some(ref prompt) = use_verb
            {
                item.prompt_override = Some(prompt.clone());
            } else if item.id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_EYE)
                && let Some(ref name) = eye_name
            {
                item.display_name = name.clone();
                let verb = pickup_verb.as_deref().unwrap_or("Pick Up");
                item.prompt_override = Some(format!("[E] {verb} {name}"));
            }
        }
    }

    /// Returns all visible alive story actors `(feet_pos_uu, hostile, display_name)` for live
    /// minimap / radar blips (**UNVERIFIED** host projection).
    pub fn minimap_actors(&self) -> Vec<([f32; 3], bool, String)> {
        self.actors
            .iter()
            .filter(|a| {
                a.visible
                    && a.alive
                    && !(self.hostiles_delegated_to_world_director && a.hostile)
                    && is_finite_vec3(a.feet_pos_uu)
            })
            .map(|a| (a.feet_pos_uu, a.hostile, a.display_name.clone()))
            .collect()
    }

    /// Returns the primary active early-campaign mission objective world coordinate and label
    /// for the current chapter (`Glacial_P` / `SouthernShelf_P` / `Ice_P`), if any (**UNVERIFIED**).
    pub fn active_objective_waypoint(&self) -> Option<([f32; 3], String)> {
        match self.mode {
            MapMode::Chapter1Glacial => {
                let got_gun = self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
                if !got_gun {
                    if !self.pistol_cabinet_unlocked
                        || !self.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap")
                    {
                        if let Some(ct) = self.actors.iter().find(|a| a.id == "claptrap" && a.visible)
                            && is_finite_vec3(ct.feet_pos_uu)
                        {
                            return Some((ct.feet_pos_uu, "Follow Claptrap".to_string()));
                        }
                    }
                    if let Some(it) = self.interactables.get_by_id(INTERACTABLE_PISTOL_CABINET)
                        && is_finite_vec3(it.position_uu)
                    {
                        return Some((
                            it.position_uu,
                            self.ch1_objective_label("loot_pistol", "Open cabinet"),
                        ));
                    }
                }
                if !self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED) {
                    if let Some(ct) = self.actors.iter().find(|a| a.id == "claptrap" && a.visible)
                        && is_finite_vec3(ct.feet_pos_uu)
                    {
                        return Some((ct.feet_pos_uu, "Follow Claptrap".to_string()));
                    }
                    if let Some(it) = self.interactables.get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH)
                        && is_finite_vec3(it.position_uu)
                    {
                        return Some((it.position_uu, "Follow Claptrap".to_string()));
                    }
                }
                if !self.save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER) {
                    if let Some(kd) = self
                        .actors
                        .iter()
                        .find(|a| a.boss_key == Some(BOSS_ID_KNUCKLE_DRAGGER) && a.visible && a.alive)
                        && is_finite_vec3(kd.feet_pos_uu)
                    {
                        return Some((
                            kd.feet_pos_uu,
                            self.ch1_objective_label(
                                "defeat_knuckle_dragger",
                                "Defeat Knuckle Dragger",
                            ),
                        ));
                    }
                }
                if !self.save.has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP)
                    && !self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
                {
                    if let Some(it) = self.interactables.get_by_id(INTERACTABLE_CLAPTRAP_EYE)
                        && is_finite_vec3(it.position_uu)
                    {
                        return Some((
                            it.position_uu,
                            self.ch1_objective_label(
                                "recover_claptrap_eye",
                                "Recover Claptrap's eye",
                            ),
                        ));
                    }
                }
                if !self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED) {
                    if let Some(ct) = self.actors.iter().find(|a| a.id == "claptrap" && a.visible)
                        && is_finite_vec3(ct.feet_pos_uu)
                    {
                        return Some((
                            ct.feet_pos_uu,
                            self.ch1_objective_label(
                                "return_claptrap_eye",
                                "Return Claptrap's eye",
                            ),
                        ));
                    }
                }
                self.portal_position_for_destination("SouthernShelf_P")
                    .filter(|p| is_finite_vec3(*p))
                    .map(|p| (p, "Travel to Southern Shelf".to_string()))
            }
            MapMode::Chapter2SouthernShelf => {
                let berg = self.save.mission_status(MISSION_CLEANING_UP_THE_BERG);
                if berg == MissionSaveStatus::Active {
                    if let Some(enemy) = self.actors.iter().find(|a| {
                        a.encounter_tag == Some("liars_berg_wave")
                            && a.visible
                            && a.alive
                            && is_finite_vec3(a.feet_pos_uu)
                    }) {
                        return Some((
                            enemy.feet_pos_uu,
                            "Clear Bandits at Liar's Berg".to_string(),
                        ));
                    }
                }
                if berg == MissionSaveStatus::ReadyToTurnIn {
                    if let Some(hl) = self.actor_position("sir_hammerlock").filter(|p| is_finite_vec3(*p)) {
                        return Some((hl, "Turn in to Sir Hammerlock".to_string()));
                    }
                }
                let minion = self.save.mission_status(MISSION_BEST_MINION_EVER);
                if minion == MissionSaveStatus::NotStarted {
                    if let Some(hl) = self.actor_position("sir_hammerlock").filter(|p| is_finite_vec3(*p)) {
                        return Some((hl, "Speak with Sir Hammerlock".to_string()));
                    }
                }
                if minion == MissionSaveStatus::Active {
                    if !self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON) {
                        if let Some(it) = self.interactables.get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX)
                            && is_finite_vec3(it.position_uu)
                        {
                            return Some((
                                it.position_uu,
                                "Destroy electric fence fuse box".to_string(),
                            ));
                        }
                    }
                    if !self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM) {
                        if let Some(bb) = self.actors.iter().find(|a| {
                            a.boss_key == Some(BOSS_ID_BOOM_BEWM)
                                && a.visible
                                && a.alive
                                && is_finite_vec3(a.feet_pos_uu)
                        }) {
                            return Some((bb.feet_pos_uu, "Defeat Boom & Bewm".to_string()));
                        }
                    }
                    if !self.save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT) {
                        if let Some(flynt) = self.actors.iter().find(|a| {
                            a.boss_key == Some(BOSS_ID_CAPTAIN_FLYNT)
                                && a.visible
                                && a.alive
                                && is_finite_vec3(a.feet_pos_uu)
                        }) {
                            return Some((flynt.feet_pos_uu, "Defeat Captain Flynt".to_string()));
                        }
                    }
                }
                self.portal_position_for_destination("Ice_P")
                    .filter(|p| is_finite_vec3(*p))
                    .map(|p| (p, "Travel to Three Horns Divide".to_string()))
            }
            MapMode::Chapter3ThreeHornsDivide => {
                if self.save.mission_status(MISSION_ROAD_TO_SANCTUARY)
                    != MissionSaveStatus::Completed
                    && !self.is_chapter3_gate_powered()
                {
                    if !self.save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED) {
                        if let Some(it) =
                            self.interactables.get_by_id(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE)
                            && is_finite_vec3(it.position_uu)
                        {
                            return Some((
                                it.position_uu,
                                "Activate Catch-A-Ride station".to_string(),
                            ));
                        }
                    }
                    if !self.save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED) {
                        if let Some(enemy) = self.actors.iter().find(|a| {
                            a.encounter_tag == Some("reiss_bandit_wave")
                                && a.visible
                                && a.alive
                                && is_finite_vec3(a.feet_pos_uu)
                        }) {
                            return Some((
                                enemy.feet_pos_uu,
                                "Rescue Corporal Reiss from bandits".to_string(),
                            ));
                        }
                    }
                    if !self.has_chapter3_power_core_collected() {
                        if let Some(it) =
                            self.interactables.get_by_id(INTERACTABLE_REISS_POWER_CORE)
                            && is_finite_vec3(it.position_uu)
                        {
                            return Some((it.position_uu, "Recover Sanctuary Power Core".to_string()));
                        }
                    }
                    if let Some(it) =
                        self.interactables.get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET)
                        && is_finite_vec3(it.position_uu)
                    {
                        return Some((
                            it.position_uu,
                            "Install Power Core at Sanctuary Gate".to_string(),
                        ));
                    }
                }
                self.portal_position_for_destination("Sanctuary_P")
                    .filter(|p| is_finite_vec3(*p))
                    .map(|p| (p, "Travel to Sanctuary".to_string()))
            }
            MapMode::SanctuaryHub | MapMode::Unknown => None,
        }
    }

    /// Returns 3D light-pillar beacons ([`LootBeamVisual`]) for currently active story pickups,
    /// switches, destructible targets (Liar's Berg electric fence fuse box, Big Bertha turret),
    /// and unlocked forward [`LevelTravelPortal`]s so players can visually spot every objective
    /// in the 3D world (**UNVERIFIED** host visual cue).
    pub fn world_objective_beacons(&self) -> Vec<LootBeamVisual> {
        let mut beacons = Vec::new();
        let boom_bewm_active = self.mode == MapMode::Chapter2SouthernShelf
            && self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON)
            && !self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM);
        let best_minion_active = self.mode == MapMode::Chapter2SouthernShelf
            && self.save.mission_status(MISSION_BEST_MINION_EVER) == MissionSaveStatus::Active;

        for item in self.interactables.items() {
            if !is_finite_vec3(item.position_uu) {
                continue;
            }
            // Both `GenericButton` (`INTERACTABLE_CLAPTRAP_POWER_SWITCH`) and `PistolCabinet`
            // (`INTERACTABLE_PISTOL_CABINET`) already render real 3D meshes, emissive indicator
            // cues, HUD objective diamonds, and `[E]` interaction prompts; suppress vertical
            // `LootBeamVisual` pillars so close-up framing is never bisected (`UNVERIFIED`).
            if item.id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_POWER_SWITCH)
                || item.id.eq_ignore_ascii_case(INTERACTABLE_PISTOL_CABINET)
            {
                continue;
            }
            match item.kind {
                StoryInteractableKind::StoryPickupObject
                    if item.state == StoryInteractableState::Ready =>
                {
                    beacons.push(LootBeamVisual {
                        position: item.position_uu,
                        color_rgb: [0.22, 0.96, 1.0],
                        height: 150.0,
                        radius: 6.5,
                        rarity_label: item.display_name.clone(),
                    });
                }
                StoryInteractableKind::PowerSwitch
                    if item.state == StoryInteractableState::Ready =>
                {
                    if item.id.eq_ignore_ascii_case(INTERACTABLE_FLYNT_ELEVATOR_LEVER)
                        && !self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
                    {
                        continue;
                    }
                    if item.id.eq_ignore_ascii_case(INTERACTABLE_SANCTUARY_POWER_SOCKET)
                        && (!self.has_chapter3_power_core_collected()
                            || self.is_chapter3_gate_powered())
                    {
                        continue;
                    }
                    beacons.push(LootBeamVisual {
                        position: item.position_uu,
                        color_rgb: [0.16, 0.80, 1.0],
                        height: 120.0,
                        radius: 5.5,
                        rarity_label: item.display_name.clone(),
                    });
                }
                StoryInteractableKind::DestructibleFuseBox
                    if item.state != StoryInteractableState::Destroyed && best_minion_active =>
                {
                    beacons.push(LootBeamVisual {
                        position: item.position_uu,
                        color_rgb: [1.0, 0.72, 0.14],
                        height: 145.0,
                        radius: 6.5,
                        rarity_label: item.display_name.clone(),
                    });
                }
                StoryInteractableKind::CannonTurret
                    if item.state != StoryInteractableState::Destroyed && boom_bewm_active =>
                {
                    beacons.push(LootBeamVisual {
                        position: item.position_uu,
                        color_rgb: [1.0, 0.30, 0.08],
                        height: 135.0,
                        radius: 6.5,
                        rarity_label: item.display_name.clone(),
                    });
                }
                _ => {}
            }
        }

        // Highlight unlocked forward story portals with a tall emerald-cyan travel pillar.
        let forward_dest = match self.mode {
            MapMode::Chapter1Glacial => Some("SouthernShelf_P"),
            MapMode::Chapter2SouthernShelf => Some("Ice_P"),
            MapMode::Chapter3ThreeHornsDivide => Some("Sanctuary_P"),
            MapMode::SanctuaryHub | MapMode::Unknown => None,
        };
        if let Some(dest) = forward_dest {
            for portal in self.portals.portals() {
                if !portal.destination_map.eq_ignore_ascii_case(dest)
                    || !is_finite_vec3(portal.position)
                {
                    continue;
                }
                let unlocked = portal
                    .locked_by_story_flag
                    .as_deref()
                    .is_none_or(|flag| self.save.has_story_flag(flag));
                if unlocked {
                    beacons.push(LootBeamVisual {
                        position: portal.position,
                        color_rgb: [0.18, 1.0, 0.65],
                        height: 240.0,
                        radius: 11.0,
                        rarity_label: portal.label.clone(),
                    });
                }
            }
        }

        beacons
    }

    /// Advances story triggers, timers, Kismet signals, boss intro cards, NPC facing/animations,
    /// turret firing arcs, and contextual prompts by `dt_sec`.
    ///
    /// Strictly deterministic and NaN/Inf-safe: non-finite or `<= 0.0` `dt_sec` and non-finite
    /// player positions never corrupt state or panic.
    pub fn step(
        &mut self,
        dt_sec: f32,
        player_pos_uu: [f32; 3],
        player_yaw_rad: f32,
        doors: &mut DoorsState,
    ) -> EarlyCampaignFrameOutput {
        self.step_with_obstacle_probe(dt_sec, player_pos_uu, player_yaw_rad, doors, |_, _| false)
    }

    /// Variant of [`Self::step`] accepting a horizontal collision query `obstacle_blocked(from, to)`
    /// so Beat 5 Claptrap escort steering locally deflects around rocks and walls instead of
    /// clipping straight through obstacles (**UNVERIFIED**).
    pub fn step_with_obstacle_probe<F>(
        &mut self,
        dt_sec: f32,
        player_pos_uu: [f32; 3],
        player_yaw_rad: f32,
        doors: &mut DoorsState,
        mut obstacle_blocked: F,
    ) -> EarlyCampaignFrameOutput
    where
        F: FnMut([f32; 3], [f32; 3]) -> bool,
    {
        let dt = sanitize_dt(dt_sec);
        let player_pos_valid = is_finite_vec3(player_pos_uu);
        let prev_player_pos = self.last_player_pos_uu;
        let safe_player_pos = if player_pos_valid {
            self.last_player_pos_uu = Some(player_pos_uu);
            player_pos_uu
        } else {
            self.spawn_origin_uu
        };
        let safe_yaw = if player_yaw_rad.is_finite() { player_yaw_rad } else { 0.0 };

        // 1. Advance existing HUD, ECHO, boss intro card, and portal debounce timers before
        //    emitting first-tick map arrival beats so a large initial `dt` never expires arrival
        //    banners before the caller observes them.
        self.advance_hud_timers(dt);
        let boss_was_active = self.boss_intro.is_active();
        let prev_boss_p = if boss_was_active {
            self.prev_boss_progress
        } else {
            0.0
        };
        self.boss_intro.step(dt);
        if boss_was_active {
            let cur_boss_p = if self.boss_intro.is_active() {
                self.boss_intro.progress()
            } else if dt > 0.0 {
                1.0
            } else {
                prev_boss_p
            };
            if !self.boss_flavortext_sfx_emitted
                && prev_boss_p < BOSS_INTRO_FLAVORTEXT_PROGRESS
                && cur_boss_p >= BOSS_INTRO_FLAVORTEXT_PROGRESS
            {
                let flavortext = match self.active_boss_intro_key {
                    Some(BOSS_ID_KNUCKLE_DRAGGER) => {
                        Some((KNUCKLE_DRAGGER_FLAVORTEXT_SFX, "knuckle_dragger"))
                    }
                    Some(BOSS_ID_SIR_HAMMERLOCK) => {
                        Some((WWISE_CIN_TITLECARD_HAMMERLOCK_FLAVORTEXT, "sir_hammerlock"))
                    }
                    Some(BOSS_ID_BOOM_BEWM) => {
                        Some((WWISE_CIN_TITLECARD_BOOM_BOOM_FLAVORTEXT, "boom"))
                    }
                    Some(BOSS_ID_CAPTAIN_FLYNT) => {
                        Some((WWISE_CIN_TITLECARD_FLYNT_FLAVORTEXT, "captain_flynt"))
                    }
                    _ => None,
                };
                if let Some((event_name, actor_id)) = flavortext {
                    self.boss_flavortext_sfx_emitted = true;
                    let pos = self
                        .actor_position(actor_id)
                        .unwrap_or(self.spawn_origin_uu);
                    self.pending_world_sfx.push(StoryWorldSfxEvent {
                        event_name,
                        position_uu: pos,
                        gain: 0.90,
                        max_distance_uu: 8_000.0,
                    });
                }
            }
            if self.boss_intro.is_active() {
                self.prev_boss_progress = cur_boss_p;
            } else {
                self.prev_boss_progress = 0.0;
                self.active_boss_intro_key = None;
            }
        }
        self.portals.tick(dt);

        // 2. First-tick map arrival beats (world discovery, Chapter 1 bootup, arrival ECHO lines).
        if !self.entry_events_emitted {
            self.entry_events_emitted = true;
            self.emit_map_entry_events(doors);
        }

        // 2a. Advance startup grace timer for `VO_EP1_INTRO_DIG`: if live Kismet did not fire
        //     `VO_EP1_INTRO_DIG` within 0.5 s (or released authority), emit fallback cleanly.
        //     Cancel immediately if the opening cinematic already left `Act1SnowWake`, or if
        //     live Kismet / fallback already triggered `VO_EP1_INTRO_DIG`.
        if self.deferred_intro_dig_pending {
            if self.mode != MapMode::Chapter1Glacial
                || !matches!(self.opening_phase, OpeningCinematicPhase::Act1SnowWake { .. })
                || self.was_live_kismet_vo_fired(VO_EP1_INTRO_DIG)
                || self.emitted_one_shot_vo_events.contains(VO_EP1_INTRO_DIG)
            {
                self.deferred_intro_dig_pending = false;
                self.opening_intro_dig_grace_sec = self.opening_intro_dig_grace_sec.max(0.5);
            } else {
                if dt.is_finite() && dt > 0.0 {
                    self.opening_intro_dig_grace_sec += dt;
                }
                if !self.kismet_live_authority || self.opening_intro_dig_grace_sec >= 0.5 {
                    self.deferred_intro_dig_pending = false;
                    // UNVERIFIED: Windshear Waste Act 1 opening dig cue.
                    self.queue_dialog_with_event(
                        "Claptrap",
                        "Echo-Claptrap",
                        "",
                        DialogDelivery {
                            is_echo: false,
                            priority: 90,
                            duration_sec: constants::VO_EP1_INTRO_DIG_DURATION_SEC,
                        },
                        Some(VO_EP1_INTRO_DIG),
                    );
                }
            }
        }

        // 2a-bis. Trigger Angel's Beat 4 ECHO cleanly on a subsequent tick after `VO_EP1_FOLLOW_GO`
        //         was queued (never on the exact same tick!), as the player starts walking up the
        //         first ridge (`>= 350 uu` from spawn) or once `VO_EP1_FOLLOW_GO` finishes, and
        //         strictly after `Health` HUD bootup finishes (`UNVERIFIED` host pacing).
        self.step_glacial_angel_echo_trigger(safe_player_pos, player_pos_valid);

        // 2b. Advance cooked 2-act Chapter 1 opening sequence (`Act1SnowWake` -> `Act2WelcomeEcho`
        //     -> `Complete`) and headless-script teleport escape compatibility.
        self.step_glacial_opening_cinematic(
            dt,
            safe_player_pos,
            prev_player_pos,
            player_pos_valid,
            doors,
        );

        // 3. Step stand-in Kismet only when live VM Kismet is inactive; retain capped fallback signals while suppressed.
        if !self.kismet_live_authority {
            let signals = std::mem::take(&mut self.pending_kismet_signals);
            let kismet_cmds = self.kismet.step(dt, safe_player_pos, &signals);
            for cmd in kismet_cmds {
                match cmd {
                    StoryKismetCommand::UnlockDoor { tag } => {
                        doors.unlock_by_tag(&tag);
                    }
                    StoryKismetCommand::SetDoorOpen { tag, open } => {
                        let _ = doors.set_open_by_tag(&tag, open);
                    }
                    _ => {}
                }
            }
        } else if self.pending_kismet_signals.len() > 64 {
            let excess = self.pending_kismet_signals.len() - 64;
            self.pending_kismet_signals.drain(..excess);
        }

        // 4. Proximity story beats (Chapter 1 follow Claptrap, boss intro triggers).
        if player_pos_valid {
            self.evaluate_proximity_story_beats(safe_player_pos, doors);
        }

        // 4b. Step Chapter 1 multi-leg cooked rendezvous escort, Front Door scan/open sequence,
        //     and Shelter Eye-Rip ambush (`InterpData_11`).
        self.step_glacial_escort_rendezvous(safe_player_pos, player_pos_valid, doors);
        self.step_glacial_front_door_sequence(dt, safe_player_pos, player_pos_valid, doors);
        self.step_glacial_eye_rip_cutscene(dt, safe_player_pos, player_pos_valid, doors);

        // 4c. Keep Chapter 2 optional side-quest and Sanctuary hub tour state synced from save
        //     (`UNVERIFIED` host stand-ins; strict map isolation, zero side-effects outside Ch2/Ch4).
        self.tick_chapter2_optional_quest();
        self.tick_sanctuary_hub_tour();

        // 5. Compute unified post-proximity boss freeze state so BOTH hostile actors and Big Bertha
        //    stay completely paused on the exact tick a boss intro card or Eye-Rip ambush triggers.
        let mut hostile_attacks: Vec<StoryHostileAttack> = Vec::new();
        let freeze_alpha = self.boss_intro.freeze_frame_alpha();
        let hostile_frozen =
            self.boss_intro.is_active() || freeze_alpha > 0.5 || self.eye_rip_cutscene.is_some();

        // 6. Advance hostile turret fire-arc cooldowns. Hostile turret shots emit
        //    `target_door_tag: None` and therefore never unlock player gates; when Big Bertha is
        //    manned by Boom during the Boom & Bewm boss fight (`BoomCannonMounted`), forward its
        //    cannon volleys to `hostile_attacks`.
        if dt > 0.0 && !hostile_frozen {
            let boom_mounted_on_bertha = self.actors.iter().any(|a| {
                a.id == "boom"
                    && a.visible
                    && a.alive
                    && a.boss_signature_phase == BossSignaturePhase::BoomCannonMounted
            });
            let boom_bewm_engaged = self.mode != MapMode::Chapter2SouthernShelf
                || (self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON)
                    && !self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
                    && boom_mounted_on_bertha);
            let hostile_target = (player_pos_valid && boom_bewm_engaged).then_some(safe_player_pos);
            let turret_events = self.interactables.step_turrets(dt, hostile_target);
            if !turret_events.is_empty() {
                let _ = apply_events_to_doors(&turret_events, doors);
                for ev in turret_events {
                    if let StoryInteractEvent::TurretFired { id, origin, .. } = ev
                        && is_finite_vec3(origin)
                    {
                        let source_name = self
                            .interactables
                            .get_by_id(&id)
                            .map(|it| it.display_name.clone())
                            .filter(|n| !n.trim().is_empty())
                            .unwrap_or_else(|| "Turret".to_string());
                        if id.eq_ignore_ascii_case(INTERACTABLE_BIG_BERTHA_TURRET) {
                            self.pending_world_sfx.push(StoryWorldSfxEvent {
                                event_name: WWISE_SEQ_EP02_BOOM_BOOM_CANNON_FIRE,
                                position_uu: origin,
                                gain: 0.92,
                                max_distance_uu: 5_000.0,
                            });
                        }
                        hostile_attacks.push(StoryHostileAttack {
                            source_id: id,
                            source_name,
                            origin_uu: [origin[0], origin[1], origin[2] + 55.0],
                            target_uu: [
                                safe_player_pos[0],
                                safe_player_pos[1],
                                safe_player_pos[2] + 64.0,
                            ],
                            damage: 22.0,
                            kind: StoryAttackKind::ExplosiveCannon,
                        });
                    }
                }
            }
        }

        // 7. Update actor locomotion, boss phase timers & facing (freeze hostiles during boss card hold).
        self.update_actors(
            dt,
            safe_player_pos,
            player_pos_valid,
            hostile_frozen,
            doors,
            &mut obstacle_blocked,
        );

        // 7a. After actor movement, check Blind Claptrap's sequential shelter exit doors
        //     (Doggy Door -> Courtyard Gate -> Rear Exit -> HyperionContainerDoor) and the
        //     scripted Hyperion Barge Gate hacking sequence (`windshear_exit_gate`) during `BLINDSIDED`.
        self.try_auto_open_blind_claptrap_exit_doors(dt, safe_player_pos, player_pos_valid, doors);
        self.step_glacial_barge_gate_hack(dt, safe_player_pos, player_pos_valid, doors);

        // 7b. Evaluate physical travel portals (prompts + optional walk-in portal triggers).
        let portal_trigger = if player_pos_valid {
            self.portals
                .update(safe_player_pos, false, &self.save.story_flags)
        } else {
            crate::fast_travel_station::LevelTravelTrigger::empty()
        };
        if let Some(req) = portal_trigger.request {
            let target = self.build_travel_target(&req);
            self.pending_level_travel = Some(target);
        }

        // 8. Compute contextual `[E]` prompt and active objective diamond waypoint.
        let forward_uu = yaw_to_forward_vec3(safe_yaw);
        let interact_prompt = if player_pos_valid {
            self.resolve_interact_prompt(safe_player_pos, forward_uu, portal_trigger.prompt)
        } else {
            None
        };
        let waypoint_world_uu = self.compute_active_waypoint();

        // 8b. Smoothly swing Chapter 1's 3D pistol cabinet doors open once Step 1 opened or looted.
        if self.mode == MapMode::Chapter1Glacial
            && (self.pistol_cabinet_doors_opened
                || self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED))
            && self.pistol_cabinet_open_frac < 1.0
        {
            if dt > 0.0 {
                self.pistol_cabinet_open_frac = (self.pistol_cabinet_open_frac
                    + dt / PISTOL_CABINET_DOOR_OPEN_DURATION_SEC)
                    .clamp(0.0, 1.0);
            }
        }

        // 9. Build outbound frame snapshot.
        let actors = self.build_actor_poses();
        let director_camera = self.evaluate_active_director_camera();
        let mission_tracker = self.build_mission_tracker();
        let dialog_requests = std::mem::take(&mut self.pending_dialogs);
        let world_sfx_events = std::mem::take(&mut self.pending_world_sfx);
        let boss_signature_cues = std::mem::take(&mut self.pending_boss_cues);
        let pending_level_travel = self.pending_level_travel.take();
        let grant_starter_pistol = std::mem::take(&mut self.pending_grant_starter_pistol);

        EarlyCampaignFrameOutput {
            world_discovery: self.world_discovery.clone(),
            echo_caller: self
                .active_echo
                .as_ref()
                .filter(|e| e.delay_sec <= 0.0)
                .map(|e| e.state.clone()),
            echo_vog_movie: self
                .active_echo
                .as_ref()
                .filter(|e| e.delay_sec <= 0.0)
                .and_then(|e| e.vog_movie_stem.clone()),
            mission_fanfare: self.mission_fanfare.clone(),
            hud_bootup: self.hud_bootup,
            mission_tracker,
            boss_intro_card: self.boss_intro.active_view(),
            freeze_frame_alpha: freeze_alpha,
            dialog_requests,
            world_sfx_events,
            actors,
            waypoint_world_uu,
            interact_prompt,
            pending_level_travel,
            grant_starter_pistol,
            hostile_attacks,
            pistol_cabinet_open_frac: self.pistol_cabinet_open_frac,
            director_camera,
            boss_signature_cues,
            front_door_id_scan_active: self.is_front_door_id_scan_active(),
            hide_rotating_fan: self.is_rotating_fan_hidden(),
            eye_sparks_active: self.is_claptrap_eye_sparks_active(),
            eye_rip_color_scale: self.active_eye_rip_color_scale(),
        }
    }

    /// Resolves a player `[E]` interaction near `player_pos_uu` looking along `player_forward_uu`:
    /// talks to story NPCs, collects story pickups (pistol cabinet, Claptrap's Eye, Power Core),
    /// flips switches, activates Catch-A-Ride, fires player-operable turrets, or activates unlocked
    /// [`LevelTravelPortal`]s (refusing locked portals until required story flags are set).
    pub fn interact(
        &mut self,
        player_pos_uu: [f32; 3],
        player_forward_uu: [f32; 3],
        doors: &mut DoorsState,
    ) -> Option<EarlyCampaignInteractOutcome> {
        if !is_finite_vec3(player_pos_uu) || !is_finite_vec3(player_forward_uu) {
            return None;
        }

        // Priority 1: Check eligible `[E]` story interactables (pickups, switches, Catch-A-Ride,
        // player-operable turrets) and friendly interactive NPCs, picking the best aimed / closest.
        let candidate = self.pick_best_interact_candidate(player_pos_uu, player_forward_uu);
        if candidate.is_some() {
            self.wake_elapsed_sec = None;
            if self.opening_phase != OpeningCinematicPhase::Complete {
                self.opening_phase = OpeningCinematicPhase::Complete;
            }
        }
        match candidate {
            Some(InteractCandidate::StoryProp(idx)) => {
                let id = self.interactables.items()[idx].id.clone();
                if self.mode == MapMode::Chapter1Glacial
                    && id.eq_ignore_ascii_case(INTERACTABLE_PISTOL_CABINET)
                    && !self.pistol_cabinet_doors_opened
                {
                    return Some(self.open_pistol_cabinet_doors_step1());
                }
                if let Some(event) = self.interactables.interact_by_id(&id) {
                    return Some(self.handle_story_interact_event(event, doors));
                }
            }
            Some(InteractCandidate::Npc(idx)) => {
                return Some(self.handle_npc_interact(idx, doors));
            }
            None => {}
        }

        // Priority 2: Physical `LevelTravelPortal` in trigger range.
        // For Chapter 1 (`Glacial_P`), keep `SouthernShelf_P` locked until `windshear_exit_gate`
        // (`DropshipDoorFront`) has finished opening AFTER the 5.5 s barge gate hack!
        let trigger = self
            .portals
            .update(player_pos_uu, true, &self.save.story_flags);
        if let Some(req) = trigger.request {
            let barge_gate_still_blocking = self.mode == MapMode::Chapter1Glacial
                && req.destination_map.eq_ignore_ascii_case("SouthernShelf_P")
                && doors
                    .door_by_tag("windshear_exit_gate")
                    .is_some_and(door_blocks_claptrap);
            if barge_gate_still_blocking {
                return Some(EarlyCampaignInteractOutcome {
                    target_id: req.portal_id,
                    kind: EarlyCampaignInteractKind::PortalLocked,
                    grant_starter_pistol: false,
                    grant_starter_shield: false,
                    xp_reward: 0,
                    cash_reward: 0,
                    unlocked_door_tags: Vec::new(),
                    level_travel: None,
                });
            }
            let target = self.build_travel_target(&req);
            self.pending_level_travel = Some(target.clone());
            return Some(EarlyCampaignInteractOutcome {
                target_id: req.portal_id,
                kind: EarlyCampaignInteractKind::ActivatedLevelTravel,
                grant_starter_pistol: false,
                grant_starter_shield: false,
                xp_reward: 0,
                cash_reward: 0,
                unlocked_door_tags: Vec::new(),
                level_travel: Some(target),
            });
        }
        if trigger.locked
            && let Some(portal_id) = trigger.nearby_portal_id
        {
            return Some(EarlyCampaignInteractOutcome {
                target_id: portal_id,
                kind: EarlyCampaignInteractKind::PortalLocked,
                grant_starter_pistol: false,
                grant_starter_shield: false,
                xp_reward: 0,
                cash_reward: 0,
                unlocked_door_tags: Vec::new(),
                level_travel: None,
            });
        }

        None
    }

    /// Applies weapon or splash damage at `hit_pos_uu` with `radius_uu` and `damage` to visible
    /// hostile story actors (enemies & bosses) and intact destructible story props
    /// (`DestructibleFuseBox`, `CannonTurret`), updating boss defeats, objective progress,
    /// quest drops, and linked door barriers.
    pub fn apply_weapon_damage_at(
        &mut self,
        hit_pos_uu: [f32; 3],
        radius_uu: f32,
        damage: f32,
        doors: &mut DoorsState,
    ) -> EarlyCampaignDamageOutcome {
        self.apply_weapon_damage_inner(
            None,
            hit_pos_uu,
            radius_uu,
            damage,
            StoryDamageElement::Kinetic,
            doors,
        )
    }

    /// Applies single-target weapon damage strictly to the specified hostile story actor `actor_id`
    /// without creating an unintended splash/AoE onto neighboring actors (`UNVERIFIED` host stand-in).
    pub fn apply_weapon_damage_to_actor(
        &mut self,
        actor_id: &str,
        hit_pos_uu: [f32; 3],
        radius_uu: f32,
        damage: f32,
        doors: &mut DoorsState,
    ) -> EarlyCampaignDamageOutcome {
        self.apply_weapon_damage_inner(
            Some(actor_id),
            hit_pos_uu,
            radius_uu,
            damage,
            StoryDamageElement::Kinetic,
            doors,
        )
    }

    /// Applies single-target elemental weapon damage to `actor_id`, honoring boss elemental
    /// resistances such as Captain Flynt's `FireImmune` flame-cloak window (`UNVERIFIED`).
    pub fn apply_elemental_weapon_damage_to_actor(
        &mut self,
        actor_id: &str,
        hit_pos_uu: [f32; 3],
        radius_uu: f32,
        damage: f32,
        element: StoryDamageElement,
        doors: &mut DoorsState,
    ) -> EarlyCampaignDamageOutcome {
        self.apply_weapon_damage_inner(
            Some(actor_id),
            hit_pos_uu,
            radius_uu,
            damage,
            element,
            doors,
        )
    }

    pub(super) fn apply_weapon_damage_inner(
        &mut self,
        target_actor_id: Option<&str>,
        hit_pos_uu: [f32; 3],
        radius_uu: f32,
        damage: f32,
        element: StoryDamageElement,
        doors: &mut DoorsState,
    ) -> EarlyCampaignDamageOutcome {
        let mut outcome = EarlyCampaignDamageOutcome::default();
        if !is_finite_vec3(hit_pos_uu)
            || !radius_uu.is_finite()
            || radius_uu < 0.0
            || !damage.is_finite()
            || damage <= 0.0
        {
            return outcome;
        }

        // 1. Damage intact destructible story props (fuse boxes, cannon turrets) on area queries.
        if target_actor_id.is_none() {
            let prop_events = self
                .interactables
                .apply_projectile_hit(hit_pos_uu, radius_uu, damage);
            if !prop_events.is_empty() {
                let _ = apply_events_to_doors(&prop_events, doors);
                for ev in prop_events {
                    if let StoryInteractEvent::Destroyed {
                        id,
                        kind,
                        target_door_tag,
                        ..
                    } = ev
                    {
                        outcome.destroyed_interactable_ids.push(id.clone());
                        if let Some(tag) = target_door_tag
                            && kind != StoryInteractableKind::CannonTurret
                        {
                            outcome.unlocked_door_tags.push(tag);
                        }
                        self.on_interactable_destroyed(
                            &id,
                            kind,
                            doors,
                            &mut outcome.unlocked_door_tags,
                        );
                    }
                }
            }
            // If Big Bertha was damaged below `60%` HP or destroyed, Boom dismounts immediately.
            if !self.is_big_bertha_intact_above_dismount()
                && let Some(boom) = self.actors.iter_mut().find(|a| {
                    a.id == "boom"
                        && a.alive
                        && a.boss_signature_phase == BossSignaturePhase::BoomCannonMounted
                })
            {
                boom.boss_signature_phase = BossSignaturePhase::BoomDismounted;
                self.pending_boss_cues.push(BossSignatureCue {
                    actor_id: boom.id.clone(),
                    phase: BossSignaturePhase::BoomDismounted,
                    cue_tag: "boom_cannon_dismount",
                    origin_uu: boom.feet_pos_uu,
                    target_uu: hit_pos_uu,
                });
            }
        }

        // 2. Damage visible alive hostile story actors (enemies and bosses).
        let mut newly_defeated_encounters: Vec<(&'static str, [f32; 3])> = Vec::new();
        let mut newly_defeated_boss_keys: Vec<(&'static str, [f32; 3])> = Vec::new();
        let mut combat_sfx: Vec<StoryWorldSfxEvent> = Vec::new();
        let mut boss_cues: Vec<BossSignatureCue> = Vec::new();
        let mut flynt_entered_flame_phase = false;

        for actor in &mut self.actors {
            if !actor.visible || !actor.hostile || !actor.alive {
                continue;
            }
            if let Some(only_id) = target_actor_id
                && actor.id != only_id
            {
                continue;
            }
            let eff_r = f64::from(radius_uu) + f64::from(actor.hit_radius_uu());
            let hit_center = actor.hit_center_uu();
            let hits_head = is_headshot_hit(
                actor.archetype,
                actor.feet_pos_uu,
                actor.yaw_rad,
                hit_pos_uu,
                radius_uu,
            );
            let hits_torso = dist_sq_f64(hit_pos_uu, hit_center)
                .is_some_and(|d2| d2 <= eff_r * eff_r);
            let hits_feet = dist_sq_f64(hit_pos_uu, actor.feet_pos_uu)
                .is_some_and(|d2| d2 <= eff_r * eff_r);
            if !hits_torso && !hits_feet && !hits_head {
                continue;
            }

            let fire_immune = actor.boss_signature_phase.is_fire_immune();
            let mut remaining = if fire_immune && element == StoryDamageElement::Fire {
                0.0
            } else if hits_head {
                outcome.is_critical = true;
                let flynt_crit_bonus = if matches!(
                    actor.boss_signature_phase,
                    BossSignaturePhase::FlyntFlameCloakEnraged
                        | BossSignaturePhase::FlyntFlameCloakCooldown
                ) {
                    FLYNT_NON_FIRE_CRIT_BONUS_MULT
                } else {
                    1.0
                };
                damage * EARLY_CAMPAIGN_CRIT_MULTIPLIER * flynt_crit_bonus
            } else {
                damage
            };
            let mut dealt = 0.0f32;
            if actor.shield > 0.0 && remaining > 0.0 {
                let absorbed = actor.shield.min(remaining);
                actor.shield = (actor.shield - absorbed).max(0.0);
                remaining -= absorbed;
                dealt += absorbed;
            }
            if remaining > 0.0 && actor.health > 0.0 {
                let hp_loss = actor.health.min(remaining);
                actor.health = (actor.health - hp_loss).max(0.0);
                dealt += hp_loss;
            }

            outcome.hit_actor_ids.push(actor.id.clone());
            outcome.total_damage_dealt += dealt;
            let is_bullymong = matches!(
                actor.archetype,
                StoryActorArchetype::BossKnuckleDragger
                    | StoryActorArchetype::BullymongMonglet
                    | StoryActorArchetype::BullymongAdult
            );

            if actor.health <= 0.0 {
                actor.alive = false;
                actor.anim_role = StoryAnimRole::Death;
                actor.anim_time_sec = 0.0;
                actor.boss_signature_phase = BossSignaturePhase::Standard;
                actor.boss_phase_timer_sec = 0.0;
                outcome.defeated_actor_ids.push(actor.id.clone());
                if is_bullymong {
                    combat_sfx.push(StoryWorldSfxEvent {
                        event_name: BULLYMONG_VOX_DEATH_SFX,
                        position_uu: actor.feet_pos_uu,
                        gain: 0.85,
                        max_distance_uu: 2_200.0,
                    });
                }
                let kill_xp = if actor.is_boss {
                    200u32.saturating_add(actor.level.saturating_mul(65))
                } else {
                    55u32.saturating_add(actor.level.saturating_mul(18))
                };
                outcome.xp_reward = outcome.xp_reward.saturating_add(kill_xp);
                if let Some(tag) = actor.encounter_tag {
                    newly_defeated_encounters.push((tag, actor.feet_pos_uu));
                }
                if let Some(boss_key) = actor.boss_key {
                    newly_defeated_boss_keys.push((boss_key, actor.feet_pos_uu));
                }
            } else {
                if apply_boss_hp_threshold_transitions(
                    actor,
                    hit_pos_uu,
                    &mut combat_sfx,
                    &mut boss_cues,
                ) {
                    flynt_entered_flame_phase = true;
                }
                if is_bullymong && dealt > 0.0 && actor.pain_sfx_cooldown_sec <= 0.0 {
                    actor.pain_sfx_cooldown_sec = 0.45;
                    combat_sfx.push(StoryWorldSfxEvent {
                        event_name: BULLYMONG_VOX_PAIN_SFX,
                        position_uu: actor.feet_pos_uu,
                        gain: 0.72,
                        max_distance_uu: 1_800.0,
                    });
                }
            }
        }
        self.pending_world_sfx.extend(combat_sfx);
        self.pending_boss_cues.extend(boss_cues);
        if flynt_entered_flame_phase {
            // UNVERIFIED: Captain Flynt flame-cloak phase taunt cue.
            self.queue_dialog_with_event(
                "Captain Flynt",
                "Echo-Flynt",
                "",
                DialogDelivery { is_echo: true, priority: 96, duration_sec: 3.2 },
                Some(VO_EP2_FLYNT_FLAME_TAUNT),
            );
        }

        // 3. Process wave & boss defeats cleanly after releasing the mutable actor borrow.
        for (boss_key, pos) in newly_defeated_boss_keys {
            self.handle_boss_member_defeated(
                boss_key,
                pos,
                doors,
                &mut outcome.defeated_boss_ids,
                &mut outcome.unlocked_door_tags,
                &mut outcome.loot_drop_positions,
            );
        }
        for (wave_tag, pos) in newly_defeated_encounters {
            self.handle_encounter_member_defeated(wave_tag, pos);
        }

        outcome
    }

    /// Satisfies Chapter 3's Catch-A-Ride objective cleanly when the player enters an Outrunner or
    /// other vehicle in Three Horns Divide (`Ice_P`).
    pub fn notify_vehicle_entered(&mut self) {
        if self.mode != MapMode::Chapter3ThreeHornsDivide {
            return;
        }
        self.complete_catch_a_ride_objective();
    }

    /// Returns the always-synchronized [`CampaignSaveState`] for `SAVE & QUIT` or travel carryover.
    pub fn save_state(&self) -> &CampaignSaveState {
        &self.save
    }

    /// Borrows the current map's [`StoryInteractablesState`].
    pub fn interactables(&self) -> &StoryInteractablesState {
        &self.interactables
    }

    /// Borrows the current map's [`LevelTravelPortalSet`].
    pub fn portals(&self) -> &LevelTravelPortalSet {
        &self.portals
    }

    /// Borrows the live [`StoryKismetRunner`] for diagnostics and testing.
    pub fn kismet(&self) -> &StoryKismetRunner {
        &self.kismet
    }

    /// Current persisted [`CampaignChapter`].
    pub fn active_chapter(&self) -> CampaignChapter {
        self.save.chapter
    }

    /// Returns the campaign-accurate [`CampaignStartProfile`] for the controller's active map
    /// (`UNVERIFIED` host progression profile).
    pub fn campaign_start_profile(&self) -> CampaignStartProfile {
        CampaignStartProfile::for_map(&self.map_name)
    }

    /// Returns the authentic Mission 1 starter pistol balance path ([`STARTER_PISTOL_BALANCE_PATH`])
    /// for chapters where Maya starts with the Level 1/3 `Basic Repeater` (`Glacial_P` and
    /// `SouthernShelf_P`), or `None` on later chapters / Sanctuary.
    pub fn starter_pistol_balance_path(&self) -> Option<&'static str> {
        match self.mode {
            MapMode::Chapter1Glacial | MapMode::Chapter2SouthernShelf => {
                Some(STARTER_PISTOL_BALANCE_PATH)
            }
            MapMode::Chapter3ThreeHornsDivide | MapMode::SanctuaryHub | MapMode::Unknown => None,
        }
    }

    /// Peeks at any pending [`EarlyCampaignTravelTarget`] staged by [`Self::interact`].
    pub fn pending_level_travel(&self) -> Option<&EarlyCampaignTravelTarget> {
        self.pending_level_travel.as_ref()
    }

    /// Builds a sanitized [`CampaignTravelCarryover`] snapshot combining player combat/wallet stats
    /// with the controller's live story flags, discovered zones, active mission, and completed
    /// missions for cross-map travel (`UNVERIFIED` host stand-in).
    #[allow(clippy::too_many_arguments)]
    pub fn export_carryover(
        &self,
        destination_map: &str,
        destination_station: Option<&str>,
        player_level: u32,
        player_xp: u32,
        health: f32,
        max_health: f32,
        shield: f32,
        max_shield: f32,
        money: u32,
        eridium: u32,
    ) -> CampaignTravelCarryover {
        let mut completed_missions: Vec<String> = self
            .save
            .mission_progress
            .iter()
            .filter(|(_, record)| record.status == MissionSaveStatus::Completed)
            .map(|(id, _)| id.clone())
            .collect();
        completed_missions.sort();

        let fallback_spawn = destination_station
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                let dest = destination_map.trim();
                if dest.is_empty() {
                    self.save.last_spawn_tag.clone()
                } else {
                    Some(format!("Spawn_{dest}"))
                }
            });

        let mut carryover = CampaignTravelCarryover {
            level: player_level,
            xp: player_xp,
            health,
            max_health,
            shield,
            max_shield,
            money,
            eridium,
            active_mission_id: self.save.active_mission_id.clone(),
            completed_missions,
            story_flags: self.save.story_flags.clone(),
            discovered_zones: self.save.discovered_zones.clone(),
            target_spawn_tag: fallback_spawn,
            ..CampaignTravelCarryover::default()
        };
        carryover.sanitize();
        carryover
    }

    /// Returns `true` once the Vault Hunter owns an active ECHO HUD (always `true` outside
    /// Chapter 1 Windshear Waste, or once [`FLAG_HUD_BOOTED`] is set during Claptrap's ECHO
    /// handover; **UNVERIFIED** host gating for Wave 2 HUD chrome visibility).
    pub fn is_hud_booted(&self) -> bool {
        self.mode != MapMode::Chapter1Glacial || self.save.has_story_flag(FLAG_HUD_BOOTED)
    }

    /// Returns `true` while Chapter 1 (`Glacial_P` / Windshear Waste) world mission markers must
    /// stay suppressed: before the ECHO HUD is booted (`!FLAG_HUD_BOOTED`), while `p1.init`
    /// bootup is still running (`hud_bootup_remaining_sec > 0.0`), or while the cooked 2-act
    /// opening cinematic is still active (`opening_phase != Complete`; matches
    /// [`Self::chapter1_world_mission_markers`]; **UNVERIFIED** host guard).
    pub fn should_suppress_world_mission_markers(&self) -> bool {
        self.mode == MapMode::Chapter1Glacial
            && (!self.save.has_story_flag(FLAG_HUD_BOOTED)
                || self.hud_bootup_remaining_sec > 0.0
                || !matches!(self.opening_phase, OpeningCinematicPhase::Complete))
    }

    /// Returns `true` when this controller already owns live cooked-anchor world markers for a
    /// [`CampaignMissionRunner`] placeholder NPC marker (matching either an active First-Hour
    /// story mission ID or an actor controlled on the current map), so unhydrated placeholder
    /// coordinates near world origin do not duplicate or float hundreds of meters away from
    /// [`Self::active_chapter_world_mission_markers`] (**UNVERIFIED** host guard).
    pub fn owns_campaign_npc_marker(&self, mission_id: &str, npc_name: &str) -> bool {
        if self.mode == MapMode::Unknown {
            return false;
        }
        let mission_owned = match self.mode {
            MapMode::Chapter1Glacial => {
                mission_id.eq_ignore_ascii_case(MISSION_MY_FIRST_GUN)
                    || mission_id.eq_ignore_ascii_case(MISSION_BLINDSIDED)
            }
            MapMode::Chapter2SouthernShelf => {
                mission_id.eq_ignore_ascii_case(MISSION_BLINDSIDED)
                    || mission_id.eq_ignore_ascii_case(MISSION_CLEANING_UP_THE_BERG)
                    || mission_id.eq_ignore_ascii_case(MISSION_BEST_MINION_EVER)
            }
            MapMode::Chapter3ThreeHornsDivide | MapMode::SanctuaryHub => {
                mission_id.eq_ignore_ascii_case(MISSION_ROAD_TO_SANCTUARY)
            }
            MapMode::Unknown => false,
        };
        if mission_owned {
            return true;
        }
        let trimmed = npc_name.trim();
        !trimmed.is_empty()
            && self.actors.iter().any(|actor| {
                actor.id.eq_ignore_ascii_case(trimmed)
                    || actor.display_name.eq_ignore_ascii_case(trimmed)
            })
    }

    pub(crate) fn wake_elapsed_sec(&self) -> Option<f32> {
        self.wake_elapsed_sec
    }

    /// Returns the current cooked 2-act opening cinematic phase on Chapter 1 Windshear Waste
    /// ([`OpeningCinematicPhase::Complete`] outside fresh Chapter 1 start).
    pub fn opening_phase(&self) -> OpeningCinematicPhase {
        self.opening_phase
    }

    /// Enables or disables live VM-native Kismet authority (`Phase 4A`; **UNVERIFIED**).
    /// When `true`, redundant hardcoded stand-in opening dialogs, opening fade-from-white timers,
    /// and stand-in `StoryKismetRunner` stepping are suppressed in favor of live cooked Kismet.
    pub fn set_kismet_live_authority(&mut self, active: bool) {
        self.kismet_live_authority = active;
        if active
            && (self.mode != MapMode::Chapter1Glacial
                || !matches!(self.opening_phase, OpeningCinematicPhase::Act1SnowWake { .. })
                || self.was_live_kismet_vo_fired(VO_EP1_INTRO_DIG)
                || self.emitted_one_shot_vo_events.contains(VO_EP1_INTRO_DIG))
        {
            self.deferred_intro_dig_pending = false;
            self.opening_intro_dig_grace_sec = self.opening_intro_dig_grace_sec.max(0.5);
        }
    }

    /// Returns `true` when live VM-native Kismet owns opening dialogs and camera fades (`Phase 4A`).
    pub fn kismet_live_authority(&self) -> bool {
        self.kismet_live_authority
    }

    pub fn take_suppressed_opening_vo_count(&mut self) -> u64 {
        std::mem::take(&mut self.suppressed_opening_vo_count)
    }

    /// Registers an explicit Wwise `short_id <-> event_name` alias so live Kismet ShortId events
    /// and fallback event-name cues correlate cleanly in [`Self::was_live_kismet_vo_fired`] and
    /// [`Self::is_vo_already_fired`].
    pub fn register_vo_short_id_mapping(&mut self, short_id: u32, event_name: &str) {
        let key = event_name.trim().to_ascii_lowercase();
        if !key.is_empty() {
            self.vo_short_id_to_event.insert(short_id, key.clone());
            self.vo_event_to_short_id.insert(key, short_id);
        }
    }

    pub(super) fn canonical_vo_short_ids_for_name(&self, normalized_name: &str) -> [Option<u32>; 3] {
        let mapped = self.vo_event_to_short_id.get(normalized_name).copied();
        let full_hash = Some(ow_assets::wwise::fnv1_32(normalized_name));
        let stripped_hash = normalized_name
            .strip_prefix("ak_")
            .map(ow_assets::wwise::fnv1_32);
        [mapped, full_hash, stripped_hash]
    }

    pub(super) fn resolve_event_name_for_short_id(&self, short_id: u32) -> Option<String> {
        if let Some(mapped) = self.vo_short_id_to_event.get(&short_id) {
            return Some(mapped.clone());
        }
        const KNOWN_VO: &[&str] = &[
            VO_EP1_INTRO_DIG,
            VO_EP1_INTRO_ALIVE,
            VO_EP1_INTRO_ECHO,
            VO_EP1_ECHO_HANDOVER,
            VO_EP1_FOLLOW_GO,
            VO_EP1_ANGEL_ECHO,
            VO_EP1_IGLOO_CABINET,
            VO_EP1_POWER_SWITCH,
            VO_EP1_KNUCKLE_DRAGGER,
            VO_EP1_EYE_RECOVERED,
            VO_EP1_EYE_RETURNED,
            VO_EP1_BARGE_APPROACH,
            VO_EP1_BARGE_LOCKED,
            VO_EP1_BARGE_HACKING,
            VO_EP1_BARGE_ANGEL_HELP,
            VO_EP1_BARGE_GRANTED,
            VO_EP1_BARGE_OPENED,
            VO_EP1_YOU_MADE_IT,
            VO_EP1_ADDED_SECURITY,
            VO_EP1_EYE_RIP_ECHO,
            VO_EP1_EYE_RIP_BLIND,
            VO_EP2_LIARS_BERG_ARRIVAL,
            VO_EP3_ARRIVAL_SCOOTER,
            VO_SANCTUARY_FIRST_ARRIVAL,
        ];
        for &ev in KNOWN_VO
            .iter()
            .chain(constants::CHAPTER2_COOKED_VO_EVENTS.iter())
            .chain(constants::CHAPTER3_COOKED_VO_EVENTS.iter())
            .chain(constants::SANCTUARY_COOKED_VO_EVENTS.iter())
        {
            let lower = ev.to_ascii_lowercase();
            let stripped = lower.strip_prefix("ak_").unwrap_or(&lower);
            if ow_assets::wwise::fnv1_32(&lower) == short_id
                || ow_assets::wwise::fnv1_32(stripped) == short_id
            {
                return Some(lower);
            }
        }
        None
    }

    /// Records that live VM Kismet fired a dialog event identified by optional Wwise `short_id`
    /// and/or `event_name` (bidirectional per-event opening VO deduplication). Correlates ShortId
    /// and event name in both directions; returns `false` if EITHER was already triggered by
    /// fallback or live Kismet so no line ever double-plays.
    pub fn mark_live_kismet_vo_pair(
        &mut self,
        short_id: Option<u32>,
        event_name: Option<&str>,
    ) -> bool {
        let norm_name = event_name
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        if let (Some(sid), Some(name)) = (short_id, &norm_name) {
            self.register_vo_short_id_mapping(sid, name);
        }
        let resolved_name = norm_name
            .or_else(|| short_id.and_then(|sid| self.resolve_event_name_for_short_id(sid)));
        if short_id.is_none() && resolved_name.is_none() {
            return true;
        }
        let already_fired = resolved_name
            .as_deref()
            .is_some_and(|n| self.is_vo_already_fired(n))
            || short_id.is_some_and(|sid| self.is_vo_already_fired(&format!("id:{sid}")));
        if let Some(sid) = short_id {
            self.live_kismet_fired_vo_events.insert(format!("id:{sid}"));
        }
        if let Some(ref name) = resolved_name {
            for sid in self.canonical_vo_short_ids_for_name(name).into_iter().flatten() {
                self.live_kismet_fired_vo_events.insert(format!("id:{sid}"));
            }
            self.live_kismet_fired_vo_events.insert(name.clone());
            if name.eq_ignore_ascii_case(VO_EP1_INTRO_DIG) {
                self.deferred_intro_dig_pending = false;
                self.opening_intro_dig_grace_sec = self.opening_intro_dig_grace_sec.max(0.5);
            }
        }
        !already_fired
    }

    /// Records that live VM Kismet fired `event_id_or_name` (bidirectional per-event opening VO
    /// deduplication). Accepts either an event name or `"id:<short_id>"`. Returns `false` if
    /// fallback or live Kismet already triggered that exact event.
    pub fn mark_live_kismet_vo_fired(&mut self, event_id_or_name: &str) -> bool {
        let trimmed = event_id_or_name.trim();
        if let Some(raw_id) = trimmed
            .strip_prefix("id:")
            .or_else(|| trimmed.strip_prefix("ID:"))
            && let Ok(sid) = raw_id.parse::<u32>()
        {
            return self.mark_live_kismet_vo_pair(Some(sid), None);
        }
        self.mark_live_kismet_vo_pair(None, Some(trimmed))
    }

    /// Records that live VM Kismet fired a Wwise short-ID dialog event, correlating it with any
    /// mapped or canonical opening VO event name.
    pub fn mark_live_kismet_vo_short_id_fired(&mut self, short_id: u32) -> bool {
        self.mark_live_kismet_vo_pair(Some(short_id), None)
    }

    /// Returns `true` if live VM Kismet has specifically fired `event_id_or_name` (checking
    /// correlated ShortId <-> event-name aliases in both directions).
    pub fn was_live_kismet_vo_fired(&self, event_id_or_name: &str) -> bool {
        let key = event_id_or_name.trim().to_ascii_lowercase();
        if key.is_empty() {
            return false;
        }
        if self.live_kismet_fired_vo_events.contains(&key) {
            return true;
        }
        if let Some(raw_id) = key.strip_prefix("id:")
            && let Ok(sid) = raw_id.parse::<u32>()
        {
            return self
                .resolve_event_name_for_short_id(sid)
                .is_some_and(|n| self.live_kismet_fired_vo_events.contains(&n));
        }
        self.canonical_vo_short_ids_for_name(&key)
            .into_iter()
            .flatten()
            .any(|sid| self.live_kismet_fired_vo_events.contains(&format!("id:{sid}")))
    }

    /// Returns `true` if EITHER live VM Kismet OR fallback has already triggered `event_id_or_name`
    /// (checking correlated ShortId <-> event-name aliases in both directions).
    pub fn is_vo_already_fired(&self, event_id_or_name: &str) -> bool {
        let key = event_id_or_name.trim().to_ascii_lowercase();
        if key.is_empty() {
            return false;
        }
        if self.was_live_kismet_vo_fired(&key) {
            return true;
        }
        let key_stripped = key.strip_prefix("ak_").unwrap_or(&key);
        if self.emitted_one_shot_vo_events.iter().any(|ev| {
            ev.eq_ignore_ascii_case(&key)
                || ev
                    .strip_prefix("Ak_")
                    .or_else(|| ev.strip_prefix("ak_"))
                    .unwrap_or(ev)
                    .eq_ignore_ascii_case(key_stripped)
        }) {
            return true;
        }
        if let Some(raw_id) = key.strip_prefix("id:")
            && let Ok(sid) = raw_id.parse::<u32>()
        {
            if let Some(name) = self.resolve_event_name_for_short_id(sid) {
                return self
                    .emitted_one_shot_vo_events
                    .iter()
                    .any(|ev| ev.eq_ignore_ascii_case(&name));
            }
            return self.emitted_one_shot_vo_events.iter().any(|ev| {
                let lower = ev.to_ascii_lowercase();
                self.canonical_vo_short_ids_for_name(&lower)
                    .into_iter()
                    .flatten()
                    .any(|s| s == sid)
            });
        }
        false
    }

    /// Returns `true` when `CookedEyeRipMatinee`'s `InterpTrackAkEvent` is the sole audio authority
    /// for the active Eye-Rip cutscene (callers must skip synthetic `eye_rip_audio_stage` SFX).
    pub fn has_cooked_eye_rip_audio_authority(&self) -> bool {
        self.eye_rip_cutscene
            .is_some_and(|cs| cs.cooked_audio_authority)
    }

    /// Returns `true` once `InterpData_11`'s `HideRotatingFan` event has fired.
    pub fn is_rotating_fan_hidden(&self) -> bool {
        self.rotating_fan_hidden
            || self.eye_rip_cutscene.is_some_and(|cs| cs.hide_rotating_fan)
    }

    /// Returns `true` while `FX_EyeSparks` is active on Claptrap's damaged eye socket (`ToggleEyeOff`+).
    pub fn is_claptrap_eye_sparks_active(&self) -> bool {
        self.claptrap_blinded
            || self.eye_rip_cutscene.is_some_and(|cs| cs.eye_sparks_active)
    }

    /// Returns the active Eye-Rip `InterpTrackColorScale` RGB multiplier, if present.
    pub fn active_eye_rip_color_scale(&self) -> Option<[f32; 3]> {
        self.eye_rip_cutscene.and_then(|cs| cs.color_scale)
    }

    /// Returns `(pitch_deg, roll_deg)` for `actor_id` when driven by an active Eye-Rip Matinee track.
    pub fn actor_pitch_roll_deg(&self, actor_id: &str) -> (f32, f32) {
        let Some(cs) = self.eye_rip_cutscene else {
            return (0.0, 0.0);
        };
        if actor_id == "claptrap" && !cs.live_claptrap_handed_off {
            (cs.claptrap_pitch_deg, cs.claptrap_roll_deg)
        } else if actor_id == "eye_rip_knuckle_dragger_prop" {
            (cs.bullymong_pitch_deg, cs.bullymong_roll_deg)
        } else {
            (0.0, 0.0)
        }
    }

    /// Returns `true` while Claptrap's Front Door ID-scan laser beam (`InterpData_2`, `0..3.51 s`)
    /// is actively firing (Claptrap continues holding at the doorway through `6.75 s` to finish
    /// `VO_EP1_ADDED_SECURITY` before rolling inside; **UNVERIFIED**).
    pub fn is_front_door_id_scan_active(&self) -> bool {
        self.front_door_anim_elapsed_sec
            .is_some_and(|t| t < FRONT_DOOR_SCAN_DURATION_SEC)
    }

    /// Returns `0.0..=1.0` progress of Claptrap's Front Door ID-scan sequence when active.
    pub fn front_door_id_scan_progress(&self) -> Option<f32> {
        self.front_door_anim_elapsed_sec
            .filter(|&t| t < FRONT_DOOR_SCAN_DURATION_SEC)
            .map(|t| (t / FRONT_DOOR_SCAN_DURATION_SEC).clamp(0.0, 1.0))
    }

    /// Returns `true` while Claptrap is holding at Claptrap's Place Front Door (covering both the
    /// `3.51 s` scan beam and the `VO_EP1_ADDED_SECURITY` hold through `6.75 s`; **UNVERIFIED**).
    pub fn is_front_door_hold_active(&self) -> bool {
        self.front_door_anim_elapsed_sec.is_some()
    }

    /// Recommended upward floor-probe distance (uu) for Claptrap's ground snapper: `32 uu` indoors
    /// (near Front Door, Shelter Stage, or courtyard doors) so he never snaps onto doorway lintels,
    /// and `64 uu` outdoors across Windshear snow slopes (**UNVERIFIED**).
    pub fn recommended_claptrap_floor_probe_up_uu(&self) -> f64 {
        let indoors = self.mode == MapMode::Chapter1Glacial
            && (matches!(
                self.glacial_escort_stage,
                GlacialEscortStage::FrontDoor
                    | GlacialEscortStage::ShelterStage
                    | GlacialEscortStage::Completed
            ) || matches!(
                self.blind_exit_stage,
                BlindExitStage::ToDoggyDoor
                    | BlindExitStage::WaitingDoggyDoorOpen
                    | BlindExitStage::ToCourtyardGate
                    | BlindExitStage::WaitingCourtyardGateOpen
                    | BlindExitStage::ToBackExit
                    | BlindExitStage::WaitingBackExitOpen
            ));
        if indoors {
            CLAPTRAP_INDOOR_FLOOR_PROBE_UP_UU
        } else {
            CLAPTRAP_OUTDOOR_FLOOR_PROBE_UP_UU
        }
    }

    /// Returns the raw cooked 5.0 s fade-from-white overlay alpha (`1.0 -> 0.0` over `0..5.0 s` of
    /// [`OpeningCinematicPhase::Act1SnowWake`], independent of `kismet_live_authority`), used both
    /// to seed late-attaching `GameplayWorld` white fades and as fallback whenever live Kismet has
    /// not yet published a `live_kismet_camera_fade` (**UNVERIFIED**).
    pub fn opening_white_fade_alpha_raw(&self) -> f32 {
        match self.opening_phase {
            OpeningCinematicPhase::Act1SnowWake { elapsed_sec } if elapsed_sec.is_finite() => {
                (1.0 - elapsed_sec.max(0.0) / OPENING_ACT1_FADE_DURATION_SEC).clamp(0.0, 1.0)
            }
            _ => 0.0,
        }
    }

    /// Returns the cooked 5.0 s fade-from-white overlay alpha (`1.0 -> 0.0` over `0..5.0 s` of
    /// [`OpeningCinematicPhase::Act1SnowWake`], matching `SeqAct_CameraFade_2.FadeTime = 5.0 s`,
    /// `0.0` thereafter or whenever live VM Kismet owns the camera fade; **UNVERIFIED**).
    pub fn fade_from_white_alpha(&self) -> f32 {
        if self.kismet_live_authority {
            return 0.0;
        }
        self.opening_white_fade_alpha_raw()
    }

    /// Returns `true` on `Glacial_P` once the opening animation clock has reached or passed the
    /// cooked shovel-planting handoff (`OPENING_ACT1_SHOVEL_DETACH_SEC = 22.75 s`), including
    /// `Act2WelcomeEcho` and `Complete` (**UNVERIFIED** live clock lockstep).
    pub fn has_passed_glacial_shovel_detach(&self) -> bool {
        self.mode == MapMode::Chapter1Glacial
            && match self.opening_phase {
                OpeningCinematicPhase::Act1SnowWake { elapsed_sec } => {
                    elapsed_sec.is_finite() && elapsed_sec >= OPENING_ACT1_SHOVEL_DETACH_SEC
                }
                OpeningCinematicPhase::Act2WelcomeEcho { .. }
                | OpeningCinematicPhase::Complete => true,
            }
    }

    /// Returns `true` on `Glacial_P` once `Act1SnowWake` has progressed past `0.5 s` (or entered
    /// `Act2WelcomeEcho` / `Complete`), meaning an async `ow-world-bringup` attach arrived too
    /// late to drive Act 1 intro dialogs in lockstep (`UNVERIFIED`).
    pub fn has_passed_opening_late_attach_grace(&self) -> bool {
        self.mode == MapMode::Chapter1Glacial
            && match self.opening_phase {
                OpeningCinematicPhase::Act1SnowWake { elapsed_sec } => {
                    elapsed_sec.is_finite() && elapsed_sec > 0.5
                }
                OpeningCinematicPhase::Act2WelcomeEcho { .. }
                | OpeningCinematicPhase::Complete => true,
            }
    }

    /// Records a checkpoint or Fast Travel station identifier as `campaign.last_spawn_tag`
    /// (`UNVERIFIED` live checkpoint tracking).
    pub fn set_last_spawn_tag(&mut self, tag: &str) {
        let trimmed = tag.trim();
        if !trimmed.is_empty() {
            self.save.last_spawn_tag = Some(trimmed.to_string());
        }
    }

    /// Marks a Fast Travel station identifier as unlocked in `campaign.unlocked_fast_travel`.
    pub fn unlock_fast_travel_station(&mut self, station_id: &str) {
        let trimmed = station_id.trim();
        if !trimmed.is_empty() {
            self.save.unlock_fast_travel(trimmed);
        }
    }

    /// Returns `true` if `speaker` names a physical world NPC (as opposed to an ECHO-only / PA
    /// narrator like Angel or Jack) whose in-person (`!is_echo`) speech must be gated on actor
    /// presence and 3D audible range (`UNVERIFIED` host spatial VO guard).
    pub fn is_known_physical_npc_speaker(speaker: &str) -> bool {
        let norm = normalize_speaker_key(speaker);
        matches!(
            norm.as_str(),
            "claptrap"
                | "hammerlock"
                | "roland"
                | "lilith"
                | "scooter"
                | "marcus"
                | "moxxi"
                | "zed"
                | "tannis"
                | "earl"
                | "reiss"
                | "boom"
                | "bewm"
                | "boomboom"
                | "flynt"
                | "knuckledragger"
        )
    }

    /// Resolves `(actor_id, world_pos_uu)` for a visible world speaker in the active map
    /// (mapping `"Claptrap"`, `"Sir Hammerlock"`, `"Roland"`, `"Lilith"`, `"Scooter"`, `"Marcus"`,
    /// `"Moxxi"`, `"Zed"`, `"Tannis"`, `"Earl"`, `"Reiss"`, etc. to their live actor position).
    /// Returns `None` when the speaker is not present or not visible on this map (`UNVERIFIED`).
    pub fn resolve_speaker_actor_and_position(&self, speaker: &str) -> Option<(String, [f32; 3])> {
        let trimmed = speaker.trim();
        if trimmed.is_empty() {
            return None;
        }
        let norm = normalize_speaker_key(trimmed);
        let candidate_ids: &[&str] = match norm.as_str() {
            "claptrap" => &["claptrap", "claptrap_ep2", "claptrap_sanctuary"],
            "hammerlock" => &["hammerlock", "sir_hammerlock"],
            "roland" => &["roland"],
            "lilith" => &["lilith"],
            "scooter" => &["scooter"],
            "marcus" => &["marcus"],
            "moxxi" => &["moxxi", "mad_moxxi"],
            "zed" => &["zed", "dr_zed", "doctor_zed"],
            "tannis" => &["tannis", "patricia_tannis"],
            "earl" => &["crazy_earl", "earl"],
            "reiss" => &["reiss", "corporal_reiss"],
            "boom" | "boomboom" => &["boom", "boom_bewm", "bewm"],
            "bewm" => &["bewm", "boom", "boom_bewm"],
            "flynt" => &["captain_flynt", "flynt"],
            "knuckledragger" => &["knuckle_dragger"],
            _ => &[],
        };
        for &cid in candidate_ids {
            if let Some(actor) = self
                .actors
                .iter()
                .find(|a| a.visible && a.id.eq_ignore_ascii_case(cid) && is_finite_vec3(a.feet_pos_uu))
            {
                return Some((actor.id.clone(), actor.feet_pos_uu));
            }
        }
        self.actors
            .iter()
            .find(|a| {
                a.visible
                    && is_finite_vec3(a.feet_pos_uu)
                    && (a.display_name.eq_ignore_ascii_case(trimmed)
                        || a.id.eq_ignore_ascii_case(trimmed)
                        || normalize_speaker_key(&a.display_name) == norm)
            })
            .map(|a| (a.id.clone(), a.feet_pos_uu))
    }

    /// Resolves the live world-space position (Unreal Units) of `speaker` if present and visible
    /// in the active map (`UNVERIFIED` host spatial VO lookup).
    pub fn resolve_speaker_world_position(&self, speaker: &str) -> Option<[f32; 3]> {
        self.resolve_speaker_actor_and_position(speaker)
            .map(|(_, pos)| pos)
    }

    /// Returns `true` if a Kismet `TriggerDialog` or Matinee `InterpTrackAkEvent` VO cue belongs
    /// to an already-completed story beat or opening sequence on the current map and MUST be
    /// suppressed on `Continue` / reload across ALL 4 first-hour maps (`UNVERIFIED`).
    pub fn should_suppress_kismet_dialog_for_stage(
        &self,
        short_id: Option<u32>,
        event_name: Option<&str>,
    ) -> bool {
        let resolved_from_id = short_id.and_then(|sid| self.resolve_event_name_for_short_id(sid));
        let candidate_raw = event_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(resolved_from_id.as_deref());
        let Some(raw) = candidate_raw else {
            return false;
        };
        let lower = raw.to_ascii_lowercase();
        let stripped = lower.strip_prefix("ak_").unwrap_or(&lower);

        // 1. Direct match against any one-shot VO already emitted or monotonically seeded on reload.
        for &seen in &self.emitted_one_shot_vo_events {
            let seen_lower = seen.to_ascii_lowercase();
            let seen_stripped = seen_lower.strip_prefix("ak_").unwrap_or(&seen_lower);
            if stripped == seen_stripped || lower == seen_lower {
                return true;
            }
        }

        // 2. Stage-based beat-range suppression across all 4 First-Hour maps so alternate cooked
        //    takes from completed beats (or un-hydrated LevelStartup replays) never leak on reload.
        match self.mode {
            MapMode::Chapter1Glacial => {
                let hud_booted = self.save.has_story_flag(FLAG_HUD_BOOTED);
                let eye_rip_done = self.save.has_story_flag(FLAG_EYE_RIP_COMPLETED)
                    || self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
                let got_gun = self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
                let eye_returned = self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
                    || self.save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED)
                    || self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::Completed;
                let kd_defeated = eye_returned
                    || self.save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER)
                    || self.save.has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED)
                    || self.save.has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP);
                let gate_flipped = kd_defeated || self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);

                if (hud_booted || eye_rip_done || got_gun)
                    && (stripped.contains("vo_ep2_pt1_01")
                        || stripped.contains("vo_ep2_pt1_02")
                        || stripped.contains("vo_ep2_pt1_03")
                        || stripped.contains("vo_ep2_pt1_04")
                        || stripped.contains("vo_ep2_pt1_05")
                        || stripped.contains("vo_ep2_pt1_06")
                        || stripped.contains("vo_ep2_pt1_07a")
                        || stripped.contains("vo_ep2_pt1_07b"))
                {
                    return true;
                }
                if eye_rip_done
                    && (stripped.contains("vo_ep2_pt1_07c")
                        || stripped.contains("vo_ep2_pt1_08")
                        || stripped.contains("vo_ep2_pt1_09")
                        || stripped.contains("vo_ep2_pt1_10")
                        || stripped.contains("vo_ep2_pt1_11")
                        || stripped.contains("vo_ep2_pt1_12")
                        || stripped.contains("vo_ep2_pt1_13")
                        || stripped.contains("vo_ep2_pt1_14")
                        || stripped.contains("vo_ep2_pt1_15"))
                {
                    return true;
                }
                if got_gun
                    && (stripped.contains("vo_ep2_pt1_07d")
                        || stripped.contains("vo_ep2_pt1_16")
                        || stripped.contains("vo_ep2_pt1_17")
                        || stripped.contains("vo_ep2_pt1_18")
                        || stripped.contains("vo_ep2_pt1_19"))
                {
                    return true;
                }
                if gate_flipped && stripped.contains("vo_ep2_pt1_21") {
                    return true;
                }
                if kd_defeated
                    && (stripped.contains("vo_ep2_pt1_29") || stripped.contains("vo_ep2_pt1_38"))
                {
                    return true;
                }
                if eye_returned && stripped.contains("vo_ep2_pt1_39") {
                    return true;
                }
                if self.save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED)
                    && (stripped.contains("vo_ep2_pt1_40")
                        || stripped.contains("vo_ep2_pt1_41")
                        || stripped.contains("vo_ep2_pt1_42")
                        || stripped.contains("vo_ep2_pt1_45")
                        || stripped.contains("vo_ep2_pt1_46"))
                {
                    return true;
                }
            }
            MapMode::Chapter2SouthernShelf => {
                let flynt_done = self.save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT)
                    || self.save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED)
                    || self.save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS)
                    || self.save.has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED);
                let boom_done = flynt_done
                    || self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
                    || self.save.has_story_flag(FLAG_BOOM_BEWM_DEFEATED);
                let berg_done = boom_done
                    || self.save.has_story_flag(FLAG_HAMMERLOCK_MET)
                    || self.save.has_story_flag(FLAG_LIARS_BERG_CLEARED)
                    || self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON);

                if berg_done
                    && (stripped.contains("vo_ep2_pt1_48")
                        || stripped.contains("vo_ep2_pt1_49")
                        || stripped.contains("vo_ep2_pt1_50")
                        || stripped.contains("vo_ep2_pt1_51"))
                {
                    return true;
                }
                if boom_done
                    && (stripped.contains("vo_ep2_pt3_01")
                        || stripped.contains("vo_ep2_pt3_04")
                        || stripped.contains("vo_ep2_pt3_06"))
                {
                    return true;
                }
                if flynt_done
                    && (stripped.contains("vo_ep2_pt3_31")
                        || stripped.contains("vo_ep2_pt3_32")
                        || stripped.contains("vo_ep2_pt3_51"))
                {
                    return true;
                }
            }
            MapMode::Chapter3ThreeHornsDivide => {
                let gate_powered = self.save.has_story_flag(FLAG_SANCTUARY_GATE_POWERED)
                    || self.save.has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
                    || self.save.has_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED);
                let core_done = gate_powered
                    || self.save.has_story_flag(FLAG_POWER_CORE_COLLECTED)
                    || self.save.has_story_flag(FLAG_POWER_CORE_RECOVERED);
                let bandits_done = core_done || self.save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED);

                if (self.save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED) || bandits_done)
                    && (stripped.contains("vo_ep3_pt1_07")
                        || stripped.contains("vo_ep3_pt1_08")
                        || stripped.contains("vo_ep3_pt1_14"))
                {
                    return true;
                }
                if bandits_done
                    && (stripped.contains("vo_ep3_pt1_10")
                        || stripped.contains("vo_ep3_pt1_12")
                        || stripped.contains("vo_ep3_pt1_16"))
                {
                    return true;
                }
                if core_done && stripped.contains("vo_ep3_pt2_02") {
                    return true;
                }
                if gate_powered
                    && (stripped.contains("vo_ep3_pt4_06") || stripped.contains("vo_ep3_pt4_12"))
                {
                    return true;
                }
            }
            MapMode::SanctuaryHub => {
                if (self.save.has_story_flag(FLAG_SANCTUARY_ARRIVAL_VO_PLAYED)
                    || self.save.has_story_flag("sanctuary_arrival_free_roam_ready"))
                    && (stripped.contains("vo_ep4_pt1_01")
                        || stripped.contains("vo_ep4_pt1_02")
                        || stripped.contains("vo_ep4_pt4_03")
                        || stripped.contains("vo_ep4_pt4_08"))
                {
                    return true;
                }
            }
            MapMode::Unknown => {}
        }
        false
    }

    /// Returns `true` when `door_tag` is already permanently unlocked by saved story progress so
    /// un-hydrated Kismet cannot re-lock or re-close it on mid-chapter `Continue` (`UNVERIFIED`).
    pub fn is_story_door_permanently_unlocked(&self, door_tag: &str) -> bool {
        let tag = door_tag.trim();
        if tag.is_empty() {
            return false;
        }
        match self.mode {
            MapMode::Chapter1Glacial => {
                let eye_rip_or_past = self.save.has_story_flag(FLAG_EYE_RIP_COMPLETED)
                    || self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED)
                    || self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
                let gate_unlocked = self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED)
                    || self.save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER)
                    || self.save.has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED)
                    || self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
                    || self.save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED);
                let exit_unlocked = self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
                    || self.save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED);
                if eye_rip_or_past
                    && (tag.eq_ignore_ascii_case(DOOR_TAG_GLACIAL_FRONT_DOOR)
                        || tag.eq_ignore_ascii_case(DOOR_TAG_GLACIAL_SIDE_DOOR))
                {
                    return true;
                }
                if gate_unlocked
                    && (tag.eq_ignore_ascii_case(DOOR_TAG_GLACIAL_GATE)
                        || tag.eq_ignore_ascii_case(DOOR_TAG_GLACIAL_DOGGY_DOOR)
                        || tag.eq_ignore_ascii_case(DOOR_TAG_GLACIAL_COURTYARD_GATE)
                        || tag.eq_ignore_ascii_case(DOOR_TAG_GLACIAL_BACK_EXIT)
                        || tag.eq_ignore_ascii_case(DOOR_TAG_GLACIAL_CREVASSE_BOULDER)
                        || tag.eq_ignore_ascii_case(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER))
                {
                    return true;
                }
                exit_unlocked && tag.eq_ignore_ascii_case("windshear_exit_gate")
            }
            MapMode::Chapter2SouthernShelf => {
                let flynt_done = self.save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT)
                    || self.save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED)
                    || self.save.has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED);
                let boom_done = flynt_done
                    || self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
                    || self.save.has_story_flag(FLAG_BOOM_BEWM_DEFEATED);
                let power_on = boom_done || self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON);
                (power_on && tag.eq_ignore_ascii_case(DOOR_TAG_LIARS_BERG_BARRIER))
                    || (boom_done && tag.eq_ignore_ascii_case(DOOR_TAG_BOOM_BEWM_GATE))
                    || ((flynt_done || self.save.has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED))
                        && tag.eq_ignore_ascii_case(DOOR_TAG_FLYNT_ELEVATOR))
            }
            MapMode::Chapter3ThreeHornsDivide => {
                let gate_powered = self.save.has_story_flag(FLAG_SANCTUARY_GATE_POWERED)
                    || self.save.has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
                    || self.save.has_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED);
                gate_powered && tag.eq_ignore_ascii_case(DOOR_TAG_SANCTUARY_OUTER_GATE)
            }
            MapMode::SanctuaryHub => {
                let open_gate = self.save.has_story_flag("sanctuary_arrival_open_gate")
                    || self.save.has_story_flag("sanctuary_arrival_free_roam_ready");
                let scooter_open = self.save.has_story_flag("sanctuary_arrival_scooter_doors_open")
                    || self.save.has_story_flag("sanctuary_arrival_free_roam_ready");
                (open_gate
                    && (tag.eq_ignore_ascii_case("sanctuary_main_gate")
                        || tag.eq_ignore_ascii_case("sanctuary_main_gate_io")))
                    || (scooter_open && tag.to_ascii_lowercase().contains("scooter_garage"))
            }
            MapMode::Unknown => false,
        }
    }

    /// Returns `true` if a Kismet population command targets a boss already recorded in
    /// `campaign.defeated_bosses` so un-hydrated Kismet cannot respawn defeated bosses (`UNVERIFIED`).
    pub fn is_boss_defeated_for_kismet_population(
        &self,
        op_name: &str,
        population_def: Option<&str>,
        targets: &[String],
    ) -> bool {
        let matches_any = |needles: &[&str]| -> bool {
            let op_l = op_name.to_ascii_lowercase();
            let pop_l = population_def.unwrap_or("").to_ascii_lowercase();
            needles.iter().any(|n| {
                op_l.contains(n)
                    || pop_l.contains(n)
                    || targets.iter().any(|t| t.to_ascii_lowercase().contains(n))
            })
        };
        if (self.save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER)
            || self.save.has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED))
            && matches_any(&["knuckledragger", "knuckle_dragger", "primalbeast_knuckle"])
        {
            return true;
        }
        if (self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
            || self.save.has_story_flag(FLAG_BOOM_BEWM_DEFEATED))
            && matches_any(&["boomboom", "boom_bewm", "boom_and_bewm", "bigbertha"])
        {
            return true;
        }
        if (self.save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT)
            || self.save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED))
            && matches_any(&["flynt", "captainflynt", "captain_flynt"])
        {
            return true;
        }
        false
    }

    /// Returns `true` if `(short_id, event_name)` identifies one of the Act 1 / early-opening
    /// Claptrap intro dialogs (`01a` / `02` / `04`) that must not replay shifted-late when async
    /// `ow-world-bringup` attaches after `t = 0.5 s` (`UNVERIFIED`).
    pub fn is_act1_intro_dialog_event(
        &self,
        short_id: Option<u32>,
        event_name: Option<&str>,
    ) -> bool {
        const ACT1_INTRO_EVENTS: [&str; 3] = [
            VO_EP1_INTRO_DIG,
            VO_EP1_INTRO_ALIVE,
            VO_EP1_INTRO_ECHO,
        ];
        let matches_name = |name: &str| {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return false;
            }
            let stripped = trimmed
                .strip_prefix("Ak_")
                .or_else(|| trimmed.strip_prefix("ak_"))
                .or_else(|| trimmed.strip_prefix("AK_"))
                .unwrap_or(trimmed);
            ACT1_INTRO_EVENTS.iter().any(|ev| {
                ev.eq_ignore_ascii_case(trimmed)
                    || ev
                        .strip_prefix("Ak_")
                        .unwrap_or(ev)
                        .eq_ignore_ascii_case(stripped)
            })
        };
        if event_name.is_some_and(matches_name) {
            return true;
        }
        if let Some(sid) = short_id {
            if self
                .resolve_event_name_for_short_id(sid)
                .as_deref()
                .is_some_and(matches_name)
            {
                return true;
            }
        }
        false
    }

    /// Returns `true` while player movement (WASD) should stay locked during the opening cinematic
    /// (`Act1SnowWake` + `Act2WelcomeEcho`, or active `EyeRipAmbush` cutscene; **UNVERIFIED**).
    pub fn is_opening_movement_locked(&self) -> bool {
        !matches!(self.opening_phase, OpeningCinematicPhase::Complete)
            || self.eye_rip_cutscene.is_some()
    }

    /// Returns `true` while player camera turning should stay locked (`Act1SnowWake` with
    /// `elapsed_sec < 27.40 s`, matching `SeqAct_Delay_0`, or active `EyeRipAmbush`; **UNVERIFIED**).
    pub fn is_opening_look_locked(&self) -> bool {
        matches!(
            self.opening_phase,
            OpeningCinematicPhase::Act1SnowWake { elapsed_sec }
                if elapsed_sec < OPENING_ACT1_LOOK_UNLOCK_SEC
        ) || self.eye_rip_cutscene.is_some()
    }

    /// Host convenience (`UNVERIFIED`, e.g. `[Space]`/`[Esc]` skip or test helpers): cleanly skips
    /// the remaining opening cinematic, boots the ECHO HUD, unlocks movement/look, and starts
    /// Claptrap on the first active escort rendezvous leg (never setting
    /// `claptrap_shelter_route_started = true` or bypassing the locked Front Door).
    pub fn skip_opening_cinematic(&mut self) {
        if self.mode != MapMode::Chapter1Glacial
            || matches!(self.opening_phase, OpeningCinematicPhase::Complete)
        {
            return;
        }
        self.opening_phase = OpeningCinematicPhase::Complete;
        self.wake_elapsed_sec = None;
        self.deferred_intro_dig_pending = false;
        self.opening_intro_dig_grace_sec = 0.5;
        self.claptrap_greeted_player = true;
        if let Some(ct_pos) = self.actor_position("claptrap") {
            self.trigger_glacial_echo_handover(ct_pos, false);
        }
        self.begin_glacial_escort(None, false);
    }

    /// Feeds a terrain-snapped Z coordinate from `PlayWorld` back into a live story actor's
    /// `feet_pos_uu[2]` so walking NPCs (notably Claptrap crossing snow slopes and the frozen pond)
    /// stay grounded rather than drifting onto mid-air waypoint chords (`UNVERIFIED` host sync).
    pub fn sync_actor_grounded_z(&mut self, actor_id: &str, grounded_z: f32) -> bool {
        if !grounded_z.is_finite() {
            return false;
        }
        if let Some(actor) = self.actors.iter_mut().find(|a| a.id == actor_id) {
            actor.feet_pos_uu[2] = grounded_z;
            return true;
        }
        false
    }

    /// Returns `true` after Knuckle Dragger rips out Claptrap's eye (`ToggleEyeOff` at `8.20 s` in
    /// `EyeRipAmbush`) until the player recovers and returns his eye (`UNVERIFIED` host visual/anim hook).
    /// True once Step 1 (`[E] Open`) swung `Ep1_WeaponLocker` doors open (before Step 2 pickup).
    pub fn is_pistol_cabinet_doors_opened(&self) -> bool {
        self.pistol_cabinet_doors_opened
    }

    /// World-space `(pos_uu, yaw_rad)` of dropped 3D `ClaptrapEye` pickup while waiting to be collected.
    pub fn active_claptrap_eye_pickup_pose(&self) -> Option<([f32; 3], f32)> {
        let it = self.interactables.get_by_id(INTERACTABLE_CLAPTRAP_EYE)?;
        (it.state == StoryInteractableState::Ready && is_finite_vec3(it.position_uu))
            .then_some((it.position_uu, 0.0))
    }

    /// Completes Step 2 of `Ep1_WeaponLocker` when the player picks up the perched 3D Basic Repeater.
    pub fn complete_pistol_cabinet_pickup(
        &mut self,
        doors: &mut DoorsState,
    ) -> Option<EarlyCampaignInteractOutcome> {
        if self.save.has_story_flag(FLAG_GOT_FIRST_GUN) {
            return None;
        }
        self.pistol_cabinet_doors_opened = true;
        let event = self.interactables.interact_by_id(INTERACTABLE_PISTOL_CABINET)?;
        Some(self.handle_story_interact_event(event, doors))
    }

    /// Dispatches a live VM `KismetMissionCommand` (`Ep1_Clap_KillYou`, mission start/objective/complete).
    pub fn apply_kismet_mission_command(
        &mut self,
        action: &str,
        mission_path: Option<&str>,
        objective_name: Option<&str>,
        event_name: Option<&str>,
        doors: &mut DoorsState,
    ) -> bool {
        // UNVERIFIED host guard: read-only Kismet mission condition checks (`SeqCond_Mission*`,
        // `MissionCondition`, `*Status*`) must never mutate campaign mission or cutscene state.
        let action_lower = action.trim().to_ascii_lowercase();
        if action_lower.contains("cond")
            || action_lower.contains("condition")
            || action_lower.contains("status")
        {
            return false;
        }
        let joined = format!(
            "{} {} {} {}",
            action,
            mission_path.unwrap_or(""),
            objective_name.unwrap_or(""),
            event_name.unwrap_or("")
        )
        .to_ascii_lowercase();
        if joined.contains("ep1_clap_killyou") || joined.contains("clap_killyou") {
            if self.mode == MapMode::Chapter1Glacial {
                // UNVERIFIED host story-state guard: never allow premature `Ep1_Clap_KillYou`
                // while the Chapter 1 opening cinematic (`Act1SnowWake` / `Act2WelcomeEcho`) is
                // still active or before reaching Claptrap's Place (`ShelterStage`) when cooked
                // rendezvous gates are present.
                if !matches!(self.opening_phase, OpeningCinematicPhase::Complete)
                    || (self.cooked_ch1_anchors.has_rendezvous_gates()
                        && self.glacial_escort_stage < GlacialEscortStage::ShelterStage)
                {
                    return false;
                }
                self.save.mark_story_flag(FLAG_HUD_BOOTED);
                if self.save.mission_status(MISSION_MY_FIRST_GUN) == MissionSaveStatus::NotStarted {
                    self.save.start_mission(MISSION_MY_FIRST_GUN, true);
                }
                self.pistol_cabinet_unlocked = true;
                self.save
                    .advance_mission_objective(MISSION_MY_FIRST_GUN, "follow_claptrap", 1, 1);
                if !self.save.has_story_flag(FLAG_EYE_RIP_COMPLETED) && self.eye_rip_cutscene.is_none() {
                    self.save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
                    self.claptrap_blinded = true;
                }
                return true;
            }
            return false;
        }
        if joined.contains("m_ep1_champion") || joined.contains("my_first_gun") {
            if joined.contains("complete") {
                // UNVERIFIED host story-state guard: do not let a spurious opening-act Kismet
                // command complete `MY FIRST GUN` during `Act1SnowWake` / `Act2WelcomeEcho`.
                if self.mode == MapMode::Chapter1Glacial
                    && !matches!(self.opening_phase, OpeningCinematicPhase::Complete)
                {
                    return false;
                }
                self.save.complete_mission(MISSION_MY_FIRST_GUN);
                if self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::NotStarted {
                    self.save.start_mission(MISSION_BLINDSIDED, true);
                }
            } else if self.save.mission_status(MISSION_MY_FIRST_GUN) == MissionSaveStatus::NotStarted {
                self.save.start_mission(MISSION_MY_FIRST_GUN, true);
            }
            return true;
        }
        if joined.contains("m_ep2_henchman") || joined.contains("blindsided") {
            if joined.contains("complete") {
                // UNVERIFIED host story-state guard: do not let a spurious opening-act Kismet
                // command complete `BLINDSIDED` or unlock `windshear_exit_gate` during
                // `Act1SnowWake` / `Act2WelcomeEcho`.
                if self.mode == MapMode::Chapter1Glacial
                    && !matches!(self.opening_phase, OpeningCinematicPhase::Complete)
                {
                    return false;
                }
                self.save.complete_mission(MISSION_BLINDSIDED);
                self.save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
                self.save.mark_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP);
                self.save.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
                self.save.mark_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED);
                self.claptrap_blinded = false;
                if self.mode == MapMode::Chapter1Glacial {
                    self.eye_rip_cutscene = None;
                    self.opening_phase = OpeningCinematicPhase::Complete;
                    self.wake_elapsed_sec = None;
                    self.pistol_cabinet_unlocked = true;
                    self.glacial_escort_stage = GlacialEscortStage::Completed;
                    self.glacial_waiting_at_rendezvous = false;
                    self.barge_gate_hack_state = BargeGateHackState::Opened;
                    doors.unlock_by_tag("windshear_exit_gate");
                    let _ = doors.set_open_by_tag("windshear_exit_gate", true);
                    doors.unlock_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER);
                    let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER, true);
                }
            } else if self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::NotStarted {
                self.save.start_mission(MISSION_BLINDSIDED, true);
            }
            return true;
        }
        false
    }

    pub fn is_claptrap_blinded(&self) -> bool {
        self.claptrap_blinded
    }

    /// Returns the active [`EyeRipCutsceneState`] while Knuckle Dragger's shelter ambush
    /// (`InterpData_11`, `12.0 s`) is playing, or `None` otherwise.
    pub fn active_eye_rip_cutscene(&self) -> Option<EyeRipCutsceneState> {
        self.eye_rip_cutscene
    }

    /// Returns `true` once `Ep1_WeaponLocker` (`INTERACTABLE_PISTOL_CABINET`) is enabled for `[E]`
    /// interaction (starts `false` on fresh Chapter 1 start and unlocks when `EyeRipAmbush` completes).
    pub fn is_pistol_cabinet_unlocked(&self) -> bool {
        self.pistol_cabinet_unlocked
    }

    pub fn is_ready_to_return_claptrap_eye(&self) -> bool {
        self.mode == MapMode::Chapter1Glacial
            && self.save.has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP)
            && !self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
    }

    /// Enables or disables unified `WorldEncounterDirector` hostile delegation. When `true`
    /// (always set by `PlayWorld`), hostile story enemies and bosses live exclusively inside
    /// `WorldEncounterDirector` with full `CollisionWorld` grounding and `EarlyCampaignController`
    /// acts strictly as the story/mission/cutscene/door/NPC controller.
    pub fn set_hostiles_delegated_to_world_director(&mut self, delegated: bool) {
        self.hostiles_delegated_to_world_director = delegated;
    }

    pub fn hostiles_delegated_to_world_director(&self) -> bool {
        self.hostiles_delegated_to_world_director
    }

    /// Returns `true` when the named story boss (`"knuckle_dragger"`, `"boom_bewm"`,
    /// `"captain_flynt"`) must currently remain disabled/gated off in [`crate::ai::WorldEncounterDirector`]
    /// (for example during Chapter 1 Opening/Eye-Rip or after the boss has been defeated).
    pub fn is_story_boss_gated_off(&self, boss_id: &str) -> bool {
        if self.save.is_boss_defeated(boss_id) {
            return true;
        }
        match boss_id {
            BOSS_ID_KNUCKLE_DRAGGER => {
                if self.mode != MapMode::Chapter1Glacial {
                    return false;
                }
                if self.eye_rip_cutscene.is_some() {
                    return true;
                }
                !self.actors.iter().any(|a| a.id == "knuckle_dragger" && a.visible && a.alive)
            }
            BOSS_ID_BOOM_BEWM => {
                self.mode == MapMode::Chapter2SouthernShelf
                    && !self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON)
            }
            BOSS_ID_CAPTAIN_FLYNT => {
                self.mode == MapMode::Chapter2SouthernShelf
                    && !self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
            }
            _ => false,
        }
    }

    /// Returns the currently active scripted story enemies/bosses that should exist inside the
    /// unified [`crate::ai::WorldEncounterDirector`] right now (idempotently keyed by `scripted_id`).
    pub fn desired_story_encounter_spawns(&self) -> Vec<crate::ai::ScriptedEnemySpawn> {
        let mut out = Vec::new();
        for actor in &self.actors {
            if !actor.hostile || !actor.visible || !actor.alive {
                continue;
            }
            if self.eye_rip_cutscene.is_some() && actor.id == "knuckle_dragger" {
                continue;
            }
            let Some(kind) = story_archetype_to_world_enemy_kind(actor.archetype) else {
                continue;
            };
            let yaw_deg = (f64::from(actor.yaw_rad) * (180.0 / std::f64::consts::PI)) as f32;
            let half_h = f64::from(0.5 * actor.archetype.capsule_height_uu());
            out.push(crate::ai::ScriptedEnemySpawn {
                scripted_id: actor.id.clone(),
                level_name: self.map_name.clone(),
                location: [
                    f64::from(actor.feet_pos_uu[0]),
                    f64::from(actor.feet_pos_uu[1]),
                    f64::from(actor.feet_pos_uu[2]) + half_h,
                ],
                yaw_deg,
                archetype: kind,
                level: actor.level.max(1),
                max_hp_override: (actor.max_health > 0.0).then_some(actor.max_health),
                max_shield_override: Some(actor.max_shield.max(0.0)),
                display_name_override: Some(actor.display_name.clone()),
                boss_id: actor.boss_key.map(str::to_string),
                encounter_tag: actor.encounter_tag.map(str::to_string),
                blueprint: None,
            });
        }
        out
    }

    /// Updates a tracked story actor's last known feet position from [`crate::ai::WorldEncounterDirector`]
    /// so active objective waypoints follow the live grounded enemy/boss.
    pub fn sync_external_actor_position(&mut self, actor_id: &str, feet_pos_uu: [f32; 3]) {
        if !is_finite_vec3(feet_pos_uu) {
            return;
        }
        if let Some(actor) = self.actors.iter_mut().find(|a| a.id == actor_id) {
            actor.feet_pos_uu = feet_pos_uu;
        }
    }

    /// Checks boss intro card proximity against a live [`crate::ai::WorldEncounterDirector`] boss
    /// position and triggers the one-shot freeze-frame titlecard cleanly when entering range.
    pub fn trigger_external_boss_intro_if_in_range(
        &mut self,
        boss_key: &'static str,
        boss_pos_uu: [f32; 3],
        player_pos_uu: [f32; 3],
    ) -> bool {
        if !is_finite_vec3(boss_pos_uu) || !is_finite_vec3(player_pos_uu) {
            return false;
        }
        if boss_key == BOSS_ID_KNUCKLE_DRAGGER && self.eye_rip_cutscene.is_some() {
            return false;
        }
        if self.save.is_boss_defeated(boss_key) || self.save.has_shown_boss_intro(boss_key) {
            return false;
        }
        if self.boss_intro.is_active() {
            return false;
        }
        let aggro_r_sq =
            f64::from(BOSS_INTRO_TRIGGER_RANGE_UU) * f64::from(BOSS_INTRO_TRIGGER_RANGE_UU);
        if dist_sq_f64(player_pos_uu, boss_pos_uu).is_some_and(|d2| d2 <= aggro_r_sq) {
            self.trigger_boss_intro_once(boss_key, player_pos_uu);
            return true;
        }
        false
    }

    /// Synchronizes live HP/max-HP from [`crate::ai::WorldEncounterDirector`] into the matching
    /// story boss actor so HP-gated boss signature phases (Knuckle Dragger `<50%` enraged frenzy,
    /// Boom `<60%` Big Bertha dismount, and Captain Flynt `<60%` deck-valve telegraph / `FireImmune`
    /// flame cloak) fire identically under unified `WorldEncounterDirector` combat!
    pub fn sync_external_boss_health(
        &mut self,
        boss_key: &'static str,
        member_id: Option<&str>,
        hp: f32,
        max_hp: f32,
        target_uu: [f32; 3],
    ) {
        if !hp.is_finite() || !max_hp.is_finite() || max_hp <= 0.0 {
            return;
        }
        let mut combat_sfx: Vec<StoryWorldSfxEvent> = Vec::new();
        let mut boss_cues: Vec<BossSignatureCue> = Vec::new();
        let mut flynt_entered_flame_phase = false;
        let safe_target = sanitize_pos(target_uu);
        for actor in &mut self.actors {
            if !actor.alive {
                continue;
            }
            let matched = match member_id {
                Some(mid) => actor.id.eq_ignore_ascii_case(mid),
                None => actor.boss_key == Some(boss_key),
            };
            if !matched {
                continue;
            }
            actor.max_health = max_hp.max(1.0);
            actor.health = hp.clamp(0.0, actor.max_health);
            if apply_boss_hp_threshold_transitions(
                actor,
                safe_target,
                &mut combat_sfx,
                &mut boss_cues,
            ) {
                flynt_entered_flame_phase = true;
            }
            if member_id.is_some() || boss_key == BOSS_ID_BOOM_BEWM {
                break;
            }
        }
        self.pending_world_sfx.extend(combat_sfx);
        self.pending_boss_cues.extend(boss_cues);
        if flynt_entered_flame_phase {
            // UNVERIFIED: Captain Flynt flame-cloak phase taunt cue.
            self.queue_dialog_with_event(
                "Captain Flynt",
                "Echo-Flynt",
                "",
                DialogDelivery { is_echo: true, priority: 96, duration_sec: 3.2 },
                Some(VO_EP2_FLYNT_FLAME_TAUNT),
            );
        }
    }

    /// Records the defeat of a story boss killed inside [`crate::ai::WorldEncounterDirector`],
    /// spawning quest drops (`ClaptrapEye`), unlocking doors (`boom_bewm_gate`), and advancing
    /// campaign missions cleanly.
    ///
    /// For dual-boss encounters (`BOSS_ID_BOOM_BEWM`), when `scripted_id` is `None` (a cooked den
    /// whose member name could not be disambiguated), defeats at most ONE still-alive matching
    /// brother so killing a single cooked den never simultaneously marks both Boom and Bewm dead.
    pub fn notify_external_boss_defeated(
        &mut self,
        boss_key: &'static str,
        scripted_id: Option<&str>,
        pos_uu: [f32; 3],
        doors: &mut DoorsState,
    ) -> EarlyCampaignDamageOutcome {
        let mut outcome = EarlyCampaignDamageOutcome::default();
        let is_dual_boss = boss_key == BOSS_ID_BOOM_BEWM;
        for actor in &mut self.actors {
            let match_actor = match scripted_id {
                Some(sid) => actor.id.eq_ignore_ascii_case(sid),
                None => actor.boss_key == Some(boss_key),
            };
            if match_actor && actor.alive {
                actor.alive = false;
                actor.health = 0.0;
                actor.anim_role = StoryAnimRole::Death;
                outcome.defeated_actor_ids.push(actor.id.clone());
                if scripted_id.is_some() || is_dual_boss {
                    break;
                }
            }
        }
        self.handle_boss_member_defeated(
            boss_key,
            sanitize_pos(pos_uu),
            doors,
            &mut outcome.defeated_boss_ids,
            &mut outcome.unlocked_door_tags,
            &mut outcome.loot_drop_positions,
        );
        outcome
    }

    /// Records the defeat of a non-boss story encounter wave member killed inside
    /// [`crate::ai::WorldEncounterDirector`] (`"liars_berg_wave"`, `"reiss_bandit_wave"`).
    pub fn notify_external_encounter_member_defeated(
        &mut self,
        wave_tag: &'static str,
        scripted_id: Option<&str>,
        pos_uu: [f32; 3],
    ) {
        if let Some(sid) = scripted_id
            && let Some(actor) = self.actors.iter_mut().find(|a| a.id.eq_ignore_ascii_case(sid))
        {
            actor.alive = false;
            actor.health = 0.0;
            actor.anim_role = StoryAnimRole::Death;
        }
        self.handle_encounter_member_defeated(wave_tag, sanitize_pos(pos_uu));
    }

    /// Returns `true` when any visible, alive, hostile story actor is within `max_dist_uu` of `pos_uu`.
    pub fn has_live_hostile_within(&self, pos_uu: [f64; 3], max_dist_uu: f64) -> bool {
        if self.hostiles_delegated_to_world_director
            || !max_dist_uu.is_finite()
            || max_dist_uu < 0.0
            || !pos_uu.iter().all(|v| v.is_finite())
        {
            return false;
        }
        let max_sq = max_dist_uu * max_dist_uu;
        if !max_sq.is_finite() {
            return false;
        }
        self.actors.iter().any(|a| {
            a.visible
                && a.hostile
                && a.alive
                && a.health > 0.0
                && is_finite_vec3(a.feet_pos_uu)
                && {
                    let dx = f64::from(a.feet_pos_uu[0]) - pos_uu[0];
                    let dy = f64::from(a.feet_pos_uu[1]) - pos_uu[1];
                    dx * dx + dy * dy <= max_sq
                }
        })
    }

    /// Returns the active [`BossSignaturePhase`] for `actor_id`, if present (**UNVERIFIED**).
    pub fn boss_signature_phase(&self, actor_id: &str) -> Option<BossSignaturePhase> {
        self.actors
            .iter()
            .find(|a| a.id == actor_id)
            .map(|a| a.boss_signature_phase)
    }

    /// Returns `true` when `actor_id` is a living boss in an enraged state (`UNVERIFIED`).
    pub fn is_boss_enraged(&self, actor_id: &str) -> bool {
        self.actors
            .iter()
            .find(|a| a.id == actor_id && a.alive)
            .is_some_and(|a| a.boss_enraged || a.boss_signature_phase.is_enraged())
    }

    /// Returns `true` when `actor_id` is a living boss currently immune to Fire damage
    /// (e.g. Captain Flynt's flame-cloak enraged window; **UNVERIFIED**).
    pub fn is_boss_fire_immune(&self, actor_id: &str) -> bool {
        self.actors
            .iter()
            .find(|a| a.id == actor_id && a.alive)
            .is_some_and(|a| a.boss_signature_phase.is_fire_immune())
    }

    pub(super) fn emit_map_entry_events(&mut self, doors: &mut DoorsState) {
        self.bind_scene_story_doors(doors);
        // On a fresh Chapter 1 Windshear Waste start (`!FLAG_HUD_BOOTED`), defer `WorldDiscovery`
        // and `MissionFanfare(Accepted)` until Claptrap hands over the ECHO device so nothing
        // collides on Frame 1 before the player owns an ECHO HUD.
        let defer_glacial_pre_echo = self.mode == MapMode::Chapter1Glacial
            && !self.save.has_story_flag(FLAG_HUD_BOOTED);
        if !defer_glacial_pre_echo
            && let Some(zone_title) = self.mode.zone_banner_title(&self.map_name)
        {
            if !self
                .discovered_area_names
                .iter()
                .any(|seen| seen.eq_ignore_ascii_case(&zone_title))
            {
                self.discovered_area_names.push(zone_title.clone());
            }
            let is_first = self.save.record_zone_visit(&zone_title);
            self.trigger_world_discovery(zone_title, is_first);
        }

        match self.mode {
            MapMode::Chapter1Glacial => {
                // Keep Claptrap's Place front entrance LOCKED until Claptrap opens it (or already
                // past Eye-Rip / cabinet / gate on a continued save).
                if self.save.has_story_flag(FLAG_EYE_RIP_COMPLETED)
                    || self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    || self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED)
                {
                    doors.unlock_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR);
                    let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR, true);
                    doors.unlock_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR);
                    let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR, true);
                    self.claptrap_opened_front_door = true;
                }
                // Re-apply already-unlocked shelter/doggy/courtyard/back-exit/crevasse gates on reload.
                if self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED) {
                    for tag in [
                        DOOR_TAG_GLACIAL_GATE,
                        DOOR_TAG_GLACIAL_DOGGY_DOOR,
                        DOOR_TAG_GLACIAL_COURTYARD_GATE,
                        DOOR_TAG_GLACIAL_BACK_EXIT,
                        DOOR_TAG_GLACIAL_CREVASSE_BOULDER,
                        DOOR_TAG_GLACIAL_CREVASSE_CONTAINER,
                    ] {
                        doors.unlock_by_tag(tag);
                        let _ = doors.set_open_by_tag(tag, true);
                    }
                } else if (self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED))
                    && !self.save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER)
                {
                    // Resume Blind Claptrap's shelter exit encounter when reloading a save taken
                    // right after looting the pistol cabinet, waiting inside Claptrap's Place until
                    // the player is within escort range (`<= 1200 uu`) before departing through
                    // the doggy door (`UNVERIFIED` host reload pacing).
                    self.activate_encounter_actors("knuckle_dragger_wave");
                    self.blind_exit_waiting_for_player = true;
                }
                if self.save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED)
                    || self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
                {
                    doors.unlock_by_tag("windshear_exit_gate");
                    let _ = doors.set_open_by_tag("windshear_exit_gate", true);
                }

                // Fresh Windshear Waste Frame 1: Claptrap digs right in front of the player in
                // person (`is_echo: false`, no ECHO portrait, no premature HUD bootup / banners).
                if defer_glacial_pre_echo {
                    // UNVERIFIED: Windshear Waste Act 1 opening dig cue.
                    self.queue_dialog_with_event(
                        "Claptrap",
                        "Echo-Claptrap",
                        "",
                        DialogDelivery {
                            is_echo: false,
                            priority: 90,
                            duration_sec: constants::VO_EP1_INTRO_DIG_DURATION_SEC,
                        },
                        Some(VO_EP1_INTRO_DIG),
                    );
                }
            }
            MapMode::Chapter2SouthernShelf => {
                // Re-apply already-disabled barrier / unlocked Boom Bewm gate / Flynt elevator on reload.
                if self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON) {
                    doors.disable_barrier_by_fuse_box(INTERACTABLE_LIARS_BERG_FUSE_BOX);
                    doors.unlock_by_tag(DOOR_TAG_LIARS_BERG_BARRIER);
                    let _ = doors.set_open_by_tag(DOOR_TAG_LIARS_BERG_BARRIER, true);
                }
                if self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
                    || self.save.has_story_flag(FLAG_BOOM_BEWM_DEFEATED)
                {
                    doors.unlock_by_tag(DOOR_TAG_BOOM_BEWM_GATE);
                    let _ = doors.set_open_by_tag(DOOR_TAG_BOOM_BEWM_GATE, true);
                }
                if self.save.has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED) {
                    doors.unlock_by_tag(DOOR_TAG_FLYNT_ELEVATOR);
                    let _ = doors.set_open_by_tag(DOOR_TAG_FLYNT_ELEVATOR, true);
                }

                if self.save.mission_status(MISSION_CLEANING_UP_THE_BERG)
                    == MissionSaveStatus::Active
                    && !self.has_completed_objective(MISSION_CLEANING_UP_THE_BERG, "clear_liars_berg")
                    && self.save.mark_story_flag("ep2_arrival_vo_played")
                {
                    // UNVERIFIED: Chapter 2 Southern Shelf arrival cue.
                    self.queue_dialog_with_event(
                        "Sir Hammerlock",
                        "Echo-SirHammerlock",
                        "",
                        DialogDelivery { is_echo: true, priority: 80, duration_sec: 3.5 },
                        Some(VO_EP2_LIARS_BERG_ARRIVAL),
                    );
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::Accepted,
                        "CLEANING UP THE BERG",
                        Some("Clear raiding bandits in Liar's Berg"),
                    );
                }
            }
            MapMode::Chapter3ThreeHornsDivide => {
                if self.is_chapter3_gate_powered() {
                    doors.unlock_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE);
                    let _ = doors.set_open_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE, true);
                }
                if self.save.mission_status(MISSION_ROAD_TO_SANCTUARY) == MissionSaveStatus::Active
                    && !self.save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED)
                    && !self.save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED)
                    && !self.has_chapter3_power_core_collected()
                    && self.save.mark_story_flag("ep3_arrival_vo_played")
                {
                    // UNVERIFIED: Chapter 3 Three Horns Divide arrival / Catch-A-Ride cue.
                    self.queue_dialog_with_event(
                        "Scooter",
                        "Echo-Scooter",
                        "",
                        DialogDelivery { is_echo: true, priority: 85, duration_sec: 4.0 },
                        Some(VO_EP3_ARRIVAL_SCOOTER),
                    );
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::Accepted,
                        "THE ROAD TO SANCTUARY",
                        Some("Activate the Catch-A-Ride station"),
                    );
                }
            }
            MapMode::SanctuaryHub => {
                self.save.new_game_intro_completed = true;
                self.save.unlock_fast_travel("Station_Sanctuary");
                if self.save.has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
                    && self.save.mission_status(MISSION_ROAD_TO_SANCTUARY)
                        != MissionSaveStatus::Completed
                {
                    self.save.complete_mission(MISSION_ROAD_TO_SANCTUARY);
                }
                let free_roam_ready = self.save.has_story_flag("sanctuary_arrival_free_roam_ready");
                if free_roam_ready || self.save.has_story_flag("sanctuary_arrival_open_gate") {
                    for tag in ["sanctuary_gate", "SanctuaryGate"] {
                        doors.unlock_by_tag(tag);
                        let _ = doors.set_open_by_tag(tag, true);
                    }
                }
                if free_roam_ready
                    || self.save.has_story_flag("sanctuary_arrival_scooter_doors_open")
                {
                    for tag in ["InterpActor_42", "InterpActor_43", "scooter_garage"] {
                        doors.unlock_by_tag(tag);
                        let _ = doors.set_open_by_tag(tag, true);
                    }
                }
                if !free_roam_ready && self.save.mark_story_flag(FLAG_SANCTUARY_ARRIVAL_VO_PLAYED) {
                    // UNVERIFIED: Sanctuary Plaza first-arrival ECHO cue.
                    self.queue_dialog_with_event(
                        "Angel",
                        "Echo-Angel",
                        "",
                        DialogDelivery { is_echo: true, priority: 88, duration_sec: 4.0 },
                        Some(VO_SANCTUARY_FIRST_ARRIVAL),
                    );
                }
            }
            MapMode::Unknown => {}
        }
    }

    pub(super) fn advance_hud_timers(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        if self.world_discovery_remaining_sec > 0.0 {
            self.world_discovery_remaining_sec = (self.world_discovery_remaining_sec - dt).max(0.0);
            if self.world_discovery_remaining_sec <= 0.0 {
                self.world_discovery = None;
            }
        }
        if self.mission_fanfare_remaining_sec > 0.0 {
            self.mission_fanfare_remaining_sec = (self.mission_fanfare_remaining_sec - dt).max(0.0);
            if self.mission_fanfare_remaining_sec <= 0.0 {
                self.mission_fanfare = None;
            }
        }
        if self.hud_bootup_remaining_sec > 0.0 {
            self.hud_bootup_remaining_sec = (self.hud_bootup_remaining_sec - dt).max(0.0);
            if self.hud_bootup_remaining_sec <= 0.0 {
                self.hud_bootup = None;
                self.flush_deferred_glacial_post_bootup_banners();
            }
        }
        self.dialog_queue_tail_sec = (self.dialog_queue_tail_sec - dt).max(0.0);
        let mut rem_dt = dt;
        while rem_dt > 0.0 {
            if let Some(active) = self.active_echo.as_mut() {
                if active.delay_sec > 0.0 {
                    let consumed = rem_dt.min(active.delay_sec);
                    active.delay_sec = (active.delay_sec - consumed).max(0.0);
                    rem_dt -= consumed;
                }
                if rem_dt > 0.0 && active.remaining_sec > 0.0 {
                    let consumed = rem_dt.min(active.remaining_sec);
                    active.remaining_sec = (active.remaining_sec - consumed).max(0.0);
                    rem_dt -= consumed;
                }
                if active.delay_sec <= 0.0 && active.remaining_sec <= 0.0 {
                    self.active_echo = self.pending_echo_queue.pop_front();
                } else {
                    break;
                }
            } else if let Some(next) = self.pending_echo_queue.pop_front() {
                self.active_echo = Some(next);
            } else {
                break;
            }
        }
    }

    pub(super) fn flush_deferred_glacial_post_bootup_banners(&mut self) {
        if !self.deferred_post_bootup_dialogs.is_empty() {
            self.pending_dialogs
                .append(&mut self.deferred_post_bootup_dialogs);
        }
        if let Some((zone_title, is_first)) = self.deferred_glacial_discovery.take() {
            self.trigger_world_discovery(zone_title, is_first);
        }
        if self.deferred_glacial_mission_accepted {
            self.deferred_glacial_mission_accepted = false;
            if self.save.mission_status(MISSION_MY_FIRST_GUN) == MissionSaveStatus::Active {
                let title = self.ch1_mission_title();
                let detail = self.ch1_objective_label("follow_claptrap", "Follow Claptrap");
                self.trigger_mission_fanfare(
                    MissionFanfareKind::Accepted,
                    &title,
                    Some(&detail),
                );
            }
        }
    }

    pub(super) fn trigger_world_discovery(&mut self, area_name: String, is_first_discovery: bool) {
        let seq = self.next_discovery_seq;
        self.next_discovery_seq = self.next_discovery_seq.saturating_add(1);
        self.world_discovery = Some(WorldDiscoveryHudState {
            area_name,
            discovered_label: None,
            is_first_discovery,
            sequence_id: seq,
        });
        self.world_discovery_remaining_sec = WORLD_DISCOVERY_DISPLAY_SEC;
    }

    pub(super) fn trigger_mission_fanfare(
        &mut self,
        kind: MissionFanfareKind,
        mission_title: &str,
        detail_text: Option<&str>,
    ) {
        let seq = self.next_fanfare_seq;
        self.next_fanfare_seq = self.next_fanfare_seq.saturating_add(1);
        self.mission_fanfare = Some(MissionFanfareHudState {
            kind,
            mission_title: mission_title.to_string(),
            detail_text: detail_text.map(str::to_string),
            sequence_id: seq,
        });
        self.mission_fanfare_remaining_sec = MISSION_FANFARE_DISPLAY_SEC;
    }

    pub(super) fn trigger_hud_bootup(&mut self, module: HudBootupModule) {
        let seq = self.next_bootup_seq;
        self.next_bootup_seq = self.next_bootup_seq.saturating_add(1);
        self.hud_bootup = Some(HudBootupHudState::for_module(module, seq));
        self.hud_bootup_remaining_sec = match module {
            HudBootupModule::Health => constants::HEALTH_HUD_BOOTUP_DURATION_SEC,
            _ => module.duration_sec(),
        };
    }

    pub(super) fn queue_dialog_and_echo(
        &mut self,
        speaker: &str,
        portrait_key: &str,
        subtitle: &str,
        delivery: DialogDelivery,
    ) {
        self.queue_dialog_with_event(speaker, portrait_key, subtitle, delivery, None);
    }

    pub(super) fn queue_dialog_with_event(
        &mut self,
        speaker: &str,
        portrait_key: &str,
        subtitle: &str,
        delivery: DialogDelivery,
        explicit_vo_event: Option<&'static str>,
    ) {
        // Bidirectional per-event deduplication: fallback only skips an individual VO line if live
        // Kismet actually fired that specific line (or during the brief 0.5 s startup grace window
        // for `VO_EP1_INTRO_DIG`), while ALWAYS scheduling ECHO banners so Angel's Beat 4 banner is
        // never silenced when live Kismet plays the voice line.
        let mut suppressed_audio_by_live_kismet = false;
        if let Some(ev) = explicit_vo_event
            && is_one_shot_ep1_opening_vo(ev)
        {
            if self.was_live_kismet_vo_fired(ev) {
                self.suppressed_opening_vo_count =
                    self.suppressed_opening_vo_count.saturating_add(1);
                if !self.emitted_one_shot_vo_events.insert(ev) {
                    return;
                }
                suppressed_audio_by_live_kismet = true;
                if !delivery.is_echo {
                    return;
                }
            } else if ev == VO_EP1_INTRO_DIG
                && self.kismet_live_authority
                && self.opening_intro_dig_grace_sec < 0.5
                && self.mode == MapMode::Chapter1Glacial
                && matches!(self.opening_phase, OpeningCinematicPhase::Act1SnowWake { .. })
                && !self.emitted_one_shot_vo_events.contains(VO_EP1_INTRO_DIG)
            {
                self.suppressed_opening_vo_count =
                    self.suppressed_opening_vo_count.saturating_add(1);
                self.deferred_intro_dig_pending = true;
                return;
            } else if !self.emitted_one_shot_vo_events.insert(ev) {
                return;
            }
        }
        let line_id = self.next_dialog_line_id;
        self.next_dialog_line_id = self.next_dialog_line_id.saturating_add(1);

        let safe_dur = if delivery.duration_sec.is_finite() && delivery.duration_sec > 0.1 {
            delivery.duration_sec
        } else {
            3.0_f32
        };

        // Trigger the matching friendly NPC's live `Talk` animation (`Talk_Loop`) whenever they
        // speak over ECHO or in person (except Claptrap while still digging in the Windshear
        // Waste snowfield before the player greets him).
        let claptrap_still_rummaging = self.mode == MapMode::Chapter1Glacial
            && !self.claptrap_greeted_player
            && !self.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap");
        for actor in &mut self.actors {
            if !actor.hostile
                && actor.visible
                && actor.alive
                && actor.display_name.eq_ignore_ascii_case(speaker)
                && !(claptrap_still_rummaging && actor.id == "claptrap")
            {
                actor.talk_timer_sec = actor.talk_timer_sec.max(safe_dur);
            }
        }

        let explicit_event = explicit_vo_event.map(str::to_string);

        // Prefer the verbatim subtitle read at runtime from the installed game's
        // `WillowGame/Localization/INT/Ake_VO_*.int` whenever available. Never display internal
        // `[UNVERIFIED]` third-person stand-in narration on screen as fake dialogue: emit an
        // empty `subtitle_text` while keeping the Wwise VO event, talk animation, and ECHO caller
        // portrait firing normally.
        let localized_subtitle = explicit_event
            .as_deref()
            .and_then(|ev| self.text_catalog.subtitle_for_event(ev))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let trimmed_fallback = subtitle.trim();
        let upper_fallback = trimmed_fallback.to_ascii_uppercase();
        let is_placeholder_fallback = upper_fallback.starts_with("[UNVERIFIED]")
            || upper_fallback.starts_with("UNVERIFIED:")
            || upper_fallback.starts_with("[PLACEHOLDER]")
            || upper_fallback.starts_with("PLACEHOLDER:")
            || upper_fallback.starts_with("TODO:")
            || upper_fallback.starts_with("[TODO]");
        let clean_subtitle = if let Some(real) = localized_subtitle {
            real
        } else if is_placeholder_fallback {
            ""
        } else {
            trimmed_fallback
        };

        let (speaker_actor_id, source_position_uu, max_audible_distance_uu) = if delivery.is_echo {
            (None, None, None)
        } else if let Some((actor_id, pos)) = self.resolve_speaker_actor_and_position(speaker) {
            (
                Some(actor_id),
                Some(pos),
                Some(crate::audio::DEFAULT_IN_PERSON_VO_MAX_DISTANCE_UU),
            )
        } else {
            (None, None, None)
        };

        let prior_dialog_tail_sec = self.dialog_queue_tail_sec;
        if !suppressed_audio_by_live_kismet {
            let dialog_req = DialogLineRequest {
                line_id,
                speaker: speaker.to_string(),
                subtitle_text: clean_subtitle.to_string(),
                portrait_hint: Some(portrait_key.to_string()),
                wem_source_id: None,
                ak_event_id: None,
                event_name: explicit_event,
                is_echo: delivery.is_echo,
                priority: delivery.priority,
                fallback_duration_sec: safe_dur,
                speaker_actor_id,
                source_position_uu,
                max_audible_distance_uu,
            };
            let defer_dialog_for_bootup = delivery.is_echo
                && self.hud_bootup_remaining_sec > prior_dialog_tail_sec + 0.05;
            if defer_dialog_for_bootup {
                self.deferred_post_bootup_dialogs.push(dialog_req);
                self.dialog_queue_tail_sec = self.hud_bootup_remaining_sec + safe_dur;
            } else {
                self.pending_dialogs.push(dialog_req);
                self.dialog_queue_tail_sec += safe_dur;
            }
        }

        if delivery.is_echo {
            let queued_echo_sec: f32 = self
                .active_echo
                .iter()
                .chain(self.pending_echo_queue.iter())
                .map(|b| b.delay_sec + b.remaining_sec)
                .sum();
            // Keep Angel's opening ECHO transmission cleanly behind BOTH any active preceding
            // Claptrap line (`prior_dialog_tail_sec`) AND any remaining `p1.init` `"health"`
            // bootup timer so the ECHO banner never collides with HUD bootup or interrupts
            // Claptrap mid-sentence (`UNVERIFIED`).
            let min_wait_sec = prior_dialog_tail_sec.max(self.hud_bootup_remaining_sec);
            let banner = ActiveEchoBanner {
                state: EchoCallerHudState {
                    caller_name: speaker.to_string(),
                    portrait_url: Some(resolve_echo_portrait_url(portrait_key)),
                    static_interference: false,
                    active: true,
                },
                vog_movie_stem: crate::angel_vog::derive_vog_movie_stem(explicit_vo_event),
                delay_sec: (min_wait_sec - queued_echo_sec).max(0.0),
                remaining_sec: safe_dur,
            };
            if self.active_echo.is_none() {
                self.active_echo = Some(banner);
            } else {
                const MAX_PENDING_ECHO_QUEUE: usize = 12;
                while self.pending_echo_queue.len() >= MAX_PENDING_ECHO_QUEUE {
                    self.pending_echo_queue.pop_front();
                }
                self.pending_echo_queue.push_back(banner);
            }
        }
    }

    pub(super) fn evaluate_proximity_story_beats(&mut self, player_pos_uu: [f32; 3], doors: &DoorsState) {
        // Chapter 1 synthetic/headless compatibility (ONLY when no cooked rendezvous gates are
        // loaded and Claptrap has not yet left `GlacialEscortStage::Opening`): approaching
        // Claptrap triggers ECHO handover and begins his escort route WITHOUT ever prematurely
        // completing `"follow_claptrap"` or emitting `MissionFanfareKind::ObjectiveComplete`!
        if self.mode == MapMode::Chapter1Glacial
            && !self.cooked_ch1_anchors.has_rendezvous_gates()
            && self.glacial_escort_stage == GlacialEscortStage::Opening
            && self.save.mission_status(MISSION_MY_FIRST_GUN) == MissionSaveStatus::Active
            && !self.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap")
            && let Some(ct_pos) = self
                .actors
                .iter()
                .find(|a| a.id == "claptrap" && a.visible)
                .map(|a| a.feet_pos_uu)
            && let Some(d2) = dist_sq_f64(player_pos_uu, ct_pos)
        {
            let follow_r = f64::from(CLAPTRAP_FOLLOW_PROXIMITY_UU);
            let wave_r = f64::from(CLAPTRAP_WAVE_GREET_RANGE_UU);
            if d2 <= follow_r * follow_r {
                self.opening_phase = OpeningCinematicPhase::Complete;
                self.wake_elapsed_sec = None;
                self.claptrap_greeted_player = true;
                self.trigger_glacial_echo_handover(ct_pos, false);
                self.begin_glacial_escort(Some(doors), true);
            } else if !self.claptrap_greeted_player && d2 <= wave_r * wave_r {
                self.opening_phase = OpeningCinematicPhase::Complete;
                self.wake_elapsed_sec = None;
                self.claptrap_greeted_player = true;
                self.trigger_glacial_echo_handover(ct_pos, false);
                if let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap") {
                    ct.wave_timer_sec = 4.5;
                    ct.talk_timer_sec = 6.5;
                    ct.anim_time_sec = 0.0;
                }
                if (self.opening_cue_flags & (1 << 2)) == 0 {
                    self.opening_cue_flags |= 1 << 2;
                    // UNVERIFIED: Windshear Waste Act 1/2 transition intro cue.
                    self.queue_dialog_with_event(
                        "Claptrap",
                        "Echo-Claptrap",
                        "",
                        DialogDelivery {
                            is_echo: false,
                            priority: 94,
                            duration_sec: constants::VO_EP1_INTRO_ALIVE_DURATION_SEC,
                        },
                        Some(VO_EP1_INTRO_ALIVE),
                    );
                }
                if (self.opening_cue_flags & (1 << 9)) == 0 {
                    self.opening_cue_flags |= 1 << 9;
                    // UNVERIFIED: Windshear Waste ECHO introduction cue.
                    self.queue_dialog_with_event(
                        "Claptrap",
                        "Echo-Claptrap",
                        "",
                        DialogDelivery {
                            is_echo: false,
                            priority: 93,
                            duration_sec: constants::VO_EP1_INTRO_ECHO_DURATION_SEC,
                        },
                        Some(VO_EP1_INTRO_ECHO),
                    );
                }
            }
        }

        // Cooked `WorldDiscoveryArea` proximity triggers (using 2D horizontal XY distance because
        // cooked `WorldDiscoveryArea` actors in `Glacial_P.upk` sit elevated above the terrain).
        let mut entered_area: Option<String> = None;
        for area in &self.text_catalog.map_text.discovery_areas {
            if self
                .discovered_area_names
                .iter()
                .any(|seen| seen.eq_ignore_ascii_case(&area.display_name))
            {
                continue;
            }
            let dx = f64::from(player_pos_uu[0]) - f64::from(area.location_uu[0]);
            let dy = f64::from(player_pos_uu[1]) - f64::from(area.location_uu[1]);
            let r = f64::from(area.radius_uu);
            if dx.is_finite()
                && dy.is_finite()
                && r.is_finite()
                && r > 0.0
                && dx * dx + dy * dy <= r * r
            {
                entered_area = Some(area.display_name.clone());
                break;
            }
        }
        if let Some(area_name) = entered_area {
            self.discovered_area_names.push(area_name.clone());
            let is_first = self.save.record_zone_visit(&area_name);
            self.trigger_world_discovery(area_name.to_ascii_uppercase(), is_first);
        }

        // Boss intro card triggers: fire ONCE per boss_key when entering aggro/sight radius
        // (never firing Knuckle Dragger's Arena Boss Card during the shelter Eye-Rip ambush!).
        // When hostiles are delegated to `WorldEncounterDirector`, `PlayWorld` invokes
        // `trigger_external_boss_intro_if_in_range` using the live grounded boss position.
        let mut boss_to_trigger: Option<&'static str> = None;
        let aggro_r_sq = f64::from(BOSS_INTRO_TRIGGER_RANGE_UU) * f64::from(BOSS_INTRO_TRIGGER_RANGE_UU);
        if !self.hostiles_delegated_to_world_director {
            for actor in &self.actors {
                let Some(boss_key) = actor.boss_key else {
                    continue;
                };
                if boss_key == BOSS_ID_KNUCKLE_DRAGGER
                    && (self.eye_rip_cutscene.is_some()
                        || (!self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED)
                            && self
                                .interactables
                                .get_by_id(INTERACTABLE_PISTOL_CABINET)
                                .and_then(|cab| dist_sq_f64(player_pos_uu, cab.position_uu))
                                .is_some_and(|d2| d2 <= 250.0 * 250.0)))
                {
                    continue;
                }
                if !actor.visible || !actor.alive {
                    continue;
                }
                if self.save.is_boss_defeated(boss_key) || self.save.has_shown_boss_intro(boss_key) {
                    continue;
                }
                if dist_sq_f64(player_pos_uu, actor.feet_pos_uu).is_some_and(|d2| d2 <= aggro_r_sq) {
                    boss_to_trigger = Some(boss_key);
                    break;
                }
            }
        }

        // Chapter 2: Sir Hammerlock's one-shot graphic-novel intro title card fires on first
        // Liar's Berg arrival/approach (`<= 1200 uu`, `UNVERIFIED` host trigger range), without
        // interrupting an already-active boss intro card.
        if boss_to_trigger.is_none()
            && !self.boss_intro.is_active()
            && self.mode == MapMode::Chapter2SouthernShelf
            && !self.save.has_shown_boss_intro(BOSS_ID_SIR_HAMMERLOCK)
            && let Some(hl) = self
                .actors
                .iter()
                .find(|a| a.id == "sir_hammerlock" && a.visible && a.alive)
            && dist_sq_f64(player_pos_uu, hl.feet_pos_uu).is_some_and(|d2| d2 <= aggro_r_sq)
        {
            boss_to_trigger = Some(BOSS_ID_SIR_HAMMERLOCK);
        }

        if let Some(boss_key) = boss_to_trigger {
            self.trigger_boss_intro_once(boss_key, player_pos_uu);
        }

        // Chapter 3 (`Ice_P`): Corporal Reiss one-shot distress ECHO when approaching the bandit
        // ambush camp before the bandits are defeated (`UNVERIFIED` host trigger range).
        if self.mode == MapMode::Chapter3ThreeHornsDivide
            && !self.save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED)
            && !self.save.has_story_flag("ep3_reiss_distress_vo_played")
            && !self.emitted_one_shot_vo_events.contains(VO_EP3_REISS_DISTRESS)
        {
            let distress_r_sq =
                f64::from(REISS_DISTRESS_TRIGGER_RANGE_UU) * f64::from(REISS_DISTRESS_TRIGGER_RANGE_UU);
            let near_reiss = self.actors.iter().any(|a| {
                a.visible
                    && a.alive
                    && (a.id == "corporal_reiss" || a.encounter_tag == Some("reiss_bandit_wave"))
                    && dist_sq_f64(player_pos_uu, a.feet_pos_uu).is_some_and(|d2| d2 <= distress_r_sq)
            });
            if near_reiss && self.save.mark_story_flag("ep3_reiss_distress_vo_played") {
                // UNVERIFIED: Corporal Reiss bandit ambush distress ECHO cue.
                self.queue_dialog_with_event(
                    "Corporal Reiss",
                    "Echo-Generic",
                    "",
                    DialogDelivery { is_echo: true, priority: 90, duration_sec: 3.4 },
                    Some(VO_EP3_REISS_DISTRESS),
                );
            }
        }
    }

    pub(super) fn trigger_boss_intro_once(&mut self, boss_key: &'static str, player_pos_uu: [f32; 3]) {
        if !self.save.record_boss_intro_shown(boss_key) {
            return;
        }
        let aggro_sq = f64::from(ENEMY_AGGRO_RANGE_UU) * f64::from(ENEMY_AGGRO_RANGE_UU);
        let player_valid = is_finite_vec3(player_pos_uu);
        if let Some(mut spec) = early_game_boss_intro_spec(boss_key) {
            if let Some(localized_name) = self.text_catalog.boss_display_name(boss_key) {
                spec.title = localized_name.to_string();
            }
            self.boss_intro.trigger(spec);
            self.prev_boss_progress = 0.0;
            self.active_boss_intro_key = Some(boss_key);
            // Guarantee a brief post-titlecard windup so hostiles never instant-hit on the first
            // live frame after the boss intro freeze-frame ends (`UNVERIFIED` host tuning), and
            // orient the boss + nearby aggro'd escorts cleanly toward `player_pos_uu`.
            for actor in &mut self.actors {
                if actor.hostile
                    && actor.alive
                    && player_valid
                    && actor.visible
                    && (actor.boss_key == Some(boss_key)
                        || dist_sq_f64(actor.feet_pos_uu, player_pos_uu)
                            .is_some_and(|d2| d2 <= aggro_sq))
                {
                    actor.yaw_rad =
                        yaw_toward_f32(actor.feet_pos_uu, player_pos_uu, actor.yaw_rad);
                }
            }
        }
        self.boss_flavortext_sfx_emitted = false;
        match boss_key {
            BOSS_ID_KNUCKLE_DRAGGER => {
                // Arena Boss Title Card (`InterpData_1`, `10.35 s`, `Shot_1`): distinct from the
                // shelter Eye-Rip ambush (`InterpData_11`), so `CLAPTRAP_EYE_STOLEN_SFX` does NOT
                // replay here!
                let kd_pos = self
                    .actor_position("knuckle_dragger")
                    .unwrap_or(self.spawn_origin_uu);
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: KNUCKLE_DRAGGER_TITLECARD_SFX,
                    position_uu: kd_pos,
                    gain: 0.90,
                    max_distance_uu: 8_000.0,
                });
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: BULLYMONG_VOX_ROAR_SFX,
                    position_uu: kd_pos,
                    gain: 0.88,
                    max_distance_uu: 4_000.0,
                });
                // UNVERIFIED: Knuckle Dragger encounter warning cue.
                self.queue_dialog_with_event(
                    "Claptrap",
                    "Echo-Claptrap",
                    "",
                    DialogDelivery { is_echo: true, priority: 95, duration_sec: 3.6 },
                    Some(VO_EP1_KNUCKLE_DRAGGER),
                );
            }
            BOSS_ID_SIR_HAMMERLOCK => {
                let hl_pos = self
                    .actor_position("sir_hammerlock")
                    .unwrap_or(self.spawn_origin_uu);
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: WWISE_CIN_TITLECARD_HAMMERLOCK,
                    position_uu: hl_pos,
                    gain: 0.90,
                    max_distance_uu: 8_000.0,
                });
                // UNVERIFIED: Sir Hammerlock Liar's Berg greeting cue.
                self.queue_dialog_with_event(
                    "Sir Hammerlock",
                    "Echo-SirHammerlock",
                    "",
                    DialogDelivery { is_echo: false, priority: 86, duration_sec: 3.2 },
                    Some(VO_EP2_HAMMERLOCK_GREETING),
                );
            }
            BOSS_ID_BOOM_BEWM => {
                let bb_pos = self
                    .actor_position("boom")
                    .or_else(|| self.actor_position("bewm"))
                    .unwrap_or(self.spawn_origin_uu);
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: WWISE_CIN_TITLECARD_BOOM_BOOM,
                    position_uu: bb_pos,
                    gain: 0.90,
                    max_distance_uu: 8_000.0,
                });
                // UNVERIFIED: Boom & Bewm encounter intro cues.
                self.queue_dialog_with_event(
                    "Claptrap",
                    "Echo-Claptrap",
                    "",
                    DialogDelivery { is_echo: true, priority: 95, duration_sec: 3.2 },
                    Some(VO_EP2_BOOM_BEWM_ENCOUNTER),
                );
                self.queue_dialog_with_event(
                    "Boom",
                    "Echo-Generic",
                    "",
                    DialogDelivery { is_echo: false, priority: 94, duration_sec: 2.6 },
                    Some(VO_EP2_BOOM_BEWM_TAUNT),
                );
            }
            BOSS_ID_CAPTAIN_FLYNT => {
                let flynt_pos = self
                    .actor_position("captain_flynt")
                    .unwrap_or(self.spawn_origin_uu);
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: WWISE_CIN_TITLECARD_FLYNT,
                    position_uu: flynt_pos,
                    gain: 0.90,
                    max_distance_uu: 8_000.0,
                });
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: WWISE_SEQ_EP02_FIRE_DECK_ON,
                    position_uu: flynt_pos,
                    gain: 0.86,
                    max_distance_uu: 6_000.0,
                });
                // UNVERIFIED: Captain Flynt ship deck intro taunt cue.
                self.queue_dialog_with_event(
                    "Captain Flynt",
                    "Echo-Flynt",
                    "",
                    DialogDelivery { is_echo: true, priority: 98, duration_sec: 3.5 },
                    Some(VO_EP2_FLYNT_TAUNT),
                );
            }
            _ => {}
        }
    }

    pub(super) fn update_actors<F>(
        &mut self,
        dt: f32,
        player_pos_uu: [f32; 3],
        player_pos_valid: bool,
        hostile_frozen: bool,
        doors: &DoorsState,
        obstacle_blocked: &mut F,
    ) where
        F: FnMut([f32; 3], [f32; 3]) -> bool,
    {
        let aggro_sq = f64::from(ENEMY_AGGRO_RANGE_UU) * f64::from(ENEMY_AGGRO_RANGE_UU);
        let npc_look_sq = f64::from(NPC_LOOK_AT_RANGE_UU) * f64::from(NPC_LOOK_AT_RANGE_UU);
        let wake = self.wake_elapsed_sec();
        let claptrap_ch1_rummaging = self.mode == MapMode::Chapter1Glacial
            && !self.is_hud_booted()
            && !self.claptrap_greeted_player
            && !self.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap");
        let ready_to_return_claptrap_eye = self.is_ready_to_return_claptrap_eye();
        let big_bertha_mounted_ok = self.is_big_bertha_intact_above_dismount();
        let mut attack_sfx: Vec<StoryWorldSfxEvent> = Vec::new();
        let mut boss_cues: Vec<BossSignatureCue> = Vec::new();

        for actor in &mut self.actors {
            if !actor.visible {
                continue;
            }
            if !actor.alive {
                actor.anim_role = StoryAnimRole::Death;
                actor.anim_time_sec = (actor.anim_time_sec + dt).min(30.0);
                continue;
            }

            if actor.hostile {
                // All live hostile locomotion, floor collision grounding, melee swings, leaps, and
                // ballistic rock throws now execute exclusively inside `WorldEncounterDirector`
                // (`crates/ow-host/src/ai.rs`). Here we only maintain non-moving story/boss phase
                // timers (e.g. Flynt flame-cloak timer, pain SFX debounce, and titlecard facing).
                if player_pos_valid
                    && (self.active_boss_intro_key == actor.boss_key
                        || dist_sq_f64(actor.feet_pos_uu, player_pos_uu)
                            .is_some_and(|d2| d2 <= aggro_sq))
                {
                    actor.yaw_rad =
                        yaw_toward_f32(actor.feet_pos_uu, player_pos_uu, actor.yaw_rad);
                }
                if hostile_frozen {
                    continue;
                }
                actor.anim_time_sec = wrap_anim_time(actor.anim_time_sec + dt);
                if actor.pain_sfx_cooldown_sec > 0.0 {
                    actor.pain_sfx_cooldown_sec = (actor.pain_sfx_cooldown_sec - dt).max(0.0);
                }
                if actor.boss_phase_timer_sec > 0.0 {
                    actor.boss_phase_timer_sec = (actor.boss_phase_timer_sec - dt).max(0.0);
                }
                let hp_frac = if actor.max_health > 0.0 {
                    actor.health / actor.max_health
                } else {
                    1.0
                };
                if actor.archetype == StoryActorArchetype::BossBoom
                    && actor.boss_signature_phase == BossSignaturePhase::BoomCannonMounted
                    && (hp_frac < BOOM_DISMOUNT_HP_FRAC || !big_bertha_mounted_ok)
                {
                    actor.boss_signature_phase = BossSignaturePhase::BoomDismounted;
                    boss_cues.push(BossSignatureCue {
                        actor_id: actor.id.clone(),
                        phase: BossSignaturePhase::BoomDismounted,
                        cue_tag: "boom_cannon_dismount",
                        origin_uu: actor.feet_pos_uu,
                        target_uu: player_pos_uu,
                    });
                } else if actor.archetype == StoryActorArchetype::BossCaptainFlynt
                    && dt > 0.0
                    && actor.boss_phase_timer_sec <= 0.0
                {
                    match actor.boss_signature_phase {
                        BossSignaturePhase::FlyntDeckBurstTelegraph => {
                            actor.boss_signature_phase =
                                BossSignaturePhase::FlyntFlameCloakEnraged;
                            actor.boss_phase_timer_sec = FLYNT_FLAME_CLOAK_DURATION_SEC;
                            attack_sfx.push(StoryWorldSfxEvent {
                                event_name: WWISE_SEQ_EP02_FIRE_DECK_ON,
                                position_uu: actor.feet_pos_uu,
                                gain: 0.92,
                                max_distance_uu: 6_000.0,
                            });
                            boss_cues.push(BossSignatureCue {
                                actor_id: actor.id.clone(),
                                phase: BossSignaturePhase::FlyntFlameCloakEnraged,
                                cue_tag: "flynt_flame_cloak_ignite",
                                origin_uu: actor.feet_pos_uu,
                                target_uu: player_pos_uu,
                            });
                        }
                        BossSignaturePhase::FlyntFlameCloakEnraged => {
                            actor.boss_signature_phase =
                                BossSignaturePhase::FlyntFlameCloakCooldown;
                            actor.boss_phase_timer_sec = FLYNT_FLAME_COOLDOWN_SEC;
                            boss_cues.push(BossSignatureCue {
                                actor_id: actor.id.clone(),
                                phase: BossSignaturePhase::FlyntFlameCloakCooldown,
                                cue_tag: "flynt_flame_cloak_cooldown",
                                origin_uu: actor.feet_pos_uu,
                                target_uu: player_pos_uu,
                            });
                        }
                        BossSignaturePhase::FlyntFlameCloakCooldown => {
                            actor.boss_signature_phase =
                                BossSignaturePhase::FlyntDeckBurstTelegraph;
                            actor.boss_phase_timer_sec = FLYNT_DECK_TELEGRAPH_SEC;
                            boss_cues.push(BossSignatureCue {
                                actor_id: actor.id.clone(),
                                phase: BossSignaturePhase::FlyntDeckBurstTelegraph,
                                cue_tag: "flynt_deck_valve_telegraph",
                                origin_uu: actor.feet_pos_uu,
                                target_uu: player_pos_uu,
                            });
                        }
                        _ => {}
                    }
                }
            } else {
                let prev_waiting = actor.waiting_for_player;
                actor.anim_time_sec = wrap_anim_time(actor.anim_time_sec + dt);
                if actor.talk_timer_sec > 0.0 {
                    actor.talk_timer_sec = (actor.talk_timer_sec - dt).max(0.0);
                }
                if actor.wave_timer_sec > 0.0 {
                    actor.wave_timer_sec = (actor.wave_timer_sec - dt).max(0.0);
                }
                if actor.move_audio_cooldown_sec > 0.0 {
                    actor.move_audio_cooldown_sec = (actor.move_audio_cooldown_sec - dt).max(0.0);
                }
                if actor.servo_audio_cooldown_sec > 0.0 {
                    actor.servo_audio_cooldown_sec = (actor.servo_audio_cooldown_sec - dt).max(0.0);
                }

                let is_claptrap = actor.id == "claptrap";
                let is_ambient_patrol = actor.patrol_loop_uu.len() >= 2;
                if is_ambient_patrol
                    && actor.move_waypoints_uu.is_empty()
                    && actor.talk_timer_sec <= 0.0
                {
                    let loop_pts = actor.patrol_loop_uu.clone();
                    actor.set_move_path(loop_pts);
                }
                let claptrap_is_blind = is_claptrap && self.claptrap_blinded;
                let player_dist_uu = player_pos_valid
                    .then(|| dist_sq_f64(actor.feet_pos_uu, player_pos_uu).map(sqrt_f64))
                    .flatten();
                let on_cooked_escort_leg = self.mode == MapMode::Chapter1Glacial
                    && self.cooked_ch1_anchors.has_rendezvous_gates()
                    && (matches!(
                        self.glacial_escort_stage,
                        GlacialEscortStage::SnowfieldRidge1
                            | GlacialEscortStage::SnowfieldRidge2
                            | GlacialEscortStage::Signpost
                            | GlacialEscortStage::FrontDoor
                            | GlacialEscortStage::ShelterStage
                    ) || self.claptrap_exit_route_started
                        || !matches!(
                            self.barge_gate_hack_state,
                            BargeGateHackState::Inactive | BargeGateHackState::Opened
                        ));
                let open_leash = if prev_waiting {
                    CLAPTRAP_RESUME_PLAYER_DIST_UU
                } else {
                    CLAPTRAP_WAIT_PLAYER_DIST_UU
                };
                // Apply gentle mid-snowfield player-distance leash (`750 uu` slow-down, `1,100 uu`
                // wait-and-beckon, `750 uu` resume) on sighted escort legs and Blind Claptrap's
                // shack-exit escort so Claptrap does not immediately abandon the player into the
                // snowstorm mid-sentence (`UNVERIFIED` host pacing).
                let blind_exit_escort_active = is_claptrap
                    && claptrap_is_blind
                    && matches!(
                        self.blind_exit_stage,
                        BlindExitStage::ToDoggyDoor
                            | BlindExitStage::ToCourtyardGate
                            | BlindExitStage::ToBackExit
                            | BlindExitStage::ThroughBackExit
                            | BlindExitStage::ToCrevasseContainer
                    );
                let player_is_ahead_of_claptrap = player_pos_valid
                    && actor.move_waypoints_uu.back().is_some_and(|&goal| {
                        let gx = f64::from(goal[0]) - f64::from(actor.feet_pos_uu[0]);
                        let gy = f64::from(goal[1]) - f64::from(actor.feet_pos_uu[1]);
                        let px = f64::from(player_pos_uu[0]) - f64::from(actor.feet_pos_uu[0]);
                        let py = f64::from(player_pos_uu[1]) - f64::from(actor.feet_pos_uu[1]);
                        let forward_dot = gx * px + gy * py;
                        let ct_to_goal = dist_sq_f64(actor.feet_pos_uu, goal);
                        let pl_to_goal = dist_sq_f64(player_pos_uu, goal);
                        forward_dot > 0.0
                            || matches!((ct_to_goal, pl_to_goal), (Some(c), Some(p)) if p < c)
                    });
                let in_shelter_entry = self.mode == MapMode::Chapter1Glacial
                    && self.claptrap_opened_front_door
                    && matches!(self.glacial_escort_stage, GlacialEscortStage::ShelterStage);
                let player_too_far = is_claptrap
                    && !is_ambient_patrol
                    && !in_shelter_entry
                    && !actor.move_waypoints_uu.is_empty()
                    && !player_is_ahead_of_claptrap
                    && player_dist_uu.is_some_and(|d| d > open_leash)
                    && (blind_exit_escort_active || !claptrap_is_blind);
                let waiting_at_rendezvous = is_claptrap
                    && self.mode == MapMode::Chapter1Glacial
                    && self.glacial_waiting_at_rendezvous
                    && actor.move_waypoints_uu.is_empty();
                let claptrap_escort_beckon_pause = is_claptrap
                    && self.mode == MapMode::Chapter1Glacial
                    && !claptrap_is_blind
                    && actor.wave_timer_sec > 0.0
                    && !actor.move_waypoints_uu.is_empty();

                let mut moving = false;
                let claptrap_front_door_scanning =
                    is_claptrap && self.front_door_anim_elapsed_sec.is_some();
                let claptrap_hacking_hyperion_gate = is_claptrap
                    && (matches!(self.barge_gate_hack_state, BargeGateHackState::Hacking { .. })
                        || self.crevasse_container_hack_elapsed_sec.is_some());
                let claptrap_in_opening = is_claptrap
                    && self.mode == MapMode::Chapter1Glacial
                    && !matches!(self.opening_phase, OpeningCinematicPhase::Complete);
                let waiting_for_eye_return = is_claptrap
                    && ready_to_return_claptrap_eye
                    && player_pos_valid
                    && dist_sq_f64(actor.feet_pos_uu, player_pos_uu).is_some_and(|d2| {
                        d2 <= f64::from(STORY_INTERACT_RANGE_UU)
                            * f64::from(STORY_INTERACT_RANGE_UU)
                    });
                let turn_rate = if is_claptrap {
                    CLAPTRAP_TURN_RATE_RAD_PER_SEC
                } else {
                    NPC_TURN_RATE_RAD_PER_SEC
                };
                if claptrap_front_door_scanning
                    || claptrap_hacking_hyperion_gate
                    || claptrap_in_opening
                    || waiting_for_eye_return
                {
                    actor.waiting_for_player = false;
                } else if claptrap_escort_beckon_pause {
                    actor.waiting_for_player = false;
                    if player_pos_valid {
                        let target_yaw =
                            yaw_toward_f32(actor.feet_pos_uu, player_pos_uu, actor.yaw_rad);
                        actor.yaw_rad = slew_yaw_rad(actor.yaw_rad, target_yaw, turn_rate, dt);
                    }
                } else if player_too_far || waiting_at_rendezvous {
                    actor.waiting_for_player = true;
                    if player_pos_valid && !claptrap_is_blind {
                        let target_yaw =
                            yaw_toward_f32(actor.feet_pos_uu, player_pos_uu, actor.yaw_rad);
                        actor.yaw_rad = slew_yaw_rad(actor.yaw_rad, target_yaw, turn_rate, dt);
                    }
                } else if is_ambient_patrol && actor.talk_timer_sec > 0.0 {
                    actor.waiting_for_player = false;
                } else {
                    actor.waiting_for_player = false;
                    const NPC_ARRIVE_DIST_UU: f64 = 12.0;
                    let base_move_speed = if let Some(patrol_speed) = actor.patrol_speed_uu_per_sec {
                        patrol_speed
                    } else if is_claptrap {
                        if claptrap_is_blind {
                            CLAPTRAP_MOVE_SPEED_UU_PER_SEC
                        } else if player_dist_uu
                            .is_some_and(|d| d > CLAPTRAP_ESCORT_SLOWDOWN_DIST_UU)
                        {
                            CLAPTRAP_ESCORT_TRAILING_SPEED_UU_PER_SEC
                        } else if on_cooked_escort_leg {
                            CLAPTRAP_ESCORT_ADVANCE_SPEED_UU_PER_SEC
                        } else {
                            CLAPTRAP_ESCORT_CLOSE_SPEED_UU_PER_SEC
                        }
                    } else {
                        210.0
                    };
                    // Smooth curved cornering: ease Claptrap's rolling speed while turning through
                    // sharp corners so his wheel arcs smoothly instead of pivoting in 1 frame
                    // (**UNVERIFIED** host corner-easing calibration).
                    let corner_scale = if is_claptrap
                        && dt > 0.0
                        && let Some(&first_wp) = actor.move_waypoints_uu.front()
                    {
                        let target_yaw =
                            yaw_toward_f32(actor.feet_pos_uu, first_wp, actor.yaw_rad);
                        let yaw_err = shortest_yaw_delta_rad(actor.yaw_rad, target_yaw).abs();
                        if yaw_err > 0.35 {
                            0.45 + 0.55 * cos_f64(f64::from(yaw_err)).max(0.0)
                        } else {
                            1.0
                        }
                    } else {
                        1.0
                    };
                    let mut remaining_step = base_move_speed * corner_scale * f64::from(dt.max(0.0));
                    let mut desired_move_yaw: Option<f32> = None;
                    while let Some(&target) = actor.move_waypoints_uu.front() {
                        let dx = f64::from(target[0]) - f64::from(actor.feet_pos_uu[0]);
                        let dy = f64::from(target[1]) - f64::from(actor.feet_pos_uu[1]);
                        let dz = f64::from(target[2]) - f64::from(actor.feet_pos_uu[2]);
                        let xy_dist = sqrt_f64(dx * dx + dy * dy);
                        let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
                        if !dist.is_finite() {
                            actor.move_waypoints_uu.pop_front();
                            continue;
                        }
                        let start_z = actor.feet_pos_uu[2];
                        let horiz_ok = dz.abs() <= 480.0;
                        if dist <= NPC_ARRIVE_DIST_UU
                            || (xy_dist <= NPC_ARRIVE_DIST_UU && horiz_ok)
                        {
                            // Preserve grounded Z when popping horizontally across a steep/elevated
                            // move node (`|dz| <= 480 uu`, matching `snap_story_actor_feet_z_with_recovery`)
                            // so terrain snap and waypoint arrival never oscillate or escape probe bounds
                            // (`[-140, +90]` / `[-480, +40]`; UNVERIFIED).
                            actor.feet_pos_uu = if dz.abs() <= 40.0 {
                                target
                            } else {
                                [target[0], target[1], start_z]
                            };
                            actor.move_waypoints_uu.pop_front();
                            continue;
                        }
                        if remaining_step <= 0.0 {
                            desired_move_yaw =
                                Some(yaw_toward_f32(actor.feet_pos_uu, target, actor.yaw_rad));
                            moving = true;
                            break;
                        }
                        // When a waypoint sits within the `480 uu` recovery probe bound, advance
                        // horizontally at full speed and clamp single-step Z drift to `±40 uu`
                        // (strictly inside `snap_story_actor_feet_z_with_recovery`'s `[-140, +90]`
                        // primary probe window) so actors can never step above or below floor probes
                        // (UNVERIFIED).
                        let horiz_mode = xy_dist > 1e-6 && horiz_ok;
                        let advance_dist = if horiz_mode { xy_dist } else { dist };
                        let step = remaining_step.min(advance_dist);
                        let frac = step / advance_dist;
                        let dz_step = if horiz_mode {
                            (dz * frac).clamp(-40.0, 40.0)
                        } else {
                            dz * frac
                        };
                        let raw_next_pos = [
                            (f64::from(actor.feet_pos_uu[0]) + dx * frac) as f32,
                            (f64::from(actor.feet_pos_uu[1]) + dy * frac) as f32,
                            (f64::from(start_z) + dz_step) as f32,
                        ];
                        let prev_pos = actor.feet_pos_uu;
                        let next_pos = if is_claptrap && !claptrap_is_blind {
                            let (steered, next_sign) = steer_escort_step_with_obstacle_avoidance(
                                prev_pos,
                                raw_next_pos,
                                self.claptrap_obstacle_avoid_sign,
                                &mut *obstacle_blocked,
                            );
                            self.claptrap_obstacle_avoid_sign = next_sign;
                            steered
                        } else {
                            raw_next_pos
                        };
                        if is_claptrap && next_pos == prev_pos {
                            desired_move_yaw =
                                Some(yaw_toward_f32(prev_pos, target, actor.yaw_rad));
                            moving = false;
                            break;
                        }
                        // Closed-door clearance gate: if Claptrap's proposed step enters within
                        // `CLAPTRAP_CYLINDER_RADIUS_UU + 90.0` (`130 uu`) of any door that is
                        // locked, closed, or still opening (`open_fraction < 0.85`), hold Claptrap
                        // at the threshold facing the door until it opens past `0.85`!
                        if is_claptrap
                            && let Some(door_pos) =
                                find_blocking_door_for_step(doors, prev_pos, next_pos)
                        {
                            if claptrap_is_blind {
                                desired_move_yaw =
                                    Some(yaw_toward_f32(prev_pos, door_pos, actor.yaw_rad));
                            }
                            moving = false;
                            break;
                        }
                        actor.feet_pos_uu = next_pos;
                        let rem_xy = xy_dist_sq(next_pos, target)
                            .map(sqrt_f64)
                            .unwrap_or(f64::INFINITY);
                        let rem_3d = dist_sq_f64(next_pos, target)
                            .map(sqrt_f64)
                            .unwrap_or(f64::INFINITY);
                        if rem_3d <= NPC_ARRIVE_DIST_UU
                            || (rem_xy <= NPC_ARRIVE_DIST_UU && horiz_ok)
                        {
                            actor.feet_pos_uu = if !horiz_mode || dz.abs() <= 40.0 {
                                target
                            } else {
                                [target[0], target[1], start_z]
                            };
                            actor.move_waypoints_uu.pop_front();
                            if let Some(&next_wp) = actor.move_waypoints_uu.front() {
                                desired_move_yaw =
                                    Some(yaw_toward_f32(actor.feet_pos_uu, next_wp, actor.yaw_rad));
                            }
                            remaining_step = (remaining_step - step).max(0.0);
                            moving = !actor.move_waypoints_uu.is_empty();
                        } else {
                            let aim_pt = if is_claptrap && rem_xy <= 65.0 {
                                actor.move_waypoints_uu.get(1).copied().unwrap_or(target)
                            } else {
                                target
                            };
                            desired_move_yaw =
                                Some(yaw_toward_f32(actor.feet_pos_uu, aim_pt, actor.yaw_rad));
                            moving = true;
                            break;
                        }
                    }
                    if let Some(target_yaw) = desired_move_yaw {
                        actor.yaw_rad = slew_yaw_rad(actor.yaw_rad, target_yaw, turn_rate, dt);
                    }
                }

                let claptrap_digging_locked = is_claptrap
                    && self.mode == MapMode::Chapter1Glacial
                    && matches!(
                        self.opening_phase,
                        OpeningCinematicPhase::Act1SnowWake { elapsed_sec }
                            if elapsed_sec < OPENING_ACT1_SHOVEL_DETACH_SEC
                    );
                let is_rummaging_claptrap =
                    claptrap_ch1_rummaging && is_claptrap && !moving;
                let look_range_sq = if is_claptrap {
                    f64::from(CLAPTRAP_LOOK_AT_RANGE_UU) * f64::from(CLAPTRAP_LOOK_AT_RANGE_UU)
                } else {
                    npc_look_sq
                };
                if !moving
                    && !claptrap_front_door_scanning
                    && !claptrap_hacking_hyperion_gate
                    && !claptrap_is_blind
                    && !claptrap_digging_locked
                    && player_pos_valid
                    && dist_sq_f64(actor.feet_pos_uu, player_pos_uu)
                        .is_some_and(|d2| d2 <= look_range_sq)
                {
                    let target_yaw =
                        yaw_toward_f32(actor.feet_pos_uu, player_pos_uu, actor.yaw_rad);
                    if shortest_yaw_delta_rad(actor.yaw_rad, target_yaw).abs()
                        > CLAPTRAP_LOOK_AT_DEADBAND_RAD
                    {
                        actor.yaw_rad = slew_yaw_rad(actor.yaw_rad, target_yaw, turn_rate, dt);
                    }
                }
                if let Some(scan_t) = self.front_door_anim_elapsed_sec
                    && is_claptrap
                {
                    if scan_t < FRONT_DOOR_SCAN_DURATION_SEC {
                        actor.anim_role = StoryAnimRole::DoorEnter;
                        actor.anim_time_sec = scan_t;
                    } else {
                        actor.anim_role = StoryAnimRole::Talk;
                    }
                } else if claptrap_hacking_hyperion_gate {
                    actor.anim_role = StoryAnimRole::Typing;
                } else if is_claptrap
                    && self.mode == MapMode::Chapter1Glacial
                    && let OpeningCinematicPhase::Act1SnowWake { elapsed_sec } = self.opening_phase
                {
                    actor.anim_role = StoryAnimRole::IntroDig;
                    actor.anim_time_sec = elapsed_sec;
                    if claptrap_digging_locked
                        && let Some(stage_yaw) = self.claptrap_intro_stage_yaw_rad
                    {
                        actor.yaw_rad = stage_yaw;
                    }
                } else if is_claptrap
                    && self.mode == MapMode::Chapter1Glacial
                    && let OpeningCinematicPhase::Act2WelcomeEcho { elapsed_sec } = self.opening_phase
                {
                    actor.anim_role = StoryAnimRole::IntroSpeech;
                    actor.anim_time_sec = elapsed_sec;
                } else if claptrap_is_blind {
                    actor.anim_role = if moving {
                        StoryAnimRole::BlindMove
                    } else {
                        StoryAnimRole::BlindIdle
                    };
                } else if is_rummaging_claptrap {
                    if let Some(elapsed) = wake {
                        actor.anim_role = StoryAnimRole::IntroDig;
                        actor.anim_time_sec = elapsed;
                    } else {
                        actor.anim_role = StoryAnimRole::Work;
                    }
                } else if actor.waiting_for_player {
                    actor.anim_role = StoryAnimRole::Wave;
                } else {
                    actor.anim_role = if moving {
                        StoryAnimRole::Move
                    } else if actor.wave_timer_sec > 0.0 {
                        if self.mode == MapMode::Chapter1Glacial
                            && is_claptrap
                            && !self.glacial_escort_vo_started
                        {
                            StoryAnimRole::IntroSpeech
                        } else {
                            StoryAnimRole::Wave
                        }
                    } else if actor.talk_timer_sec > 0.0 {
                        StoryAnimRole::Talk
                    } else {
                        StoryAnimRole::Idle
                    };
                }

                // Confirmed live in `oracle_v2/opening_vo_and_sfx_truth.json` (95 s capture):
                // real BL2 Claptrap emits ONLY `Ak_Play_Claptrap_Run_Start_V2` when starting to
                // move and `Ak_Play_Claptrap_Run_End_V2` when stopping — NEVER constant rolling
                // short loops or periodic servo/beckon noise spam!
                if is_claptrap {
                    if !actor.was_moving && moving {
                        if dt > 0.0 && actor.move_audio_cooldown_sec <= 0.0 {
                            attack_sfx.push(StoryWorldSfxEvent {
                                event_name: CLAPTRAP_RUN_START_SFX,
                                position_uu: actor.feet_pos_uu,
                                gain: 0.78,
                                max_distance_uu: 1_500.0,
                            });
                            actor.move_audio_cooldown_sec = CLAPTRAP_SERVO_AUDIO_COOLDOWN_SEC;
                        }
                    } else if actor.was_moving && !moving {
                        if dt > 0.0 && actor.servo_audio_cooldown_sec <= 0.0 {
                            attack_sfx.push(StoryWorldSfxEvent {
                                event_name: CLAPTRAP_RUN_END_SFX,
                                position_uu: actor.feet_pos_uu,
                                gain: 0.76,
                                max_distance_uu: 1_500.0,
                            });
                            actor.servo_audio_cooldown_sec = CLAPTRAP_SERVO_AUDIO_COOLDOWN_SEC;
                        }
                    }
                    if dt > 0.0 {
                        actor.was_moving = moving;
                    }
                }
            }
        }

        let claptrap_waiting_for_player = self
            .actors
            .iter()
            .any(|a| a.id == "claptrap" && a.visible && a.waiting_for_player);
        let claptrap_beckon_audible = !player_pos_valid
            || self.actor_position("claptrap").is_some_and(|ct_pos| {
                let max_d = f64::from(crate::audio::DEFAULT_IN_PERSON_VO_MAX_DISTANCE_UU);
                dist_sq_f64(player_pos_uu, ct_pos).is_some_and(|d2| d2 <= max_d * max_d)
            });
        let claptrap_is_waiting_for_beckon =
            (self.glacial_waiting_at_rendezvous || claptrap_waiting_for_player)
                && claptrap_beckon_audible;
        let mut emit_beckon_vo = false;
        if self.mode == MapMode::Chapter1Glacial
            && dt > 0.0
            && matches!(self.opening_phase, OpeningCinematicPhase::Complete)
            && self.eye_rip_cutscene.is_none()
            && !self.claptrap_blinded
            && self.front_door_anim_elapsed_sec.is_none()
            && claptrap_is_waiting_for_beckon
        {
            if self.dialog_queue_tail_sec <= 0.0 && self.claptrap_wait_beckon_count < 2 {
                self.claptrap_wait_beckon_timer_sec += dt;
                let wait_sec = if self.claptrap_wait_beckon_count == 0 {
                    12.0
                } else {
                    30.0
                };
                if self.claptrap_wait_beckon_timer_sec >= wait_sec {
                    self.claptrap_wait_beckon_timer_sec = 0.0;
                    self.claptrap_wait_beckon_count =
                        self.claptrap_wait_beckon_count.saturating_add(1);
                    emit_beckon_vo = true;
                }
            }
        } else if dt > 0.0 {
            self.claptrap_wait_beckon_timer_sec = 0.0;
            if !claptrap_is_waiting_for_beckon {
                self.claptrap_wait_beckon_count = 0;
            }
        }
        if emit_beckon_vo {
            // UNVERIFIED: Escort wait beckon cue.
            self.queue_dialog_with_event(
                "Claptrap",
                "Echo-Claptrap",
                "",
                DialogDelivery { is_echo: false, priority: 78, duration_sec: 2.5 },
                Some(VO_EP1_WAIT_BECKON),
            );
        }

        self.pending_world_sfx.extend(attack_sfx);
        self.pending_boss_cues.extend(boss_cues);
    }

    pub(super) fn handle_story_interact_event(
        &mut self,
        event: StoryInteractEvent,
        doors: &mut DoorsState,
    ) -> EarlyCampaignInteractOutcome {
        let _ = apply_events_to_doors(std::slice::from_ref(&event), doors);

        match event {
            StoryInteractEvent::Collected { id, .. } => {
                let mut grant_starter_pistol = false;
                let mut xp_reward = 0u32;
                let mut cash_reward = 0u32;
                let unlocked_door_tags = Vec::new();

                if id.eq_ignore_ascii_case(INTERACTABLE_PISTOL_CABINET) {
                    let first_gun_pickup = !self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                        && !self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
                    self.save.mark_story_flag(FLAG_HUD_BOOTED);
                    self.save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
                    self.save.mark_story_flag(FLAG_GOT_FIRST_GUN);
                    self.save.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
                    self.save.unlock_fast_travel("GlacialIgloo");
                    self.save.last_spawn_tag = Some("GlacialIgloo".to_string());
                    self.pistol_cabinet_unlocked = true;
                    self.pistol_cabinet_doors_opened = true;
                    doors.unlock_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR);
                    let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR, true);
                    self.save
                        .advance_mission_objective(MISSION_MY_FIRST_GUN, "follow_claptrap", 1, 1);
                    self.save
                        .advance_mission_objective(MISSION_MY_FIRST_GUN, "loot_pistol", 1, 1);
                    self.save.complete_mission(MISSION_MY_FIRST_GUN);
                    if self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::NotStarted {
                        self.save.start_mission(MISSION_BLINDSIDED, true);
                    }
                    grant_starter_pistol = true;
                    xp_reward = MY_FIRST_GUN_REWARD_XP;
                    cash_reward = MY_FIRST_GUN_REWARD_CASH;
                    self.pending_grant_starter_pistol = true;
                    if let Some(cab_pos) = self
                        .interactables
                        .get_by_id(INTERACTABLE_PISTOL_CABINET)
                        .map(|it| it.position_uu)
                    {
                        self.pending_world_sfx.push(StoryWorldSfxEvent {
                            event_name: AK_METAL_CRATE_OPEN,
                            position_uu: cab_pos,
                            gain: 0.80,
                            max_distance_uu: 1_200.0,
                        });
                        self.pending_world_sfx.push(StoryWorldSfxEvent {
                            event_name: WEAPON_LOCKER_OPEN_SFX,
                            position_uu: cab_pos,
                            gain: 0.80,
                            max_distance_uu: 1_200.0,
                        });
                    }
                    if first_gun_pickup {
                        self.trigger_hud_bootup(HudBootupModule::Weapon);
                    }
                    let completed_title = self
                        .text_catalog
                        .missions
                        .mission_name("M_Ep1_Champion")
                        .map(|s| s.to_ascii_uppercase())
                        .unwrap_or_else(|| "MY FIRST GUN".to_string());
                    let completed_obj = self.ch1_objective_label(
                        "loot_pistol",
                        "Open cabinet",
                    );
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::Completed,
                        &completed_title,
                        Some(&completed_obj),
                    );
                    // Send Blind Claptrap along the shelter exit path to unlock Doggy Door,
                    // Courtyard Gate, and Rear Exit (`InterpActor_18`), and activate Crevasse wave
                    // once exit doors open.
                    self.activate_encounter_actors("knuckle_dragger_wave");
                    self.start_blind_claptrap_exit_route(doors);
                    // UNVERIFIED: Starter pistol cabinet looted reaction cue.
                    self.queue_dialog_with_event(
                        "Claptrap",
                        "Echo-Claptrap",
                        "",
                        DialogDelivery { is_echo: false, priority: 90, duration_sec: 4.0 },
                        Some(VO_EP1_IGLOO_CABINET),
                    );
                    self.pending_kismet_signals
                        .push(StoryKismetSignal::InteractableActivated {
                            tag: INTERACTABLE_PISTOL_CABINET.to_string(),
                        });
                } else if id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_EYE) {
                    self.complete_single_objective(MISSION_BLINDSIDED, "recover_claptrap_eye");
                    self.complete_single_objective(MISSION_MY_FIRST_GUN, "recover_claptrap_eye");
                    if self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::NotStarted {
                        self.save.start_mission(MISSION_BLINDSIDED, true);
                    }
                    self.save.mark_mission_ready_to_turn_in(MISSION_BLINDSIDED);
                    self.save.mark_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED);
                    self.save.mark_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED_ALIAS);
                    self.save.mark_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP);
                    self.glacial_escort_stage = GlacialEscortStage::Completed;
                    let eye_pos_opt = self
                        .interactables
                        .get_by_id(INTERACTABLE_CLAPTRAP_EYE)
                        .map(|it| it.position_uu);
                    if let Some(eye_pos) = eye_pos_opt {
                        self.pending_world_sfx.push(StoryWorldSfxEvent {
                            event_name: CLAPTRAP_EYE_PICKUP_SFX,
                            position_uu: eye_pos,
                            gain: 0.85,
                            max_distance_uu: 1_200.0,
                        });
                    }
                    let title = self.ch1_mission_title();
                    let detail = self.ch1_objective_label(
                        "return_claptrap_eye",
                        "Return Claptrap's eye",
                    );
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::ReadyToTurnIn,
                        &title,
                        Some(&detail),
                    );
                    // UNVERIFIED: Claptrap eye recovered turn-in prompt cue.
                    self.queue_dialog_with_event(
                        "Claptrap",
                        "Echo-Claptrap",
                        "",
                        DialogDelivery { is_echo: true, priority: 92, duration_sec: 4.0 },
                        Some(VO_EP1_EYE_RECOVERED),
                    );
                    // Route Claptrap down to the player-approach side of the Hyperion Barge exit
                    // (`windshear_exit_gate`) along cooked `WillowAIMoveNode`s once the player
                    // recovers his eye (only snapping when no cooked move nodes exist in synthetic
                    // tests). Turning in his eye then opens the barge gate right behind him
                    // (`UNVERIFIED` host choreography).
                    if self.mode == MapMode::Chapter1Glacial
                        && let Some(dest) = self.resolve_glacial_barge_wait_pos(doors, eye_pos_opt)
                    {
                        let kd_ref = self
                            .cooked_ch1_anchors
                            .knuckle_dragger
                            .or(eye_pos_opt)
                            .unwrap_or(dest);
                        if self.cooked_ch1_anchors.move_nodes_slice().is_empty() {
                            if let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap") {
                                ct.visible = true;
                                ct.feet_pos_uu = dest;
                                ct.move_waypoints_uu.clear();
                                ct.yaw_rad = yaw_toward_f32(dest, kd_ref, ct.yaw_rad);
                            }
                        } else {
                            if let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap") {
                                ct.visible = true;
                            }
                            let already_near_dest = self
                                .actor_position("claptrap")
                                .and_then(|pos| xy_dist_sq(pos, dest))
                                .is_some_and(|d2| d2 <= 160.0 * 160.0);
                            if !already_near_dest {
                                self.route_claptrap_to(dest);
                            }
                        }
                    }
                    self.pending_kismet_signals
                        .push(StoryKismetSignal::InteractableActivated {
                            tag: INTERACTABLE_CLAPTRAP_EYE.to_string(),
                        });
                } else if id.eq_ignore_ascii_case(INTERACTABLE_REISS_POWER_CORE) {
                    self.complete_single_objective(MISSION_ROAD_TO_SANCTUARY, "recover_power_core");
                    self.save.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
                    self.save.mark_story_flag(FLAG_POWER_CORE_RECOVERED);
                    xp_reward = 120;
                    if let Some(core_pos) = self
                        .interactables
                        .get_by_id(INTERACTABLE_REISS_POWER_CORE)
                        .map(|it| it.position_uu)
                    {
                        self.pending_world_sfx.push(StoryWorldSfxEvent {
                            event_name: POWER_SWITCH_CONFIRM_SFX,
                            position_uu: core_pos,
                            gain: 0.84,
                            max_distance_uu: 1_500.0,
                        });
                    }
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::ObjectiveComplete,
                        "THE ROAD TO SANCTUARY",
                        Some("Install Power Core at Sanctuary Gate"),
                    );
                    // UNVERIFIED: Power Core collected objective cue.
                    self.queue_dialog_with_event(
                        "Corporal Reiss",
                        "Echo-Generic",
                        "",
                        DialogDelivery { is_echo: true, priority: 92, duration_sec: 3.5 },
                        Some(VO_EP3_POWER_CORE_PICKUP),
                    );
                    self.pending_kismet_signals
                        .push(StoryKismetSignal::InteractableActivated {
                            tag: INTERACTABLE_REISS_POWER_CORE.to_string(),
                        });
                } else if self.mode == MapMode::Chapter2SouthernShelf
                    && southern_shelf::is_fur_sample_interactable_id(&id)
                {
                    // UNVERIFIED: Optional Chapter 2 fur-sample pickup wired to
                    // `SouthernShelfOptionalQuestState` without affecting main story progression.
                    let before = self.chapter2_fur_samples_collected();
                    let after = self.chapter2_collect_fur_sample();
                    if after > before
                        && self.chapter2_fur_collection_ready()
                        && self.mission_fanfare.is_none()
                    {
                        self.trigger_mission_fanfare(
                            MissionFanfareKind::ReadyToTurnIn,
                            "FUR COLLECTION",
                            Some("Return fur samples to Sir Hammerlock or Claptrap"),
                        );
                    }
                }

                EarlyCampaignInteractOutcome {
                    target_id: id,
                    kind: EarlyCampaignInteractKind::CollectedStoryPickup,
                    grant_starter_pistol,
                    grant_starter_shield: false,
                    xp_reward,
                    cash_reward,
                    unlocked_door_tags,
                    level_travel: None,
                }
            }
            StoryInteractEvent::Activated {
                id,
                target_door_tag,
                ..
            } => {
                let mut unlocked_door_tags = Vec::new();
                let mut xp_reward = 40u32;
                let mut cash_reward = 0u32;
                if let Some(tag) = target_door_tag {
                    unlocked_door_tags.push(tag);
                }
                let kind = if id.eq_ignore_ascii_case(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE) {
                    self.complete_catch_a_ride_objective();
                    EarlyCampaignInteractKind::ActivatedCatchARide
                } else {
                    if id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_POWER_SWITCH) {
                        // Cooked `GenericButton` opens ONLY optional side room `DOOR_TAG_GLACIAL_GATE`;
                        // never hijacks `FLAG_GLACIAL_GATE_UNLOCKED` or skips the Crevasse Container hack.
                        self.complete_single_objective(MISSION_MY_FIRST_GUN, "flip_power_switch");
                        doors.unlock_by_tag(DOOR_TAG_GLACIAL_GATE);
                        let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_GATE, true);
                        if !unlocked_door_tags
                            .iter()
                            .any(|t| t.eq_ignore_ascii_case(DOOR_TAG_GLACIAL_GATE))
                        {
                            unlocked_door_tags.push(DOOR_TAG_GLACIAL_GATE.to_string());
                        }
                        if let Some(sw_pos) = self
                            .interactables
                            .get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH)
                            .map(|it| it.position_uu)
                        {
                            self.pending_world_sfx.push(StoryWorldSfxEvent {
                                event_name: POWER_SWITCH_CONFIRM_SFX,
                                position_uu: sw_pos,
                                gain: 0.85,
                                max_distance_uu: 1_500.0,
                            });
                            self.pending_world_sfx.push(StoryWorldSfxEvent {
                                event_name: QUICK_DOOR_OPEN_SFX,
                                position_uu: sw_pos,
                                gain: 0.84,
                                max_distance_uu: 2_200.0,
                            });
                            self.pending_world_sfx.push(StoryWorldSfxEvent {
                                event_name: METAL_GATE_OPEN_SFX,
                                position_uu: sw_pos,
                                gain: 0.86,
                                max_distance_uu: 2_400.0,
                            });
                        }
                        self.pending_kismet_signals
                            .push(StoryKismetSignal::InteractableActivated {
                                tag: INTERACTABLE_CLAPTRAP_POWER_SWITCH.to_string(),
                            });
                    } else if id.eq_ignore_ascii_case(INTERACTABLE_FLYNT_ELEVATOR_LEVER) {
                        self.save.mark_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED);
                        doors.unlock_by_tag(DOOR_TAG_FLYNT_ELEVATOR);
                        let _ = doors.set_open_by_tag(DOOR_TAG_FLYNT_ELEVATOR, true);
                        if !unlocked_door_tags
                            .iter()
                            .any(|t| t.eq_ignore_ascii_case(DOOR_TAG_FLYNT_ELEVATOR))
                        {
                            unlocked_door_tags.push(DOOR_TAG_FLYNT_ELEVATOR.to_string());
                        }
                        if let Some(lever_pos) = self
                            .interactables
                            .get_by_id(INTERACTABLE_FLYNT_ELEVATOR_LEVER)
                            .map(|it| it.position_uu)
                        {
                            self.pending_world_sfx.push(StoryWorldSfxEvent {
                                event_name: POWER_SWITCH_CONFIRM_SFX,
                                position_uu: lever_pos,
                                gain: 0.85,
                                max_distance_uu: 1_800.0,
                            });
                            self.pending_world_sfx.push(StoryWorldSfxEvent {
                                event_name: METAL_GATE_OPEN_SFX,
                                position_uu: lever_pos,
                                gain: 0.88,
                                max_distance_uu: 3_600.0,
                            });
                        }
                        // UNVERIFIED: Captain Flynt ship hoist / elevator engaged cue.
                        if self.save.mark_story_flag("ep2_vo_flynt_ship_elevator") {
                            self.queue_dialog_with_event(
                                "Claptrap",
                                "Echo-Claptrap",
                                "",
                                DialogDelivery {
                                    is_echo: true,
                                    priority: 84,
                                    duration_sec: constants::VO_EP2_FLYNT_SHIP_ELEVATOR_DURATION_SEC,
                                },
                                Some(constants::VO_EP2_FLYNT_SHIP_ELEVATOR),
                            );
                        }
                        self.pending_kismet_signals
                            .push(StoryKismetSignal::InteractableActivated {
                                tag: INTERACTABLE_FLYNT_ELEVATOR_LEVER.to_string(),
                            });
                        self.pending_kismet_signals.push(StoryKismetSignal::RemoteEvent(
                            "flynt_elevator_activated".to_string(),
                        ));
                    } else if id.eq_ignore_ascii_case(INTERACTABLE_SANCTUARY_POWER_SOCKET) {
                        self.complete_single_objective(
                            MISSION_ROAD_TO_SANCTUARY,
                            "install_power_core",
                        );
                        self.save.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
                        self.save.mark_story_flag(FLAG_POWER_CORE_RECOVERED);
                        self.save.mark_story_flag(FLAG_SANCTUARY_GATE_POWERED);
                        self.save.mark_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED);
                        self.save.mark_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED);
                        self.save.complete_mission(MISSION_ROAD_TO_SANCTUARY);
                        self.save.unlock_fast_travel("Station_ThreeHornsDivide");
                        doors.unlock_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE);
                        let _ = doors.set_open_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE, true);
                        if !unlocked_door_tags
                            .iter()
                            .any(|t| t.eq_ignore_ascii_case(DOOR_TAG_SANCTUARY_OUTER_GATE))
                        {
                            unlocked_door_tags.push(DOOR_TAG_SANCTUARY_OUTER_GATE.to_string());
                        }
                        if let Some(socket_pos) = self
                            .interactables
                            .get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET)
                            .map(|it| it.position_uu)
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
                        xp_reward = 450;
                        cash_reward = 240;
                        self.trigger_mission_fanfare(
                            MissionFanfareKind::Completed,
                            "THE ROAD TO SANCTUARY",
                            Some("Travel to Sanctuary"),
                        );
                        // UNVERIFIED: Sanctuary outer gate powered confirmation cue.
                        self.queue_dialog_with_event(
                            "Roland",
                            "Echo-Roland",
                            "",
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
                        self.pending_kismet_signals.push(StoryKismetSignal::RemoteEvent(
                            "sanctuary_outer_gate_open".to_string(),
                        ));
                    }
                    EarlyCampaignInteractKind::FlippedPowerSwitch
                };

                EarlyCampaignInteractOutcome {
                    target_id: id,
                    kind,
                    grant_starter_pistol: false,
                    grant_starter_shield: false,
                    xp_reward,
                    cash_reward,
                    unlocked_door_tags,
                    level_travel: None,
                }
            }
            StoryInteractEvent::TurretFired {
                id,
                target_door_tag,
                ..
            } => EarlyCampaignInteractOutcome {
                target_id: id,
                kind: EarlyCampaignInteractKind::FiredPlayerTurret,
                grant_starter_pistol: false,
                grant_starter_shield: false,
                xp_reward: 0,
                cash_reward: 0,
                unlocked_door_tags: target_door_tag.into_iter().collect(),
                level_travel: None,
            },
            StoryInteractEvent::Destroyed { id, .. } => EarlyCampaignInteractOutcome {
                target_id: id,
                kind: EarlyCampaignInteractKind::FlippedPowerSwitch,
                grant_starter_pistol: false,
                grant_starter_shield: false,
                xp_reward: 0,
                cash_reward: 0,
                unlocked_door_tags: Vec::new(),
                level_travel: None,
            },
        }
    }

    pub(super) fn handle_npc_interact(
        &mut self,
        actor_idx: usize,
        doors: &mut DoorsState,
    ) -> EarlyCampaignInteractOutcome {
        let actor_id = self.actors[actor_idx].id.clone();
        self.actors[actor_idx].talk_timer_sec = NPC_TALK_ANIM_SEC;
        let mut grant_starter_shield = false;
        let mut xp_reward = 0u32;
        let mut cash_reward = 0u32;
        let mut unlocked_door_tags = Vec::new();

        match (self.mode, actor_id.as_str()) {
            (MapMode::Chapter1Glacial, "claptrap") => {
                self.claptrap_greeted_player = true;
                let ct_pos = self.actors[actor_idx].feet_pos_uu;
                self.trigger_glacial_echo_handover(ct_pos, false);
                self.actors[actor_idx].wave_timer_sec = 1.4;
                self.actors[actor_idx].talk_timer_sec = 3.2;
                if self.is_ready_to_return_claptrap_eye() {
                    // Beat 11 Eye Return: immediately clear `claptrap_blinded`, trigger celebration
                    // Wave/Talk, complete `BLINDSIDED`, and advance HUD off completed `BLINDSIDED`.
                    self.claptrap_blinded = false;
                    self.actors[actor_idx].wave_timer_sec = 2.6;
                    self.actors[actor_idx].talk_timer_sec = 4.2;
                    self.complete_single_objective(MISSION_BLINDSIDED, "return_claptrap_eye");
                    self.save.complete_mission(MISSION_BLINDSIDED);
                    self.save.complete_mission(MISSION_MY_FIRST_GUN);
                    self.save.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
                    xp_reward = BLINDSIDED_REWARD_XP;
                    cash_reward = BLINDSIDED_REWARD_CASH;

                    let has_locked_barge_gate = doors
                        .door_by_tag("windshear_exit_gate")
                        .is_some_and(door_blocks_claptrap);
                    if has_locked_barge_gate {
                        // Do NOT clip through or instantaneously snap open the Hyperion barge
                        // gate! Route Claptrap to the player-side gate threshold so
                        // `step_glacial_barge_gate_hack` plays his scripted door-hacking dialogue
                        // & typing beat and ONLY unlocks the gate once it completes.
                        if let Some(wait_pos) = self.resolve_glacial_barge_wait_pos(doors, None) {
                            self.route_claptrap_to(wait_pos);
                        }
                        self.barge_gate_hack_state = BargeGateHackState::ApproachingGate;
                    } else {
                        // Synthetic/doorless fallback: unlock immediately.
                        self.save.mark_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED);
                        doors.unlock_by_tag("windshear_exit_gate");
                        let _ = doors.set_open_by_tag("windshear_exit_gate", true);
                        unlocked_door_tags.push("windshear_exit_gate".to_string());
                        self.barge_gate_hack_state = BargeGateHackState::Opened;
                        if let Some(portal_pos) = self.portal_position_for_destination("SouthernShelf_P") {
                            let dest = anchor_yaw(portal_pos, self.spawn_yaw_rad, [-120.0, -70.0, 0.0]);
                            self.route_claptrap_to(dest);
                            if let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap") {
                                ct.talk_timer_sec = NPC_TALK_ANIM_SEC;
                            }
                        }
                    }
                    let title = self.ch1_mission_title();
                    let detail = self.ch1_objective_label(
                        "travel_southern_shelf",
                        "Travel to Southern Shelf",
                    );
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::Completed,
                        &title,
                        Some(&detail),
                    );
                    // UNVERIFIED: Claptrap eye returned / barge gate departure cue.
                    self.queue_dialog_with_event(
                        "Claptrap",
                        "Echo-Claptrap",
                        "",
                        DialogDelivery { is_echo: false, priority: 95, duration_sec: 4.0 },
                        Some(VO_EP1_EYE_RETURNED),
                    );
                } else {
                    // UNVERIFIED: Generic Windshear Waste Claptrap encouragement prompt (no Wwise VO).
                    self.queue_dialog_and_echo(
                        "Claptrap",
                        "Echo-Claptrap",
                        "",
                        DialogDelivery { is_echo: false, priority: 92, duration_sec: 3.0 },
                    );
                }
            }
            (MapMode::Chapter2SouthernShelf, "sir_hammerlock") => {
                let berg_status = self.save.mission_status(MISSION_CLEANING_UP_THE_BERG);
                let minion_status = self.save.mission_status(MISSION_BEST_MINION_EVER);
                let hl_pos = self.actors[actor_idx].feet_pos_uu;
                if berg_status == MissionSaveStatus::ReadyToTurnIn {
                    self.complete_single_objective(
                        MISSION_CLEANING_UP_THE_BERG,
                        "talk_to_hammerlock",
                    );
                    self.save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
                    self.save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
                    self.save.unlock_fast_travel("Station_LiarsBerg");
                    let _ = self.trigger_hammerlock_eye_repair(hl_pos);
                    grant_starter_shield = true;
                    xp_reward = 250;
                    cash_reward = 120;
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::Completed,
                        "CLEANING UP THE BERG",
                        Some("Speak with Sir Hammerlock for next assignment"),
                    );
                    // UNVERIFIED: Hammerlock starter shield reward cue.
                    self.queue_dialog_with_event(
                        "Sir Hammerlock",
                        "Echo-SirHammerlock",
                        "",
                        DialogDelivery { is_echo: true, priority: 88, duration_sec: 3.0 },
                        Some(VO_EP2_HAMMERLOCK_EYE_REPAIR),
                    );
                } else if berg_status == MissionSaveStatus::Completed
                    && minion_status == MissionSaveStatus::NotStarted
                {
                    let _ = self.trigger_hammerlock_eye_repair(hl_pos);
                    self.save.start_mission(MISSION_BEST_MINION_EVER, true);
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::Accepted,
                        "BEST MINION EVER",
                        Some("Destroy the electric fence fuse box"),
                    );
                    // UNVERIFIED: Best Minion Ever mission briefing cue.
                    self.queue_dialog_with_event(
                        "Sir Hammerlock",
                        "Echo-SirHammerlock",
                        "",
                        DialogDelivery { is_echo: true, priority: 88, duration_sec: 3.5 },
                        Some(VO_EP2_HAMMERLOCK_BEST_MINION),
                    );
                } else if self.trigger_hammerlock_eye_repair(hl_pos) {
                    // UNVERIFIED: Hammerlock eye repair & Liar's Berg bandit objective cue.
                    self.queue_dialog_with_event(
                        "Sir Hammerlock",
                        "Echo-SirHammerlock",
                        "",
                        DialogDelivery { is_echo: false, priority: 86, duration_sec: 3.5 },
                        Some(VO_EP2_HAMMERLOCK_GREETING),
                    );
                } else {
                    // UNVERIFIED: Hammerlock optional fur-collection branch (accept / turn-in)
                    // runs strictly after main-story turn-in/accept and eye repair complete.
                    let mut opt = southern_shelf::SouthernShelfOptionalQuestState::from_save(&self.save);
                    if opt.is_fur_ready_to_turn_in()
                        && opt
                            .turn_in_fur_quest(southern_shelf::SouthernShelfFurTurnInTarget::Hammerlock)
                            .is_ok()
                    {
                        let _ = opt.sync_into_save(&mut self.save);
                        xp_reward = 150;
                        cash_reward = 60;
                        self.trigger_mission_fanfare(
                            MissionFanfareKind::Completed,
                            "FUR COLLECTION",
                            Some("Turned in to Sir Hammerlock"),
                        );
                    } else if !opt.fur_quest_accepted
                        && opt.fur_turn_in_choice.is_none()
                        && opt.accept_fur_quest()
                    {
                        let _ = opt.sync_into_save(&mut self.save);
                        self.trigger_mission_fanfare(
                            MissionFanfareKind::Accepted,
                            "FUR COLLECTION",
                            Some("Collect creature fur samples"),
                        );
                    }
                    // UNVERIFIED: Hammerlock Liar's Berg repeat-interact cue.
                    self.queue_dialog_with_event(
                        "Sir Hammerlock",
                        "Echo-SirHammerlock",
                        "",
                        DialogDelivery { is_echo: true, priority: 60, duration_sec: 2.5 },
                        Some(VO_SANCTUARY_HAMMERLOCK_GREET),
                    );
                }
            }
            (MapMode::Chapter2SouthernShelf, "claptrap") => {
                self.actors[actor_idx].wave_timer_sec = 1.4;
                self.actors[actor_idx].talk_timer_sec = 3.0;
                // UNVERIFIED: Optional Chapter 2 fur-collection turn-in to Claptrap.
                let mut opt = southern_shelf::SouthernShelfOptionalQuestState::from_save(&self.save);
                if opt.is_fur_ready_to_turn_in()
                    && opt
                        .turn_in_fur_quest(southern_shelf::SouthernShelfFurTurnInTarget::Claptrap)
                        .is_ok()
                {
                    let _ = opt.sync_into_save(&mut self.save);
                    xp_reward = 150;
                    cash_reward = 60;
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::Completed,
                        "FUR COLLECTION",
                        Some("Turned in to Claptrap"),
                    );
                }
                // UNVERIFIED: Claptrap Southern Shelf repeat-interact greeting cue.
                self.queue_dialog_with_event(
                    "Claptrap",
                    "Echo-Claptrap",
                    "",
                    DialogDelivery { is_echo: false, priority: 90, duration_sec: 2.8 },
                    Some(VO_SANCTUARY_CLAPTRAP_GREET),
                );
            }
            (MapMode::Chapter3ThreeHornsDivide, "corporal_reiss") => {
                if !self.save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED) {
                    // UNVERIFIED: Corporal Reiss ambush distress cue.
                    self.queue_dialog_with_event(
                        "Corporal Reiss",
                        "Echo-Generic",
                        "",
                        DialogDelivery { is_echo: false, priority: 88, duration_sec: 3.0 },
                        Some(VO_EP3_REISS_DISTRESS),
                    );
                } else if !self.has_chapter3_power_core_collected() {
                    // UNVERIFIED: Corporal Reiss Power Core pickup objective cue.
                    self.queue_dialog_with_event(
                        "Corporal Reiss",
                        "Echo-Generic",
                        "",
                        DialogDelivery { is_echo: false, priority: 88, duration_sec: 3.0 },
                        Some(VO_EP3_REISS_BANDITS_CLEARED),
                    );
                } else {
                    // UNVERIFIED: Corporal Reiss Sanctuary gate install objective cue.
                    self.queue_dialog_with_event(
                        "Corporal Reiss",
                        "Echo-Generic",
                        "",
                        DialogDelivery { is_echo: false, priority: 86, duration_sec: 3.0 },
                        Some(VO_EP3_POWER_CORE_PICKUP),
                    );
                }
            }
            (MapMode::SanctuaryHub, "roland") => {
                // UNVERIFIED: Sanctuary Roland HQ briefing repeat-interact cue.
                self.queue_dialog_with_event(
                    "Roland",
                    "Echo-Roland",
                    "",
                    DialogDelivery {
                        is_echo: true,
                        priority: 80,
                        duration_sec: constants::VO_SANCTUARY_ROLAND_HQ_DURATION_SEC,
                    },
                    Some(constants::VO_SANCTUARY_ROLAND_HQ),
                );
            }
            (MapMode::SanctuaryHub, "marcus") => {
                // UNVERIFIED: Sanctuary Marcus repeat-interact cue.
                self.queue_dialog_with_event(
                    "Marcus",
                    "Echo-Generic",
                    "",
                    DialogDelivery { is_echo: false, priority: 65, duration_sec: 2.5 },
                    Some(VO_SANCTUARY_MARCUS_GREET),
                );
            }
            (MapMode::SanctuaryHub, "dr_zed") => {
                // UNVERIFIED: Sanctuary Dr. Zed clinic intro repeat-interact cue.
                self.queue_dialog_with_event(
                    "Dr. Zed",
                    "Echo-Generic",
                    "",
                    DialogDelivery {
                        is_echo: false,
                        priority: 65,
                        duration_sec: constants::VO_SANCTUARY_ZED_GREET_DURATION_SEC,
                    },
                    Some(constants::VO_SANCTUARY_ZED_GREET),
                );
            }
            (MapMode::SanctuaryHub, "scooter") => {
                // UNVERIFIED: Sanctuary Scooter repeat-interact cue.
                self.queue_dialog_with_event(
                    "Scooter",
                    "Echo-Scooter",
                    "",
                    DialogDelivery { is_echo: false, priority: 65, duration_sec: 2.5 },
                    Some(VO_SANCTUARY_SCOOTER_GREET),
                );
            }
            (MapMode::SanctuaryHub, "crazy_earl") => {
                // UNVERIFIED: Sanctuary Crazy Earl Black Market repeat-interact cue.
                self.queue_dialog_with_event(
                    "Crazy Earl",
                    "Echo-Generic",
                    "",
                    DialogDelivery {
                        is_echo: false,
                        priority: 65,
                        duration_sec: constants::VO_SANCTUARY_EARL_GREET_DURATION_SEC,
                    },
                    Some(constants::VO_SANCTUARY_EARL_GREET),
                );
            }
            (MapMode::SanctuaryHub, "moxxi") => {
                // UNVERIFIED: Sanctuary Moxxi lounge repeat-interact cue.
                self.queue_dialog_with_event(
                    "Moxxi",
                    "Echo-Generic",
                    "",
                    DialogDelivery {
                        is_echo: false,
                        priority: 65,
                        duration_sec: constants::VO_SANCTUARY_MOXXI_GREET_DURATION_SEC,
                    },
                    Some(constants::VO_SANCTUARY_MOXXI_GREET),
                );
            }
            (MapMode::SanctuaryHub, "sir_hammerlock") => {
                // UNVERIFIED: Sanctuary Sir Hammerlock repeat-interact cue.
                self.queue_dialog_with_event(
                    "Sir Hammerlock",
                    "Echo-SirHammerlock",
                    "",
                    DialogDelivery { is_echo: false, priority: 65, duration_sec: 2.5 },
                    Some(VO_SANCTUARY_HAMMERLOCK_GREET),
                );
            }
            (_, "claptrap") => {
                self.actors[actor_idx].wave_timer_sec = 1.4;
                self.actors[actor_idx].talk_timer_sec = 3.0;
                // UNVERIFIED: Claptrap repeat-interact greeting cue.
                self.queue_dialog_with_event(
                    "Claptrap",
                    "Echo-Claptrap",
                    "",
                    DialogDelivery { is_echo: false, priority: 90, duration_sec: 2.8 },
                    Some(VO_SANCTUARY_CLAPTRAP_GREET),
                );
            }
            _ => {}
        }

        // Advance Sanctuary hub onboarding tour beats live when talking to their matching NPC
        // (`UNVERIFIED` host stand-in; strictly scoped to `SanctuaryHub` and idempotent).
        if self.mode == MapMode::SanctuaryHub
            && let Some(beat) = sanctuary::sanctuary_hub_tour_beat_for_npc(&actor_id)
            && self.complete_sanctuary_hub_tour_beat(beat.as_str())
        {
            let tour = sanctuary::SanctuaryHubTourState::from_save(&self.save);
            if tour.is_complete() {
                self.trigger_mission_fanfare(
                    MissionFanfareKind::Completed,
                    "SANCTUARY HUB TOUR",
                    Some(tour.next_objective_summary()),
                );
            } else {
                self.trigger_mission_fanfare(
                    MissionFanfareKind::ObjectiveComplete,
                    "SANCTUARY HUB TOUR",
                    Some(beat.label()),
                );
            }
        }

        EarlyCampaignInteractOutcome {
            target_id: actor_id,
            kind: EarlyCampaignInteractKind::TalkedToNpc,
            grant_starter_pistol: false,
            grant_starter_shield,
            xp_reward,
            cash_reward,
            unlocked_door_tags,
            level_travel: None,
        }
    }

    pub(super) fn on_interactable_destroyed(
        &mut self,
        id: &str,
        kind: StoryInteractableKind,
        doors: &mut DoorsState,
        unlocked_door_tags: &mut Vec<String>,
    ) {
        if kind == StoryInteractableKind::DestructibleFuseBox
            && id.eq_ignore_ascii_case(INTERACTABLE_LIARS_BERG_FUSE_BOX)
        {
            self.save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
            doors.disable_barrier_by_fuse_box(INTERACTABLE_LIARS_BERG_FUSE_BOX);
            doors.unlock_by_tag(DOOR_TAG_LIARS_BERG_BARRIER);
            let _ = doors.set_open_by_tag(DOOR_TAG_LIARS_BERG_BARRIER, true);
            if let Some(fuse_pos) = self
                .interactables
                .get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX)
                .map(|it| it.position_uu)
            {
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: WWISE_SEQ_EP02_LIARSBERG_GEN_ON,
                    position_uu: fuse_pos,
                    gain: 0.88,
                    max_distance_uu: 4_000.0,
                });
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: WWISE_SEQ_EP02_LIARSBERG_REAR_GATE_OPEN,
                    position_uu: fuse_pos,
                    gain: 0.88,
                    max_distance_uu: 4_000.0,
                });
            }
            if !unlocked_door_tags
                .iter()
                .any(|t| t.eq_ignore_ascii_case(DOOR_TAG_LIARS_BERG_BARRIER))
            {
                unlocked_door_tags.push(DOOR_TAG_LIARS_BERG_BARRIER.to_string());
            }
            if self.save.mission_status(MISSION_BEST_MINION_EVER) == MissionSaveStatus::Active {
                self.complete_single_objective(MISSION_BEST_MINION_EVER, "destroy_fuse_box");
                self.trigger_mission_fanfare(
                    MissionFanfareKind::ObjectiveComplete,
                    "BEST MINION EVER",
                    Some("Destroy electric fence fuse box"),
                );
            }
            self.activate_encounter_actors("boom_bewm_wave");
            self.pending_kismet_signals
                .push(StoryKismetSignal::InteractableActivated {
                    tag: INTERACTABLE_LIARS_BERG_FUSE_BOX.to_string(),
                });
        }
    }

    pub(super) fn handle_boss_member_defeated(
        &mut self,
        boss_key: &'static str,
        pos: [f32; 3],
        doors: &mut DoorsState,
        defeated_boss_ids: &mut Vec<String>,
        unlocked_door_tags: &mut Vec<String>,
        loot_drop_positions: &mut Vec<[f32; 3]>,
    ) {
        // Multi-actor boss check (e.g. Boom AND Bewm must both be defeated).
        let any_alive = self
            .actors
            .iter()
            .any(|a| a.boss_key == Some(boss_key) && a.alive);
        if any_alive {
            return;
        }

        // Strict map isolation: optional Southern Shelf miniboss Midgemong only records on Ch2.
        if boss_key == southern_shelf::BOSS_ID_OPT_MIDGEMONG
            && self.mode != MapMode::Chapter2SouthernShelf
        {
            return;
        }

        if !self.save.record_boss_defeated(boss_key) {
            return;
        }
        if !defeated_boss_ids.iter().any(|b| b == boss_key) {
            defeated_boss_ids.push(boss_key.to_string());
        }
        if is_finite_vec3(pos) {
            loot_drop_positions.push(pos);
        }

        match boss_key {
            BOSS_ID_KNUCKLE_DRAGGER => {
                // Out-of-order anti-softlock: if Knuckle Dragger is defeated before the opening,
                // escort rendezvous, or eye-rip cutscene finishes, reconcile prerequisites so
                // picking up and returning Claptrap's eye can never deadlock (`UNVERIFIED`).
                let eye_already_returned = self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
                    || self.save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED)
                    || self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::Completed;
                if self.mode == MapMode::Chapter1Glacial {
                    if self.eye_rip_cutscene.is_some()
                        || !matches!(self.opening_phase, OpeningCinematicPhase::Complete)
                        || self.glacial_escort_stage != GlacialEscortStage::Completed
                        || !self.save.has_story_flag(FLAG_EYE_RIP_COMPLETED)
                    {
                        self.eye_rip_cutscene = None;
                        self.opening_phase = OpeningCinematicPhase::Complete;
                        self.wake_elapsed_sec = None;
                        self.glacial_escort_stage = GlacialEscortStage::Completed;
                        self.glacial_waiting_at_rendezvous = false;
                        self.pistol_cabinet_unlocked = true;
                        self.save.mark_story_flag(FLAG_HUD_BOOTED);
                        self.save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
                        self.save.advance_mission_objective(
                            MISSION_MY_FIRST_GUN,
                            "follow_claptrap",
                            1,
                            1,
                        );
                        self.ensure_pistol_cabinet_spawned();
                        if !eye_already_returned {
                            self.claptrap_blinded = true;
                            stamp_claptrap_blind_idle(&mut self.actors);
                        }
                    }
                    if self.save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED) {
                        doors.unlock_by_tag(DOOR_TAG_GLACIAL_GATE);
                        let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_GATE, true);
                        if !unlocked_door_tags
                            .iter()
                            .any(|t| t.eq_ignore_ascii_case(DOOR_TAG_GLACIAL_GATE))
                        {
                            unlocked_door_tags.push(DOOR_TAG_GLACIAL_GATE.to_string());
                        }
                    }
                    if self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::NotStarted
                    {
                        self.save.start_mission(MISSION_BLINDSIDED, true);
                    }
                }
                self.save.mark_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED);
                self.complete_single_objective(MISSION_BLINDSIDED, "defeat_knuckle_dragger");
                self.complete_single_objective(MISSION_MY_FIRST_GUN, "defeat_knuckle_dragger");
                self.ensure_claptrap_eye_spawned(pos);
                let title = self.ch1_mission_title();
                let completed_obj =
                    self.ch1_objective_label("defeat_knuckle_dragger", "Defeat Knuckle Dragger");
                self.trigger_mission_fanfare(
                    MissionFanfareKind::ObjectiveComplete,
                    &title,
                    Some(&completed_obj),
                );
                // UNVERIFIED: Knuckle Dragger defeated; recover Claptrap's eye objective cue.
                self.queue_dialog_with_event(
                    "Claptrap",
                    "Echo-Claptrap",
                    "",
                    DialogDelivery { is_echo: true, priority: 92, duration_sec: 3.6 },
                    Some(VO_EP1_EYE_RECOVERED),
                );
                self.pending_kismet_signals
                    .push(StoryKismetSignal::EnemyDefeated {
                        wave_tag: "knuckle_dragger_ambush".to_string(),
                    });
            }
            BOSS_ID_BOOM_BEWM => {
                self.save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
                if self.save.mission_status(MISSION_BEST_MINION_EVER) == MissionSaveStatus::Active {
                    self.complete_single_objective(MISSION_BEST_MINION_EVER, "defeat_boom_bewm");
                }
                if let Some(bertha) = self
                    .interactables
                    .items_mut()
                    .iter_mut()
                    .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_BIG_BERTHA_TURRET))
                {
                    bertha.health = 0.0;
                    bertha.state = StoryInteractableState::Destroyed;
                }
                doors.unlock_by_tag(DOOR_TAG_BOOM_BEWM_GATE);
                let _ = doors.set_open_by_tag(DOOR_TAG_BOOM_BEWM_GATE, true);
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: WWISE_SEQ_EP02_GATEFALL,
                    position_uu: pos,
                    gain: 0.90,
                    max_distance_uu: 6_000.0,
                });
                if !unlocked_door_tags
                    .iter()
                    .any(|t| t.eq_ignore_ascii_case(DOOR_TAG_BOOM_BEWM_GATE))
                {
                    unlocked_door_tags.push(DOOR_TAG_BOOM_BEWM_GATE.to_string());
                }
                self.activate_encounter_actors("captain_flynt_wave");
                self.trigger_mission_fanfare(
                    MissionFanfareKind::ObjectiveComplete,
                    "BEST MINION EVER",
                    Some("Defeat Boom & Bewm"),
                );
                self.pending_kismet_signals
                    .push(StoryKismetSignal::EnemyDefeated {
                        wave_tag: "boom_bewm_wave".to_string(),
                    });
            }
            BOSS_ID_CAPTAIN_FLYNT => {
                // Out-of-order anti-softlock: defeating Captain Flynt ahead of intermediate
                // Chapter 2 triggers monotonically unlocks prior barriers/gates so Southern Shelf
                // -> Three Horns Divide handoff never stalls (`UNVERIFIED`).
                self.save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
                self.save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
                self.save.mark_story_flag(FLAG_HAMMERLOCK_MET);
                self.save.record_boss_intro_shown(BOSS_ID_SIR_HAMMERLOCK);
                self.save.unlock_fast_travel("Station_LiarsBerg");
                self.save.record_boss_defeated(BOSS_ID_BOOM_BEWM);
                self.save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
                self.save.mark_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED);
                for tag in [
                    DOOR_TAG_LIARS_BERG_BARRIER,
                    DOOR_TAG_BOOM_BEWM_GATE,
                    DOOR_TAG_FLYNT_ELEVATOR,
                ] {
                    doors.unlock_by_tag(tag);
                    let _ = doors.set_open_by_tag(tag, true);
                    if !unlocked_door_tags
                        .iter()
                        .any(|t| t.eq_ignore_ascii_case(tag))
                    {
                        unlocked_door_tags.push(tag.to_string());
                    }
                }
                for actor in &mut self.actors {
                    if matches!(
                        actor.id.as_str(),
                        "liars_berg_bandit_1"
                            | "liars_berg_bandit_2"
                            | "liars_berg_bandit_3"
                            | "boom"
                            | "bewm"
                    ) && (actor.alive || actor.visible)
                    {
                        actor.alive = false;
                        actor.visible = false;
                        actor.health = 0.0;
                        actor.shield = 0.0;
                    }
                }
                if let Some(fb) = self
                    .interactables
                    .items_mut()
                    .iter_mut()
                    .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_LIARS_BERG_FUSE_BOX))
                {
                    fb.health = 0.0;
                    fb.state = StoryInteractableState::Destroyed;
                }
                if let Some(bertha) = self
                    .interactables
                    .items_mut()
                    .iter_mut()
                    .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_BIG_BERTHA_TURRET))
                {
                    bertha.health = 0.0;
                    bertha.state = StoryInteractableState::Destroyed;
                }
                if let Some(lever) = self
                    .interactables
                    .items_mut()
                    .iter_mut()
                    .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_FLYNT_ELEVATOR_LEVER))
                {
                    lever.state = StoryInteractableState::Activated;
                }
                self.complete_single_objective(MISSION_BEST_MINION_EVER, "defeat_captain_flynt");
                self.save.complete_mission(MISSION_BEST_MINION_EVER);
                self.save.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED);
                self.save.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS);
                self.save.mark_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED);
                if is_finite_vec3(pos) {
                    // Captain Flynt drops a second celebratory boss loot drop beside the first
                    // (**UNVERIFIED** host reward).
                    loot_drop_positions.push([pos[0] + 45.0, pos[1] - 35.0, pos[2]]);
                }
                if let Some(ship_pos) = self.portal_position_for_destination("Ice_P")
                    && let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap")
                {
                    ct.set_move_target(anchor_yaw(
                        ship_pos,
                        self.spawn_yaw_rad,
                        [-110.0, -70.0, 0.0],
                    ));
                    ct.talk_timer_sec = NPC_TALK_ANIM_SEC;
                }
                self.trigger_mission_fanfare(
                    MissionFanfareKind::Completed,
                    "BEST MINION EVER",
                    Some("Board ship to Three Horns Divide"),
                );
                // UNVERIFIED: Captain Flynt defeated; board ship to Three Horns Divide cue.
                self.queue_dialog_with_event(
                    "Claptrap",
                    "Echo-Claptrap",
                    "",
                    DialogDelivery { is_echo: true, priority: 92, duration_sec: 3.5 },
                    Some(VO_EP2_FLYNT_DEFEAT),
                );
                self.pending_kismet_signals
                    .push(StoryKismetSignal::EnemyDefeated {
                        wave_tag: "captain_flynt_wave".to_string(),
                    });
            }
            southern_shelf::BOSS_ID_OPT_MIDGEMONG => {
                // Record persistent optional-encounter flag + boss defeat idempotently through
                // `SouthernShelfOptionalQuestState` (`UNVERIFIED` host stand-in); zero impact on
                // main-story mission progression.
                let opt = southern_shelf::SouthernShelfOptionalQuestState::from_save(&self.save);
                let _ = opt.sync_into_save(&mut self.save);
                if self.mission_fanfare.is_none() {
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::ObjectiveComplete,
                        "OPTIONAL ENCOUNTER",
                        Some("Midgemong defeated"),
                    );
                }
            }
            _ => {}
        }
    }

    pub(super) fn handle_encounter_member_defeated(&mut self, wave_tag: &'static str, pos: [f32; 3]) {
        match wave_tag {
            "liars_berg_wave" => {
                if self.save.mission_status(MISSION_CLEANING_UP_THE_BERG)
                    == MissionSaveStatus::Active
                {
                    let completed = self.save.advance_mission_objective(
                        MISSION_CLEANING_UP_THE_BERG,
                        "clear_liars_berg",
                        1u32,
                        LIARS_BERG_BANDIT_WAVE_COUNT,
                    );
                    if completed {
                        self.save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
                        self.save
                            .mark_mission_ready_to_turn_in(MISSION_CLEANING_UP_THE_BERG);
                        // Keep Claptrap blinded until the player actually completes Sir
                        // Hammerlock's eye-repair turn-in beat!
                        let _ = pos;
                        self.trigger_mission_fanfare(
                            MissionFanfareKind::ReadyToTurnIn,
                            "CLEANING UP THE BERG",
                            Some("Turn in to Sir Hammerlock"),
                        );
                    }
                }
            }
            "reiss_bandit_wave" => {
                let remaining = self
                    .actors
                    .iter()
                    .any(|a| a.encounter_tag == Some("reiss_bandit_wave") && a.alive);
                if !remaining {
                    self.ensure_reiss_power_core_spawned(pos);
                    self.complete_single_objective(
                        MISSION_ROAD_TO_SANCTUARY,
                        "rescue_corporal_reiss",
                    );
                    if self.save.mark_story_flag(FLAG_REISS_BANDITS_DEFEATED) {
                        self.trigger_mission_fanfare(
                            MissionFanfareKind::ObjectiveComplete,
                            "THE ROAD TO SANCTUARY",
                            Some("Recover Sanctuary Power Core"),
                        );
                        // UNVERIFIED: Reiss ambush cleared; Power Core recovery cues.
                        self.queue_dialog_with_event(
                            "Corporal Reiss",
                            "Echo-Generic",
                            "",
                            DialogDelivery { is_echo: true, priority: 90, duration_sec: 3.2 },
                            Some(VO_EP3_REISS_BANDITS_CLEARED),
                        );
                        self.queue_dialog_with_event(
                            "Scooter",
                            "Echo-Scooter",
                            "",
                            DialogDelivery { is_echo: true, priority: 88, duration_sec: 3.0 },
                            Some(VO_EP3_REISS_BANDITS_CLEARED_SCOOTER),
                        );
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn complete_single_objective(&mut self, mission_id: &str, objective_id: &str) -> bool {
        self.save
            .advance_mission_objective(mission_id, objective_id, 1, 1)
    }

    pub(super) fn activate_encounter_actors(&mut self, wave_tag: &'static str) {
        for actor in &mut self.actors {
            if actor.encounter_tag == Some(wave_tag) {
                let defeated = actor
                    .boss_key
                    .is_some_and(|bk| self.save.is_boss_defeated(bk));
                if !defeated {
                    actor.visible = true;
                }
            }
        }
    }

    pub(super) fn pick_best_interact_candidate(
        &self,
        player_pos_uu: [f32; 3],
        player_forward_uu: [f32; 3],
    ) -> Option<InteractCandidate> {
        let max_r_sq = f64::from(STORY_INTERACT_RANGE_UU) * f64::from(STORY_INTERACT_RANGE_UU);
        let close_r_sq = INTERACT_CLOSE_PROXIMITY_UU * INTERACT_CLOSE_PROXIMITY_UU;
        let fwd_unit = normalize_vec3(player_forward_uu);

        let mut best: Option<(InteractCandidate, f64)> = None;

        // 1. Usable story interactables (`PowerSwitch`, `StoryPickupObject`, player-operable `CannonTurret`).
        for (idx, item) in self.interactables.items().iter().enumerate() {
            if !item.is_use_interactable() {
                continue;
            }
            if self.mode == MapMode::Chapter1Glacial
                && !self.pistol_cabinet_unlocked
                && (item.id.eq_ignore_ascii_case(INTERACTABLE_PISTOL_CABINET)
                    || item.id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_POWER_SWITCH))
            {
                continue;
            }
            if self.mode == MapMode::Chapter1Glacial
                && self.cooked_ch1_anchors.has_rendezvous_gates()
                && !(self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED))
                && item.id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_POWER_SWITCH)
            {
                continue;
            }
            if self.mode == MapMode::Chapter3ThreeHornsDivide
                && !self.has_chapter3_power_core_collected()
                && item.id.eq_ignore_ascii_case(INTERACTABLE_SANCTUARY_POWER_SOCKET)
            {
                continue;
            }
            let Some(score) =
                score_interact_target(player_pos_uu, fwd_unit, item.position_uu, max_r_sq, close_r_sq)
            else {
                continue;
            };
            if best.is_none_or(|(_, best_score)| score < best_score) {
                best = Some((InteractCandidate::StoryProp(idx), score));
            }
        }

        // 2. Friendly visible interactive NPCs.
        for (idx, actor) in self.actors.iter().enumerate() {
            if !actor.visible || actor.hostile || !actor.alive {
                continue;
            }
            if self.mode == MapMode::Chapter1Glacial
                && actor.id == "claptrap"
                && !self.claptrap_glacial_is_interactive()
            {
                continue;
            }
            if self.npc_interact_prompt(actor).is_none() {
                continue;
            }
            let target_pos = [
                actor.feet_pos_uu[0],
                actor.feet_pos_uu[1],
                actor.feet_pos_uu[2] + 0.5 * actor.archetype.capsule_height_uu(),
            ];
            let Some(score) =
                score_interact_target(player_pos_uu, fwd_unit, target_pos, max_r_sq, close_r_sq)
            else {
                continue;
            };
            if best.is_none_or(|(_, best_score)| score < best_score) {
                best = Some((InteractCandidate::Npc(idx), score));
            }
        }

        best.map(|(candidate, _)| candidate)
    }

    pub(super) fn resolve_interact_prompt(
        &self,
        player_pos_uu: [f32; 3],
        player_forward_uu: [f32; 3],
        portal_prompt: Option<String>,
    ) -> Option<String> {
        match self.pick_best_interact_candidate(player_pos_uu, player_forward_uu) {
            Some(InteractCandidate::StoryProp(idx)) => {
                self.interactables.items()[idx].prompt_text()
            }
            Some(InteractCandidate::Npc(idx)) => {
                let actor = &self.actors[idx];
                self.npc_interact_prompt(actor)
            }
            None => portal_prompt,
        }
    }

    pub(super) fn npc_interact_prompt(&self, actor: &ManagedStoryActor) -> Option<String> {
        match (self.mode, actor.id.as_str()) {
            (MapMode::Chapter1Glacial, "claptrap") => {
                if self.claptrap_glacial_is_interactive() {
                    Some("[E] Return Claptrap's Eye".to_string())
                } else {
                    None
                }
            }
            (MapMode::Chapter2SouthernShelf, "sir_hammerlock") => {
                match self.npc_marker_for(actor) {
                    Some(StoryNpcMarker::TurnIn) => {
                        Some("[E] Turn In: Cleaning Up the Berg".to_string())
                    }
                    Some(StoryNpcMarker::Available) => {
                        Some("[E] Accept: Best Minion Ever".to_string())
                    }
                    None => {
                        if self.chapter2_fur_collection_ready() {
                            Some("[E] Turn In: Fur Collection (Sir Hammerlock)".to_string())
                        } else if !self.chapter2_fur_quest_accepted()
                            && self.chapter2_fur_turn_in_choice().is_none()
                            && self.save.has_story_flag(FLAG_HAMMERLOCK_MET)
                        {
                            Some("[E] Accept: Fur Collection".to_string())
                        } else {
                            Some("[E] Talk to Sir Hammerlock".to_string())
                        }
                    }
                }
            }
            (MapMode::Chapter2SouthernShelf, "claptrap") => {
                if self.chapter2_fur_collection_ready() {
                    Some("[E] Turn In: Fur Collection (Claptrap)".to_string())
                } else {
                    Some("[E] Talk to Claptrap".to_string())
                }
            }
            (MapMode::Chapter3ThreeHornsDivide, "corporal_reiss") => {
                Some("[E] Talk to Corporal Reiss".to_string())
            }
            (MapMode::SanctuaryHub, id) => {
                if let Some(beat) = sanctuary::sanctuary_hub_tour_beat_for_npc(id)
                    && !self.is_sanctuary_hub_tour_beat_completed(beat.as_str())
                {
                    Some(format!(
                        "[E] Talk to {} ({})",
                        actor.display_name,
                        beat.label()
                    ))
                } else {
                    Some(format!("[E] Talk to {}", actor.display_name))
                }
            }
            _ => None,
        }
    }

    pub(super) fn npc_marker_for(&self, actor: &ManagedStoryActor) -> Option<StoryNpcMarker> {
        if actor.hostile || !actor.visible {
            return None;
        }
        match (self.mode, actor.id.as_str()) {
            (MapMode::Chapter1Glacial, "claptrap") => {
                if self.is_ready_to_return_claptrap_eye() {
                    Some(StoryNpcMarker::TurnIn)
                } else if !self.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap") {
                    Some(StoryNpcMarker::Available)
                } else {
                    None
                }
            }
            (MapMode::Chapter2SouthernShelf, "sir_hammerlock") => {
                let berg = self.save.mission_status(MISSION_CLEANING_UP_THE_BERG);
                let minion = self.save.mission_status(MISSION_BEST_MINION_EVER);
                if berg == MissionSaveStatus::ReadyToTurnIn {
                    Some(StoryNpcMarker::TurnIn)
                } else if berg == MissionSaveStatus::Completed
                    && minion == MissionSaveStatus::NotStarted
                {
                    Some(StoryNpcMarker::Available)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub(super) fn evaluate_active_director_camera(&self) -> Option<DirectorCameraState> {
        let cs = self.eye_rip_cutscene?;
        if let Some(ref m) = self.cooked_eye_rip_matinee {
            return m.director_camera_at(cs.elapsed_sec);
        }
        // Clean synthetic fallback framing `cs.anchor_pos_uu` for headless tests without a `.upk`.
        let yaw_f64 = f64::from(cs.anchor_yaw_rad);
        let cam_loc = [
            (f64::from(cs.anchor_pos_uu[0]) + cos_f64(yaw_f64) * 260.0) as f32,
            (f64::from(cs.anchor_pos_uu[1]) + sin_f64(yaw_f64) * 260.0) as f32,
            cs.anchor_pos_uu[2] + 95.0,
        ];
        let look_yaw = yaw_toward_f32(cam_loc, cs.anchor_pos_uu, cs.anchor_yaw_rad + std::f32::consts::PI);
        let yaw_units = (f64::from(look_yaw) * 65536.0 / std::f64::consts::TAU) as i32;
        let fade_alpha = (1.0 - cs.elapsed_sec / 0.5).clamp(0.0, 1.0);
        Some(DirectorCameraState {
            view_target: matinee_camera_sentinel_obj_ref()?,
            camera_group: match cs.active_camera_index {
                0 => "Camera".to_string(),
                1 => "Camera2".to_string(),
                _ => "Camera3".to_string(),
            },
            transition_time: 0.0,
            location: cam_loc,
            rotation: Rotator::new(-1820, yaw_units, 0),
            fov_angle_deg: Some(if cs.active_camera_index == 0 { 70.0 } else { 50.0 }),
            fade_alpha: Some(fade_alpha),
            color_scale: self.active_eye_rip_color_scale(),
        })
    }

    pub(super) fn build_actor_poses(&self) -> Vec<EarlyCampaignActorPose> {
        let aggro_sq = f64::from(ENEMY_AGGRO_RANGE_UU) * f64::from(ENEMY_AGGRO_RANGE_UU);
        let eye_rip_ct_cinematic_visible = self.eye_rip_cutscene.is_some_and(|cs| {
            if cs.live_claptrap_handed_off {
                false
            } else if let Some(ref m) = self.cooked_eye_rip_matinee {
                m.claptrap_pose_at(cs.elapsed_sec).2
            } else {
                cs.elapsed_sec < 10.5
            }
        });
        let mut poses: Vec<EarlyCampaignActorPose> = self
            .actors
            .iter()
            .filter(|a| {
                if !a.visible {
                    return false;
                }
                if self.hostiles_delegated_to_world_director && a.hostile {
                    return false;
                }
                // Hide live gameplay Claptrap ONLY while cinematic Matinee Claptrap is visible
                // (`0.0..10.5 s`); the moment `VisibilityTrack` hides Matinee Claptrap at `10.5 s`,
                // live `"claptrap"` immediately unhides at the committed final Matinee pose.
                // Live combat boss `"knuckle_dragger"` stays hidden for the entire cutscene.
                if self.eye_rip_cutscene.is_some()
                    && (a.id == "knuckle_dragger"
                        || (a.id == "claptrap" && eye_rip_ct_cinematic_visible))
                {
                    return false;
                }
                true
            })
            .map(|a| {
                let mut pose = a.to_pose(self.npc_marker_for(a));
                if a.alive
                    && self.active_boss_intro_key == Some(a.id.as_str())
                    && a.archetype == StoryActorArchetype::BossKnuckleDragger
                {
                    // The title pose never advances or replaces the paused combat state.
                    pose.anim_role = StoryAnimRole::TitleCard;
                    pose.anim_time_sec = crate::overlay::boss_title_pose_time(self.boss_intro.progress());
                    if let Some(player_pos) = self.last_player_pos_uu {
                        pose.yaw_rad = yaw_toward_f32(a.feet_pos_uu, player_pos, pose.yaw_rad);
                    }
                } else if a.alive
                    && a.hostile
                    && self.active_boss_intro_key.is_some()
                    && let Some(player_pos) = self.last_player_pos_uu
                    && (self.active_boss_intro_key == a.boss_key
                        || dist_sq_f64(a.feet_pos_uu, player_pos).is_some_and(|d2| d2 <= aggro_sq))
                {
                    pose.yaw_rad = yaw_toward_f32(a.feet_pos_uu, player_pos, pose.yaw_rad);
                }
                pose
            })
            .collect();

        if let Some(cs) = self.eye_rip_cutscene {
            let (ct_pos, ct_yaw, ct_visible, ct_anim_t) =
                if let Some(ref m) = self.cooked_eye_rip_matinee {
                    m.claptrap_pose_at(cs.elapsed_sec)
                } else {
                    (
                        cs.anchor_pos_uu,
                        cs.anchor_yaw_rad,
                        cs.elapsed_sec < 10.5,
                        (cs.elapsed_sec - 0.5).max(0.0),
                    )
                };
            if ct_visible && !cs.live_claptrap_handed_off {
                poses.push(EarlyCampaignActorPose {
                    id: "claptrap".to_string(),
                    archetype: StoryActorArchetype::Claptrap,
                    display_name: StoryActorArchetype::Claptrap.display_name().to_string(),
                    feet_pos_uu: ct_pos,
                    yaw_rad: ct_yaw,
                    anim_role: StoryAnimRole::EyeRipVictim,
                    anim_time_sec: ct_anim_t,
                    hostile: false,
                    is_boss: false,
                    level: 1,
                    health: 100.0,
                    max_health: 100.0,
                    shield: 0.0,
                    max_shield: 0.0,
                    alive: true,
                    mission_giver_marker: None,
                    matinee_driven: true,
                    suppress_boss_bar: false,
                });
            }

            let (kd_pos, kd_yaw, kd_visible, kd_anim_t) =
                if let Some(ref m) = self.cooked_eye_rip_matinee {
                    m.bullymong_pose_at(cs.elapsed_sec)
                } else {
                    (
                        cs.anchor_pos_uu,
                        cs.anchor_yaw_rad,
                        cs.elapsed_sec < 11.5,
                        (cs.elapsed_sec - 0.5).max(0.0),
                    )
                };
            if kd_visible {
                poses.push(EarlyCampaignActorPose {
                    id: "eye_rip_knuckle_dragger_prop".to_string(),
                    archetype: StoryActorArchetype::BossKnuckleDragger,
                    display_name: StoryActorArchetype::BossKnuckleDragger
                        .display_name()
                        .to_string(),
                    feet_pos_uu: kd_pos,
                    yaw_rad: kd_yaw,
                    anim_role: StoryAnimRole::EyeRip,
                    anim_time_sec: kd_anim_t,
                    hostile: false,
                    is_boss: false,
                    level: 2,
                    health: 0.0,
                    max_health: 0.0,
                    shield: 0.0,
                    max_shield: 0.0,
                    alive: true,
                    mission_giver_marker: None,
                    matinee_driven: true,
                    suppress_boss_bar: true,
                });
            }
        }

        poses
    }

    pub(super) fn compute_active_waypoint(&self) -> Option<[f32; 3]> {
        match self.mode {
            MapMode::Chapter1Glacial => {
                let got_gun = self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
                let eye_returned = self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
                    || self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::Completed;
                if eye_returned {
                    return self.portal_position_for_destination("SouthernShelf_P");
                }
                if !got_gun {
                    if !self.pistol_cabinet_unlocked
                        || !self.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap")
                    {
                        return self.actor_position("claptrap");
                    }
                    return self
                        .interactables
                        .get_by_id(INTERACTABLE_PISTOL_CABINET)
                        .map(|it| it.position_uu);
                }
                if !self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED) {
                    return self
                        .actor_position("claptrap")
                        .or_else(|| {
                            self.interactables
                                .get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH)
                                .map(|it| it.position_uu)
                        });
                }
                if !self.save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER) {
                    return self.actor_position("knuckle_dragger");
                }
                if !self.save.has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP) {
                    return self
                        .interactables
                        .get_by_id(INTERACTABLE_CLAPTRAP_EYE)
                        .map(|it| it.position_uu);
                }
                self.actor_position("claptrap")
                    .or_else(|| self.portal_position_for_destination("SouthernShelf_P"))
            }
            MapMode::Chapter2SouthernShelf => {
                let berg = self.save.mission_status(MISSION_CLEANING_UP_THE_BERG);
                if berg == MissionSaveStatus::Active {
                    return self
                        .actors
                        .iter()
                        .find(|a| a.encounter_tag == Some("liars_berg_wave") && a.alive)
                        .map(|a| a.feet_pos_uu);
                }
                if berg == MissionSaveStatus::ReadyToTurnIn {
                    return self.actor_position("sir_hammerlock");
                }
                let minion = self.save.mission_status(MISSION_BEST_MINION_EVER);
                if minion == MissionSaveStatus::NotStarted {
                    return self.actor_position("sir_hammerlock");
                }
                if minion == MissionSaveStatus::Completed {
                    return self.portal_position_for_destination("Ice_P");
                }
                if !self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON) {
                    return self
                        .interactables
                        .get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX)
                        .map(|it| it.position_uu);
                }
                if !self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM) {
                    return self
                        .actors
                        .iter()
                        .find(|a| a.boss_key == Some(BOSS_ID_BOOM_BEWM) && a.alive)
                        .map(|a| a.feet_pos_uu);
                }
                if !self.save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT) {
                    return self.actor_position("captain_flynt");
                }
                self.portal_position_for_destination("Ice_P")
            }
            MapMode::Chapter3ThreeHornsDivide => {
                if self.save.mission_status(MISSION_ROAD_TO_SANCTUARY)
                    == MissionSaveStatus::Completed
                    || self.is_chapter3_gate_powered()
                {
                    return self.portal_position_for_destination("Sanctuary_P");
                }
                if !self.save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED) {
                    return self
                        .interactables
                        .get_by_id(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE)
                        .map(|it| it.position_uu);
                }
                if !self.save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED) {
                    return self
                        .actors
                        .iter()
                        .find(|a| a.encounter_tag == Some("reiss_bandit_wave") && a.alive)
                        .map(|a| a.feet_pos_uu)
                        .or_else(|| self.actor_position("corporal_reiss"));
                }
                if !self.has_chapter3_power_core_collected() {
                    return self
                        .interactables
                        .get_by_id(INTERACTABLE_REISS_POWER_CORE)
                        .map(|it| it.position_uu);
                }
                self.interactables
                    .get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET)
                    .map(|it| it.position_uu)
                    .or_else(|| self.portal_position_for_destination("Sanctuary_P"))
            }
            MapMode::SanctuaryHub | MapMode::Unknown => None,
        }
    }

    pub(super) fn build_mission_tracker(&self) -> Option<MissionTrackerState> {
        match self.mode {
            MapMode::Chapter1Glacial => {
                // Reveal one active objective at a time, matching Borderlands 2's sequential
                // mission tracker (`MY FIRST GUN` -> `BLINDSIDED` -> `Return Claptrap's eye`).
                let got_gun = self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
                let eye_returned = self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
                    || self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::Completed;
                let (tracker_title, active_line, turn_in) = if eye_returned {
                    let obj = if self.save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED) {
                        self.ch1_objective_label("travel_southern_shelf", "Travel to Southern Shelf")
                    } else {
                        "Follow Claptrap to the barge gate".to_string()
                    };
                    ("CLEANING UP THE BERG".to_string(), obj, false)
                } else if !got_gun {
                    if !self.pistol_cabinet_unlocked
                        || !self.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap")
                    {
                        (
                            self.ch1_mission_title(),
                            self.ch1_objective_label("follow_claptrap", "Follow Claptrap"),
                            false,
                        )
                    } else if self.pistol_cabinet_doors_opened {
                        (
                            self.ch1_mission_title(),
                            "Pick up Basic Repeater".to_string(),
                            false,
                        )
                    } else {
                        (
                            self.ch1_mission_title(),
                            self.ch1_objective_label("loot_pistol", "Open cabinet"),
                            false,
                        )
                    }
                } else if !self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED) {
                    (
                        self.ch1_mission_title(),
                        self.ch1_objective_label("follow_claptrap", "Follow Claptrap"),
                        false,
                    )
                } else if !self.save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER) {
                    (
                        self.ch1_mission_title(),
                        self.ch1_objective_label("defeat_knuckle_dragger", "Defeat Knuckle Dragger"),
                        false,
                    )
                } else if !self.save.has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP) {
                    (
                        self.ch1_mission_title(),
                        self.ch1_objective_label("recover_claptrap_eye", "Recover Claptrap's eye"),
                        false,
                    )
                } else {
                    (
                        self.ch1_mission_title(),
                        self.ch1_objective_label("return_claptrap_eye", "Return Claptrap's eye"),
                        true,
                    )
                };
                let mut tracker = MissionTrackerState::new(
                    tracker_title,
                    vec![MissionTrackerLine::new(active_line, false, false)],
                );
                tracker.turn_in = turn_in;
                Some(tracker)
            }
            MapMode::Chapter2SouthernShelf => {
                let berg = self.save.mission_status(MISSION_CLEANING_UP_THE_BERG);
                if matches!(
                    berg,
                    MissionSaveStatus::Active | MissionSaveStatus::ReadyToTurnIn
                ) {
                    let kills = self.objective_count(MISSION_CLEANING_UP_THE_BERG, "clear_liars_berg");
                    let cleared = berg == MissionSaveStatus::ReadyToTurnIn;
                    let line = if cleared {
                        MissionTrackerLine::new("Return to Sir Hammerlock", false, false)
                    } else {
                        MissionTrackerLine::new(
                            format!(
                                "Clear Bandits at Liar's Berg ({kills}/{LIARS_BERG_BANDIT_WAVE_COUNT})"
                            ),
                            false,
                            false,
                        )
                    };
                    let mut tracker = MissionTrackerState::new("CLEANING UP THE BERG", vec![line]);
                    tracker.turn_in = cleared;
                    return Some(tracker);
                }

                let minion = self.save.mission_status(MISSION_BEST_MINION_EVER);
                let active_line = if minion == MissionSaveStatus::NotStarted {
                    "Speak with Sir Hammerlock"
                } else if minion == MissionSaveStatus::Completed {
                    "Travel to Three Horns Divide"
                } else if !self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON) {
                    "Destroy electric fence fuse box"
                } else if !self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM) {
                    "Defeat Boom & Bewm"
                } else if !self.save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT) {
                    "Defeat Captain Flynt"
                } else {
                    "Travel to Three Horns Divide"
                };
                Some(MissionTrackerState::new(
                    "BEST MINION EVER",
                    vec![MissionTrackerLine::new(active_line, false, false)],
                ))
            }
            MapMode::Chapter3ThreeHornsDivide => {
                let done = self.is_chapter3_gate_powered();
                let active_line = if done {
                    "Enter Sanctuary"
                } else if !self.save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED) {
                    "Activate Catch-A-Ride station"
                } else if !self.save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED) {
                    "Rescue Corporal Reiss from bandits"
                } else if !self.has_chapter3_power_core_collected() {
                    "Recover Sanctuary Power Core"
                } else {
                    "Install Power Core at Sanctuary Gate"
                };
                Some(MissionTrackerState::new(
                    "THE ROAD TO SANCTUARY",
                    vec![MissionTrackerLine::new(active_line, false, false)],
                ))
            }
            MapMode::SanctuaryHub | MapMode::Unknown => None,
        }
    }

    pub(super) fn build_travel_target(&self, req: &LevelTravelRequest) -> EarlyCampaignTravelTarget {
        let mut next_save = self.save.clone();
        let dest_mode = MapMode::from_map_name(&req.destination_map);
        let next_chapter = match dest_mode.canonical_chapter() {
            Some(ch) if ch > next_save.chapter => ch,
            _ => next_save.chapter,
        };
        let dest_station = {
            let trimmed = req.destination_spawn_tag.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        };
        next_save.set_chapter_and_map(next_chapter, &req.destination_map, dest_station.as_deref());
        if dest_mode == MapMode::SanctuaryHub {
            next_save.new_game_intro_completed = true;
            next_save.unlock_fast_travel("Station_Sanctuary");
        }
        next_save.sanitize();
        let serialized_campaign_kv = encode_campaign_kv(&next_save);

        EarlyCampaignTravelTarget {
            portal_id: req.portal_id.clone(),
            destination_map: req.destination_map.clone(),
            destination_station: dest_station,
            campaign_save: next_save,
            serialized_campaign_kv,
        }
    }

    pub fn actor_position(&self, id: &str) -> Option<[f32; 3]> {
        self.actors
            .iter()
            .find(|a| a.id == id && a.visible)
            .map(|a| a.feet_pos_uu)
    }

    pub(super) fn portal_position_for_destination(&self, dest_map: &str) -> Option<[f32; 3]> {
        self.portals
            .portals()
            .iter()
            .find(|p| p.destination_map.eq_ignore_ascii_case(dest_map))
            .map(|p| p.position)
    }

    pub fn has_completed_objective(&self, mission_id: &str, objective_id: &str) -> bool {
        self.save.mission_progress.get(mission_id).is_some_and(|r| {
            r.completed_objectives
                .iter()
                .any(|o| o.eq_ignore_ascii_case(objective_id))
        })
    }

    pub(super) fn objective_count(&self, mission_id: &str, objective_id: &str) -> u32 {
        self.save
            .mission_progress
            .get(mission_id)
            .and_then(|r| r.objective_counts.get(objective_id))
            .copied()
            .unwrap_or(0)
    }

}

/// Normalizes a dialogue speaker label (stripping honorifics/titles like `"Sir "`, `"Dr. "`,
/// `"Captain "`, `"Corporal "`, `"Crazy "`, `"Mad "`, `"Patricia "`, punctuation, and spaces)
/// into a lowercase lookup key for actor-presence & 3D spatial VO resolution (`UNVERIFIED`).
fn normalize_speaker_key(raw: &str) -> String {
    let mut s = raw.trim().to_ascii_lowercase();
    for prefix in [
        "sir ",
        "dr. ",
        "dr ",
        "doctor ",
        "captain ",
        "corporal ",
        "cpl. ",
        "cpl ",
        "lt. ",
        "lt ",
        "lieutenant ",
        "crazy ",
        "mad ",
        "patricia ",
        "echo-",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start().to_string();
        }
    }
    s.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}
