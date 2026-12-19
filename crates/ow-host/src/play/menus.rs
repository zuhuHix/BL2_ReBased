//! Front-end menu, save/load, pause, fast-travel, vendor, and status-menu sync for [`PlayWorld`].
//! Extracted from `play.rs` without behaviour change (AI-assisted (Antigravity / Gemini 4 Neon)).

use super::*;

impl PlayWorld {
    /// Exports live `PlayWorld` progression, wallet, ammo pools, skills, Sanctuary mission status,
    /// backpack capacity, active weapon slot, and visited teleporters into an `OWSV` v1
    /// [`PlayerSaveGame`] snapshot (lane WAB-INT, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** host stand-in).
    pub fn export_host_save(&self, slot_id: u32, map_name: &str) -> PlayerSaveGame {
        let level = self
            .sanctuary_mission
            .as_ref()
            .map(|m| m.to_mission_log_view().player_level)
            .unwrap_or(self.player_level)
            .max(self.player_level)
            .clamp(MIN_LEVEL, MAX_LEVEL);
        let experience = self.player_experience.max(0);
        let character_class = match self.front_end_menu.selected_class {
            VaultHunterClass::Siren => "GD_Siren.Character.CharClass_Siren",
            VaultHunterClass::Commando => "GD_Soldier.Character.CharClass_Soldier",
            VaultHunterClass::Gunzerker => "GD_Mercenary.Character.CharClass_Mercenary",
            VaultHunterClass::Assassin => "GD_Assassin.Character.CharClass_Assassin",
            VaultHunterClass::Mechromancer => "GD_Tulip_Mechromancer.Character.CharClass_Mechromancer",
            VaultHunterClass::Psycho => "GD_Lilac_Psycho.Character.CharClass_Psycho",
        };
        let mut save = PlayerSaveGame::new(slot_id);
        save.schema_version = HOST_SESSION_VERSION;
        save.character.character_class = character_class.to_string();
        save.character.character_name =
            self.front_end_menu.selected_class.display_name().to_string();
        save.character.level = level;
        save.character.experience = experience;
        save.character.skill_points_unspent = self.saved_skill_points_unspent;
        save.character.head_customization.clear();
        save.character.skin_customization.clear();
        save.wallet.money = self.player_money;
        save.wallet.eridium = self.player_eridium;
        save.wallet.seraph_crystals = 0;
        save.wallet.torgue_tokens = 0;
        save.ammo_pools = AMMO_POOL_KEYS
            .iter()
            .enumerate()
            .map(|(i, key)| {
                let cap = self.ammo_caps[i].max(0) as u32;
                let cur = (self.ammo_reserves[i].max(0) as u32).min(cap);
                SaveAmmoPool::new(*key, cur, cap, 0)
            })
            .collect();
        save.skills = self.saved_skill_allocations.clone();
        if let Some((stage, tracked)) = self
            .sanctuary_mission
            .as_ref()
            .map(|m| (m.stage(), m.tracked()))
            .or(self.saved_sanctuary_mission_state)
        {
            let (status, objective_progress) = match stage {
                SanctuaryFireMissionStage::NotStarted => (SaveMissionStatus::NotStarted, vec![0, 0]),
                SanctuaryFireMissionStage::GoToRange => (SaveMissionStatus::Active, vec![0, 0]),
                SanctuaryFireMissionStage::KillTargetWithFire => (SaveMissionStatus::Active, vec![1, 0]),
                SanctuaryFireMissionStage::ReadyToTurnIn => (SaveMissionStatus::ReadyToTurnIn, vec![1, 1]),
                SanctuaryFireMissionStage::Complete => (SaveMissionStatus::Complete, vec![1, 1]),
            };
            let mut rec = SaveMissionRecord::default();
            rec.mission_path = SANCTUARY_FIRE_MISSION_PATH.to_string();
            rec.status = status;
            rec.objective_progress = objective_progress;
            rec.active_tracked = tracked;
            save.missions.push(rec);
        }
        // Persist completed data-driven CampaignMissionRunner IDs without duplicating Sanctuary Fire Mission
        // (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
        for completed_id in self.campaign_missions.export_completed_ids() {
            if completed_id.eq_ignore_ascii_case("rock_paper_genocide_fire")
                && save
                    .missions
                    .iter()
                    .any(|m| m.mission_path.eq_ignore_ascii_case(SANCTUARY_FIRE_MISSION_PATH))
            {
                continue;
            }
            if !save
                .missions
                .iter()
                .any(|m| m.mission_path.eq_ignore_ascii_case(&completed_id))
            {
                let mut rec = SaveMissionRecord::default();
                rec.mission_path = completed_id;
                rec.status = SaveMissionStatus::Complete;
                save.missions.push(rec);
            }
        }
        let clean_map = map_name.trim();
        let last_map_name = if clean_map.is_empty() {
            self.map_label.clone()
        } else {
            clean_map.to_string()
        };
        let active_weapon_slot = self
            .loadout
            .as_ref()
            .map_or(0u8, |l| l.active_index().min(3) as u8);
        let raw_play_time = self.saved_play_time_offset_sec + f64::from(self.sim_time_sec.max(0.0));
        let play_time_seconds = if raw_play_time.is_finite() && raw_play_time >= 0.0 {
            raw_play_time
        } else {
            0.0
        };
        save.world.last_map_name = last_map_name;
        save.world.last_travel_station = self.last_travel_station.clone();
        save.world.visited_teleporters = self.visited_teleporters.clone();
        save.world.playthrough_index = 0;
        save.world.backpack_capacity = self.inventory.capacity() as u32;
        save.world.active_weapon_slot = active_weapon_slot;
        save.world.play_time_seconds = play_time_seconds;
        save.world.badass_rank = 0;
        save.world.badass_tokens = 0;
        // Persist opening-campaign progression (`OWCM`, lane STORY-C3, AI-assisted
        // (Antigravity / Gemini 4 Neon); UNVERIFIED host stand-in).
        if let Some(ec) = self.early_campaign.as_ref() {
            save.campaign = ec.save_state().clone();
        } else if let Some(ref camp) = self.saved_campaign_state {
            save.campaign = camp.clone();
        }
        if !save.campaign.is_default_empty()
            && !save.world.last_map_name.is_empty()
            && !is_front_end_menu_map(&save.world.last_map_name)
        {
            save.campaign.current_map = save.world.last_map_name.clone();
        }
        save.normalize_for_load();
        save
    }

    /// Restores `PlayWorld` progression, wallet, ammo pools, skills, Sanctuary mission status,
    /// backpack capacity, active weapon slot, and visited teleporters from an `OWSV` v1
    /// [`PlayerSaveGame`] following [`PlayerSaveGame::canonical_load_order`] (lane WAB-INT,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub fn import_host_save(&mut self, save: &PlayerSaveGame) {
        let had_campaign_profile = self.campaign_start_profile.is_some();
        let mut normalized = save.clone();
        normalized.normalize_for_load();
        for stage in PlayerSaveGame::canonical_load_order() {
            match stage {
                LoadStage::IdentityAndLevel => {
                    let raw_cls = normalized.character.character_class.trim();
                    let matched_cls = VaultHunterClass::ALL
                        .iter()
                        .copied()
                        .find(|c| {
                            c.character_class_path().eq_ignore_ascii_case(raw_cls)
                                || c.class_title().eq_ignore_ascii_case(raw_cls)
                                || c.display_name().eq_ignore_ascii_case(raw_cls)
                        })
                        .or_else(|| {
                            use ow_save::bl2_sav::CharacterClass;
                            match CharacterClass::from_player_class_path(raw_cls) {
                                CharacterClass::Siren => Some(VaultHunterClass::Siren),
                                CharacterClass::Soldier => Some(VaultHunterClass::Commando),
                                CharacterClass::Mercenary => Some(VaultHunterClass::Gunzerker),
                                CharacterClass::Assassin => Some(VaultHunterClass::Assassin),
                                CharacterClass::Mechromancer => Some(VaultHunterClass::Mechromancer),
                                CharacterClass::Psycho => Some(VaultHunterClass::Psycho),
                                CharacterClass::Unknown => None,
                            }
                        });
                    if let Some(cls) = matched_cls {
                        self.select_vault_hunter(cls);
                        self.pause_menu.class_icon =
                            Some(cls.player_list_class_icon_url().to_string());
                    }
                    self.player_level = normalized.character.level.clamp(MIN_LEVEL, MAX_LEVEL);
                    self.player_experience = normalized.character.experience.max(0);
                    self.saved_skill_points_unspent = normalized.character.skill_points_unspent;
                    if let Some(director) = self.world_encounters.as_mut() {
                        director.set_enemy_level(self.player_level.max(1));
                    }
                    self.sync_skill_runtime_profile();
                    if let Some(mission) = self.sanctuary_mission.as_mut() {
                        let xp_pct = ((self.player_experience.rem_euclid(1000)) / 10) as u8;
                        mission.set_player_progression(self.player_level, xp_pct);
                    }
                    if let Some(hud) = self.last_hud.as_mut() {
                        hud.exp_level = Some(self.player_level as i32);
                    }
                }
                LoadStage::WalletAndSdu => {
                    self.player_money = normalized.wallet.money;
                    self.player_eridium = normalized.wallet.eridium;
                    if normalized.world.backpack_capacity > 0 {
                        let cap = (normalized.world.backpack_capacity as usize)
                            .clamp(DEFAULT_BACKPACK_CAPACITY, MAX_BACKPACK_CAPACITY);
                        if cap > self.inventory.capacity() {
                            let _ = self.inventory.upgrade_capacity(cap - self.inventory.capacity());
                        } else {
                            self.inventory.capacity = cap;
                        }
                    }
                }
                LoadStage::Skills => {
                    self.saved_skill_allocations = normalized.skills.clone();
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        bridge.set_skill_allocations_to_ui(
                            self.player_level,
                            self.saved_skill_allocations.clone(),
                        );
                    }
                }
                LoadStage::EquippedAndBackpackItems => {
                    let target_slot = usize::from(normalized.world.active_weapon_slot);
                    if let Some(loadout) = self.loadout.as_mut()
                        && target_slot < loadout.len()
                    {
                        loadout.select_key((target_slot + 1) as u8);
                        if let Some(slot) = loadout.active_slot() {
                            self.gun = slot.gun.clone();
                            self.pending_gun_swap = Some(slot.gun.clone());
                        }
                        self.sync_ads_weapon_optic();
                    }
                }
                LoadStage::AmmoPools => {
                    for pool in &normalized.ammo_pools {
                        if let Some((idx, fam)) = ammo_pool_key_index(&pool.pool_key) {
                            let cap = pool.max.min(i32::MAX as u32) as i32;
                            let cur = pool.current.min(pool.max).min(i32::MAX as u32) as i32;
                            if cap > 0 {
                                self.ammo_caps[idx] = cap;
                            }
                            self.ammo_reserves[idx] = cur.clamp(0, self.ammo_caps[idx]);
                            self.apply_ammo_reserve_to_loadout(fam);
                        }
                    }
                }
                LoadStage::MissionsAndObjectives => {
                    if let Some(rec) = normalized
                        .missions
                        .iter()
                        .find(|m| m.mission_path.eq_ignore_ascii_case(SANCTUARY_FIRE_MISSION_PATH))
                    {
                        let stage = match rec.status {
                            SaveMissionStatus::NotStarted => SanctuaryFireMissionStage::NotStarted,
                            SaveMissionStatus::Active => {
                                if rec.objective_progress.first().copied().unwrap_or(0) >= 1 {
                                    SanctuaryFireMissionStage::KillTargetWithFire
                                } else {
                                    SanctuaryFireMissionStage::GoToRange
                                }
                            }
                            SaveMissionStatus::ReadyToTurnIn => SanctuaryFireMissionStage::ReadyToTurnIn,
                            SaveMissionStatus::Complete => SanctuaryFireMissionStage::Complete,
                        };
                        self.saved_sanctuary_mission_state = Some((stage, rec.active_tracked));
                        if let Some(mission) = self.sanctuary_mission.as_mut() {
                            mission.force_stage(stage);
                            mission.set_tracked(rec.active_tracked);
                        }
                    }
                    // Restore completed campaign missions from both OWSV and imported PC BL2 `.sav` paths
                    // (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
                    let completed_campaign_ids: Vec<String> = normalized
                        .missions
                        .iter()
                        .filter(|m| m.status == SaveMissionStatus::Complete)
                        .filter_map(|m| {
                            let path = m.mission_path.trim();
                            self.campaign_missions
                                .missions()
                                .iter()
                                .find(|def| {
                                    def.id.eq_ignore_ascii_case(path)
                                        || def
                                            .package_object_path
                                            .as_deref()
                                            .is_some_and(|p| p.eq_ignore_ascii_case(path))
                                })
                                .map(|def| def.id.clone())
                        })
                        .collect();
                    if !completed_campaign_ids.is_empty() {
                        self.campaign_missions.import_completed_ids(&completed_campaign_ids);
                    }
                }
                LoadStage::WorldAndTeleporters => {
                    if !normalized.world.visited_teleporters.is_empty() {
                        self.visited_teleporters = normalized.world.visited_teleporters.clone();
                    }
                    if !normalized.world.last_travel_station.trim().is_empty() {
                        self.last_travel_station = normalized.world.last_travel_station.clone();
                    }
                    if normalized.world.play_time_seconds.is_finite()
                        && normalized.world.play_time_seconds >= 0.0
                    {
                        self.saved_play_time_offset_sec = normalized.world.play_time_seconds;
                    }
                    // Restore opening-campaign progression (`OWCM`, lane STORY-C3, AI-assisted
                    // (Antigravity / Gemini 4 Neon); UNVERIFIED host stand-in).
                    if !normalized.campaign.is_default_empty() {
                        self.saved_campaign_state = Some(normalized.campaign.clone());
                        if self.early_campaign.is_some() {
                            self.rebuild_early_campaign_for_current_map();
                        }
                    }
                }
            }
        }
        // Reconcile `campaign_start_profile` with the imported save (lane PARITY-WIRE, UNVERIFIED):
        // - A fresh opening New Game handoff from `Menumap_P` -> `Glacial_P` keeps Chapter 1's Lv 1
        //   profile (`80 HP`, `0` shield, `0/0` grenades, `$0`, `0` Eridium).
        // - Any progressed / continued save clears `campaign_start_profile` and restores
        //   level-scaled vitals & grenades so a continued save is never pinned to Chapter 1 stats.
        let is_fresh_new_game_opening = normalized.character.level <= 1
            && normalized.character.experience == 0
            && normalized.wallet.money == 0
            && normalized.wallet.eridium == 0
            && normalized.campaign.chapter == ow_save::CampaignChapter::WindshearWaste
            && !normalized.campaign.new_game_intro_completed
            && !normalized
                .campaign
                .has_story_flag(ow_save::campaign::FLAG_FIRST_GUN_LOOTED);
        if is_fresh_new_game_opening {
            let opening_profile =
                crate::loadout::CampaignStartProfile::for_map(NEW_GAME_OPENING_MAP_NAME);
            self.apply_campaign_start_profile(&opening_profile);
        } else if had_campaign_profile {
            self.campaign_start_profile = None;
            self.melee_state = MeleeState::new(self.player_level.clamp(1, 80) as u8);
            let restored_hp = crate::loadout::bl2_player_max_health_for_level(self.player_level)
                .max(crate::hud_movie::PLAY_FALLBACK_HEALTH);
            self.host_max_health = restored_hp;
            self.host_health = restored_hp;
            self.host_base_max_shield = crate::hud_movie::PLAY_FALLBACK_SHIELD;
            let restored_shield = (self.host_base_max_shield
                * self.live_skill_mods.shield_capacity_multiplier())
            .max(1.0);
            self.host_max_shield = restored_shield;
            self.host_shield = restored_shield;
            self.sync_equipped_shield_base_stats(true);
            self.recompute_equipped_gear_stats(true);
            let default_grenades = crate::hud_movie::PLAY_FALLBACK_GRENADES;
            self.grenade_max = default_grenades;
            self.grenade_count = default_grenades;
            let g_i32 = i32::try_from(default_grenades).unwrap_or(3);
            self.inventory.set_grenades(g_i32, g_i32);
            if let Some(hud) = self.last_hud.as_mut() {
                hud.health = Some(self.host_health);
                hud.max_health = Some(self.host_max_health);
                hud.shield = Some(self.host_shield);
                hud.max_shield = Some(self.host_max_shield);
                hud.exp_level = Some(self.player_level as i32);
            }
        }
    }

    /// Populates `PlayWorld`'s Badass Rank / Challenges tab state from extracted `Startup.upk`
    /// `ChallengeDefinition` records via [`BadassRankTabView::with_extracted_challenges`]
    /// (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn with_extracted_challenges(
        mut self,
        defs: &[ow_assets::challenges::ExtractedChallengeDef],
    ) -> Self {
        self.set_extracted_challenges(defs);
        self
    }

    /// Updates `PlayWorld`'s Badass Rank / Challenges tab state from extracted `Startup.upk`
    /// `ChallengeDefinition` records and schedules a one-shot snapshot sync (Wave 2; **UNVERIFIED**).
    pub fn set_extracted_challenges(
        &mut self,
        defs: &[ow_assets::challenges::ExtractedChallengeDef],
    ) {
        let mut view = self.badass_rank_view.take().unwrap_or_default();
        view.with_extracted_challenges(defs);
        self.badass_rank_view = Some(view);
        self.badass_rank_revision = self.badass_rank_revision.wrapping_add(1);
    }

    /// Read-only view of the extracted Badass Rank / Challenges tab data, if populated.
    pub fn badass_rank_view(&self) -> Option<&BadassRankTabView> {
        self.badass_rank_view.as_ref()
    }

    /// Read-only view of the interactive Pause Menu state (Wave 2).
    pub fn pause_menu(&self) -> &PauseMenuState {
        &self.pause_menu
    }

    /// Queues a native Scaleform Vending Machine click directly (for host tests without a window).
    pub fn push_vendor_click(&mut self, action: VendorClickAction) {
        self.pending_vendor_clicks.push(action);
    }

    /// Queues a Pause Menu entry click directly (for host tests without a window).
    pub fn push_pause_click(&mut self, index: usize) {
        self.pending_pause_clicks.push(index);
    }

    /// Sets player credits balance directly (for synthetic host tests).
    pub fn set_player_money(&mut self, money: u32) {
        self.player_money = money;
    }

    /// Finds the nearest interactive [`crate::sanctuary_slice::NpcWorldMarker`] (`!` Available or `?` ReadyToTurnIn)
    /// within interaction distance (`350 uu`), skipping `rock_paper_genocide_fire` when `sanctuary_mission`
    /// already owns Marcus on `Sanctuary_P` (lane PHASE-BC-LIVE-WIRE, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub(super) fn nearest_campaign_npc_marker_in_range(
        &self,
    ) -> Option<crate::sanctuary_slice::NpcWorldMarker> {
        let pos = self.mover.location;
        if !pos.iter().all(|c| c.is_finite()) {
            return None;
        }
        let max_dist = f64::from(ow_mission::interactive::PLAYER_INTERACTION_DISTANCE);
        let markers = self.campaign_missions.npc_markers_for_map(&self.map_label);
        let mut best: Option<(crate::sanctuary_slice::NpcWorldMarker, f64)> = None;
        for marker in markers {
            if (self.sanctuary_mission.is_some() || is_sanctuary_map_label(&self.map_label))
                && marker.mission_id.eq_ignore_ascii_case("rock_paper_genocide_fire")
            {
                continue;
            }
            let dx = marker.location_uu[0] - pos[0];
            let dy = marker.location_uu[1] - pos[1];
            let dz = marker.location_uu[2] - pos[2];
            let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
            if dist.is_finite()
                && dist <= max_dist
                && best.as_ref().is_none_or(|(_, bd)| dist < *bd)
            {
                best = Some((marker, dist));
            }
        }
        best.map(|(m, _)| m)
    }

    /// Formats the `[E]` HUD interact prompt for a nearby campaign NPC `!` or `?` marker (`UNVERIFIED`).
    pub(super) fn campaign_npc_interact_prompt(&self) -> Option<String> {
        let marker = self.nearest_campaign_npc_marker_in_range()?;
        match marker.kind {
            crate::sanctuary_slice::NpcMarkerKind::AvailableExclamation => {
                Some(format!("[E] Talk to {} (!)", marker.npc_name))
            }
            crate::sanctuary_slice::NpcMarkerKind::TurnInQuestion => {
                Some(format!("[E] Turn In to {} (?)", marker.npc_name))
            }
        }
    }

    /// Handles `[E]` interaction with the nearest campaign NPC `!`/`?` marker: accepts an `Available`
    /// mission or turns in a `ReadyToTurnIn` mission, awarding XP/money/Eridium and surfacing dialog
    /// toasts as HUD notifications (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** host stand-in).
    pub(super) fn try_interact_campaign_npc_marker(&mut self) -> bool {
        let Some(marker) = self.nearest_campaign_npc_marker_in_range() else {
            return false;
        };
        match marker.kind {
            crate::sanctuary_slice::NpcMarkerKind::AvailableExclamation => {
                if let Some(toast) = self.campaign_missions.accept_mission(&marker.mission_id) {
                    let drained = self.campaign_missions.drain_dialog_toasts();
                    let display = drained.last().cloned().unwrap_or(toast);
                    self.push_audio_cue(PlayAudioCue::MissionAccept);
                    self.set_dialog_subtitle(
                        marker.npc_name,
                        display.clone(),
                        Self::DIALOG_SUBTITLE_DURATION_SEC,
                    );
                    self.set_status_toast(display);
                    return true;
                }
            }
            crate::sanctuary_slice::NpcMarkerKind::TurnInQuestion => {
                if let Some(payout) = self.campaign_missions.turn_in_mission(&marker.mission_id) {
                    self.player_money = self.player_money.saturating_add(payout.money);
                    self.player_eridium = self.player_eridium.saturating_add(payout.eridium);
                    if payout.xp > 0 {
                        self.award_player_xp(payout.xp);
                    }
                    let drained = self.campaign_missions.drain_dialog_toasts();
                    let display = drained.last().cloned().unwrap_or_else(|| {
                        format!(
                            "Mission Complete: {} (+{} XP, +${})",
                            payout.mission_title, payout.xp, payout.money
                        )
                    });
                    self.push_audio_cue(PlayAudioCue::MissionComplete);
                    self.set_dialog_subtitle(
                        marker.npc_name,
                        display.clone(),
                        Self::DIALOG_SUBTITLE_DURATION_SEC,
                    );
                    self.set_status_toast(display);
                    return true;
                }
            }
        }
        false
    }

    /// Attaches loaded Sanctuary Fast Travel stations and New-U respawn exit points
    /// (Wave 2 / W3-INTEGRATION-HOST, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn with_fast_travel_stations(mut self, stations: FastTravelStationsState) -> Self {
        if let Some(primary) = stations.primary_fast_travel() {
            self.rerez_station_loc = primary.location;
        }
        let respawn_station = stations
            .primary_fast_travel()
            .filter(|s| !s.exit_points.is_empty())
            .or_else(|| {
                stations
                    .stations()
                    .iter()
                    .find(|s| s.can_resurrect && !s.exit_points.is_empty())
            });
        if let Some(station) = respawn_station {
            let exits = station.exit_points.iter().map(|ep| {
                let yaw_ru = (f64::from(ep.yaw_deg) * 65536.0 / 360.0).round() as i32;
                crate::down::RespawnExitPoint::new(
                    [
                        f64::from(ep.location[0]),
                        f64::from(ep.location[1]),
                        f64::from(ep.location[2]),
                    ],
                    Rotator::new(0, frame::normalize_axis(yaw_ru), 0),
                )
            });
            self.host_down.set_respawn_exit_points(exits);
        }
        self.fast_travel_stations = stations;
        self
    }

    /// Read-only access to the attached Fast Travel stations & New-U respawn exit points.
    pub fn fast_travel_stations(&self) -> &FastTravelStationsState {
        &self.fast_travel_stations
    }

    /// Read-only access to the interactive Fast Travel menu state (Wave 2).
    pub fn fast_travel_menu(&self) -> &FastTravelMenuState {
        &self.fast_travel_menu
    }

    /// Queues a native Scaleform Fast Travel click action directly (for host tests without a window).
    pub fn push_fast_travel_action(&mut self, action: FastTravelAction) {
        self.pending_fast_travel_actions.push(action);
    }

    /// Most recent post-respawn `Reconstruction` cost notice emitted by `HostPlayDownRuntime`, if any.
    pub fn last_respawn_cost_notice(&self) -> Option<&RespawnCostNotice> {
        self.last_respawn_cost_notice.as_ref()
    }

    /// Live 3rd-person `Player_ReRez` Maya visual state during `RespawnStage::ReMaterializing`, or `None`.
    pub fn rerez_visual(&self) -> Option<RerezMayaVisual> {
        let RespawnStage::ReMaterializing {
            progress,
            camera_zoom_blend,
        } = self.host_down.respawn_stage()
        else {
            return None;
        };
        let p = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // Smooth levitation arch across `progress` `0.15..0.85` landing cleanly at `0.0` by `1.0`
        // (matching `14_real_rerez_at_station.png` & `14b_real_rerez_late.png`; UNVERIFIED).
        let levitation_z = if (0.15..=0.85).contains(&p) {
            let u = (p - 0.15) / 0.70;
            (sin_f64(f64::from(u) * std::f64::consts::PI) * 24.0) as f32
        } else {
            0.0
        };
        Some(RerezMayaVisual {
            location: [
                self.rerez_exit_loc[0],
                self.rerez_exit_loc[1],
                self.rerez_exit_loc[2] + levitation_z,
            ],
            yaw_rad: self.rerez_exit_yaw_rad,
            progress: p,
            camera_zoom_blend: if camera_zoom_blend.is_finite() {
                camera_zoom_blend.clamp(0.0, 1.0)
            } else {
                0.0
            },
        })
    }

    /// True while Maya is inside a New-U wormhole tunnel or 3rd-person `Player_ReRez` materialization.
    pub(super) fn is_in_respawn_cinematic(&self) -> bool {
        self.host_down.phase() == DownPhase::Respawning
            || matches!(
                self.host_down.respawn_stage(),
                RespawnStage::ReMaterializing { .. }
            )
            || self.fast_travel_tunnel_sec.is_some()
            || self.fast_travel_warp.is_active()
    }

    /// Opens the interactive Fast Travel menu populated with clean-room BL2 station names and
    /// active Sanctuary mission metadata (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED**).
    pub(super) fn open_fast_travel_menu(&mut self) {
        if self.inventory.is_open() {
            let _ = self.inventory.close();
        }
        if self.vendors.is_open() {
            let _ = self.vendors.close();
        }
        self.pause_menu.open = false;

        let mut sanctuary_missions = Vec::new();
        if let Some(mission) = self.sanctuary_mission.as_ref() {
            let icon = match mission.stage() {
                SanctuaryFireMissionStage::NotStarted => FastTravelMissionIcon::New,
                SanctuaryFireMissionStage::GoToRange | SanctuaryFireMissionStage::KillTargetWithFire => {
                    FastTravelMissionIcon::InProgressPlot
                }
                SanctuaryFireMissionStage::ReadyToTurnIn => FastTravelMissionIcon::TurnIn,
                SanctuaryFireMissionStage::Complete => FastTravelMissionIcon::None,
            };
            if mission.stage() != SanctuaryFireMissionStage::Complete {
                sanctuary_missions.push(FastTravelMissionEntry {
                    title: mission.mission_title().to_string(),
                    icon,
                });
            }
        }
        if sanctuary_missions.is_empty() {
            sanctuary_missions.push(FastTravelMissionEntry {
                title: "Plan B".to_string(),
                icon: FastTravelMissionIcon::InProgressPlot,
            });
        }

        // Clean-room discovered station catalog: prefer live installed BL2 maps discovered from
        // `CookedPCConsole` (`Startup.upk` + `*_P.upk`), falling back to clean-room station names
        // when no cooked directory was attached (`AGENTS.md` rule 1; UNVERIFIED list order).
        let locations: Vec<FastTravelLocationEntry> = if !self.installed_travel_destinations.is_empty() {
            self.installed_travel_destinations
                .iter()
                .map(|dest| {
                    let is_sanctuary = dest.map_package_name.eq_ignore_ascii_case("Sanctuary_P")
                        || dest.station_id.eq_ignore_ascii_case("Sanctuary");
                    FastTravelLocationEntry {
                        id: dest.station_id.clone(),
                        display_name: dest.display_name.clone(),
                        outpost_name: dest.map_package_name.clone(),
                        category: "Borderlands 2".to_string(),
                        is_current: dest.is_current_map,
                        is_waypoint: is_sanctuary && !sanctuary_missions.is_empty(),
                        missions: if is_sanctuary {
                            sanctuary_missions.clone()
                        } else {
                            Vec::new()
                        },
                    }
                })
                .collect()
        } else {
            vec![
                FastTravelLocationEntry {
                    id: "GD_FastTravelStations.GlacialIntro".to_string(),
                    display_name: "Claptrap's Place".to_string(),
                    outpost_name: "GlacialIntro".to_string(),
                    category: "Borderlands 2".to_string(),
                    is_current: false,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
                FastTravelLocationEntry {
                    id: "GD_FastTravelStations.SouthernShelf".to_string(),
                    display_name: "Southern Shelf".to_string(),
                    outpost_name: "SouthernShelf".to_string(),
                    category: "Borderlands 2".to_string(),
                    is_current: false,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
                FastTravelLocationEntry {
                    id: "GD_FastTravelStations.ThreeHornsDivide".to_string(),
                    display_name: "Three Horns Divide".to_string(),
                    outpost_name: "ThreeHornsDivide".to_string(),
                    category: "Borderlands 2".to_string(),
                    is_current: false,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
                FastTravelLocationEntry {
                    id: "GD_FastTravelStations.Sanctuary".to_string(),
                    display_name: "Sanctuary".to_string(),
                    outpost_name: "Sanctuary".to_string(),
                    category: "Borderlands 2".to_string(),
                    is_current: true,
                    is_waypoint: true,
                    missions: sanctuary_missions,
                },
            ]
        };
        let sanctuary_idx = locations
            .iter()
            .position(|l| l.is_current)
            .unwrap_or(0);

        self.fast_travel_menu = FastTravelMenuState {
            open: true,
            selected: sanctuary_idx,
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: "Borderlands 2".to_string(),
            locations,
            status_note: None,
        };
        self.push_audio_cue(PlayAudioCue::FastTravelOpen);
    }

    /// Executes a confirmed [`FastTravelAction`] from keyboard or `Bl2FastTravelMovieDriver` mouse input.
    pub(super) fn execute_fast_travel_action(&mut self, action: FastTravelAction) {
        match action {
            FastTravelAction::Travel {
                location_id,
                outpost_name,
                ..
            } => {
                let planned = if let Some(cooked) = self.cooked_dir.as_deref() {
                    match plan_fast_travel_transition(
                        &self.map_label,
                        &location_id,
                        &outpost_name,
                        cooked,
                    ) {
                        Ok(req) => Some(req),
                        Err(err) => {
                            self.fast_travel_menu.status_note = Some(err);
                            return;
                        }
                    }
                } else {
                    None
                };

                self.fast_travel_menu.open = false;
                self.fast_travel_menu.status_note = None;
                if self.vendors.is_open() {
                    let _ = self.vendors.close();
                }
                if self.inventory.is_open() {
                    let _ = self.inventory.close();
                }
                // Trigger cobalt-blue New-U hyperspace wormhole tunnel -> either cross-map handoff
                // via `FastTravelWarpState` (WG1) or 3rd-person `ReMaterializing` arrival at this
                // map's Fast Travel station with zero death fee (UNVERIFIED).
                self.pending_map_transition = None;
                if let Some(req) = planned.filter(|req| !req.is_same_map) {
                    let ft_dur = self.host_down.speed_mode().travel_tunnel_duration_sec();
                    self.fast_travel_warp.start_warp(req, ft_dur);
                    self.fast_travel_tunnel_sec = None;
                } else {
                    self.fast_travel_warp.cancel();
                    self.fast_travel_tunnel_sec = Some(0.0);
                }
                self.fast_travel_arrival_no_fee = true;
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.interact_held = false;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
            }
            FastTravelAction::AlreadyHere { .. } => {
                self.fast_travel_menu.status_note = Some("Already at this location".to_string());
            }
            FastTravelAction::ToggleSort(mode) => {
                let _ = self.fast_travel_menu.cycle_sort_mode();
                self.fast_travel_menu.sort_mode = mode;
                self.fast_travel_menu.status_note = None;
            }
            FastTravelAction::Close => {
                self.fast_travel_menu.open = false;
                self.fast_travel_menu.status_note = None;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
            }
        }
    }

    /// Selects the next round-robin respawn exit point from `FastTravelStationsState` when loaded,
    /// falling back cleanly to `(fallback_loc, fallback_rot)` for maps or synthetic tests without stations.
    pub(super) fn select_respawn_exit_pose(
        &mut self,
        fallback_loc: [f32; 3],
        fallback_rot: Rotator,
    ) -> ([f32; 3], [f32; 3], Rotator) {
        let station_loc = self
            .fast_travel_stations
            .primary_fast_travel()
            .map(|s| s.location)
            .unwrap_or(fallback_loc);
        if let Some((exit_loc, yaw_deg)) = self.fast_travel_stations.next_respawn_exit_point() {
            let yaw_ru = (f64::from(yaw_deg) * 65536.0 / 360.0).round() as i32;
            (station_loc, exit_loc, Rotator::new(0, frame::normalize_axis(yaw_ru), 0))
        } else if let Some(primary) = self.fast_travel_stations.primary_fast_travel() {
            let yaw_ru = 16384; // +90 deg outward from Sanctuary FastTravelStation_0
            (primary.location, fallback_loc, Rotator::new(0, yaw_ru, 0))
        } else {
            (station_loc, fallback_loc, fallback_rot)
        }
    }

    /// Teleports Maya to `(exit_loc, exit_rot)`, records active `ReMaterializing` station/exit framing,
    /// and settles onto floor collision cleanly.
    pub(super) fn teleport_to_rerez_exit(
        &mut self,
        station_loc: [f32; 3],
        exit_loc: [f32; 3],
        exit_rot: Rotator,
    ) {
        self.mover.params = self.standing_params;
        self.mover.location = [
            f64::from(exit_loc[0]),
            f64::from(exit_loc[1]),
            f64::from(exit_loc[2]),
        ];
        self.mover.velocity = ZERO;
        self.mover.physics = Physics::Falling;
        self.mover.view = Rotator::new(0, frame::normalize_axis(exit_rot.yaw), 0);
        self.mover.lift_out_of_solid(&self.world);
        self.prev_location = self.mover.location;
        self.prev_eye = self.mover.eye();
        self.rerez_station_loc = station_loc;
        self.rerez_exit_loc = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            self.mover.location[2] as f32,
        ];
        self.rerez_exit_yaw_rad =
            (f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
        self.stats.borrow_mut().end = self.mover.location;
    }

    /// Refills the 5 non-rocket / non-grenade ammo pools on station respawn using BL2's 32%
    /// `compute_respawn_ammo_refill(current, max)` rule (`docs/verification/COMBAT_DOWN_RESPAWN.md`;
    /// **UNVERIFIED** live). Launcher rockets (index 5) and grenades are excluded.
    pub(super) fn refill_respawn_ammo(&mut self) {
        // Indices 0..5 = [Pistol, SMG, AR, Shotgun, Sniper]; index 5 = Launcher (excluded).
        for i in 0..5 {
            self.ammo_reserves[i] =
                compute_respawn_ammo_refill(self.ammo_reserves[i], self.ammo_caps[i]);
        }
        for fam in [
            WeaponFamily::Pistol,
            WeaponFamily::Smg,
            WeaponFamily::AssaultRifle,
            WeaponFamily::Shotgun,
            WeaponFamily::SniperRifle,
        ] {
            self.apply_ammo_reserve_to_loadout(fam);
        }
    }

    /// Builds full BL2 [`VendorMovieDetails`] (rolled weapon stats, elemental perks, Ammo/Health
    /// consumable cards, live 7-pool Ammo Dump readout, Dr. Zed health/shield bars, backpack counts)
    /// plus a matching [`VendorThumbPayload`] for GPU 3D cell & IOTD thumbnails (Wave 2, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn build_vendor_movie_details(
        &self,
        vendor_view: &VendorOverlayView,
        player_level: u32,
    ) -> (VendorMovieDetails, VendorThumbPayload) {
        let grenades_cur = i32::try_from(self.grenade_count).unwrap_or(0);
        let grenades_max = i32::try_from(self.grenade_max).unwrap_or(3).max(grenades_cur);
        let ammo_panel = VendorAmmoPanelSnapshot {
            pistol: VendorAmmoPoolEntry {
                current: self.ammo_reserves[0],
                max: self.ammo_caps[0],
            },
            smg: VendorAmmoPoolEntry {
                current: self.ammo_reserves[1],
                max: self.ammo_caps[1],
            },
            ar: VendorAmmoPoolEntry {
                current: self.ammo_reserves[2],
                max: self.ammo_caps[2],
            },
            shotgun: VendorAmmoPoolEntry {
                current: self.ammo_reserves[3],
                max: self.ammo_caps[3],
            },
            sniper: VendorAmmoPoolEntry {
                current: self.ammo_reserves[4],
                max: self.ammo_caps[4],
            },
            launcher: VendorAmmoPoolEntry {
                current: self.ammo_reserves[5],
                max: self.ammo_caps[5],
            },
            grenade: VendorAmmoPoolEntry {
                current: grenades_cur,
                max: grenades_max,
            },
            highlighted: None,
        };
        let health_shield = VendorHealthShieldSnapshot {
            health_current: self.host_health.max(0.0),
            health_max: self.host_max_health.max(1.0),
            shield_current: self.host_shield.max(0.0),
            shield_max: self.host_max_shield.max(0.0),
        };

        if self.is_open_vendor_black_market() {
            let (_, bm_details) = self.black_market.build_overlay_view(
                self.player_eridium,
                self.black_market_selected_index,
                self.black_market_toast.clone(),
            );
            let details = bm_details
                .with_player_level(player_level)
                .with_eridium(self.player_eridium)
                .with_backpack(self.inventory.used(), self.inventory.capacity())
                .with_ammo_panel(ammo_panel)
                .with_health_shield(health_shield)
                .with_external_thumbnails(false);
            return (details, VendorThumbPayload::default());
        }

        let equipped_compare = self.loadout.as_ref().and_then(PlayLoadout::active_slot);
        let active_weapon_idx = self.loadout.as_ref().map(|l| l.active);
        let equipped_gear = &self.inventory.equipped_gear;
        let mut row_details: Vec<Option<VendorCardDetail>> = Vec::with_capacity(vendor_view.rows.len());
        let mut featured_detail: Option<VendorCardDetail> = None;
        let mut thumb_payload = VendorThumbPayload {
            tab_override: self
                .vendors
                .is_buy_back_tab()
                .then_some(VendorMovieTab::BuyBack),
            ..VendorThumbPayload::default()
        };

        if let Some(machine_idx) = self.vendors.open_machine_index()
            && let Some(machine) = self.vendors.machines().get(machine_idx)
        {
            match self.vendors.page() {
                VendorPage::Buy => {
                    for (row_idx, stock) in machine.stock.iter().enumerate() {
                        let synth_id = vendor_synthetic_item_id(&machine.id, 0, row_idx, &stock.title);
                        let (mut detail, mut thumb_opt) =
                            if let Some(gear) = self.vendors.rolled_gear_for(machine_idx, row_idx) {
                                let has_3d = gear.visual.has_3d_asset();
                                let eq_gear = equipped_gear[gear.slot.index()].as_ref();
                                let detail = build_vendor_gear_card_detail(gear, eq_gear, has_3d);
                                let item_id = if gear.id != 0 { gear.id } else { synth_id };
                                let thumb = has_3d.then(|| VendorThumbItem::Gear {
                                    item_id,
                                    kind: gear.slot,
                                    spec: gear.visual.clone(),
                                    rarity_color: gear.rarity_color,
                                });
                                (detail, thumb)
                            } else {
                                build_vendor_stock_card_detail(
                                    stock,
                                    synth_id,
                                    equipped_compare,
                                    equipped_gear,
                                )
                            };
                        if stock.sold_out {
                            detail.has_external_thumbnail = false;
                            thumb_opt = None;
                        }
                        if stock.featured && featured_detail.is_none() {
                            featured_detail = Some(detail.clone());
                            if let Some(th) = thumb_opt.clone() {
                                thumb_payload.featured = Some(th);
                            }
                        }
                        if let Some(th) = thumb_opt {
                            thumb_payload.rows.insert(row_idx, th);
                        }
                        row_details.push(Some(detail));
                    }
                }
                VendorPage::Sell => {
                    // Must match `VendorsState::overlay_view_with_inventory` ordering:
                    // `inventory.backpack` first, then equipped `loadout.slots`.
                    let mut row_idx = 0usize;
                    for item in &self.inventory.backpack {
                        match item {
                            crate::inventory::BackpackItem::Weapon { id, slot, .. } => {
                                let detail = build_vendor_weapon_card_detail(slot, equipped_compare, true);
                                thumb_payload.rows.insert(
                                    row_idx,
                                    VendorThumbItem::Weapon {
                                        item_id: *id,
                                        slot: (**slot).clone(),
                                    },
                                );
                                row_details.push(Some(detail));
                            }
                            crate::inventory::BackpackItem::Gear(gear) => {
                                let has_3d = gear.visual.has_3d_asset();
                                let eq_gear = equipped_gear[gear.slot.index()]
                                    .as_ref()
                                    .filter(|eq| eq.id == 0 || eq.id != gear.id);
                                let detail = build_vendor_gear_card_detail(gear, eq_gear, has_3d);
                                if has_3d {
                                    thumb_payload.rows.insert(
                                        row_idx,
                                        VendorThumbItem::Gear {
                                            item_id: gear.id,
                                            kind: gear.slot,
                                            spec: gear.visual.clone(),
                                            rarity_color: gear.rarity_color,
                                        },
                                    );
                                }
                                row_details.push(Some(detail));
                            }
                        }
                        row_idx += 1;
                    }
                    if let Some(loadout) = self.loadout.as_ref() {
                        for (slot_idx, slot) in loadout.slots.iter().enumerate() {
                            let synth_id =
                                vendor_synthetic_item_id(&machine.id, 1, slot_idx, &slot.formatted_title());
                            let cmp = if active_weapon_idx == Some(slot_idx) {
                                None
                            } else {
                                equipped_compare
                            };
                            let detail = build_vendor_weapon_card_detail(slot, cmp, true);
                            thumb_payload.rows.insert(
                                row_idx,
                                VendorThumbItem::Weapon {
                                    item_id: synth_id,
                                    slot: slot.clone(),
                                },
                            );
                            row_details.push(Some(detail));
                            row_idx += 1;
                        }
                    }
                }
                VendorPage::BuyBack => {
                    for (row_idx, entry) in self.vendors.buy_back_entries().iter().enumerate() {
                        match &entry.kind {
                            BuyBackItemKind::Weapon(slot) => {
                                let synth_id =
                                    vendor_synthetic_item_id(&machine.id, 2, row_idx, &entry.title);
                                let detail =
                                    build_vendor_weapon_card_detail(slot, equipped_compare, true);
                                thumb_payload.rows.insert(
                                    row_idx,
                                    VendorThumbItem::Weapon {
                                        item_id: synth_id,
                                        slot: (**slot).clone(),
                                    },
                                );
                                row_details.push(Some(detail));
                            }
                            BuyBackItemKind::Gear(gear) => {
                                let has_3d = gear.visual.has_3d_asset();
                                let eq_gear = equipped_gear[gear.slot.index()]
                                    .as_ref()
                                    .filter(|eq| eq.id == 0 || eq.id != gear.id);
                                let detail = build_vendor_gear_card_detail(gear, eq_gear, has_3d);
                                if has_3d {
                                    let item_id = if gear.id != 0 {
                                        gear.id
                                    } else {
                                        vendor_synthetic_item_id(
                                            &machine.id,
                                            2,
                                            row_idx,
                                            &entry.title,
                                        )
                                    };
                                    thumb_payload.rows.insert(
                                        row_idx,
                                        VendorThumbItem::Gear {
                                            item_id,
                                            kind: gear.slot,
                                            spec: gear.visual.clone(),
                                            rarity_color: gear.rarity_color,
                                        },
                                    );
                                }
                                row_details.push(Some(detail));
                            }
                        }
                    }
                }
            }
        }

        let details = VendorMovieDetails::default()
            .with_player_level(player_level)
            .with_eridium(self.player_eridium)
            .with_backpack(self.inventory.used(), self.inventory.capacity())
            .with_ammo_panel(ammo_panel)
            .with_health_shield(health_shield)
            .with_row_details(row_details)
            .with_external_thumbnails(false);
        let details = if let Some(feat) = featured_detail {
            details.with_featured_detail(feat)
        } else {
            details
        };
        (details, thumb_payload)
    }


    /// Applies a confirmed [`PauseMenuAction`] (`Resume`, `Options`, `ReturnToSanctuary`, `QuitToDesktop`)
    /// (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub(super) fn execute_pause_action(&mut self, action: PauseMenuAction) {
        match action {
            PauseMenuAction::Resume => {
                self.pause_menu.open = false;
                self.pause_menu.status_note = None;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
            }
            PauseMenuAction::ToggleOptionsHint => {
                let (w, h) = if self.viewport.0 > 0 && self.viewport.1 > 0 {
                    self.viewport
                } else {
                    (1280, 720)
                };
                let fov_int = self.fov_deg.round() as i32;
                if self.pause_menu.selected_entry() == Some(PauseMenuEntry::Options) {
                    let mode = self.host_down.toggle_speed_mode();
                    let mode_label = match mode {
                        RespawnSpeedMode::FastWarp => "RESPAWN MODE: FAST WARP (2.4s)",
                        RespawnSpeedMode::ClassicBl2 => "RESPAWN MODE: CLASSIC BL2 (12.3s)",
                    };
                    self.pause_menu.fast_warp_respawn = mode == RespawnSpeedMode::FastWarp;
                    self.set_status_toast(mode_label);
                    self.pause_menu.status_note = Some(format!(
                        "{mode_label}  |  RES {w}x{h}  |  FOV {fov_int}  |  [WASD] Move  [Tab] ECHO  [F] Phaselock  [E] Use"
                    ));
                } else if self.pause_menu.status_note.is_some() {
                    self.pause_menu.status_note = None;
                } else {
                    self.pause_menu.status_note = Some(format!(
                        "RES {w}x{h}  |  FOV {fov_int}  |  [WASD] Move  [Tab] ECHO  [F] Phaselock  [E] Use"
                    ));
                }
            }
            PauseMenuAction::ReturnToSanctuary => {
                self.mover.params = self.standing_params;
                self.mover.location = self.spawn_location;
                self.mover.velocity = ZERO;
                self.mover.physics = Physics::Falling;
                self.mover.view = Rotator::new(0, frame::normalize_axis(self.spawn_rotation.yaw), 0);
                self.mover.lift_out_of_solid(&self.world);
                self.prev_location = self.mover.location;
                self.prev_eye = self.mover.eye();
                self.stats.borrow_mut().end = self.mover.location;
                self.pause_menu.open = false;
                self.pause_menu.status_note = None;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
                self.set_status_toast("Returned to Sanctuary Spawn");
            }
            PauseMenuAction::QuitToDesktop => {
                self.pause_menu.open = false;
                self.pause_menu.status_note = None;
                let save = self.export_host_save(self.save_slot_id.unwrap_or(0), &self.map_label);
                if !is_front_end_menu_map(&self.map_label) {
                    // Real BL2 lifecycle: Pause `SAVE & QUIT` during live gameplay saves progress on
                    // the current gameplay map and transitions back to the live 3D `Menumap` Main Menu
                    // (lane UNIFIED-BOOT, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
                    let target_map = crate::pause_movie::FRONT_END_MENU_MAP_NAME.to_string();
                    let target_upk_path = self
                        .cooked_dir
                        .as_deref()
                        .and_then(|dir| {
                            ow_core::install::resolve(dir, &format!("{target_map}.upk"))
                                .ok()
                                .flatten()
                        })
                        .unwrap_or_else(|| PathBuf::from(format!("{target_map}.upk")));
                    let req = MapTransitionRequest {
                        target_map_name: target_map.clone(),
                        target_station_id: target_map,
                        target_display_name: "Main Menu".to_string(),
                        target_upk_path,
                        is_same_map: false,
                    };
                    self.pending_map_transition = Some(req.clone());
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        bridge.set_session_save(save);
                        bridge.set_map_transition(req);
                    }
                } else if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.set_session_save(save);
                }
                self.quit_requested = true;
            }
        }
    }

    /// Transitions out of `Menumap.upk` into live gameplay on `target_map`, exporting a carryover
    /// `PlayerSaveGame` (preserving chosen Vault Hunter class & save state) and publishing a
    /// cross-map [`MapTransitionRequest`] onto [`ActionBridge`] (lane WE-INT; AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub(super) fn trigger_menumap_live_transition(&mut self, target_map: String) {
        self.entered_live_play = true;
        self.front_end_menu.open = false;
        self.front_end_menu.status_hint = None;
        self.fire = false;
        self.fire_latched = false;
        self.jump = false;
        self.turn = (0, 0);
        self.ads_held = false;
        self.interact_held = false;
        let target_upk_path = self
            .cooked_dir
            .as_deref()
            .and_then(|dir| {
                ow_core::install::resolve(dir, &format!("{target_map}.upk"))
                    .ok()
                    .flatten()
            })
            .unwrap_or_else(|| PathBuf::from(format!("{target_map}.upk")));
        let req = MapTransitionRequest {
            target_map_name: target_map.clone(),
            target_station_id: target_map.clone(),
            target_display_name: target_map.clone(),
            target_upk_path,
            is_same_map: false,
        };
        let carryover = self.export_host_save(self.save_slot_id.unwrap_or(0), &target_map);
        self.pending_map_transition = Some(req.clone());
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_session_save(carryover);
            bridge.set_map_transition(req);
        }
        self.quit_requested = true;
    }

    /// Applies a confirmed [`FrontEndMenuAction`] from keyboard or `Bl2PauseMovieDriver` mouse clicks
    /// (lane WAB-INT / WE-INT, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub(super) fn execute_front_end_action(&mut self, action: FrontEndMenuAction) {
        match action {
            FrontEndMenuAction::ContinueSession { .. } => {
                // Prefer non-empty non-Menumap `save.campaign.current_map` first, then
                // `save.world.last_map_name`, then `DEFAULT_LIVE_PLAY_MAP_NAME` (lane STORY-C3;
                // AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
                let saved_target_map = self.pending_continue_save.as_ref().and_then(|s| {
                    let camp_map = s.campaign.current_map.trim();
                    if !camp_map.is_empty() && !is_front_end_menu_map(camp_map) {
                        Some(camp_map.to_string())
                    } else {
                        let world_map = s.world.last_map_name.trim();
                        (!world_map.is_empty() && !is_front_end_menu_map(world_map))
                            .then(|| world_map.to_string())
                    }
                });
                if let Some(save) = self.pending_continue_save.take() {
                    self.import_host_save(&save);
                }
                self.pause_menu.class_icon = Some(
                    self.front_end_menu
                        .selected_class
                        .player_list_class_icon_url()
                        .to_string(),
                );
                if is_front_end_menu_map(&self.map_label) {
                    let target_map = saved_target_map
                        .unwrap_or_else(|| DEFAULT_LIVE_PLAY_MAP_NAME.to_string());
                    self.trigger_menumap_live_transition(target_map);
                    return;
                }
                self.front_end_menu.open = false;
                self.front_end_menu.status_hint = None;
                self.entered_live_play = true;
                self.fire = false;
                self.fire_latched = false;
                self.jump = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.interact_held = false;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
            }
            FrontEndMenuAction::OpenNewGame => {
                self.front_end_menu.page = FrontEndPage::SelectCharacter;
                self.front_end_menu.new_game_select = true;
                self.front_end_menu.selected_index = VaultHunterClass::ALL
                    .iter()
                    .position(|c| *c == self.front_end_menu.selected_class)
                    .unwrap_or(0);
                self.front_end_menu.status_hint =
                    Some("Select a Vault Hunter to start a New Game".to_string());
            }
            FrontEndMenuAction::StartNewGame { class } => {
                self.front_end_menu.new_game_select = false;
                self.pending_continue_save = None;
                self.select_vault_hunter(class);
                self.saved_campaign_state = Some(CampaignSaveState::new_game_opening());
                self.pause_menu.class_icon = Some(class.player_list_class_icon_url().to_string());
                if is_front_end_menu_map(&self.map_label) {
                    // Boot straight into Windshear Waste (`Glacial_P`), falling back to
                    // `DEFAULT_LIVE_PLAY_MAP_NAME` ONLY if `cooked_dir` is attached AND
                    // `Glacial_P.upk` is missing on disk (lane STORY-C3, AI-assisted
                    // (Antigravity / Gemini 4 Neon); UNVERIFIED).
                    let target_map = if let Some(cooked) = self.cooked_dir.as_deref() {
                        if ow_core::install::resolve(
                            cooked,
                            &format!("{NEW_GAME_OPENING_MAP_NAME}.upk"),
                        )
                        .ok()
                        .flatten()
                        .is_some()
                        {
                            NEW_GAME_OPENING_MAP_NAME.to_string()
                        } else {
                            DEFAULT_LIVE_PLAY_MAP_NAME.to_string()
                        }
                    } else {
                        NEW_GAME_OPENING_MAP_NAME.to_string()
                    };
                    self.player_experience = 0;
                    let opening_profile =
                        crate::loadout::CampaignStartProfile::for_map(&target_map);
                    self.apply_campaign_start_profile(&opening_profile);
                    self.trigger_menumap_live_transition(target_map);
                    return;
                }
                self.player_experience = 0;
                let current_profile =
                    crate::loadout::CampaignStartProfile::for_map(&self.map_label);
                self.apply_campaign_start_profile(&current_profile);
                if is_early_campaign_story_map(&self.map_label) {
                    self.rebuild_early_campaign_for_current_map();
                }
                self.front_end_menu.open = false;
                self.front_end_menu.status_hint = None;
                self.entered_live_play = true;
                self.fire = false;
                self.fire_latched = false;
                self.jump = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.interact_held = false;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
            }
            FrontEndMenuAction::OpenSelectCharacter => {
                self.front_end_menu.page = FrontEndPage::SelectCharacter;
                self.front_end_menu.new_game_select = false;
                self.front_end_menu.selected_index = VaultHunterClass::ALL
                    .iter()
                    .position(|c| *c == self.front_end_menu.selected_class)
                    .unwrap_or(0);
            }
            FrontEndMenuAction::SelectVaultHunter { class } => {
                self.select_vault_hunter(class);
                self.pause_menu.class_icon = Some(class.player_list_class_icon_url().to_string());
            }
            FrontEndMenuAction::OpenOptions => {
                self.front_end_menu.page = FrontEndPage::Options;
                self.front_end_menu.new_game_select = false;
                self.front_end_menu.selected_index = 0;
            }
            FrontEndMenuAction::ToggleFastWarpRespawn => {
                let new_mode = self.host_down.toggle_speed_mode();
                let is_fast = new_mode == RespawnSpeedMode::FastWarp;
                self.front_end_menu.fast_warp_respawn = is_fast;
                self.pause_menu.fast_warp_respawn = is_fast;
            }
            FrontEndMenuAction::BackToMain => {
                if self.front_end_menu.page != FrontEndPage::Main {
                    let _ = self.front_end_menu.back();
                } else {
                    self.front_end_menu.new_game_select = false;
                    self.front_end_menu.status_hint = None;
                }
                self.front_end_menu.move_selection(0);
            }
            FrontEndMenuAction::Quit => {
                self.front_end_menu.open = false;
                // Do not export/overwrite a save slot when quitting straight from the Front-End
                // without ever entering live play; if live play was already entered, `Drop` persists it.
                self.quit_requested = true;
            }
        }
    }

    /// Executes one vendor buy/sell confirmation (including Crazy Earl's Black Market Eridium SDU
    /// upgrades) and syncs loadout, backpack, ammo caps, grenade cap, and health side effects.
    pub(super) fn confirm_open_vendor(
        &mut self,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
        frame_arms_action: &mut Option<ArmsAction>,
    ) {
        if self.is_open_vendor_black_market() {
            let Some(kind) = self
                .black_market
                .rows
                .get(self.black_market_selected_index)
                .map(|r| r.kind)
            else {
                return;
            };
            match self.black_market.try_purchase(kind, &mut self.player_eridium) {
                Ok(updated) => {
                    let new_cap = updated.current_capacity;
                    let tier = updated.current_tier;
                    let max_tier = updated.max_tier;
                    match kind {
                        BlackMarketSduKind::Backpack => {
                            let target_cap = new_cap as usize;
                            let cur_cap = self.inventory.capacity();
                            if target_cap > cur_cap {
                                let _ = self.inventory.upgrade_capacity(target_cap - cur_cap);
                            }
                        }
                        BlackMarketSduKind::Bank => {}
                        BlackMarketSduKind::Pistol => {
                            let idx = family_index(WeaponFamily::Pistol);
                            self.ammo_caps[idx] = self.ammo_caps[idx].max(new_cap as i32);
                        }
                        BlackMarketSduKind::Smg => {
                            let idx = family_index(WeaponFamily::Smg);
                            self.ammo_caps[idx] = self.ammo_caps[idx].max(new_cap as i32);
                        }
                        BlackMarketSduKind::AssaultRifle => {
                            let idx = family_index(WeaponFamily::AssaultRifle);
                            self.ammo_caps[idx] = self.ammo_caps[idx].max(new_cap as i32);
                        }
                        BlackMarketSduKind::Shotgun => {
                            let idx = family_index(WeaponFamily::Shotgun);
                            self.ammo_caps[idx] = self.ammo_caps[idx].max(new_cap as i32);
                        }
                        BlackMarketSduKind::Sniper => {
                            let idx = family_index(WeaponFamily::SniperRifle);
                            self.ammo_caps[idx] = self.ammo_caps[idx].max(new_cap as i32);
                        }
                        BlackMarketSduKind::RocketLauncher => {
                            let idx = family_index(WeaponFamily::Launcher);
                            self.ammo_caps[idx] = self.ammo_caps[idx].max(new_cap as i32);
                        }
                        BlackMarketSduKind::Grenade => {
                            self.grenade_max = self.grenade_max.max(new_cap);
                            self.inventory.set_grenades(
                                i32::try_from(self.grenade_count).unwrap_or(0),
                                i32::try_from(self.grenade_max).unwrap_or(3),
                            );
                        }
                    }
                    let msg = format!(
                        "Purchased {} (Tier {tier}/{max_tier} -> {new_cap} {})",
                        kind.display_name(),
                        kind.unit_label()
                    );
                    self.black_market_toast = Some((msg.clone(), false));
                    frame_world_audio_cues.push(WorldAudioCue::VendorBuy);
                    {
                        let mut stats = self.stats.borrow_mut();
                        stats.interact_uses = stats.interact_uses.saturating_add(1);
                    }
                    if self.echo {
                        println!(
                            "black market: {msg} (eridium: {})",
                            self.player_eridium
                        );
                    }
                }
                Err(BlackMarketPurchaseError::InsufficientEridium {
                    required,
                    available,
                }) => {
                    self.black_market_toast = Some((
                        format!("Need {required} Eridium (have {available})"),
                        true,
                    ));
                    frame_world_audio_cues.push(WorldAudioCue::VendorDenied);
                }
                Err(BlackMarketPurchaseError::AlreadyMaxed) => {
                    self.black_market_toast = Some((
                        format!("{} already maxed", kind.display_name()),
                        true,
                    ));
                    frame_world_audio_cues.push(WorldAudioCue::VendorDenied);
                }
                Err(BlackMarketPurchaseError::UnknownUpgrade) => {
                    frame_world_audio_cues.push(WorldAudioCue::VendorDenied);
                }
            }
            return;
        }
        let hp_before = self.host_health;
        let mut ctx = VendorTransactionContext {
            player_money: &mut self.player_money,
            player_eridium: &mut self.player_eridium,
            player_health: &mut self.host_health,
            player_max_health: self.host_max_health,
            ammo_reserves: &mut self.ammo_reserves,
            ammo_caps: &self.ammo_caps,
            loadout: self.loadout.as_mut(),
            inventory: Some(&mut self.inventory),
        };
        if let Some(outcome) = self.vendors.confirm(&mut ctx) {
            frame_world_audio_cues.push(outcome.audio_cue);
            if outcome.succeeded {
                let mut stats = self.stats.borrow_mut();
                stats.interact_uses = stats.interact_uses.saturating_add(1);
            }
            if outcome.loadout_changed {
                self.sync_loadout_mutation(frame_arms_action);
            }
            if let Some(fam) = outcome.ammo_family_refilled {
                self.apply_ammo_reserve_to_loadout(fam);
            }
            if outcome.health_changed {
                let gained = (self.host_health - hp_before).max(0.0);
                self.host_heal_bonus = (self.host_heal_bonus + gained).min(self.host_max_health);
                let hp = self.host_health;
                let max_hp = self.host_max_health;
                if let Some(hud) = self.last_hud.as_mut() {
                    hud.health = Some(hp);
                    hud.max_health = Some(max_hp);
                }
            }
            if self.echo {
                println!(
                    "vendor: {} (wallet: ${}, eridium: {})",
                    outcome.toast, self.player_money, self.player_eridium
                );
            }
        }
    }

    /// Opens the nearest vending machine to Maya regardless of distance (used by `vendor_open` play scripts).
    pub(super) fn open_nearest_vendor(&mut self, frame_world_audio_cues: &mut Vec<WorldAudioCue>) {
        if self.vendors.is_empty() {
            return;
        }
        let loc = self.mover.location;
        let dist_sq = |p: [f32; 3]| {
            let dx = f64::from(p[0]) - loc[0];
            let dy = f64::from(p[1]) - loc[1];
            let dz = f64::from(p[2]) - loc[2];
            dx * dx + dy * dy + dz * dz
        };
        let nearest = self
            .vendors
            .machines()
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| dist_sq(a.location).total_cmp(&dist_sq(b.location)))
            .map(|(idx, _)| idx);
        if let Some(idx) = nearest {
            if self.inventory.is_open() {
                let _ = self.inventory.close();
            }
            self.pause_menu.open = false;
            self.fast_travel_menu.open = false;
            if let Some(cue) = self.vendors.open_index(idx) {
                self.black_market_selected_index = 0;
                self.black_market_toast = None;
                frame_world_audio_cues.push(cue);
            }
        }
    }

    /// Opens the nearest vending machine matching `kind` to Maya regardless of distance,
    /// falling back to the nearest machine of any kind (used by `vendor_open_weapons` / `vendor_open_health` scripts).
    pub(super) fn open_nearest_vendor_of_kind(
        &mut self,
        kind: ow_mission::vendors::ShopKind,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
    ) {
        if self.vendors.is_empty() {
            return;
        }
        let loc = self.mover.location;
        let dist_sq = |p: [f32; 3]| {
            let dx = f64::from(p[0]) - loc[0];
            let dy = f64::from(p[1]) - loc[1];
            let dz = f64::from(p[2]) - loc[2];
            dx * dx + dy * dy + dz * dz
        };
        let matching_idx = self
            .vendors
            .machines()
            .iter()
            .enumerate()
            .filter(|(_, m)| m.kind == kind)
            .min_by(|(_, a), (_, b)| dist_sq(a.location).total_cmp(&dist_sq(b.location)))
            .map(|(idx, _)| idx);
        let chosen = matching_idx.or_else(|| {
            self.vendors
                .machines()
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| dist_sq(a.location).total_cmp(&dist_sq(b.location)))
                .map(|(idx, _)| idx)
        });
        if let Some(idx) = chosen {
            if self.inventory.is_open() {
                let _ = self.inventory.close();
            }
            self.pause_menu.open = false;
            self.fast_travel_menu.open = false;
            if let Some(cue) = self.vendors.open_index(idx) {
                self.black_market_selected_index = 0;
                self.black_market_toast = None;
                frame_world_audio_cues.push(cue);
            }
        }
    }

}

/// Applies ordered [`StatusMenuAction`] commands emitted by [`PlayWorld`] onto [`WindowedUiLayer`]
/// (tab switching plus Maya Skills Tree navigation, allocation, and respec; lane A6, **UNVERIFIED**).
pub fn apply_status_menu_actions(ui: &mut WindowedUiLayer, actions: &[StatusMenuAction]) {
    for &action in actions {
        match action {
            StatusMenuAction::SetTab(tab) => {
                let _ = ui.set_status_tab(tab);
            }
            StatusMenuAction::SkillCycleTree(delta) => {
                if delta != 0 && !ui.skill_tree().is_overview_mode() {
                    let _ = ui.skill_tree_mut().cycle_tree(delta as isize);
                }
            }
            StatusMenuAction::SkillSelectTree(tree_idx) => {
                if !ui.skill_tree().is_overview_mode() {
                    let _ = ui.skill_tree_mut().select_tree(usize::from(tree_idx));
                }
            }
            StatusMenuAction::SkillMoveCursor(delta) => {
                if delta != 0 && !ui.skill_tree().is_overview_mode() {
                    let _ = ui.skill_tree_mut().move_cursor(delta as isize);
                }
            }
            StatusMenuAction::SkillSpend => {
                if !ui.skill_tree().is_overview_mode() {
                    let _ = ui.skill_tree_mut().allocate_selected();
                }
            }
            StatusMenuAction::SkillRespec => {
                let _ = ui.skill_tree_mut().refund_all();
            }
            StatusMenuAction::SkillToggleOverview => {
                let _ = ui.skill_tree_mut().toggle_overview();
            }
            StatusMenuAction::MapPan { dx, dy } => {
                let _ = ui.status_tabs_mut().pan_map_steps(i32::from(dx), i32::from(dy));
            }
            StatusMenuAction::MapZoom(steps) => {
                let _ = ui.status_tabs_mut().zoom_map_steps(i32::from(steps));
            }
            StatusMenuAction::MapToggleLegend => {
                let _ = ui.status_tabs_mut().toggle_map_legend();
            }
            StatusMenuAction::MissionMoveSelection(delta) => {
                let _ = ui.status_tabs_mut().move_mission_selection(delta as isize);
            }
            StatusMenuAction::MissionTrackSelected => {
                let _ = ui.status_tabs_mut().track_selected_mission();
            }
            StatusMenuAction::MissionScrollDescription(lines) => {
                let _ = ui.status_tabs_mut().scroll_mission_description(i32::from(lines));
            }
            StatusMenuAction::BadassToggleBonusStats => {
                let _ = ui.status_tabs_mut().toggle_badass_bonus_stats();
            }
            StatusMenuAction::ChallengesTogglePanel => {
                let _ = ui.status_tabs_mut().toggle_challenges_panel();
            }
            StatusMenuAction::ChallengesMoveSelection(delta) => {
                if ui.status_tabs().challenges_panel() == ChallengesSubPanel::Challenges {
                    let _ = ui.status_tabs_mut().move_challenge_selection(delta as isize);
                }
            }
        }
    }
}

/// Pushes quantized finite player position & compass heading into `MapTabView` (preserving
/// zoom/pan/legend/landmarks cleanly).
pub(super) fn sync_map_live_pose(ui: &mut WindowedUiLayer, map_name: &str, view: Option<ViewPose>) {
    let quantize_pos = |v: f32| {
        if v.is_finite() {
            (v * 10.0).round() * 0.1
        } else {
            0.0
        }
    };
    let (player_position, compass_heading_deg) = match view {
        Some(v) => {
            let pos = [
                quantize_pos(v.eye[0]),
                quantize_pos(v.eye[1]),
                quantize_pos(v.eye[2]),
            ];
            let raw_deg = (v.rotation.yaw as f32 * (360.0 / 65536.0)).rem_euclid(360.0);
            let heading = if raw_deg.is_finite() {
                (raw_deg * 2.0).round() * 0.5
            } else {
                0.0
            };
            (pos, heading)
        }
        None => ([0.0; 3], 0.0),
    };
    let map_label = if map_name.trim().is_empty() {
        "Sanctuary".to_string()
    } else {
        map_name.trim().to_string()
    };
    let _ = ui
        .status_tabs_mut()
        .set_map_live_pose(map_label, player_position, compass_heading_deg);
}

/// Synchronizes live read-only `MapTabView`, `MissionLogTabView`, and `BadassRankTabView` snapshots
/// plus initial level-based `MayaSkillTreeState` points into `ui.status_tabs_mut()` ONLY while
/// StatusMenu is open, preserving 0-render idle stability via revision-guarded setters (lane A6;
/// **UNVERIFIED**).
pub fn sync_status_menu_views(
    ui: &mut WindowedUiLayer,
    seeded_skill_level: &mut Option<u32>,
    map_name: &str,
    view: Option<ViewPose>,
    hud: Option<&HudSnapshot>,
    inv_view: &InventoryOverlayView,
) {
    sync_status_menu_views_with_mission(ui, seeded_skill_level, map_name, view, hud, inv_view, None);
}

pub(super) fn sync_status_menu_views_with_mission(
    ui: &mut WindowedUiLayer,
    seeded_skill_level: &mut Option<u32>,
    map_name: &str,
    view: Option<ViewPose>,
    hud: Option<&HudSnapshot>,
    inv_view: &InventoryOverlayView,
    sanctuary_mission_log: Option<&MissionLogTabView>,
) {
    // 1. Seed MayaSkillTreeState available points once per player level change without clobbering
    //    spent points or pre-configured pools.
    let raw_level = hud
        .and_then(|h| h.exp_level)
        .filter(|&lvl| lvl > 0)
        .map_or(inv_view.player_level.max(1), |lvl| lvl as u32);
    if *seeded_skill_level != Some(raw_level) {
        let earned = earned_points_for_level(raw_level);
        // UNVERIFIED host preview default: grant at least 6 preview points when level < 5 so
        // Phaselock and Maya's 3 trees are immediately interactive on early-level saves/sessions.
        let target_total = if raw_level < SKILL_TRAINING_LEVEL {
            earned.max(HOST_PREVIEW_MIN_SKILL_POINTS)
        } else {
            earned
        };
        let skills = ui.skill_tree_mut();
        let spent = skills.total_points_spent();
        let current_total = spent.saturating_add(skills.available_points());
        if raw_level >= SKILL_TRAINING_LEVEL {
            if current_total <= target_total || seeded_skill_level.is_some() {
                skills.set_player_level(raw_level);
            }
        } else {
            if skills.player_level() != raw_level
                && (current_total <= target_total || seeded_skill_level.is_some())
            {
                skills.set_player_level(raw_level);
            }
            if current_total < target_total || seeded_skill_level.is_some() {
                skills.set_available_points(target_total.saturating_sub(spent));
            }
        }
        *seeded_skill_level = Some(raw_level);
    }

    // 1b. Sync equipped Siren Class Mod title & `+N` skill bonuses into MayaSkillTreeState (revision-guarded, 0 idle churn).
    let _ = ui.skill_tree_mut().sync_class_mod_from_inventory(inv_view);

    // 2. MapTabView (quantized finite coordinates & heading — seeded once on first open, then
    //    updated ONLY while on the Map tab so player pose changes never churn `status_tabs.revision`
    //    or force Ruffle re-renders on other tabs).
    if ui.active_status_tab() == StatusMenuTab::Map || ui.status_tabs().map().map_name.is_empty() {
        sync_map_live_pose(ui, map_name, view);
    }

    // 3. MissionLogTabView (Sanctuary slice view takes priority when attached; otherwise derived from live HudSnapshot).
    if let Some(mission_view) = sanctuary_mission_log {
        let _ = ui.set_mission_log_view(mission_view.clone());
    } else {
        let mission_text = hud
            .and_then(|h| h.mission_status.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let (active_mission_title, objectives, tracked_missions) = match mission_text {
            Some(text) => {
                let (title, obj_label) = match text.split_once(':') {
                    Some((t, rest)) if !t.trim().is_empty() && !rest.trim().is_empty() => {
                        (t.trim().to_string(), Some(rest.trim().to_string()))
                    }
                    _ => (text.to_string(), None),
                };
                let objectives = obj_label
                    .into_iter()
                    .map(|label| MissionObjectiveView {
                        label,
                        completed: false,
                        optional: false,
                        progress: None,
                    })
                    .collect();
                let tracked = vec![MissionEntryView {
                    title: title.clone(),
                    level: raw_level,
                    completed: false,
                    tracked: true,
                }];
                (title, objectives, tracked)
            }
            None => (String::new(), Vec::new(), Vec::new()),
        };
        // Preserve custom multi-mission views populated by tests or scripts when live HUD has no mission string.
        let preserve_existing_missions =
            mission_text.is_none() && !ui.status_tabs().mission_log().tracked_missions.is_empty();
        if !preserve_existing_missions {
            let _ = ui.status_tabs_mut().set_mission_log(MissionLogTabView {
                active_mission_title,
                active_mission_summary: String::new(),
                active_mission_level: raw_level,
                objectives,
                tracked_missions,
                player_level: raw_level,
                xp_percent: 0,
                ..Default::default()
            });
        }
    }

    // 4. BadassRankTabView: preserve user `[Q]` bonus-stats toggle and populated stats across frames
    //    (StatusMenuTabState initializes with BadassRankTabView::default(); 0 churn when unchanged).
    let _ = ui.status_tabs().badass_rank();
}

/// Double-click window for Inventory mouse clicks (`<= 350 ms`; lane P5, **UNVERIFIED**).
pub const INVENTORY_DOUBLE_CLICK_MS: u64 = 350;
/// Holographic Inventory open tween duration in seconds (`0.0 -> 1.0` over 200 ms; lane T1-WIRE, **UNVERIFIED**).
pub const INVENTORY_OPEN_TWEEN_SECS: f32 = 0.20;
/// Holographic Inventory close tween duration in seconds (`1.0 -> 0.0` over 140 ms; lane T1-WIRE, **UNVERIFIED**).
pub const INVENTORY_CLOSE_TWEEN_SECS: f32 = 0.14;
/// Maximum horizontal mouse-parallax yaw sway in degrees (`±1.5°`; lane T1-WIRE, **UNVERIFIED**).
pub const INVENTORY_SWAY_MAX_YAW_DEG: f32 = 1.5;
/// Maximum vertical mouse-parallax pitch sway in degrees (`±0.9°`; lane T1-WIRE, **UNVERIFIED**).
pub const INVENTORY_SWAY_MAX_PITCH_DEG: f32 = 0.9;
/// Exponential smoothing rate (1/s) for mouse-parallax sway damping (~83 ms time constant; **UNVERIFIED**).
pub(super) const INVENTORY_SWAY_DAMP_RATE: f32 = 12.0;
/// Minimum closed-inventory presented frames before idle background pre-warm slices begin.
pub(super) const INVENTORY_PREWARM_START_FRAME: u64 = 5;
