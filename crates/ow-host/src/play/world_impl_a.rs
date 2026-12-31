use super::*;

use std::sync::{Mutex, OnceLock};

/// Maximum spatial enemy combat bark SFX events forwarded per fixed simulation tick (`UNVERIFIED`).
const MAX_COMBAT_BARKS_PER_TICK: usize = 4;
/// Maximum tracked entries in the Wave 9C per-world / per-bridge side channels (`UNVERIFIED`).
const MAX_WAVE9C_WORLD_SIDE_ENTRIES: usize = 64;

static BRIDGED_ELEMENTAL_SCREEN_FX: OnceLock<
    Mutex<BTreeMap<usize, crate::down::ElementalScreenFxState>>,
> = OnceLock::new();

static LAST_DRY_FIRE_CLICK_COUNTS: OnceLock<Mutex<BTreeMap<usize, u64>>> = OnceLock::new();

pub(in crate::play) fn publish_bridged_elemental_screen_fx(
    bridge: &ActionBridge,
    fx: crate::down::ElementalScreenFxState,
) {
    let key = wave5_bridge_key(bridge);
    let map = BRIDGED_ELEMENTAL_SCREEN_FX.get_or_init(|| Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        if !guard.contains_key(&key) && guard.len() >= MAX_WAVE9C_WORLD_SIDE_ENTRIES
            && let Some(&oldest) = guard.keys().next()
        {
            guard.remove(&oldest);
        }
        guard.insert(key, fx.sanitized());
    }
}

pub(in crate::play) fn read_bridged_elemental_screen_fx(
    bridge: &ActionBridge,
) -> Option<crate::down::ElementalScreenFxState> {
    let key = wave5_bridge_key(bridge);
    let map = BRIDGED_ELEMENTAL_SCREEN_FX.get()?;
    let guard = map.lock().ok()?;
    guard.get(&key).copied()
}

impl PlayWorld {
    /// The pawn `mover` in `world`; driven by `script` when given, else by [`HostCommand::Play`] messages.
    pub fn new(world: CollisionWorld, mover: Mover, script: Option<Vec<Segment>>, stats: Rc<RefCell<PlayStats>>) -> PlayWorld {
        let prev_eye = mover.eye();
        let prev_location = mover.location;
        let spawn_location = mover.location;
        let spawn_rotation = mover.view;
        let standing_params = mover.params;
        let down_constraints = DownConstraints::for_phase(DownPhase::Alive, &DownConfig::default(), false);
        stats.borrow_mut().end = mover.location;
        PlayWorld {
            world,
            mover,
            standing_params,
            down_constraints,
            down_constraints_active: false,
            prev_eye,
            accumulator: 0.0,
            script: script.map(|s| ScriptCursor::new(s, step_seconds())),
            script_actions: Vec::new(),
            segment_action_fired: None,
            held: PlayInput::default(),
            jump: false,
            interact_latched: false,
            reload_latched: false,
            phaselock_latched: false,
            slot_select_latched: None,
            slot_cycle_latched: 0,
            ui_nav_latched: 0,
            ui_nav_x_latched: 0,
            ui_tab_toggle_latched: false,
            ui_confirm_latched: false,
            ui_cancel_latched: false,
            ui_inventory_toggle_latched: false,
            ui_panel_switch_latched: false,
            ui_compare_latched: false,
            ui_sort_latched: 0,
            ui_drop_latched: false,
            ui_unequip_latched: false,
            ui_inspect_latched: false,
            ui_zoom_latched: 0,
            ui_mark_fav_latched: false,
            ui_mark_junk_latched: false,
            ui_status_tab_hotkey_latched: None,
            ui_status_tab_cycle_latched: 0,
            ui_skill_confirm_latched: false,
            ui_skill_overview_latched: false,
            active_status_tab: StatusMenuTab::Inventory,
            last_status_menu_actions: Vec::new(),
            pending_inv_mouse: Vec::new(),
            action_bridge: None,
            turn: (0, 0),
            fly: None,
            viewport: (0, 0),
            sim_time: Duration::ZERO,
            stats,
            reported: 0,
            gun: Gun::new(Err(crate::weapon::equipped_weapon())),
            loadout: None,
            loadout_rng: GameRng::from_world_seed(0x5349_5245, ow_core::ParityMode::Off),
            weapon_feel: WeaponFeel::new(),
            crosshair_bloom: 0.0,
            phaselock_play: PhaselockPlayState::new(),
            pending_gun_swap: None,
            fire: false,
            fire_latched: false,
            last_shot: None,
            labels: Vec::new(),
            echo: false,
            loaded: None,
            gameplay: None,
            pending_gameplay_world: None,
            headless_ui: None,
            last_pawn_snapshots: None,
            last_hud: None,
            last_ui: None,
            doors: DoorsState::empty(),
            pending_collision_toggles: Vec::new(),
            loot: LootWorldState::empty(),
            vendors: VendorsState::empty(),
            inventory: InventoryState::new(),
            player_money: DEFAULT_STARTING_MONEY,
            player_eridium: DEFAULT_STARTING_ERIDIUM,
            host_health: crate::hud_movie::PLAY_FALLBACK_HEALTH,
            host_max_health: crate::hud_movie::PLAY_FALLBACK_HEALTH,
            host_heal_bonus: 0.0,
            host_shield: crate::hud_movie::PLAY_FALLBACK_SHIELD,
            host_base_max_shield: crate::hud_movie::PLAY_FALLBACK_SHIELD,
            host_max_shield: crate::hud_movie::PLAY_FALLBACK_SHIELD,
            host_base_shield_delay: 2.8,
            host_shield_recharge_delay: 2.8,
            host_base_shield_rate: 35.0,
            host_shield_recharge_rate: 35.0,
            host_shield_delay_timer: 0.0,
            last_equipped_shield_id: None,
            live_skill_mods: LiveMayaSkillModifiers::default(),
            last_phaselock_active_for_skills: false,
            sweet_release_triggered: false,
            ammo_reserves: [156, 270, 210, 60, 54, 9],
            ammo_caps: [210, 360, 280, 80, 72, 12],
            loadout_revision: 0,
            last_emitted_loadout_revision: 0,
            fov_deg: PLAY_DEFAULT_FOV_DEG,
            locked_phaselock_enemy: None,
            ads_held: false,
            projectile_world: ProjectileWorld::new(),
            enemy_projectile_world: ProjectileWorld::new(),
            enemy_grenade_pool: GrenadePool::new(),
            last_cannon_shell_visuals: Vec::new(),
            last_grenade_warnings: Vec::new(),
            last_boss_telegraphs: Vec::new(),
            phaselock_lift_anchor: None,
            last_phaselock_orb_motion: None,
            muzzle_kick_spring: crate::viewmodel::MuzzleKickSpring::new(
                crate::viewmodel::WeaponViewmodelClass::Pistol,
                crate::weapon::WeaponManufacturerFeel::Standard,
            ),
            last_muzzle_kick_offset: ([0.0; 3], [0.0; 3]),
            last_reload_phase_pose: None,
            last_ads_viewmodel_sample: None,
            status_tracker: TargetStatusTracker::new(),
            projectile_pattern_index: 0,
            empty_collision: CollisionWorld::new(Vec::new()),
            trigger_rng: GameRng::from_world_seed(0x5349_5246, ow_core::ParityMode::Off),
            target_registry: HostTargetRegistry::new(),
            pending_vm_projectile_hits: Vec::new(),
            projectile_damage_log: Vec::new(),
            last_projectile_samples: Vec::new(),
            last_thrown_rocks_non_empty: false,
            last_projectile_explosions: Vec::new(),
            sanctuary_mission: None,
            sanctuary_mission_synced_rev: 0,
            sanctuary_range: SanctuaryRangeCombatState::empty(),
            host_down: {
                let mut down = HostPlayDownRuntime::default();
                down.set_respawn_station(spawn_location, spawn_rotation);
                down
            },
            host_down_health_override: false,
            host_down_owns_constraints: false,
            status_toast: None,
            prev_location,
            spawn_location,
            spawn_rotation,
            map_label: "Sanctuary".to_string(),
            sim_time_sec: 0.0,
            interact_held: false,
            pause_menu: PauseMenuState::bl2_default(),
            quit_requested: false,
            badass_rank_view: None,
            badass_rank_revision: 0,
            badass_rank_synced_rev: 0,
            pending_vendor_clicks: Vec::new(),
            pending_pause_clicks: Vec::new(),
            fast_travel_stations: FastTravelStationsState::empty(),
            fast_travel_menu: FastTravelMenuState::default(),
            pending_fast_travel_actions: Vec::new(),
            fast_travel_tunnel_sec: None,
            fast_travel_warp: FastTravelWarpState::Idle,
            fast_travel_arrival_no_fee: false,
            rerez_station_loc: [
                spawn_location[0] as f32,
                spawn_location[1] as f32,
                spawn_location[2] as f32,
            ],
            rerez_exit_loc: [
                spawn_location[0] as f32,
                spawn_location[1] as f32,
                spawn_location[2] as f32,
            ],
            rerez_exit_yaw_rad: (f64::from(spawn_rotation.yaw) * std::f64::consts::TAU / 65536.0) as f32,
            last_respawn_cost_notice: None,
            player_level: crate::loadout::DEFAULT_LOADOUT_LEVEL,
            player_experience: 0,
            campaign_start_profile: None,
            saved_skill_points_unspent: earned_points_for_level(crate::loadout::DEFAULT_LOADOUT_LEVEL),
            saved_skill_allocations: Vec::new(),
            saved_sanctuary_mission_state: None,
            save_slot_id: None,
            visited_teleporters: vec!["Sanctuary".to_string()],
            last_travel_station: "Sanctuary".to_string(),
            saved_play_time_offset_sec: 0.0,
            installed_travel_destinations: Vec::new(),
            cooked_dir: None,
            pending_map_transition: None,
            front_end_menu: FrontEndMenuState {
                open: false,
                ..FrontEndMenuState::new(false)
            },
            menu_stage: None,
            pending_continue_save: None,
            entered_live_play: true,
            pending_front_end_actions: Vec::new(),
            dialog_subtitle: None,
            dialog_subtitle_queue: std::collections::VecDeque::new(),
            pending_world_sfx_events: Vec::new(),
            pending_extra_audio_cues: Vec::new(),
            pending_elemental_bursts: Vec::new(),
            grenade_pool: GrenadePool::new(),
            grenade_count: crate::hud_movie::PLAY_FALLBACK_GRENADES,
            grenade_max: crate::hud_movie::PLAY_FALLBACK_GRENADES,
            grenade_throw_latched: false,
            grenade_throw_timer_s: 0.0,
            melee_state: MeleeState::new(crate::loadout::DEFAULT_LOADOUT_LEVEL.clamp(1, 80) as u8),
            melee_latched: false,
            pending_melee_roid_bonus: 0.0,
            ads_state: AdsState::default(),
            ads_turn_rem: (0.0, 0.0),
            sprint_active: false,
            sprint_wanted: false,
            sprint_press_latched: false,
            prev_heard_fast: false,
            sprint_suppressed_until_release: false,
            sprint_blend: 0.0,
            last_ads_weapon_key: None,
            script_ads_override: None,
            loot_containers: LootContainerRegistry::new(),
            container_socket_poses: crate::loot_meshes::ContainerSocketPoseTable::new(),
            loot_container_open_seq: 0,
            hitmarker: None,
            directional_damage_arcs: Vec::new(),
            xp_popups: Vec::new(),
            level_up_banner: None,
            action_skill: ActionSkillRuntime::new(ActiveActionSkillKind::Phaselock),
            gunzerk_ammo_accum: 0.0,
            shield_breaking_pulse: false,
            outdoor_encounters_seeded: false,
            equipped_gear_stats: EquippedGearCombatStats::default(),
            badass_rank: BadassRankProfile::default(),
            world_encounters: None,
            enemy_projectiles: Vec::new(),
            campaign_missions: CampaignMissionRunner::new(),
            skill_runtime: SkillEffectsActionSkillRuntime::for_class(VaultHunterClass::Siren),
            skill_damage_taken_mult: 1.0,
            vehicles: VehicleWorldManager::for_map("Sanctuary_P", false),
            vehicle_ram_cooldown_sec: 0.0,
            last_damaged_enemy_id: None,
            last_damaged_enemy_is_range: false,
            last_damaged_enemy_linger_sec: 0.0,
            last_damaged_boss_id: None,
            last_damaged_boss_linger_sec: 0.0,
            early_campaign: None,
            story_portals: None,
            cooked_ch1_anchors: None,
            cooked_eye_rip_matinee: None,
            cooked_ch2_anchors: None,
            cooked_ch3_anchors: None,
            cooked_sanctuary_anchors: None,
            last_boss_intro_card_id: None,
            last_boss_intro_flavortext_played: false,
            black_market: BlackMarketCatalog::default_sanctuary(),
            black_market_selected_index: 0,
            black_market_toast: None,
            pending_maya_vfx: Vec::new(),
            last_cloud_kill_center: None,
            pre_rolled_starter_pistol: None,
            saved_campaign_state: None,
            last_early_campaign_actors: Vec::new(),
            last_early_campaign_director_camera: None,
            early_campaign_hit_flash_timers: DetMap::new(),
            last_damaged_early_actor_id: None,
            last_damaged_early_actor_linger_sec: 0.0,
            last_damaged_early_boss_id: None,
            last_damaged_early_boss_linger_sec: 0.0,
            early_campaign_floating_damage: Vec::new(),
            last_early_campaign_fanfare_seq: 0,
            text_catalog: None,
            cabinet_door_slots: Vec::new(),
            last_cabinet_open_frac: -1.0,
            cabinet_item1_socket: None,
            cabinet_perched_pistol_id: None,
            viewmodel_sway: crate::viewmodel::ViewModelSway::new(),
            prev_sway_view: None,
            generic_button_slots: Vec::new(),
            last_generic_button_green: None,
            boss_intro_freeze_active: false,
            angel_vog: crate::angel_vog::AngelVogState::new(),
            angel_vog_assets: None,
            user_options: HostUserOptions::default(),
            pause_options_menu: OptionsMenuState::default(),
            pause_options_open: false,
            user_options_fov_override: false,
            last_modal_open: false,
            pending_wave5_vfx: Wave5VfxQueues::default(),
            eye_rip_audio_stage: 0,
            menumap_camera_rig: None,
            mission_turn_in: Rc::new(RefCell::new(
                crate::missions_movie::MissionTurnInState::new(),
            )),
            mission_turn_in_modal_enabled: false,
            pending_mission_turn_in: None,
            turn_in_hud_bootup_override: None,
            turn_in_hud_bootup_seq: 900_000,
            kismet_live_authority: false,
            kismet_bridge_needs_clear: true,
            kismet_live_telemetry: KismetLiveTelemetry::default(),
            live_kismet_camera_fade: None,
            live_matinee_presentation: crate::world::matinee::MatineePresentationFrame::default(),
            live_matinee_director_camera: None,
            kismet_dialog_dedup_set: DetSet::new(),
            kismet_dialog_dedup_ring: std::collections::VecDeque::new(),
            kismet_dispatched_event_names: DetSet::new(),
            kismet_dispatched_event_names_ring: std::collections::VecDeque::new(),
            kismet_dispatched_short_ids: DetSet::new(),
            kismet_dispatched_short_ids_ring: std::collections::VecDeque::new(),
            next_kismet_dialog_line_id: 0x4B49_534D_0000_0001,
            recent_kismet_ai_cmds: std::collections::VecDeque::new(),
            recent_kismet_mission_cmds: std::collections::VecDeque::new(),
            pending_visibility_overrides: std::collections::VecDeque::new(),
            recent_kismet_switch_cmds: std::collections::VecDeque::new(),
            recent_kismet_attachment_cmds: std::collections::VecDeque::new(),
            live_claptrap_shovel_switch: None,
            live_planted_shovel_visible: false,
            live_kismet_cinematic_mode: None,
            live_kismet_input_locked: None,
            level_collision: None,
            last_door_bvh_state: DetMap::new(),
            collision_source_labels: DetMap::new(),
            opening_white_fade_seeded: false,
            late_attached_kismet_opening_vo_suppressed: false,
            level_up_count: 0,
            active_new_u_station_idx: None,
            last_generic_mission_log_view: None,
            last_weather_exposure: 1.0,
            last_footstep_surface: crate::audio::FootstepSurface::Concrete,
            last_synced_skill_allocations: Vec::new(),
            camera_impulses: crate::camera::CombatCameraFeel::new(),
            enemy_explosive_rockets: Vec::new(),
            dropped_first_hour_bosses: DetSet::new(),
            hammerlock_starter_shield_gifted: false,
            challenge_tracker: crate::challenges_movie::ChallengeTracker::new_first_hour("Sanctuary"),
            hud_toast_queue: crate::hud_movie::HudToastQueue::new(),
            hud_damage_arcs: crate::hud_movie::DirectionalDamageArcState::new(),
            hud_damage_number_feed: crate::hud_movie::FloatingDamageNumberFeed::new(),
            movement_controller: {
                let mut mc =
                    crate::movement::PlayerMovementController::spawn_maya(spawn_location, spawn_rotation);
                mc.base_params = standing_params;
                mc.mover = mover;
                mc
            },
            hold_interact: PlayHoldInteractState::default(),
        }
    }

    /// Authoritatively toggles a collision source across BOTH `self.world` and `self.level_collision`
    /// (plus `self.pending_collision_toggles` on transitions) so a later dynamic door BVH rebuild
    /// (`lc.with_applied_source_transforms()`) can never silently re-enable a disabled source.
    pub(super) fn set_collision_source_enabled(&mut self, source: u32, enabled: bool) {
        let prev = self.world.is_source_enabled(source);
        self.world.set_source_enabled(source, enabled);
        if let Some(lc) = self.level_collision.as_mut() {
            lc.set_source_enabled(source, enabled);
        }
        if prev != enabled {
            self.pending_collision_toggles.push((source, enabled));
        }
    }

    /// Attaches full [`crate::movement::level::LevelCollision`] (including `DynamicBlockingVolume`
    /// sources, per-source material/mesh labels, and dynamic door rigid transforms; Wave G2-1).
    pub fn with_level_collision(mut self, lc: crate::movement::level::LevelCollision) -> Self {
        self.world = lc.with_applied_source_transforms();
        for (&src, lbl) in &lc.extra_source_labels {
            self.collision_source_labels.insert(src, lbl.clone());
        }
        self.level_collision = Some(lc);
        self
    }

    /// Read-only access to the attached [`crate::movement::level::LevelCollision`], if any.
    pub fn level_collision(&self) -> Option<&crate::movement::level::LevelCollision> {
        self.level_collision.as_ref()
    }

    /// Attaches explicit `Brush::source -> material/mesh label` metadata for dynamic
    /// `Mover::ground_source()` -> [`crate::audio::FootstepSurface`] classification (Wave G2-1).
    pub fn with_collision_source_labels(mut self, labels: DetMap<u32, String>) -> Self {
        for (src, lbl) in labels {
            self.collision_source_labels.insert(src, lbl);
        }
        self
    }

    /// Applies Kismet `DynamicBlockingVolume` collision toggles onto [`Self::level_collision`]
    /// (or matching `self.collision_source_labels` when no `LevelCollision` is attached) and
    /// mirrors them onto `self.world` + `self.pending_collision_toggles` (Wave G2-1).
    pub fn apply_kismet_collision_toggles(
        &mut self,
        toggles: &[crate::world::kismet_runtime::KismetCollisionToggleCommand],
    ) -> usize {
        if toggles.is_empty() {
            return 0;
        }
        let mut applied = 0usize;
        if let Some(lc) = self.level_collision.as_mut() {
            applied = crate::world::apply_kismet_collision_toggles(lc, toggles);
            if applied > 0 {
                for toggle in toggles {
                    if let Some(src) = lc.dynamic_blocking_volume_source(&toggle.actor_path) {
                        let prev = self.world.is_source_enabled(src);
                        self.world.set_source_enabled(src, toggle.enabled);
                        if prev != toggle.enabled {
                            self.pending_collision_toggles.push((src, toggle.enabled));
                        }
                    }
                }
            }
            return applied;
        }
        for toggle in toggles {
            let needle_leaf = toggle
                .actor_path
                .rsplit(['.', ':'])
                .next()
                .unwrap_or(&toggle.actor_path);
            let matched: Vec<u32> = self
                .collision_source_labels
                .iter()
                .filter_map(|(&src, lbl)| {
                    let lbl_leaf = lbl.rsplit(['.', ':']).next().unwrap_or(lbl);
                    (lbl.eq_ignore_ascii_case(&toggle.actor_path)
                        || lbl_leaf.eq_ignore_ascii_case(needle_leaf))
                    .then_some(src)
                })
                .collect();
            for src in matched {
                self.set_collision_source_enabled(src, toggle.enabled);
                applied += 1;
            }
        }
        applied
    }

    /// Returns `true` once the player has reached BL2's Action Skill unlock level
    /// (`MAYA_ACTION_SKILL_UNLOCK_LEVEL = 5`; Wave G2-1 / Wave 2; **UNVERIFIED**).
    pub fn is_action_skill_unlocked(&self) -> bool {
        self.player_level >= u32::from(crate::skill_effects::MAYA_ACTION_SKILL_UNLOCK_LEVEL)
    }

    /// Monotonic count of real gameplay level-ups for native `Bl2HudState` (`p1.levelup`).
    pub fn level_up_count(&self) -> u32 {
        self.level_up_count
    }

    /// Mutable access to the H4 player [`Mover`] for synthetic integration tests and host positioning.
    pub fn mover_mut(&mut self) -> &mut Mover {
        &mut self.mover
    }

    /// Grants player XP through the live level-up path (incrementing `level_up_count` on real level-ups).
    pub fn grant_player_xp(&mut self, xp: u32) {
        self.award_player_xp(xp);
    }

    /// Sets the carried ammo reserve for a specific [`WeaponFamily`].
    pub fn set_ammo_reserve(&mut self, family: WeaponFamily, amount: i32) {
        let idx = family_index(family);
        if idx < self.ammo_reserves.len() {
            self.ammo_reserves[idx] = amount.clamp(0, self.ammo_caps[idx]);
        }
    }

    /// Returns the carried ammo cap for a specific [`WeaponFamily`].
    pub fn ammo_cap(&self, family: WeaponFamily) -> i32 {
        self.ammo_caps[family_index(family)]
    }

    /// Sets the carried grenade count and capacity.
    pub fn set_grenade_count(&mut self, count: u32, max: u32) {
        self.grenade_max = max.max(1);
        self.grenade_count = count.min(self.grenade_max);
    }

    /// Replaces the equipped [`PlayLoadout`] and updates the active weapon gun state.
    pub fn set_loadout(&mut self, loadout: PlayLoadout) {
        if let Some(slot) = loadout.active_slot() {
            self.gun = slot.gun.clone();
            self.pending_gun_swap = Some(slot.gun.clone());
        }
        self.loadout = Some(loadout);
        self.loadout_revision = self.loadout_revision.wrapping_add(1);
        self.sync_active_weapon_manufacturer_feel();
        self.sync_muzzle_kick_spring_for_active_manufacturer();
    }

    /// Returns `true` when fast travel is unlocked for the current map/session (always `true`
    /// outside fresh pre-unlock `Glacial_P`).
    pub(super) fn is_fast_travel_unlocked_for_pause(&self) -> bool {
        if !crate::ai::is_glacial_story_map(&self.map_label) {
            return true;
        }
        self.early_campaign.as_ref().is_some_and(|ec| {
            let save = ec.save_state();
            !save.unlocked_fast_travel_stations.is_empty()
                || save.has_story_flag(crate::early_campaign::FLAG_GLACIAL_EXIT_UNLOCKED)
        })
    }

    /// Casts 5 upward sky-visibility traces (`+1200 uu`: straight up + 4 angled rays) from eye
    /// position against `self.world`, returning outdoor exposure in `0.0..=1.0` (`0.0` indoors
    /// under a shelter roof, `1.0` open sky; Wave G2-1; **UNVERIFIED**).
    pub fn compute_weather_exposure(&self) -> f32 {
        if self.world.brushes().is_empty() {
            return 1.0;
        }
        let eye = self.mover.eye();
        if !eye.iter().all(|c| c.is_finite()) {
            return 1.0;
        }
        let ray_len = 1_200.0_f64;
        let zero = 0.0_f64;
        let tilt = 0.35_f64;
        let up = sqrt_f64(1.0 - tilt * tilt);
        let rays = [
            [zero, zero, 1.0],
            [tilt, zero, up],
            [-tilt, zero, up],
            [zero, tilt, up],
            [zero, -tilt, up],
        ];
        const PROBE: Shape = Shape::Cylinder {
            radius: 2.0,
            half_height: 2.0,
        };
        let start = [eye[0], eye[1], eye[2] + 16.0];
        let mut clear = 0u32;
        for dir in rays {
            let end = [
                start[0] + dir[0] * ray_len,
                start[1] + dir[1] * ray_len,
                start[2] + dir[2] * ray_len,
            ];
            let hit = self.world.trace(&PROBE, start, end);
            if !hit.start_solid && !hit.blocked() {
                clear += 1;
            }
        }
        (clear as f32 / rays.len() as f32).clamp(0.0, 1.0)
    }

    /// Resolves a collision source index into a [`crate::audio::FootstepSurface`] using attached
    /// source mesh/material labels (Wave G2-1 / Wave 8A; **UNVERIFIED**).
    fn classify_collision_source_surface(&self, src: u32) -> Option<crate::audio::FootstepSurface> {
        let label = self
            .collision_source_labels
            .get(&src)
            .map(String::as_str)
            .or_else(|| {
                self.level_collision
                    .as_ref()
                    .and_then(|lc| lc.extra_source_labels.get(&src))
                    .map(String::as_str)
            })
            .or_else(|| self.labels.get(src as usize).map(String::as_str));
        label.and_then(crate::audio::cues::try_classify_footstep_surface)
    }

    /// Classifies `Mover::ground_source()` into a [`crate::audio::FootstepSurface`] using attached
    /// source mesh/material labels, falling back to `footstep_surface_for_map(&self.map_label)`
    /// (Wave G2-1; **UNVERIFIED**).
    pub fn compute_footstep_surface(&self) -> crate::audio::FootstepSurface {
        let map_default = crate::audio::footstep_surface_for_map(&self.map_label);
        let Some(src) = self.mover.ground_source() else {
            return map_default;
        };
        self.classify_collision_source_surface(src)
            .unwrap_or(map_default)
    }

    /// Traces downward beneath an arbitrary world actor position `pos_uu` to classify the
    /// supporting floor/terrain [`crate::audio::FootstepSurface`] (for spatialized NPC/enemy
    /// footsteps), falling back to `footstep_surface_for_map(&self.map_label)` (Wave 8A; **UNVERIFIED**).
    pub fn classify_surface_at(&self, pos_uu: [f64; 3]) -> crate::audio::FootstepSurface {
        let map_default = crate::audio::footstep_surface_for_map(&self.map_label);
        if self.world.brushes().is_empty() || !pos_uu.iter().all(|c| c.is_finite()) {
            return map_default;
        }
        const PROBE: Shape = Shape::Cylinder {
            radius: 4.0,
            half_height: 4.0,
        };
        let start = [pos_uu[0], pos_uu[1], pos_uu[2] + 32.0];
        let end = [pos_uu[0], pos_uu[1], pos_uu[2] - 128.0];
        let hit = self.world.trace(&PROBE, start, end);
        if !hit.blocked() {
            return map_default;
        }
        hit.brush
            .and_then(|idx| self.world.brushes().get(idx as usize))
            .and_then(|b| self.classify_collision_source_surface(b.source))
            .unwrap_or(map_default)
    }

    /// Dynamically activates the nearest downstream New-U checkpoint station on proximity
    /// (`<= 420 uu`), updating `self.active_new_u_station_idx` and `self.host_down`'s respawn
    /// station so respawns always use the player's latest reached checkpoint (Wave G2-1).
    pub(super) fn update_active_new_u_checkpoint(&mut self) {
        let stations = self.fast_travel_stations.stations();
        if stations.is_empty() {
            return;
        }
        const ACTIVATE_RADIUS_SQ: f64 = 420.0 * 420.0;
        let loc = self.mover.location;
        let mut nearest: Option<(usize, f64)> = None;
        for (idx, st) in stations.iter().enumerate() {
            if !st.location.iter().all(|c| c.is_finite()) {
                continue;
            }
            let dx = loc[0] - f64::from(st.location[0]);
            let dy = loc[1] - f64::from(st.location[1]);
            let dz = (loc[2] - f64::from(st.location[2])).abs();
            let d2 = dx * dx + dy * dy;
            if d2 <= ACTIVATE_RADIUS_SQ && dz <= 260.0 && nearest.is_none_or(|(_, bd)| d2 < bd) {
                nearest = Some((idx, d2));
            }
        }
        if let Some((idx, _)) = nearest
            && self.active_new_u_station_idx != Some(idx)
        {
            self.active_new_u_station_idx = Some(idx);
            if let Some(st) = self.fast_travel_stations.stations().get(idx) {
                let rot = st
                    .exit_points
                    .first()
                    .map(|ep| ep.rotation)
                    .unwrap_or(st.rotation);
                let respawn_loc = st
                    .exit_points
                    .first()
                    .map(|ep| [f64::from(ep.location[0]), f64::from(ep.location[1]), f64::from(ep.location[2])])
                    .unwrap_or([f64::from(st.location[0]), f64::from(st.location[1]), f64::from(st.location[2])]);
                self.host_down.set_respawn_station(respawn_loc, rot);
            }
        }
    }

    /// Resolves `(station_loc, exit_loc, exit_rot)` preferring the player's dynamically activated
    /// New-U checkpoint and its cooked exit/station yaw (never hardcoding `16384`; Wave G2-1).
    pub(super) fn select_active_new_u_respawn_pose(
        &mut self,
        fallback_loc: [f32; 3],
        fallback_rot: Rotator,
    ) -> ([f32; 3], [f32; 3], Rotator) {
        let primary_idx = self
            .fast_travel_stations
            .primary_fast_travel()
            .and_then(|p| {
                self.fast_travel_stations
                    .stations()
                    .iter()
                    .position(|s| s.path == p.path)
            });
        // If a downstream New-U checkpoint (distinct from primary) was dynamically activated,
        // respawn from that checkpoint using its cooked exit point / yaw.
        if let Some(idx) = self.active_new_u_station_idx
            && Some(idx) != primary_idx
            && let Some(st) = self.fast_travel_stations.stations().get(idx)
        {
            let station_loc = st.location;
            if let Some(ep) = st.exit_points.first() {
                return (
                    station_loc,
                    ep.location,
                    Rotator::new(0, frame::normalize_axis(ep.rotation.yaw), 0),
                );
            }
            return (
                station_loc,
                [station_loc[0], station_loc[1], station_loc[2] + 80.0],
                Rotator::new(0, frame::normalize_axis(st.rotation.yaw), 0),
            );
        }
        if let Some(primary) = self.fast_travel_stations.primary_fast_travel() {
            let station_loc = primary.location;
            let cooked_rot = Rotator::new(0, frame::normalize_axis(primary.rotation.yaw), 0);
            if let Some((exit_loc, yaw_deg)) = self.fast_travel_stations.next_respawn_exit_point() {
                let yaw_ru = (f64::from(yaw_deg) * 65536.0 / 360.0).round() as i32;
                return (station_loc, exit_loc, Rotator::new(0, frame::normalize_axis(yaw_ru), 0));
            }
            return (station_loc, fallback_loc, cooked_rot);
        }
        (fallback_loc, fallback_loc, fallback_rot)
    }

    /// Formats a cooked map package stem for the Pause Menu header while preserving custom
    /// display labels verbatim (e.g. `"Glacial_P"` -> `"Windshear Waste"`, `"SynthSanctuary"` -> `"SynthSanctuary"`).
    pub(super) fn pause_map_display_name(map_label: &str) -> String {
        let stem = map_label
            .rsplit([':', '/', '\\', '.'])
            .next()
            .unwrap_or(map_label)
            .trim();
        let lower = stem.to_ascii_lowercase();
        if lower == "glacial_p" || lower == "glacialintro_p" {
            return "Windshear Waste".to_string();
        }
        if lower == "southernshelf_p" {
            return "Southern Shelf".to_string();
        }
        if lower == "sanctuary_p" || lower == "sanctuaryair_p" {
            return "Sanctuary".to_string();
        }
        if lower == "interlude_p" {
            return "Three Horns - Divide".to_string();
        }
        if lower == "ice_p" {
            return "Three Horns - Valley".to_string();
        }
        if lower == "frost_p" {
            return "Frostburn Canyon".to_string();
        }
        if lower == "dam_p" {
            return "Bloodshot Stronghold".to_string();
        }
        if stem.contains('_') || map_label.contains('/') || map_label.contains('\\') || map_label.contains('.') {
            map_display_name(map_label)
        } else {
            map_label.to_string()
        }
    }

    /// Dispatches a Pause Menu action cleanly in `PlayWorld`:
    /// - `ToggleOptionsHint` opens the interactive Pause -> Options submenu (`pause_options_open = true`)
    ///   instead of silently toggling `RespawnSpeedMode`.
    /// - `ReturnToSanctuary` is blocked while on `Glacial_P` before fast-travel unlock.
    pub(super) fn handle_pause_action(&mut self, action: PauseMenuAction) {
        match action {
            PauseMenuAction::ToggleOptionsHint => {
                self.open_pause_options();
            }
            PauseMenuAction::ReturnToSanctuary if !self.is_fast_travel_unlocked_for_pause() => {
                self.pause_menu.status_note =
                    Some("Fast Travel is locked until you reach Southern Shelf.".to_string());
            }
            other => {
                self.execute_pause_action(other);
            }
        }
    }

    /// Builds a generic [`MissionLogTabView`] from `early_campaign` + `campaign_missions` so the
    /// ECHO Mission Log tab works on ALL maps (not only `Sanctuary_P`; Wave G2-1).
    pub(super) fn build_generic_mission_log_view(
        &self,
        early_tracker: Option<&MissionTrackerState>,
    ) -> Option<MissionLogTabView> {
        if self.early_campaign.as_ref().is_some_and(|ec| !ec.is_hud_booted()) {
            return None;
        }
        let need = xp_required_for_next_level(self.player_level).max(1);
        let xp_pct = ((self.player_experience.max(0) * 100) / need).clamp(0, 99) as u8;
        if let Some(tracker) = early_tracker {
            let objectives: Vec<MissionObjectiveView> = tracker
                .lines
                .iter()
                .map(|l| MissionObjectiveView {
                    label: l.text.clone(),
                    completed: l.complete,
                    optional: l.optional,
                    progress: None,
                })
                .collect();
            let mut tracked_missions = vec![MissionEntryView {
                title: tracker.mission.clone(),
                level: self.player_level.max(1),
                completed: false,
                tracked: true,
            }];
            if let Some(ec) = self.early_campaign.as_ref() {
                for (mid, rec) in &ec.save_state().mission_progress {
                    if rec.status == ow_save::campaign::MissionSaveStatus::Completed {
                        let label = mid.replace('_', " ").to_ascii_uppercase();
                        if !tracked_missions
                            .iter()
                            .any(|e| e.title.eq_ignore_ascii_case(&label))
                        {
                            tracked_missions.push(MissionEntryView {
                                title: label,
                                level: 1,
                                completed: true,
                                tracked: false,
                            });
                        }
                    }
                }
            }
            let (reward_xp, reward_credits) = if tracker
                .mission
                .to_ascii_uppercase()
                .contains("MY FIRST GUN")
            {
                (
                    crate::early_campaign::MY_FIRST_GUN_REWARD_XP,
                    crate::early_campaign::MY_FIRST_GUN_REWARD_CASH,
                )
            } else if tracker
                .mission
                .to_ascii_uppercase()
                .contains("BLINDSIDED")
            {
                (
                    crate::early_campaign::BLINDSIDED_REWARD_XP,
                    crate::early_campaign::BLINDSIDED_REWARD_CASH,
                )
            } else {
                let default_reward = (150, 50);
                default_reward
            };
            return Some(MissionLogTabView {
                active_mission_title: tracker.mission.clone(),
                active_mission_summary: objectives
                    .first()
                    .map(|o| o.label.clone())
                    .unwrap_or_default(),
                active_mission_level: self.player_level.max(1),
                active_mission_reward_xp: reward_xp,
                active_mission_reward_credits: reward_credits,
                objectives,
                tracked_missions,
                player_level: self.player_level.max(1),
                xp_percent: xp_pct,
            });
        }
        if self.early_campaign.is_none() {
            return None;
        }
        if self.is_sanctuary_hub_map()
            && let Some(m) = self.sanctuary_mission.as_ref()
        {
            let mission_title = m.mission_title().to_string();
            let mission_level = m.mission_level().max(self.player_level.max(1));
            let mut tracked_missions = vec![MissionEntryView {
                title: mission_title.clone(),
                level: mission_level,
                completed: false,
                tracked: true,
            }];
            if let Some(ec) = self.early_campaign.as_ref() {
                for (mid, rec) in &ec.save_state().mission_progress {
                    if rec.status == ow_save::campaign::MissionSaveStatus::Completed {
                        let label = mid.replace('_', " ").to_ascii_uppercase();
                        if !tracked_missions
                            .iter()
                            .any(|e| e.title.eq_ignore_ascii_case(&label))
                        {
                            tracked_missions.push(MissionEntryView {
                                title: label,
                                level: 1,
                                completed: true,
                                tracked: false,
                            });
                        }
                    }
                }
            }
            return Some(MissionLogTabView {
                active_mission_title: mission_title,
                active_mission_summary:
                    "Visit Marcus at Marcus Munitions to test elemental fire weapons on the Sanctuary firing range."
                        .to_string(),
                active_mission_level: mission_level,
                active_mission_reward_xp: m.reward_xp(),
                active_mission_reward_credits: m.reward_credits(),
                objectives: vec![MissionObjectiveView {
                    label: "Talk to Marcus".to_string(),
                    completed: false,
                    optional: false,
                    progress: None,
                }],
                tracked_missions,
                player_level: self.player_level.max(1),
                xp_percent: xp_pct,
            });
        }
        let (title, lines) = self.campaign_missions.hud_tracker_lines();
        if title.is_empty() {
            return None;
        }
        let objectives: Vec<MissionObjectiveView> = lines
            .into_iter()
            .map(|l| MissionObjectiveView {
                label: l,
                completed: false,
                optional: false,
                progress: None,
            })
            .collect();
        Some(MissionLogTabView {
            active_mission_title: title.clone(),
            active_mission_summary: objectives
                .first()
                .map(|o| o.label.clone())
                .unwrap_or_default(),
            active_mission_level: self.player_level.max(1),
            active_mission_reward_xp: 0,
            active_mission_reward_credits: 0,
            objectives,
            tracked_missions: vec![MissionEntryView {
                title,
                level: self.player_level.max(1),
                completed: false,
                tracked: true,
            }],
            player_level: self.player_level.max(1),
            xp_percent: xp_pct,
        })
    }

    /// Enables or disables the two-page BL2 `UI_Mission.MissionInterface` turn-in modal for
    /// interactive desktop `--play` sessions (Wave 6 W6-9 / W6-11).
    pub fn with_mission_turn_in_modal(mut self, enabled: bool) -> Self {
        self.mission_turn_in_modal_enabled = enabled;
        self
    }

    /// Returns a cloned [`MissionTurnInHandle`] shared with [`PlayDrawer`] to render real
    /// `UI_Mission.MissionInterface` (or [`crate::missions_movie::MissionTurnInFallbackOverlay`]).
    pub fn mission_turn_in_handle(&self) -> MissionTurnInHandle {
        Rc::clone(&self.mission_turn_in)
    }

    /// True when the BL2 Mission Turn-In / Accept modal is currently open.
    pub fn mission_turn_in_is_open(&self) -> bool {
        self.mission_turn_in.borrow().is_open()
    }

    /// Opens the BL2 Mission Turn-In modal directly on Page 1 (`ReviewTurnIn`; useful for live
    /// wiring and deterministic unit tests).
    pub fn open_mission_turn_in(&mut self, view: crate::missions_movie::MissionTurnInView) {
        self.mission_turn_in.borrow_mut().open_turn_in(view);
    }

    /// Configures the map display label surfaced in the Pause Menu header (Wave 2), initializes
    /// Catch-A-Ride vehicle support from [`map_zone_profile_for`], and advances any matching
    /// [`CampaignMissionRunner::record_map_arrival`] travel objectives (lane PHASE-BC-LIVE-WIRE; **UNVERIFIED**).
    pub fn with_map_name(mut self, name: impl Into<String>) -> Self {
        let trimmed = name.into();
        if !trimmed.trim().is_empty() {
            let clean = trimmed.trim().to_string();
            if !self
                .visited_teleporters
                .iter()
                .any(|t| t.eq_ignore_ascii_case(&clean))
            {
                self.visited_teleporters.push(clean.clone());
            }
            self.last_travel_station = clean.clone();
            let zone_profile = map_zone_profile_for(&clean);
            self.vehicles = VehicleWorldManager::for_map_with_cooked_dir(
                &clean,
                zone_profile.supports_vehicles,
                self.cooked_dir.as_deref(),
            );
            let arrival_toasts = self.campaign_missions.record_map_arrival(&clean);
            if let Some(toast) = arrival_toasts.last() {
                self.set_status_toast(toast.clone());
            }
            self.map_label = clean.clone();
            self.challenge_tracker.set_area_name(&clean);
            self.kismet_bridge_needs_clear = true;
            if let Some(bridge) = self.action_bridge.as_ref() {
                clear_kismet_presentation(bridge);
            }
        }
        self
    }

    /// Attaches cooked or built-in [`LevelTravelPortalSet`] gateways for opening-campaign travel
    /// (lane STORY-C3, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub fn with_story_portals(mut self, portals: LevelTravelPortalSet) -> Self {
        self.story_portals = Some(portals);
        if self.early_campaign.is_some() {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Attaches dynamically discovered Chapter 1 (`Glacial_P`) cooked landmark anchors to
    /// [`EarlyCampaignController`] (lane REAL-PARITY-UNARMED-ANCHORS, AI-assisted (Antigravity /
    /// Gemini 4 Neon); **UNVERIFIED** host placement).
    pub fn with_cooked_chapter1_anchors(mut self, anchors: CookedChapter1Anchors) -> Self {
        let mut sanitized = anchors.sanitized();
        if let Some(kd) = sanitized.knuckle_dragger {
            sanitized.knuckle_dragger = Some([kd[0], kd[1], self.snap_perched_den_to_floor(kd)]);
        }
        let den_n = usize::from(sanitized.bullymong_den_count).min(sanitized.bullymong_dens.len());
        for den in &mut sanitized.bullymong_dens[..den_n] {
            den[2] = self.snap_perched_den_to_floor(*den);
        }
        self.cooked_ch1_anchors = Some(sanitized);
        if self.early_campaign.is_some() {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Attaches the dynamically discovered Chapter 1 (`Glacial_P`) cooked Eye-Rip Matinee
    /// (`InterpData_11`) to [`EarlyCampaignController`] (lane W6B-INT-WIRE-ALL; **UNVERIFIED**).
    pub fn with_cooked_eye_rip_matinee(mut self, matinee: CookedEyeRipMatinee) -> Self {
        self.cooked_eye_rip_matinee = Some(matinee);
        if self.early_campaign.is_some() {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Attaches dynamically discovered Chapter 2 (`SouthernShelf_P`) cooked landmark anchors to
    /// [`EarlyCampaignController`] (lane PERF-4, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** host placement).
    pub fn with_cooked_chapter2_anchors(mut self, anchors: CookedChapter2Anchors) -> Self {
        self.cooked_ch2_anchors = Some(anchors.sanitized());
        if self.early_campaign.is_some() {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Attaches dynamically discovered Chapter 3 (`Ice_P`) cooked landmark anchors to
    /// [`EarlyCampaignController`] (lane PERF-4, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** host placement).
    pub fn with_cooked_chapter3_anchors(mut self, anchors: CookedChapter3Anchors) -> Self {
        self.cooked_ch3_anchors = Some(anchors.sanitized());
        if self.early_campaign.is_some() {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Attaches dynamically discovered Sanctuary (`Sanctuary_P`) cooked NPC, Firing Range, and
    /// ambient patrol anchors to [`EarlyCampaignController`] (lane W3-INTEGRATION-HOST,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host placement).
    pub fn with_cooked_sanctuary_anchors(mut self, anchors: CookedSanctuaryAnchors) -> Self {
        self.cooked_sanctuary_anchors = Some(anchors.sanitized());
        if self.early_campaign.is_some() {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Read-only access to Crazy Earl's Black Market Eridium SDU catalog.
    pub fn black_market(&self) -> &BlackMarketCatalog {
        &self.black_market
    }

    /// Mutable access to Crazy Earl's Black Market Eridium SDU catalog.
    pub fn black_market_mut(&mut self) -> &mut BlackMarketCatalog {
        &mut self.black_market
    }

    /// Returns `true` when Crazy Earl's `ShopKind::BlackMarket` vendor is currently open.
    pub(super) fn is_open_vendor_black_market(&self) -> bool {
        self.vendors
            .open_machine_index()
            .and_then(|idx| self.vendors.machines().get(idx))
            .is_some_and(|m| m.kind == ow_mission::vendors::ShopKind::BlackMarket)
    }

    /// Attaches a runtime [`GameTextCatalog`] extracted from the user's installed Borderlands 2
    /// files so subtitles, missions, world discovery areas, and prompts match verbatim at runtime.
    pub fn with_text_catalog(mut self, catalog: GameTextCatalog) -> Self {
        self.text_catalog = Some(catalog);
        if self.early_campaign.is_some() {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Attaches synthesized `Ep1_WeaponLocker` 3D cabinet door slots so the cabinet doors swing
    /// open smoothly when Chapter 1's starter pistol is looted (**UNVERIFIED** host animation).
    pub fn with_cabinet_door_slots(mut self, slots: Vec<CabinetDoorSlot>) -> Self {
        self.cabinet_door_slots = slots;
        self.last_cabinet_open_frac = -1.0;
        self
    }

    /// Attaches the cooked `Ep1_WeaponLocker` `"Item1"` socket world transform so the physical 3D
    /// starter pistol pickup rests accurately on `AutoJunkPile` inside Claptrap's cabinet
    /// (**UNVERIFIED** host presentation).
    pub fn with_cabinet_item1_socket(
        mut self,
        world_pos: [f32; 3],
        world_rot: Rotator,
    ) -> Self {
        if world_pos.iter().all(|c| c.is_finite()) {
            self.cabinet_item1_socket = Some((world_pos, world_rot));
        }
        self
    }

    /// Returns the live perched 3D starter pistol pickup ID inside `self.loot`, when spawned in
    /// Claptrap's `Ep1_WeaponLocker`.
    pub fn cabinet_perched_pistol_id(&self) -> Option<u64> {
        self.cabinet_perched_pistol_id
    }

    /// Returns the current camera view kick `(pitch_rad, yaw_rad)` from BL2's `ow_combat::firing::Kick`
    /// (`WeaponFeel::view_kick_rad`, applied purely as a view offset on [`Self::view`] without mutating
    /// `mover.view`, confirmed live in `WEAPON_PROJECTILES.md` section 10).
    pub fn camera_recoil_rad(&self) -> (f32, f32) {
        self.weapon_feel.view_kick_rad()
    }

    /// Read-only access to the active [`WeaponFeel`] (accuracy pool, `ow_combat::firing::Kick`, glow impulse).
    pub fn weapon_feel(&self) -> &WeaponFeel {
        &self.weapon_feel
    }

    /// Read-only access to the active [`crate::viewmodel::ViewModelSway`] look-lead sway controller.
    pub fn viewmodel_sway(&self) -> &crate::viewmodel::ViewModelSway {
        &self.viewmodel_sway
    }

    /// Returns the active mission objective world waypoint `[x, y, z]` (uu) from
    /// `early_campaign.active_objective_waypoint()` (falling back to `sanctuary_mission` when no
    /// opening-campaign controller is attached).
    pub fn active_waypoint_world_uu(&self) -> Option<[f32; 3]> {
        if let Some(ec) = self.early_campaign.as_ref()
            && let Some((wp_pos, _)) = ec.active_objective_waypoint()
            && wp_pos.iter().all(|c| c.is_finite())
        {
            return Some(wp_pos);
        }
        if let Some(mission) = self.sanctuary_mission.as_ref() {
            let obj_loc = match mission.stage() {
                SanctuaryFireMissionStage::NotStarted
                | SanctuaryFireMissionStage::ReadyToTurnIn => Some(mission.giver_location()),
                SanctuaryFireMissionStage::GoToRange
                | SanctuaryFireMissionStage::KillTargetWithFire => Some(mission.range_center()),
                SanctuaryFireMissionStage::Complete => None,
            };
            if let Some(wp_loc) = obj_loc
                && wp_loc.iter().all(|c| c.is_finite())
            {
                return Some([wp_loc[0] as f32, wp_loc[1] as f32, wp_loc[2] as f32]);
            }
        }
        None
    }

    /// Attaches synthesized `GenericButton` Red/Green glowing bulb slots so Chapter 1's power
    /// breaker switch visibly flips from glowing red to glowing green (**UNVERIFIED** host hook).
    pub fn with_generic_button_slots(
        mut self,
        slots: Vec<crate::doors::GenericButtonSlot>,
    ) -> Self {
        self.generic_button_slots = slots;
        self.last_generic_button_green = None;
        self
    }

    /// Supplies a pre-rolled cooked Level 1 starter pistol (`Pistol_Dahl_Starter`) so looting
    /// Chapter 1's `Ep1_WeaponLocker` (`INTERACTABLE_PISTOL_CABINET`) equips the 3D weapon
    /// without hitching on `[E]` (lane REAL-PARITY-UNARMED-ANCHORS; **UNVERIFIED**).
    pub fn with_starter_pistol_slot(mut self, slot: Option<LoadoutSlot>) -> Self {
        self.pre_rolled_starter_pistol = slot;
        self
    }

    /// Returns `true` when the player currently has no weapon equipped in any loadout slot (such
    /// as fresh Chapter 1 `Glacial_P` before looting Claptrap's `Ep1_WeaponLocker`; **UNVERIFIED**).
    pub fn is_unarmed(&self) -> bool {
        match self.loadout.as_ref() {
            Some(lo) => lo.is_empty(),
            None => {
                self.campaign_start_profile
                    .as_ref()
                    .is_some_and(|p| p.starts_unarmed)
                    && self.gun.stats().is_err()
            }
        }
    }

    /// Attaches an explicit [`CampaignSaveState`] for opening-campaign progression and initializes
    /// or re-syncs [`EarlyCampaignController`] when on a story map (lane STORY-C3, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub fn with_campaign_save(mut self, mut save: CampaignSaveState) -> Self {
        save.sanitize();
        self.saved_campaign_state = Some(save);
        if is_early_campaign_story_map(&self.map_label) && !is_front_end_menu_map(&self.map_label) {
            self.rebuild_early_campaign_for_current_map();
        }
        self
    }

    /// Read-only view of the live [`EarlyCampaignController`], when active on a story map.
    pub fn early_campaign(&self) -> Option<&EarlyCampaignController> {
        self.early_campaign.as_ref()
    }

    /// Mutable access to the live [`EarlyCampaignController`], when active on a story map.
    pub fn early_campaign_mut(&mut self) -> Option<&mut EarlyCampaignController> {
        self.early_campaign.as_mut()
    }

    /// Snaps a story actor's ground-contact Z coordinate (`feet_pos_uu[2]`) onto real walkable
    /// collision geometry beneath `(x, y)` using a bounded two-stage downward cylinder sweep
    /// `(feet_z + 90) -> (feet_z - 140)` whenever `self.world` has collision brushes:
    /// 1. Center-line probe (`Shape::Cylinder { radius: 0.0, half_height: 8.0 }`) for exact
    ///    slope-free contact on flat/sloped brushes and zero-thickness terrain triangles
    ///    (`Brush::from_triangle`, which a zero-half-height ray tunnels through because
    ///    `enter == leave` in `clip()`).
    /// 2. Character-footprint fallback (`Shape::Cylinder { radius: 24.0, half_height: 8.0 }`)
    ///    when the center-line falls through a narrow seam between discrete static-mesh
    ///    floor/ice plates (such as `Glacial_P`'s snow/ice plates over the deep canyon floor).
    ///
    /// Falls back cleanly to `feet_pos_uu[2]` when no walkable surface (`normal.z >= 0.5`) lies
    /// Probes downward for a walkable floor surface within `[pos_z - probe_down, pos_z + probe_up]`
    /// using an axis ray (`radius = 0`) followed by a 24 uu character-footprint cylinder.
    pub(super) fn probe_story_actor_floor_z(
        &self,
        pos_uu: [f32; 3],
        probe_up: f64,
        probe_down: f64,
    ) -> Option<f32> {
        if !pos_uu.iter().all(|c| c.is_finite()) || self.world.brushes().is_empty() {
            return None;
        }
        const PROBE_HALF_HEIGHT_UU: f64 = 8.0;
        const PROBES: [Shape; 2] = [
            Shape::Cylinder { radius: 0.0, half_height: PROBE_HALF_HEIGHT_UU },
            Shape::Cylinder { radius: 24.0, half_height: PROBE_HALF_HEIGHT_UU },
        ];
        let x = f64::from(pos_uu[0]);
        let y = f64::from(pos_uu[1]);
        let z = f64::from(pos_uu[2]);
        let start = [x, y, z + probe_up + PROBE_HALF_HEIGHT_UU];
        let end = [x, y, z - probe_down + PROBE_HALF_HEIGHT_UU];
        for probe in &PROBES {
            let tr = self.world.trace(probe, start, end);
            if tr.fraction < 1.0
                && !tr.start_solid
                && tr.end[2].is_finite()
                && tr.normal[2].is_finite()
                && tr.normal[2] >= 0.5
            {
                let snapped = tr.end[2] - PROBE_HALF_HEIGHT_UU;
                if snapped.is_finite() {
                    return Some(snapped as f32);
                }
            }
        }
        None
    }

    /// Snaps a story actor's `feet_pos_uu` Z onto the nearest walkable collision surface beneath it
    /// within `[feet_z - 140, feet_z + 90]` or in headless/synthetic runs without collision
    /// geometry (lanes STORY-C3 / STORY-CLAPTRAP-FRAMING, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** host ground-snap heuristic).
    pub(super) fn snap_story_actor_feet_z(&self, feet_pos_uu: [f32; 3]) -> f32 {
        if !feet_pos_uu.iter().all(|c| c.is_finite()) {
            return if feet_pos_uu[2].is_finite() { feet_pos_uu[2] } else { 0.0 };
        }
        self.probe_story_actor_floor_z(feet_pos_uu, 90.0, 140.0)
            .unwrap_or(feet_pos_uu[2])
    }

    /// Grounding probe for live story actors (e.g. Claptrap traversing steep snow slopes): tries the
    /// primary `[feet_z - 140, feet_z + 90]` surface probe first and, if `None`, runs a bounded
    /// downward recovery probe `[feet_z - 480, feet_z + 40]` while still rejecting deep `-1000 uu`
    /// canyon voids (lane W5-INT / W5-4; **UNVERIFIED** host ground-snap recovery).
    pub(super) fn snap_story_actor_feet_z_with_recovery(&self, feet_pos_uu: [f32; 3]) -> f32 {
        if !feet_pos_uu.iter().all(|c| c.is_finite()) {
            return if feet_pos_uu[2].is_finite() { feet_pos_uu[2] } else { 0.0 };
        }
        if let Some(snapped) = self.probe_story_actor_floor_z(feet_pos_uu, 90.0, 140.0) {
            return snapped;
        }
        self.probe_story_actor_floor_z(feet_pos_uu, 40.0, 480.0)
            .unwrap_or(feet_pos_uu[2])
    }

    /// Snaps a perched `PopulationOpportunityDen` anchor (which UE3 editors often place 150-350 uu
    /// above the arena floor) down onto walkable collision within `[-600, +110]` uu at map load,
    /// without relaxing [`Self::snap_story_actor_feet_z`]'s per-frame `[-140, +90]` uu seam/void
    /// invariant (**UNVERIFIED** host load-time den grounding).
    pub(super) fn snap_perched_den_to_floor(&self, pos_uu: [f32; 3]) -> f32 {
        if !pos_uu.iter().all(|c| c.is_finite()) {
            return if pos_uu[2].is_finite() { pos_uu[2] } else { 0.0 };
        }
        if let Some(near) = self.probe_story_actor_floor_z(pos_uu, 90.0, 140.0) {
            return near;
        }
        self.probe_story_actor_floor_z(pos_uu, 110.0, 600.0)
            .unwrap_or(pos_uu[2])
    }

    /// Returns the player capsule half-height in UE3 uu (falling back to `78.0` if non-finite).
    pub(super) fn player_capsule_half_height(&self) -> f64 {
        match self.mover.params.shape {
            Shape::Cylinder { half_height, .. } if half_height.is_finite() && half_height > 0.0 => {
                half_height
            }
            _ => 78.0,
        }
    }

    /// Computes the player's actual ground-contact spawn origin `[x, y, feet_z]` (never `[0, 0, 0]`
    /// unless the player actually spawned there; snapped onto floor collision when available).
    pub(super) fn early_campaign_spawn_feet_origin(&self) -> [f32; 3] {
        let loc = if self.spawn_location.iter().all(|c| c.is_finite()) {
            self.spawn_location
        } else {
            self.mover.location
        };
        let half_h = self.player_capsule_half_height();
        let raw = [loc[0] as f32, loc[1] as f32, (loc[2] - half_h) as f32];
        let snapped_z = self.snap_story_actor_feet_z(raw);
        [raw[0], raw[1], snapped_z]
    }

    /// Returns `true` while an [`EarlyCampaignController`] boss-intro cinematic freeze-frame card
    /// is active so ALL hostile subsystems and incoming projectiles freeze with 0 incoming damage
    /// (lane L5-G1).
    pub(super) fn is_boss_intro_freeze_active(&self) -> bool {
        self.boss_intro_freeze_active
    }

    /// Synchronizes [`Self::early_campaign`] story gating, scripted bosses/waves, boss-intro card
    /// triggers, and active boss waypoints with the ONE unified [`Self::world_encounters`] director
    /// so ALL hostile Bullymongs, Bandits, and Bosses run with full `CollisionWorld` floor grounding,
    /// `EnemyBlueprint` cooked stats, `EnemyAnimClipKind` playback, and visible 3D thrown boulders.
    pub(super) fn sync_story_encounters_to_world_director(&mut self) {
        if self.early_campaign.is_none() {
            return;
        }
        let half_h = self.player_capsule_half_height();
        let player_feet = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            (self.mover.location[2] - half_h) as f32,
        ];
        let player_loc = self.mover.location;
        if self.world_encounters.is_none() {
            self.world_encounters = Some(
                WorldEncounterDirector::new(Vec::new(), 0x574F_524C_445F_4149)
                    .with_enemy_level(self.player_level.max(1)),
            );
        }
        let Some(ec) = self.early_campaign.as_mut() else {
            return;
        };
        ec.set_hostiles_delegated_to_world_director(true);

        // 1. Gate/enable story bosses inside `WorldEncounterDirector` (e.g. keep Knuckle Dragger
        //    hidden & non-spawning during Glacial Opening / Eye-Rip cutscene, and re-enable once
        //    Frostbite Crevasse unlocks).
        let boss_ids = [
            crate::early_campaign::BOSS_ID_KNUCKLE_DRAGGER,
            crate::early_campaign::BOSS_ID_BOOM_BEWM,
            crate::early_campaign::BOSS_ID_CAPTAIN_FLYNT,
        ];
        let desired_spawns = ec.desired_story_encounter_spawns();
        let gated_flags: [bool; 3] = [
            ec.is_story_boss_gated_off(boss_ids[0]),
            ec.is_story_boss_gated_off(boss_ids[1]),
            ec.is_story_boss_gated_off(boss_ids[2]),
        ];

        let mut boss_live_state: Vec<(&'static str, String, [f32; 3], u64, f32, f32)> = Vec::new();
        let mut any_encounter_disabled = false;
        if let Some(director) = self.world_encounters.as_mut() {
            let has_cooked_glacial_bullymong_dens = crate::ai::is_glacial_story_map(&self.map_label)
                && director.spawns().iter().any(|s| {
                    matches!(
                        s.archetype,
                        crate::ai::WorldEnemyKind::BullymongMonglet
                            | crate::ai::WorldEnemyKind::BullymongAdult
                    ) && s.blueprint.is_some()
                });

            for (idx, &boss_id) in boss_ids.iter().enumerate() {
                let gated = gated_flags[idx];
                let touched = director.set_encounter_enabled(boss_id, !gated);
                if gated && touched > 0 {
                    any_encounter_disabled = true;
                }
                if !gated && director.enemies_matching_boss_id(boss_id).is_empty() {
                    let _ = director.force_activate_encounter(boss_id, Some(&self.world));
                }
            }

            // Ensure any active scripted story wave or boss not already covered by a cooked map den
            // exists inside `WorldEncounterDirector` (inheriting any decoded `EnemyBlueprint` for
            // that archetype from the map's `.upk` packages!).
            for mut spec in desired_spawns {
                // On real installed `Glacial_P` with cooked Bullymong dens, avoid spawning redundant
                // synthetic flank monglets alongside the real cooked Crevasse dens.
                if has_cooked_glacial_bullymong_dens
                    && spec.boss_id.is_none()
                    && (spec.scripted_id == "glacial_monglet_1"
                        || spec.scripted_id == "glacial_monglet_2")
                {
                    continue;
                }
                if let Some(ref bid) = spec.boss_id {
                    let existing = director.enemies_matching_boss_id(bid);
                    if bid == crate::early_campaign::BOSS_ID_BOOM_BEWM {
                        // Match Boom & Bewm individually so a cooked single-member den
                        // (`PopDef_Boom`, `scripted_id: None`) never causes a duplicate `"boom"`
                        // while still allowing `"bewm"` to spawn cleanly!
                        let want_member = spec.scripted_id.as_str();
                        let member_present = existing.iter().any(|e| {
                            e.scripted_id
                                .as_deref()
                                .is_some_and(|s| s.eq_ignore_ascii_case(want_member))
                                || e.inferred_boss_member_id()
                                    .is_some_and(|m| m.eq_ignore_ascii_case(want_member))
                        });
                        if member_present || existing.len() >= 2 {
                            continue;
                        }
                    } else if !existing.is_empty() {
                        // Single-actor boss (Knuckle Dragger, Captain Flynt): reuse cooked den.
                        continue;
                    }
                }
                if spec.blueprint.is_none() {
                    spec.blueprint = director.blueprint_for_archetype(spec.archetype);
                }
                let _ = director.spawn_scripted_enemy(spec, Some(&self.world));
            }

            for &boss_id in &boss_ids {
                for enemy in director.enemies_matching_boss_id(boss_id) {
                    if !enemy.is_alive() || !enemy.location.iter().all(|c| c.is_finite()) {
                        continue;
                    }
                    let (_, hh) = enemy.collision_cylinder_uu();
                    let feet = [
                        enemy.location[0] as f32,
                        enemy.location[1] as f32,
                        (enemy.location[2] - hh) as f32,
                    ];
                    let actor_key = enemy
                        .scripted_id
                        .clone()
                        .or_else(|| enemy.inferred_boss_member_id().map(str::to_string))
                        .unwrap_or_else(|| boss_id.to_string());
                    boss_live_state.push((
                        boss_id,
                        actor_key,
                        feet,
                        enemy.entity_id,
                        enemy.hp,
                        enemy.max_hp,
                    ));
                }
            }
        }

        // Clear any stale HUD damage-linger IDs if disabling a gated encounter despawned them.
        if any_encounter_disabled {
            if let Some(boss_eid) = self.last_damaged_boss_id
                && !self
                    .world_encounters
                    .as_ref()
                    .and_then(|d| d.enemy(boss_eid))
                    .is_some_and(|e| e.is_alive())
            {
                self.last_damaged_boss_id = None;
                self.last_damaged_boss_linger_sec = 0.0;
            }
            if !self.last_damaged_enemy_is_range
                && let Some(enemy_eid) = self.last_damaged_enemy_id
                && !self
                    .world_encounters
                    .as_ref()
                    .and_then(|d| d.enemy(enemy_eid))
                    .is_some_and(|e| e.is_alive())
            {
                self.last_damaged_enemy_id = None;
                self.last_damaged_enemy_linger_sec = 0.0;
            }
        }

        // 2. Sync live grounded boss positions & HP back for mission waypoints, HP-gated boss
        //    signature phases (KD enrage, Boom dismount, Flynt flame cloak), and one-shot boss
        //    intro titlecard triggers!
        let mut newly_triggered_boss_intro = false;
        if let Some(ec) = self.early_campaign.as_mut() {
            for (boss_id, actor_key, feet, _, hp, max_hp) in &boss_live_state {
                ec.sync_external_actor_position(actor_key, *feet);
                if actor_key != boss_id {
                    ec.sync_external_actor_position(boss_id, *feet);
                }
                let member_opt = (actor_key != boss_id).then_some(actor_key.as_str());
                ec.sync_external_boss_health(boss_id, member_opt, *hp, *max_hp, player_feet);
                if ec.trigger_external_boss_intro_if_in_range(boss_id, *feet, player_feet) {
                    newly_triggered_boss_intro = true;
                }
            }
        }
        if newly_triggered_boss_intro {
            self.boss_intro_freeze_active = true;
            if let Some(director) = self.world_encounters.as_mut() {
                for (_, _, _, eid, _, _) in &boss_live_state {
                    director.set_enemy_yaw_toward(*eid, player_loc);
                }
                director.suppress_enemy_attacks_for(0.85);
            }
        }
    }

    /// Builds or rebuilds [`Self::early_campaign`] for [`Self::map_label`] anchored at the player's
    /// actual ground-contact spawn origin with any saved [`CampaignSaveState`] and [`LevelTravelPortalSet`].
    pub(super) fn rebuild_early_campaign_for_current_map(&mut self) {
        self.boss_intro_freeze_active = false;
        self.last_boss_intro_card_id = None;
        self.last_boss_intro_flavortext_played = false;
        self.dialog_subtitle = None;
        self.dialog_subtitle_queue.clear();
        self.reset_kismet_dynamic_actor_state();
        if !is_early_campaign_story_map(&self.map_label) || is_front_end_menu_map(&self.map_label) {
            self.early_campaign = None;
            self.last_early_campaign_actors.clear();
            self.last_early_campaign_director_camera = None;
            return;
        }
        let origin = self.early_campaign_spawn_feet_origin();
        let lower = self.map_label.trim().to_ascii_lowercase();
        let leaf = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
        let stem = leaf.strip_suffix(".upk").unwrap_or(leaf);
        let save = self.saved_campaign_state.clone().unwrap_or_else(|| {
            if matches!(stem, "glacial_p" | "glacialintro_p") {
                CampaignSaveState::new_game_opening()
            } else {
                CampaignSaveState::default()
            }
        });
        let mut portals = self.story_portals.clone().unwrap_or_default();
        portals.mark_arrived_at(origin, 0.0);
        // Anchor to PlayerStart's spawn yaw (`spawn_rotation.yaw`, initialized from `mover.view`
        // at map spawn) so rebuilding after the player turns never rotates the map's actors/portals.
        let raw_yaw =
            (f64::from(self.spawn_rotation.yaw) * std::f64::consts::TAU / 65536.0) as f32;
        let spawn_yaw_rad = if raw_yaw.is_finite() { raw_yaw } else { 0.0 };
        let mut controller = EarlyCampaignController::for_map_with_yaw(
            &self.map_label,
            origin,
            spawn_yaw_rad,
            save,
            portals,
        );
        if let Some(anchors) = self.cooked_ch1_anchors {
            controller = controller.with_cooked_chapter1_anchors(anchors);
        }
        if let Some(matinee) = self.cooked_eye_rip_matinee.clone() {
            controller = controller.with_cooked_eye_rip_matinee(matinee);
        }
        if let Some(anchors) = self.cooked_ch2_anchors {
            controller = controller.with_cooked_chapter2_anchors(anchors);
        }
        if let Some(anchors) = self.cooked_ch3_anchors {
            controller = controller.with_cooked_chapter3_anchors(anchors);
        }
        if let Some(anchors) = self.cooked_sanctuary_anchors.clone() {
            controller = controller.with_cooked_sanctuary_anchors(anchors);
        }
        if let Some(catalog) = self.text_catalog.clone() {
            controller = controller.with_text_catalog(catalog);
        }
        let already_got_first_gun = controller
            .save_state()
            .has_story_flag(crate::early_campaign::FLAG_GOT_FIRST_GUN)
            || controller
                .save_state()
                .has_story_flag(ow_save::campaign::FLAG_FIRST_GUN_LOOTED);
        controller.set_hostiles_delegated_to_world_director(true);
        controller.set_kismet_live_authority(self.kismet_live_authority);
        self.early_campaign = Some(controller);
        // Always run the 4-map anti-softlock reload sanitizer right after binding cooked anchors &
        // story doors so `Continue` / reload invariants execute even when `import_host_save()` ran
        // before lazy `early_campaign` initialization (`UNVERIFIED` host reload consistency).
        let _ = self.sanitize_active_campaign_for_reload();
        if let Some(ec) = self.early_campaign.as_ref() {
            self.saved_campaign_state = Some(ec.save_state().clone());
        }
        self.last_early_campaign_actors.clear();
        self.last_early_campaign_director_camera = None;
        self.sync_story_encounters_to_world_director();
        if already_got_first_gun && self.is_unarmed() {
            let mut ignored_action = None;
            self.ensure_starter_pistol_equipped(&mut ignored_action);
        }
    }

    /// Tracks live player proximity to placed `FastTravelStation` and `ResurrectCheckpoint`
    /// actors on the current map, updating `last_travel_station`, `visited_teleporters`, and
    /// `campaign.last_spawn_tag` so `Continue` respawns at the last visited checkpoint/station
    /// (`UNVERIFIED` host checkpoint persistence).
    pub(super) fn update_checkpoint_and_station_proximity(&mut self, player_pos: [f32; 3]) {
        if self.front_end_menu.open
            || self.pause_menu.open
            || is_front_end_menu_map(&self.map_label)
            || self.fast_travel_stations.stations().is_empty()
            || !player_pos.iter().all(|c| c.is_finite())
        {
            return;
        }
        const FALLBACK_CHECKPOINT_TOUCH_RADIUS_UU: f32 = 650.0;
        let mut touched: Option<(String, bool)> = None;
        for station in self.fast_travel_stations.stations() {
            if self.fast_travel_stations.is_station_hidden(station)
                || !station.is_within_discovery_volume(player_pos, FALLBACK_CHECKPOINT_TOUCH_RADIUS_UU)
            {
                continue;
            }
            let station_id = station
                .travel_definition
                .as_deref()
                .and_then(|d| d.rsplit('.').next())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    station
                        .path
                        .rsplit('.')
                        .next()
                        .unwrap_or(&station.path)
                        .trim()
                });
            if station_id.is_empty() {
                continue;
            }
            let is_ft = station.kind.is_fast_travel();
            touched = Some((station_id.to_string(), is_ft));
            // Prefer FastTravel stations when overlapping both a station and checkpoint.
            if is_ft {
                break;
            }
        }
        let Some((station_id, is_fast_travel)) = touched else {
            return;
        };
        if let Some(ec) = self.early_campaign.as_mut() {
            ec.set_last_spawn_tag(&station_id);
            if is_fast_travel {
                ec.unlock_fast_travel_station(&station_id);
            }
            self.saved_campaign_state = Some(ec.save_state().clone());
        } else if let Some(camp) = self.saved_campaign_state.as_mut() {
            camp.last_spawn_tag = Some(station_id.clone());
            if is_fast_travel {
                camp.unlock_fast_travel(&station_id);
            }
        }
        if is_fast_travel {
            self.last_travel_station = station_id.clone();
            if !self
                .visited_teleporters
                .iter()
                .any(|t| t.eq_ignore_ascii_case(&station_id))
            {
                self.visited_teleporters.push(station_id);
            }
        }
    }

    /// Attaches 3D spatial source metadata to in-person (`!is_echo`) [`DialogLineRequest`]s and
    /// suppresses BOTH audio AND subtitles whenever a physical world speaker is absent/hidden or
    /// farther than `max_audible_distance_uu` (`2_200 uu` default) from the player listener.
    /// ECHO radio transmissions (`is_echo == true`) always pass unattenuated (`UNVERIFIED`).
    pub(super) fn filter_and_spatialize_dialog_request(
        &self,
        req: &mut DialogLineRequest,
    ) -> bool {
        if req.is_echo {
            req.source_position_uu = None;
            req.max_audible_distance_uu = None;
            return true;
        }
        let default_max = crate::audio::DEFAULT_IN_PERSON_VO_MAX_DISTANCE_UU;
        if req.source_position_uu.is_none() {
            if let Some(ec) = self.early_campaign.as_ref() {
                if let Some((actor_id, pos)) = ec.resolve_speaker_actor_and_position(&req.speaker) {
                    req.speaker_actor_id = Some(actor_id);
                    req.source_position_uu = Some(pos);
                } else if EarlyCampaignController::is_known_physical_npc_speaker(&req.speaker) {
                    // Known physical NPC is not present/visible on the active map -> suppress!
                    return false;
                } else if req.speaker.eq_ignore_ascii_case("Hyperion") {
                    if let Some(pos) = self
                        .doors
                        .door_by_tag("windshear_exit_gate")
                        .map(|d| {
                            let t = d.rest_affine.translation;
                            [t[0] as f32, t[1] as f32, t[2] as f32]
                        })
                        .or_else(|| ec.resolve_speaker_world_position("Claptrap"))
                    {
                        req.source_position_uu = Some(pos);
                    }
                }
            }
        }
        let Some(src_pos) = req.source_position_uu else {
            return true;
        };
        if !src_pos.iter().all(|c| c.is_finite()) {
            return false;
        }
        let max_dist = req
            .max_audible_distance_uu
            .filter(|d| d.is_finite() && *d > 0.0)
            .unwrap_or(default_max);
        req.max_audible_distance_uu = Some(max_dist);

        let eye = self.mover.eye();
        let dx = f64::from(src_pos[0]) - eye[0];
        let dy = f64::from(src_pos[1]) - eye[1];
        let dz = f64::from(src_pos[2]) - eye[2];
        let dist_sq = dx * dx + dy * dy + dz * dz;
        let max_d = f64::from(max_dist);
        dist_sq.is_finite() && dist_sq <= max_d * max_d
    }

    /// Lazily initializes [`Self::early_campaign`] on the first live gameplay step of a story map.
    pub(super) fn ensure_early_campaign_initialized(&mut self) {
        if self.early_campaign.is_none()
            && is_early_campaign_story_map(&self.map_label)
            && !is_front_end_menu_map(&self.map_label)
        {
            self.rebuild_early_campaign_for_current_map();
        }
    }

    /// Advances [`Self::early_campaign`] by `ec_dt` seconds, immediately synchronizing
    /// `self.boss_intro_freeze_active` BEFORE generic world/range combat runs on the same tick
    /// (lane L5-G1; **UNVERIFIED** host stand-in).
    pub(super) fn step_early_campaign_slice(
        &mut self,
        ec_dt: f32,
        accum: &mut EarlyCampaignFrameAccum,
        frame_arms_action: &mut Option<ArmsAction>,
        starter_pistol_granted_this_step: &mut bool,
    ) {
        if self.front_end_menu.open
            || self.pause_menu.open
            || is_front_end_menu_map(&self.map_label)
        {
            return;
        }
        self.ensure_early_campaign_initialized();
        if self.early_campaign.is_none() {
            self.boss_intro_freeze_active = false;
            return;
        }
        let half_h = self.player_capsule_half_height();
        let player_feet = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            (self.mover.location[2] - half_h) as f32,
        ];
        let player_yaw_rad =
            (f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
        if let Some(ec) = self.early_campaign.as_mut() {
            ec.set_kismet_live_authority(self.kismet_live_authority);
        }
        let world_ref = &self.world;
        let mut frame_out = self
            .early_campaign
            .as_mut()
            .expect("early_campaign checked above")
            .step_with_obstacle_probe(
                ec_dt,
                player_feet,
                player_yaw_rad,
                &mut self.doors,
                |from, to| {
                    if world_ref.brushes().is_empty()
                        || !from.iter().all(|c| c.is_finite())
                        || !to.iter().all(|c| c.is_finite())
                    {
                        return false;
                    }
                    // Sweep above UE3 `MaxStepHeight` (`35 uu`): bottom at `feet_z + 36 uu`,
                    // top at `feet_z + 76 uu` so walls/rocks deflect Claptrap without snagging
                    // on stairs, doorway lips, or shelter thresholds.
                    const CLAPTRAP_PROBE: Shape = Shape::Cylinder {
                        radius: 22.0,
                        half_height: 20.0,
                    };
                    let start = [f64::from(from[0]), f64::from(from[1]), f64::from(from[2]) + 56.0];
                    let end = [f64::from(to[0]), f64::from(to[1]), f64::from(to[2]) + 56.0];
                    let hit = world_ref.trace(&CLAPTRAP_PROBE, start, end);
                    !hit.start_solid && hit.blocked() && hit.fraction < 0.95 && hit.normal[2].abs() < 0.5
                },
            );
        self.boss_intro_freeze_active =
            frame_out.boss_intro_card.is_some() || frame_out.freeze_frame_alpha > 0.5;
        if let Some(ec) = self.early_campaign.as_mut() {
            let suppressed = ec.take_suppressed_opening_vo_count();
            if suppressed > 0 {
                self.kismet_live_telemetry.stand_in_dialogs_suppressed = self
                    .kismet_live_telemetry
                    .stand_in_dialogs_suppressed
                    .saturating_add(suppressed);
            }
            self.saved_campaign_state = Some(ec.save_state().clone());
        }
        self.sync_glacial_shovel_lockstep();
        if frame_out.grant_starter_pistol && !*starter_pistol_granted_this_step {
            *starter_pistol_granted_this_step = true;
            self.ensure_starter_pistol_equipped(frame_arms_action);
        }
        if !frame_out.hostile_attacks.is_empty() && !self.boss_intro_freeze_active {
            self.apply_early_campaign_hostile_attacks(&frame_out.hostile_attacks);
        }
        if let Some(fanfare) = frame_out.mission_fanfare.as_ref()
            && fanfare.sequence_id > self.last_early_campaign_fanfare_seq
        {
            self.last_early_campaign_fanfare_seq = fanfare.sequence_id;
            let cue = match fanfare.kind {
                MissionFanfareKind::Completed => PlayAudioCue::MissionComplete,
                _ => PlayAudioCue::MissionObjective,
            };
            self.push_audio_cue(cue);
        }
        if !self.quit_requested
            && let Some(target) = frame_out.pending_level_travel.take()
        {
            self.trigger_early_campaign_level_travel(target);
        }
        let mut filtered_dialogs = Vec::with_capacity(frame_out.dialog_requests.len());
        for mut dialog in frame_out.dialog_requests {
            let duplicate_of_live_kismet = self.kismet_live_authority
                && (dialog
                    .ak_event_id
                    .is_some_and(|sid| self.kismet_dispatched_short_ids.contains(&sid))
                    || dialog.event_name.as_deref().is_some_and(|ev| {
                        self.kismet_dispatched_event_names
                            .contains(&ev.trim().to_ascii_lowercase())
                            || self
                                .early_campaign
                                .as_ref()
                                .is_some_and(|ec| ec.was_live_kismet_vo_fired(ev))
                    }));
            if duplicate_of_live_kismet {
                self.kismet_live_telemetry.stand_in_dialogs_suppressed = self
                    .kismet_live_telemetry
                    .stand_in_dialogs_suppressed
                    .saturating_add(1);
                continue;
            }
            if !self.filter_and_spatialize_dialog_request(&mut dialog) {
                self.kismet_live_telemetry.stand_in_dialogs_suppressed = self
                    .kismet_live_telemetry
                    .stand_in_dialogs_suppressed
                    .saturating_add(1);
                continue;
            }
            let trimmed = dialog.subtitle_text.trim();
            if !trimmed.is_empty() {
                let reading_dur = Self::dialog_subtitle_duration_sec(trimmed, None);
                let dur = if dialog.fallback_duration_sec.is_finite()
                    && dialog.fallback_duration_sec > 0.0
                {
                    reading_dur.max(dialog.fallback_duration_sec.clamp(1.2, 22.0))
                } else {
                    reading_dur
                };
                // Enqueue cleanly in bounded FIFO order for headless/no-audio fallback without
                // clobbering multi-line bursts (when audio is attached, `VoiceOverBus` is the sole authority).
                self.enqueue_dialog_subtitle(&dialog.speaker, trimmed, dur);
            }
            filtered_dialogs.push(dialog);
        }
        frame_out.dialog_requests = filtered_dialogs;
        accum.world_discovery = frame_out.world_discovery;
        accum.echo_caller = frame_out.echo_caller;
        accum.echo_vog_movie = frame_out.echo_vog_movie;
        accum.mission_fanfare = frame_out.mission_fanfare;
        accum.hud_bootup = frame_out.hud_bootup;
        if let Some(card) = frame_out.boss_intro_card.as_ref() {
            let is_new_card =
                self.last_boss_intro_card_id.as_deref() != Some(card.boss_id.as_str());
            if is_new_card {
                self.last_boss_intro_card_id = Some(card.boss_id.clone());
                self.last_boss_intro_flavortext_played = false;
                self.push_audio_cue(PlayAudioCue::BossIntroFreezeStinger);
                if let Some((main_sting, _)) =
                    crate::audio::cues::titlecard_sfx_events(&card.boss_id)
                    && !frame_out
                        .world_sfx_events
                        .iter()
                        .any(|ev| ev.event_name == main_sting)
                {
                    accum.story_world_sfx_events.push(
                        crate::early_campaign::StoryWorldSfxEvent {
                            event_name: main_sting,
                            position_uu: player_feet,
                            gain: 1.0,
                            max_distance_uu: 10_000.0,
                        },
                    );
                }
            }
            if !self.last_boss_intro_flavortext_played && card.progress >= 0.22 {
                self.last_boss_intro_flavortext_played = true;
                if let Some((_, flavor_sting)) =
                    crate::audio::cues::titlecard_sfx_events(&card.boss_id)
                    && !frame_out
                        .world_sfx_events
                        .iter()
                        .any(|ev| ev.event_name == flavor_sting)
                {
                    accum.story_world_sfx_events.push(
                        crate::early_campaign::StoryWorldSfxEvent {
                            event_name: flavor_sting,
                            position_uu: player_feet,
                            gain: 0.95,
                            max_distance_uu: 10_000.0,
                        },
                    );
                }
            }
        } else {
            self.last_boss_intro_card_id = None;
            self.last_boss_intro_flavortext_played = false;
        }
        // Fire Wave 5B P5-13 Wwise cues across cooked `InterpData_11` Eye-Rip ambush beats
        // (`0.0 s` onset/roar, `3.5 s` ice smash, `6.5 s` grab/tear, `8.2 s` eye-off panic sparks;
        // timing beats beyond `0.0/3.5/8.2 s` are UNVERIFIED host choreography).
        if let Some(eye_rip) = self
            .early_campaign
            .as_ref()
            .and_then(EarlyCampaignController::active_eye_rip_cutscene)
        {
            if self.eye_rip_audio_stage < 1 {
                self.eye_rip_audio_stage = 1;
                self.push_audio_cue(PlayAudioCue::EyeRipCinematic);
                self.push_audio_cue(PlayAudioCue::BullymongRoar);
            }
            if self.eye_rip_audio_stage < 2
                && (eye_rip.active_camera_index >= 1 || eye_rip.elapsed_sec >= 3.5)
            {
                self.eye_rip_audio_stage = 2;
                self.push_audio_cue(PlayAudioCue::BullymongIceSmash);
            }
            if self.eye_rip_audio_stage < 3 && eye_rip.elapsed_sec >= 6.5 {
                self.eye_rip_audio_stage = 3;
                self.push_audio_cue(PlayAudioCue::BullymongGrabTear);
            }
            if self.eye_rip_audio_stage < 4
                && (eye_rip.eye_toggled_off || eye_rip.elapsed_sec >= 8.2)
            {
                self.eye_rip_audio_stage = 4;
                self.push_audio_cue(PlayAudioCue::ClaptrapPanicSparks);
            }
        } else {
            self.eye_rip_audio_stage = 0;
        }
        for sfx in &frame_out.world_sfx_events {
            if let Some(cue) = crate::audio::cues::eye_rip_cue_for_token(sfx.event_name)
                && !self.pending_extra_audio_cues.contains(&cue)
            {
                self.push_audio_cue(cue);
            }
        }
        accum.boss_intro_card = frame_out.boss_intro_card;
        accum.mission_tracker = frame_out.mission_tracker;
        accum.interact_prompt = frame_out.interact_prompt;
        accum.pistol_cabinet_open_frac = Some(frame_out.pistol_cabinet_open_frac);
        accum.eye_rip_color_scale = frame_out.eye_rip_color_scale;
        accum.hide_rotating_fan = frame_out.hide_rotating_fan;
        accum.eye_sparks_active = frame_out.eye_sparks_active;
        accum.story_dialog_requests.extend(frame_out.dialog_requests);
        accum.story_world_sfx_events.extend(frame_out.world_sfx_events);
        self.last_early_campaign_actors = frame_out.actors;
        self.last_early_campaign_director_camera = frame_out.director_camera;
        accum.stepped = true;
    }

    /// Ensures the player holds a usable starter pistol in loadout slot 0 when Chapter 1's pistol
    /// cabinet is looted, delegating to [`crate::early_campaign::apply_starter_pistol_cabinet_grant`]
    /// and rolling a cooked `Pistol_Dahl_Starter` from `self.cooked_dir` when unarmed (lanes STORY-C3 /
    /// PARITY-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub(super) fn ensure_starter_pistol_equipped(&mut self, frame_arms_action: &mut Option<ArmsAction>) {
        let unarmed = self.loadout.as_ref().is_none_or(PlayLoadout::is_empty);
        let cooked_starter_pistol = if unarmed {
            self.pre_rolled_starter_pistol.take().or_else(|| {
                self.cooked_dir.as_deref().and_then(|cooked| {
                    let slot = crate::loadout::roll_bl2_starter_pistol(
                        cooked,
                        1,
                        crate::loadout::DEFAULT_LOADOUT_SEED,
                    )
                    .ok()?;
                    let mut single = PlayLoadout::new(vec![slot]);
                    populate_loadout_firing_profiles(
                        &mut single,
                        cooked,
                        WeaponRegistryScope::BaseStartupOnly,
                        None,
                    );
                    single.slots.into_iter().next()
                })
            })
        } else {
            None
        };
        let grant = crate::early_campaign::apply_starter_pistol_cabinet_grant(
            &mut self.loadout,
            cooked_starter_pistol,
            &mut self.ammo_reserves[0],
            self.ammo_caps[0],
        );
        self.apply_ammo_reserve_to_loadout(WeaponFamily::Pistol);
        if grant.equipped_new_pistol {
            if let Some(slot) = self.loadout.as_ref().and_then(PlayLoadout::active_slot) {
                let gun = slot.gun.clone();
                self.gun = gun.clone();
                self.pending_gun_swap = Some(gun);
            }
            self.loadout_revision = self.loadout_revision.wrapping_add(1);
            self.sync_ads_weapon_optic();
            self.sync_active_weapon_skill_modifiers();
            *frame_arms_action = Some(ArmsAction::Equip);
        } else if grant.selected_slot_zero {
            if let Some(slot) = self.loadout.as_ref().and_then(PlayLoadout::active_slot) {
                let gun = slot.gun.clone();
                self.gun = gun.clone();
                self.pending_gun_swap = Some(gun);
            }
            self.sync_ads_weapon_optic();
            self.sync_active_weapon_skill_modifiers();
            *frame_arms_action = Some(ArmsAction::Equip);
        }
        self.clear_cabinet_perched_pistol();
        self.set_status_toast(grant.toast);
    }

    /// Removes any live perched starter pistol pickup from `self.loot`.
    pub(super) fn clear_cabinet_perched_pistol(&mut self) {
        if let Some(id) = self.cabinet_perched_pistol_id.take() {
            let _ = self.loot.remove_pickup(id);
        }
    }

    /// Keeps a stationary, perched 3D starter pistol pickup resting at `Ep1_WeaponLocker`'s cooked
    /// `"Item1"` socket (falling back to the cabinet anchor + synthetic vertical offset when no
    /// socket table is attached) while the cabinet awaits looting, gated behind the cabinet doors
    /// until opened so single-interact `[E]` cabinet scripts remain intact (**UNVERIFIED**).
    pub(super) fn sync_cabinet_perched_pistol(&mut self, cab_open_frac: f32) {
        let cabinet_anchor = self.early_campaign.as_ref().and_then(|ec| {
            if ec
                .save_state()
                .has_story_flag(crate::early_campaign::FLAG_GOT_FIRST_GUN)
            {
                return None;
            }
            ec.interactables()
                .get_by_id(crate::early_campaign::INTERACTABLE_PISTOL_CABINET)
                .map(|it| it.position_uu)
        });
        let Some(anchor_pos) = cabinet_anchor else {
            self.clear_cabinet_perched_pistol();
            return;
        };
        if !self.is_unarmed() {
            self.clear_cabinet_perched_pistol();
            return;
        }
        let id = match self.cabinet_perched_pistol_id {
            Some(existing) if self.loot.pickups().iter().any(|p| p.id == existing) => existing,
            _ => {
                let (pos, rot) = if let Some((sock_pos, sock_rot)) = self.cabinet_item1_socket {
                    (sock_pos, sock_rot)
                } else {
                    // Synthetic fallback offset above the cabinet anchor when socket table is absent (UNVERIFIED).
                    ([anchor_pos[0], anchor_pos[1], anchor_pos[2] + 48.0], Rotator::default())
                };
                let yaw_deg = (f64::from(frame::normalize_axis(rot.yaw)) * (360.0 / 65536.0)) as f32;
                let pitch_deg = (f64::from(frame::normalize_axis(rot.pitch)) * (360.0 / 65536.0)) as f32;
                let display_slot = self.pre_rolled_starter_pistol.clone().unwrap_or_else(|| {
                    let mut stats = crate::weapon::WeaponStats::new(15.0, 0.22, Some(1.0), Some(4500.0));
                    stats.clip_size = Some(12);
                    stats.initial_clip = Some(12);
                    stats.reload_time = Some(1.6);
                    let mut slot = LoadoutSlot::new(
                        "Basic Repeater",
                        "Dahl",
                        WeaponFamily::Pistol,
                        "Common",
                        1,
                        stats,
                        crate::loadout::GestaltParts::default(),
                    );
                    slot.balance_path = Some(crate::early_campaign::STARTER_PISTOL_BALANCE_PATH.to_string());
                    slot
                });
                let spawned = self
                    .loot
                    .spawn_perched_weapon_pickup(pos, yaw_deg, pitch_deg, display_slot);
                // Preserve full cooked `"Item1"` socket orientation (including roll!) while
                // applying BL2's weapon-local `+90 deg` yaw alignment (`-Y` barrel -> socket `+X`,
                // `+X` right -> socket `+Y`, matching `viewmodel.rs`) so the Basic Repeater lies
                // cleanly inside the left compartment instead of clipping the `Y = 0` divider.
                let [fwd, right, up] = rotator_axes(rot);
                let basis = [
                    [right[0] as f32, right[1] as f32, right[2] as f32],
                    [-fwd[0] as f32, -fwd[1] as f32, -fwd[2] as f32],
                    [up[0] as f32, up[1] as f32, up[2] as f32],
                ];
                if basis.iter().flatten().all(|c| c.is_finite()) {
                    let _ = self.loot.set_pickup_orientation(spawned, Some(basis));
                }
                self.cabinet_perched_pistol_id = Some(spawned);
                spawned
            }
        };
        let doors_opened = self
            .early_campaign
            .as_ref()
            .is_some_and(|ec| ec.is_pistol_cabinet_doors_opened());
        let doors_closed = !doors_opened && (!cab_open_frac.is_finite() || cab_open_frac <= 0.05);
        let _ = self.loot.set_pickup_display_gate(id, doors_closed, doors_closed);
    }

    /// Equips or spawns Sir Hammerlock's first-hour starter shield reward (Lv 2–3 Tediore/Anshin/
    /// Pangolin) when completing *Cleaning Up the Berg* at Liar's Berg, guarded by an idempotent
    /// per-session latch so Hammerlock never double-gifts (**UNVERIFIED** host progression stand-in).
    pub(super) fn ensure_liars_berg_starter_shield_equipped(&mut self) {
        if self.hammerlock_starter_shield_gifted {
            return;
        }
        self.hammerlock_starter_shield_gifted = true;
        let level = self.player_level.clamp(2, 80);
        let shield_idx = GearSlotKind::Shield.index();
        if self.inventory.equipped_gear[shield_idx].is_some() {
            // Player already holds a shield: drop Hammerlock's starter shield cleanly at their feet
            // via `LootWorldState::spawn_hammerlock_starter_shield` so the reward is never lost.
            let half_h = self.player_capsule_half_height();
            let feet = [
                self.mover.location[0] as f32,
                self.mover.location[1] as f32,
                (self.mover.location[2] - half_h) as f32,
            ];
            let _ = self.loot.spawn_hammerlock_starter_shield(feet, level, 0);
            self.set_status_toast("Sir Hammerlock gifted a Starter Shield!");
            return;
        }
        let seed = self.loadout_rng.world_seed()
            ^ self.loadout_rng.draws().wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ 0x4841_4D4D_4552_0001;
        let mut shield = crate::loot::make_hammerlock_starter_shield(level, 0, seed);
        shield.id = self.inventory.alloc_id();
        let cap = shield
            .stats
            .iter()
            .find(|s| s.key.eq_ignore_ascii_case("capacity"))
            .map_or(65.0, |s| s.value);
        self.inventory.equipped_gear[shield_idx] = Some(shield);
        self.sync_equipped_shield_base_stats(false);
        self.recompute_equipped_gear_stats(false);
        self.host_shield = self.host_max_shield;
        if let Some(hud) = self.last_hud.as_mut() {
            hud.shield = Some(self.host_shield);
            hud.max_shield = Some(self.host_max_shield);
        }
        self.set_status_toast(format!(
            "Equipped Starter Shield (+{} Capacity)",
            cap.round() as i32
        ));
    }

    /// Routes incoming hostile story attacks (Bullymongs, Knuckle Dragger, Bandits, Boom & Bewm,
    /// Big Bertha cannon, Captain Flynt fire bursts) through [`Self::apply_incoming_world_enemy_damage`]
    /// so menus, respawn/fast-travel cinematics, VM down states, Zer0 stealth cloak, Gunzerking /
    /// Buzz Axe Rampage damage reduction, and Outrunner vehicle hull absorption are all honored
    /// (**UNVERIFIED** host combat stand-in).
    pub(super) fn apply_early_campaign_hostile_attacks(&mut self, attacks: &[StoryHostileAttack]) {
        if attacks.is_empty()
            || self.fly.is_some()
            || self.quit_requested
            || self.inventory.is_open()
            || self.vendors.is_open()
            || self.fast_travel_menu.open
            || self.host_down.phase() != DownPhase::Alive
            || self.is_player_downed_by_vm()
            || self.is_in_respawn_cinematic()
            || self.is_player_cloaked()
            || self.is_boss_intro_freeze_active()
        {
            return;
        }
        for atk in attacks {
            if !atk.damage.is_finite() || atk.damage <= 0.0 {
                continue;
            }
            if atk.kind == StoryAttackKind::RangedBallistic {
                // NEVER deal instant hitscan damage for ballistic throws — ALWAYS launch a real
                // visible 3D ballistic rock through `self.enemy_projectile_world` + `CollisionWorld`!
                if atk.origin_uu.iter().all(|c| c.is_finite())
                    && atk.target_uu.iter().all(|c| c.is_finite())
                {
                    let origin = [
                        f64::from(atk.origin_uu[0]),
                        f64::from(atk.origin_uu[1]),
                        f64::from(atk.origin_uu[2]),
                    ];
                    let target = [
                        f64::from(atk.target_uu[0]),
                        f64::from(atk.target_uu[1]),
                        f64::from(atk.target_uu[2]),
                    ];
                    if let Some((vel, _)) = crate::ai::solve_ballistic_velocity(
                        origin,
                        target,
                        f64::from(crate::ai::BOULDER_NOMINAL_SPEED_UU_S),
                        f64::from(crate::ai::BOULDER_GRAVITY_UU_S2),
                    ) {
                        let _ = self.enemy_projectile_world.spawn_enemy_thrown_rock(
                            origin,
                            vel,
                            f64::from(crate::ai::BOULDER_GRAVITY_UU_S2),
                            f64::from(atk.damage),
                            crate::projectiles::THROWN_ROCK_DEFAULT_RADIUS_UU,
                            DamageElement::Normal,
                            None,
                        );
                    }
                }
                continue;
            }
            let attacker_pos = if atk.origin_uu.iter().all(|c| c.is_finite()) {
                let snapped_z = self.snap_story_actor_feet_z(atk.origin_uu);
                [
                    f64::from(atk.origin_uu[0]),
                    f64::from(atk.origin_uu[1]),
                    f64::from(snapped_z + 64.0),
                ]
            } else {
                [f64::NAN, f64::NAN, f64::NAN]
            };
            self.apply_incoming_ai_enemy_damage(
                atk.damage,
                attacker_pos,
                &atk.source_id,
                "early_campaign",
                false,
            );
            match atk.kind {
                StoryAttackKind::ExplosiveCannon => {
                    self.push_audio_cue(PlayAudioCue::GrenadeExplosion);
                    let shake_origin = if attacker_pos.iter().all(|c| c.is_finite()) {
                        attacker_pos
                    } else {
                        self.mover.eye()
                    };
                    let _ = self.trigger_explosion_camera_shake(shake_origin, 1_200.0, 0.85);
                }
                StoryAttackKind::IncendiaryFlame => {
                    self.push_audio_cue(PlayAudioCue::EnemyHit);
                    self.host_down
                        .combat_feedback_mut()
                        .notify_elemental_affliction(
                            crate::down::ScreenFeedbackElement::Fire,
                            0.85,
                            None,
                        );
                    let shake_origin = if attacker_pos.iter().all(|c| c.is_finite()) {
                        attacker_pos
                    } else {
                        self.mover.eye()
                    };
                    let _ = self.trigger_explosion_camera_shake(shake_origin, 900.0, 0.65);
                }
                StoryAttackKind::Melee => {
                    self.push_audio_cue(PlayAudioCue::EnemyHit);
                }
                StoryAttackKind::RangedBallistic => {}
            }
            if self.host_down.phase() != DownPhase::Alive {
                break;
            }
        }
    }

    /// Exports synchronized [`PlayerSaveGame`] (carrying the target [`CampaignSaveState`]) and
    /// triggers a seamless cross-map [`MapTransitionRequest`] onto [`ActionBridge`] (lane STORY-C3,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub(super) fn trigger_early_campaign_level_travel(&mut self, target: EarlyCampaignTravelTarget) {
        self.entered_live_play = true;
        self.dialog_subtitle = None;
        self.dialog_subtitle_queue.clear();
        self.reset_kismet_dynamic_actor_state();
        self.saved_campaign_state = Some(target.campaign_save.clone());
        let dest_map = target.destination_map.clone();
        let target_upk_path = self
            .cooked_dir
            .as_deref()
            .and_then(|dir| {
                ow_core::install::resolve(dir, &format!("{dest_map}.upk"))
                    .ok()
                    .flatten()
            })
            .unwrap_or_else(|| PathBuf::from(format!("{dest_map}.upk")));
        let station_id = target
            .destination_station
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| dest_map.clone());
        let display_name = map_display_name(&dest_map);
        let req = MapTransitionRequest {
            target_map_name: dest_map.clone(),
            target_station_id: station_id,
            target_display_name: display_name,
            target_upk_path,
            is_same_map: false,
        };
        let mut carryover = self.export_host_save(self.save_slot_id.unwrap_or(0), &dest_map);
        carryover.campaign = target.campaign_save;
        carryover.normalize_for_load();
        self.pending_map_transition = Some(req.clone());
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_session_save(carryover);
            bridge.set_map_transition(req);
        }
        self.fire = false;
        self.fire_latched = false;
        self.jump = false;
        self.turn = (0, 0);
        self.ads_held = false;
        self.interact_held = false;
        self.quit_requested = true;
    }

    /// Processes hits, kills, destructible unlocks, hitmarkers, floating damage numbers, and HUD
    /// linger timers from [`EarlyCampaignController::apply_weapon_damage_at`] (lane STORY-C3; **UNVERIFIED**).
    pub(super) fn apply_early_campaign_damage_outcome(
        &mut self,
        outcome: &crate::early_campaign::EarlyCampaignDamageOutcome,
        impact_hint: [f32; 3],
    ) {
        if outcome.hit_actor_ids.is_empty() && outcome.destroyed_interactable_ids.is_empty() {
            return;
        }
        let killed_any = !outcome.defeated_actor_ids.is_empty();
        self.trigger_hitmarker(outcome.is_critical, killed_any, None);
        if killed_any {
            self.push_audio_cue(PlayAudioCue::EnemyDeath);
        } else {
            self.push_audio_cue(PlayAudioCue::EnemyHit);
        }
        {
            let mut stats = self.stats.borrow_mut();
            stats.combat_hits = stats
                .combat_hits
                .saturating_add(outcome.hit_actor_ids.len().max(1) as u64);
            stats.combat_kills = stats
                .combat_kills
                .saturating_add(outcome.defeated_actor_ids.len() as u64);
        }
        if outcome.total_damage_dealt > 0.0 && impact_hint.iter().all(|c| c.is_finite()) {
            let popup_rgba = if outcome.is_critical {
                [255, 214, 72, 255]
            } else {
                [255, 245, 224, 255]
            };
            let popup = FloatingDamageView::new(
                [impact_hint[0], impact_hint[1], impact_hint[2] + 42.0],
                outcome.total_damage_dealt.round().max(1.0),
                popup_rgba,
                outcome.is_critical,
                false,
                0.0,
            );
            if self.early_campaign_floating_damage.len() >= 24 {
                self.early_campaign_floating_damage.remove(0);
            }
            self.early_campaign_floating_damage.push(popup);
            self.push_hud_floating_damage(
                [
                    f64::from(impact_hint[0]),
                    f64::from(impact_hint[1]),
                    f64::from(impact_hint[2] + 42.0),
                ],
                outcome.total_damage_dealt,
                outcome.is_critical,
                crate::hud_movie::DamageNumberElement::Normal,
            );
            if outcome.is_critical {
                self.record_first_hour_challenge(
                    crate::challenges_movie::FirstHourChallengeKind::CriticalHits,
                    1,
                );
            }
        }
        for id in &outcome.hit_actor_ids {
            self.early_campaign_hit_flash_timers.insert(id.clone(), 0.14);
            let is_defeated = outcome.defeated_actor_ids.iter().any(|d| d == id);
            if is_defeated {
                if self.last_damaged_early_actor_id.as_deref() == Some(id.as_str()) {
                    self.last_damaged_early_actor_id = None;
                    self.last_damaged_early_actor_linger_sec = 0.0;
                }
                if self.last_damaged_early_boss_id.as_deref() == Some(id.as_str()) {
                    self.last_damaged_early_boss_id = None;
                    self.last_damaged_early_boss_linger_sec = 0.0;
                }
            } else {
                self.last_damaged_early_actor_id = Some(id.clone());
                self.last_damaged_early_actor_linger_sec = 3.0;
                let is_boss = self
                    .last_early_campaign_actors
                    .iter()
                    .any(|a| a.id == *id && a.is_boss);
                if is_boss {
                    self.last_damaged_early_boss_id = Some(id.clone());
                    self.last_damaged_early_boss_linger_sec = 6.0;
                }
            }
        }
        if outcome.xp_reward > 0 {
            self.award_player_xp(outcome.xp_reward);
        }
        // Spawn idempotent first-hour boss loot fountains (`spawn_first_hour_boss_loot`) when
        // Knuckle Dragger, Boom & Bewm, or Captain Flynt dies (Wave 6 live wire; **UNVERIFIED**).
        let mut boss_fountain_handled = false;
        for (idx, boss_id) in outcome.defeated_boss_ids.iter().enumerate() {
            let pool_opt = match boss_id.as_str() {
                "knuckle_dragger" => Some(crate::loot::BossLootPoolKind::KnuckleDragger),
                "boom_bewm" | "boom" | "bewm" => Some(crate::loot::BossLootPoolKind::BoomBewm),
                "captain_flynt" => Some(crate::loot::BossLootPoolKind::CaptainFlynt),
                _ => None,
            };
            if let Some(pool) = pool_opt {
                boss_fountain_handled = true;
                let drop_pos = outcome
                    .loot_drop_positions
                    .get(idx)
                    .or_else(|| outcome.loot_drop_positions.first())
                    .copied()
                    .unwrap_or(impact_hint);
                if drop_pos.iter().all(|c| c.is_finite()) {
                    let boss_lv = self.player_level.max(1);
                    let _ = self.maybe_spawn_first_hour_boss_loot(pool, drop_pos, boss_lv);
                }
            }
        }
        if !boss_fountain_handled {
            for &drop_pos in &outcome.loot_drop_positions {
                if drop_pos.iter().all(|c| c.is_finite()) {
                    let snapped_z = self.snap_story_actor_feet_z(drop_pos);
                    let base_z = f64::from(snapped_z) + 18.0;
                    self.spawn_range_weapon_drop([
                        f64::from(drop_pos[0]),
                        f64::from(drop_pos[1]),
                        base_z,
                    ]);
                    // Celebratory BL2 boss loot fountain (ammo, cash, health vials; UNVERIFIED).
                    let origin = [drop_pos[0], drop_pos[1], snapped_z + 36.0];
                    let fountain: [([f32; 2], LootPickupKind); 5] = [
                        (
                            [58.0, 28.0],
                            LootPickupKind::Ammo {
                                family: WeaponFamily::Pistol,
                                amount: 24,
                            },
                        ),
                        (
                            [-54.0, 32.0],
                            LootPickupKind::Ammo {
                                family: WeaponFamily::Smg,
                                amount: 24,
                            },
                        ),
                        ([36.0, -56.0], LootPickupKind::Cash { amount: 18 }),
                        ([-40.0, -48.0], LootPickupKind::Cash { amount: 14 }),
                        ([0.0, 64.0], LootPickupKind::Health { amount: 35.0 }),
                    ];
                    for ([ox, oy], kind) in fountain {
                        let rest = [drop_pos[0] + ox, drop_pos[1] + oy, snapped_z + 10.0];
                        self.loot.spawn_pickup_with_arc(origin, rest, kind, None);
                    }
                }
            }
        }
        // Advance first-hour Badass challenges for defeated story enemies/bosses (Wave 6; UNVERIFIED).
        for defeated_id in &outcome.defeated_actor_ids {
            if self.active_weapon_family() == WeaponFamily::Pistol {
                self.record_first_hour_challenge(
                    crate::challenges_movie::FirstHourChallengeKind::PistolKills,
                    1,
                );
            }
            let lower = defeated_id.to_ascii_lowercase();
            if lower.contains("bullymong")
                || lower.contains("monglet")
                || lower.contains("knuckle_dragger")
            {
                self.record_first_hour_challenge(
                    crate::challenges_movie::FirstHourChallengeKind::BullymongKills,
                    1,
                );
            } else if lower.contains("bandit")
                || lower.contains("marauder")
                || lower.contains("psycho")
                || lower.contains("boom")
                || lower.contains("bewm")
                || lower.contains("flynt")
            {
                self.record_first_hour_challenge(
                    crate::challenges_movie::FirstHourChallengeKind::BanditKills,
                    1,
                );
            }
        }
        // Drop ammo/cash/health from defeated non-boss hostile story enemies (e.g. Frostbite
        // Crevasse Bullymong Monglets; **UNVERIFIED** host loot table).
        for defeated_id in &outcome.defeated_actor_ids {
            if outcome.defeated_boss_ids.iter().any(|b| b == defeated_id) {
                continue;
            }
            if let Some(actor) = self
                .last_early_campaign_actors
                .iter()
                .find(|a| a.id == *defeated_id && !a.is_boss)
                && actor.feet_pos_uu.iter().all(|c| c.is_finite())
            {
                let drop_pos = actor.feet_pos_uu;
                let snapped_z = self.snap_story_actor_feet_z(drop_pos);
                let origin = [drop_pos[0], drop_pos[1], snapped_z + 32.0];
                let rest = [drop_pos[0] + 28.0, drop_pos[1] - 20.0, snapped_z + 10.0];
                self.loot_container_open_seq = self.loot_container_open_seq.wrapping_add(1);
                let kind = match self.loot_container_open_seq % 3 {
                    0 => LootPickupKind::Ammo {
                        family: WeaponFamily::Pistol,
                        amount: 18,
                    },
                    1 => LootPickupKind::Cash { amount: 9 },
                    _ => LootPickupKind::Health { amount: 30.0 },
                };
                self.loot.spawn_pickup_with_arc(origin, rest, kind, None);
            }
        }
        for defeated_id in &outcome.defeated_actor_ids {
            if let Some(actor) = self
                .last_early_campaign_actors
                .iter()
                .find(|a| a.id == *defeated_id)
            {
                let tag = match actor.archetype {
                    ow_assets::story_cast::StoryActorArchetype::BossKnuckleDragger => {
                        "knuckledragger"
                    }
                    ow_assets::story_cast::StoryActorArchetype::BullymongMonglet
                    | ow_assets::story_cast::StoryActorArchetype::BullymongAdult => "bullymong",
                    ow_assets::story_cast::StoryActorArchetype::BanditPsycho
                    | ow_assets::story_cast::StoryActorArchetype::BanditMarauder => "bandit",
                    ow_assets::story_cast::StoryActorArchetype::BossBoom
                    | ow_assets::story_cast::StoryActorArchetype::BossBewm => "boom_bewm",
                    ow_assets::story_cast::StoryActorArchetype::BossCaptainFlynt => "captain_flynt",
                    ow_assets::story_cast::StoryActorArchetype::SkagPup => "skag",
                    _ => actor.id.as_str(),
                };
                let _ = self.campaign_missions.record_kill(tag, &self.map_label);
                let _ = self
                    .campaign_missions
                    .record_kill(&actor.display_name, &self.map_label);
            }
        }
        if killed_any {
            self.maybe_trigger_host_second_wind();
        }
    }

    /// Routes non-`ProjectileWorld` weapon rays (VM `reply.shot`) and vehicle impacts/explosions
    /// into [`EarlyCampaignController::apply_weapon_damage_at`] using ground-snapped actor hit
    /// spheres so players can shoot enemies, bosses, fuse boxes, and turrets accurately even on
    /// sloped terrain without double-hitting targets already routed by `ProjectileWorld`
    /// (lanes STORY-C3 / W6-4, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub(super) fn apply_early_campaign_weapon_hits(
        &mut self,
        eye: [f64; 3],
        new_shots: &[ShotVfxEvent],
        new_impacts: &[([f32; 3], [f32; 3], DamageElement)],
        new_explosions: &[ExplosionVfxEvent],
    ) {
        let eye_rip_active = match self.early_campaign.as_ref() {
            Some(ec) => ec.active_eye_rip_cutscene().is_some(),
            None => return,
        };
        let weapon_dmg = self
            .gun
            .stats()
            .as_ref()
            .ok()
            .map(|s| s.damage as f32)
            .filter(|d| d.is_finite() && *d > 0.0)
            .unwrap_or(24.0);
        let eye_f = [eye[0] as f32, eye[1] as f32, eye[2] as f32];

        // 1. Test each new shot ray segment `[eye, end_point]` against ground-snapped visible
        //    hostile story actors and intact destructible story props, falling back to `end_point`.
        for shot in new_shots {
            let end_f = shot.end_point;
            if !eye_f.iter().all(|c| c.is_finite()) || !end_f.iter().all(|c| c.is_finite()) {
                continue;
            }
            let seg = [
                f64::from(end_f[0] - eye_f[0]),
                f64::from(end_f[1] - eye_f[1]),
                f64::from(end_f[2] - eye_f[2]),
            ];
            let seg_len_sq = seg[0] * seg[0] + seg[1] * seg[1] + seg[2] * seg[2];
            let mut best_ray_target: Option<(f64, [f32; 3], [f32; 3])> = None;

            if seg_len_sq > 1.0 {
                // Check visible alive hostile story actors (at their ground-snapped visual torso).
                for actor in &self.last_early_campaign_actors {
                    if !actor.hostile
                        || !actor.alive
                        || (eye_rip_active && actor.id == "knuckle_dragger")
                    {
                        continue;
                    }
                    let snapped_z = self.snap_story_actor_feet_z(actor.feet_pos_uu);
                    let torso_height = 0.5 * actor.archetype.capsule_height_uu();
                    let hit_r = f64::from(crate::early_campaign::actor_cylinder_radius_uu(actor.archetype));
                    let vis_center = [
                        actor.feet_pos_uu[0],
                        actor.feet_pos_uu[1],
                        snapped_z + torso_height,
                    ];
                    let to_c = [
                        f64::from(vis_center[0] - eye_f[0]),
                        f64::from(vis_center[1] - eye_f[1]),
                        f64::from(vis_center[2] - eye_f[2]),
                    ];
                    let t = ((to_c[0] * seg[0] + to_c[1] * seg[1] + to_c[2] * seg[2]) / seg_len_sq)
                        .clamp(0.0, 1.0);
                    let closest = [
                        f64::from(eye_f[0]) + seg[0] * t,
                        f64::from(eye_f[1]) + seg[1] * t,
                        f64::from(eye_f[2]) + seg[2] * t,
                    ];
                    let dx = closest[0] - f64::from(vis_center[0]);
                    let dy = closest[1] - f64::from(vis_center[1]);
                    let dz = closest[2] - f64::from(vis_center[2]);
                    let perp_sq = dx * dx + dy * dy + dz * dz;
                    if perp_sq <= hit_r * hit_r
                        && best_ray_target.as_ref().is_none_or(|(bt, _, _)| t < *bt)
                    {
                        let logical_hit = [
                            closest[0] as f32,
                            closest[1] as f32,
                            (closest[2] as f32) - snapped_z + actor.feet_pos_uu[2],
                        ];
                        let vis_hit = [closest[0] as f32, closest[1] as f32, closest[2] as f32];
                        best_ray_target = Some((t, logical_hit, vis_hit));
                    }
                }
                // Check intact destructible story interactables (fuse boxes, cannon turrets).
                if let Some(ec) = self.early_campaign.as_ref() {
                    for item in ec.interactables().items() {
                        if !matches!(
                            item.kind,
                            crate::doors::StoryInteractableKind::DestructibleFuseBox
                                | crate::doors::StoryInteractableKind::CannonTurret
                        ) || item.state == crate::doors::StoryInteractableState::Destroyed
                        {
                            continue;
                        }
                        let pos = item.position_uu;
                        let to_c = [
                            f64::from(pos[0] - eye_f[0]),
                            f64::from(pos[1] - eye_f[1]),
                            f64::from(pos[2] - eye_f[2]),
                        ];
                        let t = ((to_c[0] * seg[0] + to_c[1] * seg[1] + to_c[2] * seg[2])
                            / seg_len_sq)
                            .clamp(0.0, 1.0);
                        let closest = [
                            f64::from(eye_f[0]) + seg[0] * t,
                            f64::from(eye_f[1]) + seg[1] * t,
                            f64::from(eye_f[2]) + seg[2] * t,
                        ];
                        let dx = closest[0] - f64::from(pos[0]);
                        let dy = closest[1] - f64::from(pos[1]);
                        let dz = closest[2] - f64::from(pos[2]);
                        let hit_r = f64::from(item.hit_radius_uu.clamp(48.0, 120.0));
                        if dx * dx + dy * dy + dz * dz <= hit_r * hit_r
                            && best_ray_target.as_ref().is_none_or(|(bt, _, _)| t < *bt)
                        {
                            best_ray_target = Some((t, pos, pos));
                        }
                    }
                }
            }

            let (query_pos, visual_pos, radius) = match best_ray_target {
                Some((_, logical, vis)) => (logical, vis, 56.0f32),
                None => (end_f, end_f, 48.0f32),
            };
            let outcome = if let Some(ec) = self.early_campaign.as_mut() {
                ec.apply_weapon_damage_at(query_pos, radius, weapon_dmg, &mut self.doors)
            } else {
                continue;
            };
            self.apply_early_campaign_damage_outcome(&outcome, visual_pos);
        }

        // 2. Route non-`ProjectileWorld` impact points & splash explosions into `early_campaign`.
        if !eye_rip_active {
            for &(pos, _, _) in new_impacts {
                if let Some(ec) = self.early_campaign.as_mut() {
                    let outcome = ec.apply_weapon_damage_at(pos, 52.0, weapon_dmg, &mut self.doors);
                    self.apply_early_campaign_damage_outcome(&outcome, pos);
                }
            }
            for exp in new_explosions {
                let pos = [exp.origin[0] as f32, exp.origin[1] as f32, exp.origin[2] as f32];
                let radius = if exp.radius.is_finite() && exp.radius > 0.0 {
                    (exp.radius as f32).clamp(64.0, 600.0)
                } else {
                    220.0
                };
                if let Some(ec) = self.early_campaign.as_mut() {
                    let outcome =
                        ec.apply_weapon_damage_at(pos, radius, (weapon_dmg * 1.5).max(30.0), &mut self.doors);
                    self.apply_early_campaign_damage_outcome(&outcome, pos);
                }
            }
        }
    }

    /// Routes front-cone melee strikes into [`EarlyCampaignController::apply_weapon_damage_at`]
    /// when no Sanctuary range or open-world encounter enemy was struck (lane STORY-C3; **UNVERIFIED**).
    pub(super) fn apply_early_campaign_melee_hit(
        &mut self,
        eye: [f64; 3],
        fwd: [f64; 3],
        max_range: f64,
        total_damage: f32,
    ) {
        let Some(ec) = self.early_campaign.as_ref() else {
            return;
        };
        if ec.active_eye_rip_cutscene().is_some()
            || !total_damage.is_finite()
            || total_damage <= 0.0
        {
            return;
        }
        let mut best: Option<([f32; 3], [f32; 3], f64)> = None;
        for actor in &self.last_early_campaign_actors {
            if !actor.hostile || !actor.alive {
                continue;
            }
            let snapped_z = self.snap_story_actor_feet_z(actor.feet_pos_uu);
            let vis_pt = [
                f64::from(actor.feet_pos_uu[0]),
                f64::from(actor.feet_pos_uu[1]),
                f64::from(snapped_z + 52.0),
            ];
            let dx = vis_pt[0] - eye[0];
            let dy = vis_pt[1] - eye[1];
            let dz = vis_pt[2] - eye[2];
            let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
            if !dist.is_finite() || dist > max_range + 64.0 {
                continue;
            }
            let dot = if dist <= 1e-4 {
                1.0
            } else {
                (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist
            };
            if dot < MELEE_AIM_CONE_MIN_DOT {
                continue;
            }
            if best.as_ref().is_none_or(|(_, _, bd)| dist < *bd) {
                best = Some((
                    [
                        actor.feet_pos_uu[0],
                        actor.feet_pos_uu[1],
                        actor.feet_pos_uu[2] + 52.0,
                    ],
                    [vis_pt[0] as f32, vis_pt[1] as f32, vis_pt[2] as f32],
                    dist,
                ));
            }
        }
        let (hit_pos, vis_pos, radius) = match best {
            Some((logical, vis, _)) => (logical, vis, 64.0f32),
            None => {
                let reach = (max_range * 0.65).clamp(80.0, 160.0);
                let pt = [
                    (eye[0] + fwd[0] * reach) as f32,
                    (eye[1] + fwd[1] * reach) as f32,
                    (eye[2] + fwd[2] * reach) as f32,
                ];
                (pt, pt, 110.0f32)
            }
        };
        let outcome = if let Some(ec) = self.early_campaign.as_mut() {
            ec.apply_weapon_damage_at(hit_pos, radius, total_damage, &mut self.doors)
        } else {
            return;
        };
        if !outcome.hit_actor_ids.is_empty() || !outcome.destroyed_interactable_ids.is_empty() {
            self.push_audio_cue(PlayAudioCue::MeleeImpact);
            self.apply_early_campaign_damage_outcome(&outcome, vis_pos);
        }
    }

    /// Resolves `[E]` interaction with [`Self::early_campaign`] NPCs, story pickups, switches,
    /// Catch-A-Ride consoles, turrets, and unlocked physical [`LevelTravelPortal`]s (lane STORY-C3;
    /// **UNVERIFIED**).
    pub(super) fn try_interact_early_campaign(
        &mut self,
        frame_arms_action: &mut Option<ArmsAction>,
        starter_pistol_granted_this_step: &mut bool,
    ) -> bool {
        if self.early_campaign.is_none() {
            return false;
        }
        let half_h = self.player_capsule_half_height();
        let player_feet = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            (self.mover.location[2] - half_h) as f32,
        ];
        let [fwd_d, _, _] = rotator_axes(self.mover.view);
        let forward = [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32];
        // Interactive two-page `UI_Mission.MissionInterface` turn-in screen on `Ep1_WeaponLocker`
        // (`My First Gun`, Wave 6 W6-11 / W6-9): opens Page 1 (`ReviewTurnIn`) before committing
        // the weapon grant so `[Escape]` cancels cleanly and `[Enter]` -> `[Enter]` grants the
        // reward pistol, triggers `"weapon"` HUD bootup, and flashes `p1.xpbar` without a kill `+XP` popup.
        if self.mission_turn_in_modal_enabled
            && !self.mission_turn_in.borrow().is_open()
            && self.should_open_pistol_cabinet_turn_in_modal(player_feet)
        {
            let view = self.build_my_first_gun_turn_in_view();
            self.mission_turn_in.borrow_mut().open_turn_in(view);
            self.pending_mission_turn_in = Some(PendingMissionTurnIn::EarlyCampaignPistolCabinet {
                player_feet,
                forward,
            });
            {
                let mut stats = self.stats.borrow_mut();
                stats.interact_uses = stats.interact_uses.saturating_add(1);
            }
            return true;
        }
        // Beat 11 Eye Return turn-in modal when returning Claptrap's Eye (`BLINDSIDED`).
        if self.mission_turn_in_modal_enabled
            && !self.mission_turn_in.borrow().is_open()
            && self.should_open_claptrap_eye_return_turn_in_modal(player_feet)
        {
            let view = crate::missions_movie::MissionTurnInView {
                title: "Blindsided".to_string(),
                is_story: true,
                level: 1,
                difficulty: "normal".to_string(),
                summary: "Return Claptrap's eye to him.".to_string(),
                description: "Hand Claptrap his recovered eye so he can open the barge gate to Southern Shelf.".to_string(),
                turn_in_giver: "Claptrap".to_string(),
                xp_reward: crate::early_campaign::BLINDSIDED_REWARD_XP,
                cash_reward: crate::early_campaign::BLINDSIDED_REWARD_CASH,
                gear_reward: None,
                is_accept_vs_turnin: false,
            };
            self.mission_turn_in.borrow_mut().open_turn_in(view);
            self.pending_mission_turn_in = Some(PendingMissionTurnIn::EarlyCampaignClaptrapEyeReturn {
                player_feet,
                forward,
            });
            {
                let mut stats = self.stats.borrow_mut();
                stats.interact_uses = stats.interact_uses.saturating_add(1);
            }
            return true;
        }
        let outcome = match self.early_campaign.as_mut() {
            Some(ec) => ec.interact(player_feet, forward, &mut self.doors),
            None => None,
        };
        let Some(outcome) = outcome else {
            return false;
        };
        {
            let mut stats = self.stats.borrow_mut();
            stats.interact_uses = stats.interact_uses.saturating_add(1);
        }
        self.apply_early_campaign_interact_outcome(
            outcome,
            frame_arms_action,
            starter_pistol_granted_this_step,
            false,
        );
        true
    }

    pub(super) fn is_near_unlocked_pistol_cabinet(&self, player_feet: [f32; 3]) -> bool {
        let Some(ec) = self.early_campaign.as_ref() else {
            return false;
        };
        if ec
            .save_state()
            .has_story_flag(crate::early_campaign::FLAG_GOT_FIRST_GUN)
            || !ec.is_pistol_cabinet_unlocked()
        {
            return false;
        }
        let Some(cab) = ec
            .interactables()
            .get_by_id(crate::early_campaign::INTERACTABLE_PISTOL_CABINET)
        else {
            return false;
        };
        if cab.state != crate::doors::StoryInteractableState::Ready {
            return false;
        }
        let dx = f64::from(cab.position_uu[0] - player_feet[0]);
        let dy = f64::from(cab.position_uu[1] - player_feet[1]);
        let dz = f64::from(cab.position_uu[2] - player_feet[2]);
        let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
        let range = f64::from(cab.hit_radius_uu.max(180.0));
        dist.is_finite() && dist <= range
    }

    pub(super) fn should_open_pistol_cabinet_turn_in_modal(&self, player_feet: [f32; 3]) -> bool {
        self.early_campaign
            .as_ref()
            .is_some_and(|ec| ec.is_pistol_cabinet_doors_opened())
            && self.is_near_unlocked_pistol_cabinet(player_feet)
    }

    pub(super) fn should_open_claptrap_eye_return_turn_in_modal(&self, player_feet: [f32; 3]) -> bool {
        let Some(ec) = self.early_campaign.as_ref() else {
            return false;
        };
        if !ec.is_ready_to_return_claptrap_eye() {
            return false;
        }
        let Some(ct_pos) = ec.actor_position("claptrap") else {
            return false;
        };
        let dx = f64::from(ct_pos[0] - player_feet[0]);
        let dy = f64::from(ct_pos[1] - player_feet[1]);
        let dz = f64::from(ct_pos[2] - player_feet[2]);
        let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
        dist.is_finite() && dist <= 260.0
    }

    pub(super) fn build_my_first_gun_turn_in_view(&self) -> crate::missions_movie::MissionTurnInView {
        let gear_reward = Some(match self.pre_rolled_starter_pistol.as_ref() {
            Some(slot) => {
                let mut stats_rows = Vec::new();
                if let Ok(ws) = slot.gun.stats() {
                    stats_rows.push((
                        "Damage".to_string(),
                        ow_core::fmt::fmt_f(ws.damage.max(1.0), 0),
                    ));
                    let fire_rate = if ws.fire_interval > 1e-4 {
                        1.0 / ws.fire_interval
                    } else {
                        0.0
                    };
                    stats_rows.push((
                        "Fire Rate".to_string(),
                        ow_core::fmt::fmt_f(fire_rate, 1),
                    ));
                    if let Some(clip) = ws.clip_size {
                        stats_rows.push(("Magazine Size".to_string(), clip.to_string()));
                    }
                    if let Some(reload) = ws.reload_time {
                        stats_rows.push((
                            "Reload Speed".to_string(),
                            ow_core::fmt::fmt_f(reload, 1),
                        ));
                    }
                }
                crate::missions_movie::MissionTurnInGearReward {
                    name: slot.formatted_title(),
                    rarity_label: slot.rarity_name.clone(),
                    rarity_color_hex: "#FFFFFF".to_string(),
                    item_type: slot.weapon_type.label().to_string(),
                    manufacturer: slot.manufacturer.clone(),
                    level: slot.level.max(1),
                    stats: stats_rows,
                    special_text: None,
                    sell_value: 14,
                }
            }
            None => crate::missions_movie::MissionTurnInGearReward {
                name: "Basic Repeater".to_string(),
                rarity_label: "Common".to_string(),
                rarity_color_hex: "#FFFFFF".to_string(),
                item_type: "Pistol".to_string(),
                manufacturer: "Dahl".to_string(),
                level: 1,
                stats: vec![
                    ("Damage".to_string(), "15".to_string()),
                    ("Fire Rate".to_string(), "4.5".to_string()),
                    ("Magazine Size".to_string(), "12".to_string()),
                ],
                special_text: None,
                sell_value: 14,
            },
        });
        let title = self
            .text_catalog
            .as_ref()
            .map(|c| c.mission_title_or("M_Ep1_Champion", "My First Gun").to_string())
            .unwrap_or_else(|| "My First Gun".to_string());
        crate::missions_movie::MissionTurnInView {
            title,
            is_story: true,
            level: 1,
            difficulty: "normal".to_string(),
            summary: "Collect your starter weapon from the cabinet.".to_string(),
            description: "Take the pistol inside to equip your first firearm and initialize your weapon HUD."
                .to_string(),
            turn_in_giver: "Cabinet".to_string(),
            xp_reward: crate::early_campaign::MY_FIRST_GUN_REWARD_XP,
            cash_reward: crate::early_campaign::MY_FIRST_GUN_REWARD_CASH,
            gear_reward,
            is_accept_vs_turnin: false,
        }
    }

    pub(super) fn apply_early_campaign_interact_outcome(
        &mut self,
        outcome: crate::early_campaign::EarlyCampaignInteractOutcome,
        frame_arms_action: &mut Option<ArmsAction>,
        starter_pistol_granted_this_step: &mut bool,
        trigger_weapon_bootup: bool,
    ) {
        if outcome.grant_starter_pistol && !*starter_pistol_granted_this_step {
            *starter_pistol_granted_this_step = true;
            self.ensure_starter_pistol_equipped(frame_arms_action);
            if trigger_weapon_bootup {
                self.turn_in_hud_bootup_seq = self.turn_in_hud_bootup_seq.wrapping_add(1);
                let bootup = HudBootupHudState::for_module(
                    crate::hud_movie::HudBootupModule::Weapon,
                    self.turn_in_hud_bootup_seq,
                );
                self.turn_in_hud_bootup_override = Some((
                    bootup,
                    crate::hud_movie::HudBootupModule::Weapon.duration_sec(),
                ));
            }
        }
        if outcome.xp_reward > 0 {
            // Plot mission turn-in XP advances progression & triggers `p1.xpbar.flash` WITHOUT
            // spawning a floating `p1.xp` kill popup (`ORACLE-LIVE-2` `mission_turnin_truth.json`).
            self.award_player_xp_with_popup(outcome.xp_reward, false);
        }
        if outcome.cash_reward > 0 {
            self.player_money = self.player_money.saturating_add(outcome.cash_reward);
        }
        if outcome.grant_starter_shield {
            self.ensure_liars_berg_starter_shield_equipped();
        }
        if matches!(
            outcome.kind,
            crate::early_campaign::EarlyCampaignInteractKind::ActivatedCatchARide
        ) || self.early_campaign.as_ref().is_some_and(|ec| {
            ec.save_state()
                .has_story_flag(crate::early_campaign::FLAG_SANCTUARY_GATE_POWERED)
        }) {
            let unlocked = self.vehicles.socket_power_core();
            if unlocked > 0 {
                self.set_status_toast("Catch-A-Ride Online — Power Core Installed!");
            }
        }
        if let Some(target) = outcome.level_travel
            && !self.quit_requested
        {
            if let Some(bridge) = self.action_bridge.as_ref() {
                queue_bridge_map_audio_switch(bridge, target.destination_map.clone());
            }
            self.trigger_early_campaign_level_travel(target);
        }
    }

    pub(super) fn commit_pending_mission_turn_in(
        &mut self,
        pending: PendingMissionTurnIn,
        frame_arms_action: &mut Option<ArmsAction>,
        starter_pistol_granted_this_step: &mut bool,
        early_campaign_dirty_after_step: &mut bool,
    ) {
        match pending {
            PendingMissionTurnIn::EarlyCampaignPistolCabinet {
                player_feet,
                forward,
            }
            | PendingMissionTurnIn::EarlyCampaignClaptrapEyeReturn {
                player_feet,
                forward,
            } => {
                let outcome = self
                    .early_campaign
                    .as_mut()
                    .and_then(|ec| ec.interact(player_feet, forward, &mut self.doors));
                if let Some(outcome) = outcome {
                    self.apply_early_campaign_interact_outcome(
                        outcome,
                        frame_arms_action,
                        starter_pistol_granted_this_step,
                        true,
                    );
                    *early_campaign_dirty_after_step = true;
                }
            }
            PendingMissionTurnIn::SanctuaryFireMission { eye, rot } => {
                if let Some(interaction) = self
                    .sanctuary_mission
                    .as_mut()
                    .and_then(|m| m.try_interact(eye, rot))
                    && interaction.completed
                {
                    self.apply_sanctuary_mission_completion(
                        interaction.reward_xp,
                        interaction.reward_credits,
                        interaction.reward_drop_pos,
                        interaction.status_toast,
                    );
                }
            }
            PendingMissionTurnIn::CampaignNpcMarker {
                mission_id,
                npc_name,
                is_story,
            } => {
                if let Some(payout) = self.campaign_missions.turn_in_mission(&mission_id) {
                    self.player_money = self.player_money.saturating_add(payout.money);
                    self.player_eridium = self.player_eridium.saturating_add(payout.eridium);
                    if payout.xp > 0 {
                        // Plot mission turn-ins flash `p1.xpbar` without spawning a floating
                        // `p1.xp` kill popup (`ORACLE-LIVE-2` `hud_bootup_truth.json`).
                        self.award_player_xp_with_popup(payout.xp, !is_story);
                    }
                    let drained = self.campaign_missions.drain_dialog_toasts();
                    let display = drained.last().cloned().unwrap_or_else(|| {
                        format!(
                            "Mission Complete: {} (+{} XP, +${})",
                            payout.mission_title, payout.xp, payout.money
                        )
                    });
                    self.push_audio_cue(PlayAudioCue::MissionComplete);
                    let sub_dur = Self::dialog_subtitle_duration_sec(&display, None);
                    self.set_dialog_subtitle(npc_name, display.clone(), sub_dur);
                    self.set_status_toast(display);
                }
            }
        }
    }

    /// Selects fallback native `p1.ring` ([`TargetEnemyHudState`]) and `p1.bossModule`
    /// ([`BossEnemyHudState`]) payloads from visible alive hostile `early_campaign` actors when
    /// `world_encounters` / `sanctuary_range` did not already claim the bar (lane STORY-C3,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub(super) fn select_early_campaign_enemy_hud_bars(
        &self,
        view: ViewPose,
    ) -> (Option<TargetEnemyHudState>, Option<BossEnemyHudState>) {
        if self.last_early_campaign_actors.is_empty()
            || self
                .early_campaign
                .as_ref()
                .is_some_and(|ec| ec.active_eye_rip_cutscene().is_some())
        {
            return (None, None);
        }
        let eye = [
            f64::from(view.eye[0]),
            f64::from(view.eye[1]),
            f64::from(view.eye[2]),
        ];
        if !eye.iter().all(|c| c.is_finite()) {
            return (None, None);
        }
        let [fwd, _, _] = rotator_axes(view.rotation);
        let min_cos = cos_f64(6.0 * (std::f64::consts::PI / 180.0));

        let mut best_aim: Option<(&EarlyCampaignActorPose, f64, f64)> = None;
        let mut best_boss: Option<(&EarlyCampaignActorPose, f64)> = None;

        for actor in &self.last_early_campaign_actors {
            if !actor.hostile || !actor.alive || actor.max_health <= 0.0 {
                continue;
            }
            let snapped_z = self.snap_story_actor_feet_z(actor.feet_pos_uu);
            let feet_loc = [
                f64::from(actor.feet_pos_uu[0]),
                f64::from(actor.feet_pos_uu[1]),
                f64::from(snapped_z),
            ];
            let spine_top = if actor.is_boss { 140.0 } else { 100.0 };
            if let Some((dot, dist)) =
                self.enemy_aim_dot_and_los(eye, fwd, feet_loc, spine_top, 3200.0, min_cos)
                && best_aim.as_ref().is_none_or(|(_, bd, bdist)| {
                    dot > *bd + 1e-6 || ((dot - *bd).abs() <= 1e-6 && dist < *bdist)
                })
            {
                best_aim = Some((actor, dot, dist));
            }
            if actor.is_boss && !actor.suppress_boss_bar {
                let chest_pt = [feet_loc[0], feet_loc[1], feet_loc[2] + 75.0];
                let dx = chest_pt[0] - eye[0];
                let dy = chest_pt[1] - eye[1];
                let dz = chest_pt[2] - eye[2];
                let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
                if dist.is_finite()
                    && dist <= 2800.0
                    && self.has_clear_los_to_point(eye, chest_pt)
                    && best_boss.as_ref().is_none_or(|(_, bdist)| dist < *bdist)
                {
                    best_boss = Some((actor, dist));
                }
            }
        }

        let target_actor = best_aim.map(|(a, _, _)| a).or_else(|| {
            if self.last_damaged_early_actor_linger_sec <= 0.0 {
                return None;
            }
            let id = self.last_damaged_early_actor_id.as_deref()?;
            self.last_early_campaign_actors
                .iter()
                .find(|a| a.id == id && a.hostile && a.alive && a.max_health > 0.0)
        });
        let target_hud = target_actor.map(|a| {
            let hp_frac = (a.health / a.max_health).clamp(0.0, 1.0);
            let has_shield = a.max_shield > 0.0 && a.shield > 0.0;
            let shield_frac = if a.max_shield > 0.0 {
                (a.shield / a.max_shield).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let diff = a.level as i32 - self.player_level as i32;
            let threat = if diff >= 5 {
                EnemyBarThreatKind::Deadly
            } else if diff >= 3 {
                EnemyBarThreatKind::Dangerous
            } else {
                EnemyBarThreatKind::Normal
            };
            TargetEnemyHudState {
                display_name: a.display_name.clone(),
                level: a.level.max(1),
                health_frac: hp_frac,
                shield_frac,
                has_shield,
                health_kind: EnemyBarHealthKind::Flesh,
                threat,
            }
        });

        let boss_actor = best_boss.map(|(a, _)| a).or_else(|| {
            if self.last_damaged_early_boss_linger_sec <= 0.0 {
                return None;
            }
            let id = self.last_damaged_early_boss_id.as_deref()?;
            self.last_early_campaign_actors
                .iter()
                .find(|a| {
                    a.id == id
                        && a.hostile
                        && a.is_boss
                        && !a.suppress_boss_bar
                        && a.alive
                        && a.max_health > 0.0
                })
        });
        let boss_hud = boss_actor.map(|b| {
            let hp_frac = (b.health / b.max_health).clamp(0.0, 1.0);
            let has_shield = b.max_shield > 0.0 && b.shield > 0.0;
            let shield_frac = if b.max_shield > 0.0 {
                (b.shield / b.max_shield).clamp(0.0, 1.0)
            } else {
                0.0
            };
            BossEnemyHudState {
                display_name: b.display_name.clone(),
                level: b.level.max(1),
                health_frac: hp_frac,
                shield_frac,
                has_shield,
            }
        });

        (target_hud, boss_hud)
    }

    /// Attaches a data-driven [`WorldEncounterDirector`] for combat maps (lane PHASE-BC-LIVE-WIRE,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub fn with_world_encounters(mut self, director: WorldEncounterDirector) -> Self {
        self.world_encounters = Some(director);
        self
    }

    /// Read-only access to the live [`CollisionWorld`] held by this `PlayWorld`.
    pub fn collision_world(&self) -> &CollisionWorld {
        &self.world
    }

    /// Read-only access to the attached [`WorldEncounterDirector`], if any.
    pub fn world_encounters(&self) -> Option<&WorldEncounterDirector> {
        self.world_encounters.as_ref()
    }

    /// Mutable access to the attached [`WorldEncounterDirector`], if any.
    pub fn world_encounters_mut(&mut self) -> Option<&mut WorldEncounterDirector> {
        self.world_encounters.as_mut()
    }

    /// Replaces the [`CampaignMissionRunner`] (lane PHASE-BC-LIVE-WIRE; **UNVERIFIED**).
    pub fn with_campaign_missions(mut self, runner: CampaignMissionRunner) -> Self {
        self.campaign_missions = runner;
        let _ = self.campaign_missions.record_map_arrival(&self.map_label);
        self
    }

    /// Hydrates `PlayWorld`'s [`CampaignMissionRunner`] from installed `CookedPCConsole` packages
    /// (gracefully retaining clean-room fallbacks if absent; lane PHASE-BC-LIVE-WIRE; **UNVERIFIED**).
    pub fn with_cooked_campaign_missions(mut self, cooked: &Path) -> Self {
        let _ = self.campaign_missions.hydrate_from_cooked(cooked);
        let _ = self.campaign_missions.record_map_arrival(&self.map_label);
        self.try_init_angel_vog_from_cooked(cooked);
        self
    }

    /// Initializes `angel_vog` from cooked `Startup.upk` / `Glacial_Dynamic.upk` / `WillowGame.upk`
    /// when `Startup.upk` is present under `cooked_or_game_dir`, preserving [`AngelVogState::new`]
    /// cleanly when unavailable (Wave 5 P5-01 / P5-19).
    pub(super) fn try_init_angel_vog_from_cooked(&mut self, cooked_or_game_dir: &Path) {
        if self.angel_vog_assets.is_some() {
            return;
        }
        if let Ok(assets) = ow_assets::vog_assets::extract_vog_echo_assets(cooked_or_game_dir) {
            self.angel_vog.apply_assets(&assets);
            self.angel_vog_assets = Some(assets);
        }
    }

    /// Attaches pre-extracted cooked `Part_VoG_Echo` assets to [`PlayWorld`] (Wave 5 P5-01 / P5-19).
    pub fn with_angel_vog_assets(
        mut self,
        assets: ow_assets::vog_assets::VogEchoAssets,
    ) -> Self {
        self.angel_vog.apply_assets(&assets);
        self.angel_vog_assets = Some(assets);
        self
    }

    /// Attempts to extract cooked `Part_VoG_Echo` assets from `cooked_or_game_dir` (builder form),
    /// falling back silently to [`AngelVogState::new`] when packages are absent.
    pub fn with_angel_vog_from_cooked(mut self, cooked_or_game_dir: &Path) -> Self {
        self.try_init_angel_vog_from_cooked(cooked_or_game_dir);
        self
    }

    /// Read-only view of the live screen-space Angel / Lilith `Part_VoG_Echo` hologram state
    /// (Wave 5 P5-01 / P5-19).
    pub fn angel_vog_state(&self) -> &crate::angel_vog::AngelVogState {
        &self.angel_vog
    }

    /// Mutable access to the live screen-space Angel / Lilith `Part_VoG_Echo` hologram state.
    pub fn angel_vog_state_mut(&mut self) -> &mut crate::angel_vog::AngelVogState {
        &mut self.angel_vog
    }

    /// Extracted cooked `Part_VoG_Echo` textures, material parameters, and emote tables, if loaded.
    pub fn angel_vog_assets(&self) -> Option<&ow_assets::vog_assets::VogEchoAssets> {
        self.angel_vog_assets.as_ref()
    }

    /// Synchronizes [`Self::angel_vog`] with the active ECHO / story dialog speaker and advances
    /// its `0.5 s` fade opacity & shader phase by `dt_sec` (Wave 5 P5-01 / P5-19).
    pub(super) fn sync_and_tick_angel_vog(
        &mut self,
        echo_caller: Option<&EchoCallerHudState>,
        dt_sec: f32,
    ) {
        let active_speaker = if self.boss_intro_freeze_active || self.front_end_menu.open {
            None
        } else if let Some(ec) = echo_caller.filter(|e| e.active) {
            Some(ec.caller_name.as_str())
        } else {
            self.dialog_subtitle.as_ref().map(|sub| sub.speaker.as_str())
        };
        match active_speaker.and_then(crate::angel_vog::VogCaller::from_speaker_name) {
            Some(caller) => {
                if self.angel_vog.active_caller() != Some(caller)
                    || !self.angel_vog.desired_visible()
                {
                    self.angel_vog.begin_call(caller, None);
                }
            }
            None => {
                if self.angel_vog.desired_visible() {
                    self.angel_vog.end_call();
                }
            }
        }
        self.angel_vog.tick(dt_sec);
        // Wave 9C (#1333, #1335, #1336): drain & forward spatialized enemy combat barks,
        // emit rising-edge WeaponDryFire cues from ReticleFeedbackState, and publish live
        // ElementalScreenFxState + Maya Phaselock edge pulse across ActionBridge.
        let _ = self.drain_and_forward_director_combat_barks();
        let _ = self.sync_reticle_dry_fire_audio();
        let _ = self.sync_and_publish_elemental_screen_fx();
    }

    /// Maps a throttled [`crate::ai::EnemyCombatBarkEvent`] onto a bounded spatialized Wwise
    /// [`crate::early_campaign::StoryWorldSfxEvent`] (rejecting non-finite coordinates cleanly;
    /// Wave 9C `#1333`, **UNVERIFIED** host audio routing).
    pub fn combat_bark_to_world_sfx(
        bark: &crate::ai::EnemyCombatBarkEvent,
    ) -> Option<crate::early_campaign::StoryWorldSfxEvent> {
        use crate::ai::{EnemyBarkPriority, EnemyBarkVoiceProfile, EnemyCombatBarkKind};
        if !bark.position_uu.iter().all(|c| c.is_finite()) {
            return None;
        }
        let event_name: &'static str = match (bark.voice_profile, bark.kind) {
            (
                EnemyBarkVoiceProfile::BullymongMonglet
                | EnemyBarkVoiceProfile::BullymongAdult
                | EnemyBarkVoiceProfile::BossKnuckleDragger
                | EnemyBarkVoiceProfile::Skag,
                EnemyCombatBarkKind::DeathCry,
            ) => "Ak_Play_Mon_BMong_Vox_Death",
            (
                EnemyBarkVoiceProfile::BullymongMonglet
                | EnemyBarkVoiceProfile::BullymongAdult
                | EnemyBarkVoiceProfile::BossKnuckleDragger
                | EnemyBarkVoiceProfile::Skag,
                _,
            ) => crate::audio::cues::BULLYMONG_ROAR_SFX,
            (
                EnemyBarkVoiceProfile::LoaderBot | EnemyBarkVoiceProfile::BanditTechnical,
                EnemyCombatBarkKind::DeathCry,
            ) => "Ak_Play_Mon_Loader_Death_Impact",
            (_, EnemyCombatBarkKind::ThrowingGrenade) => "Ak_Play_Mon_Loader_Grenade_Throw",
            (
                EnemyBarkVoiceProfile::LoaderBot | EnemyBarkVoiceProfile::BanditTechnical,
                _,
            ) => "Ak_Play_Mon_Loader_Damage_Critical",
            (_, EnemyCombatBarkKind::DeathCry) => {
                "Ak_Play_FX_Death_and_Dying_Materialization_3D"
            }
            (_, EnemyCombatBarkKind::BossPhaseShift) => crate::audio::cues::BULLYMONG_ROAR_SFX,
            (_, EnemyCombatBarkKind::AggroSpotted | EnemyCombatBarkKind::MeleeCharge) => {
                crate::audio::cues::BULLYMONG_ROAR_SFX
            }
            (_, EnemyCombatBarkKind::TakingFire | EnemyCombatBarkKind::Reloading) => {
                "Ak_Play_Mon_Loader_Damage_Critical"
            }
        };
        let gain = match bark.priority {
            EnemyBarkPriority::Boss => 0.92,
            EnemyBarkPriority::Urgent => 0.84,
            EnemyBarkPriority::Tactical => 0.72,
            EnemyBarkPriority::Ambient => 0.58,
        };
        let max_distance_uu = if bark.max_audible_distance_uu.is_finite()
            && bark.max_audible_distance_uu > 0.0
        {
            bark.max_audible_distance_uu.clamp(400.0, 5_000.0)
        } else {
            crate::ai::STANDARD_BARK_MAX_DISTANCE_UU
        };
        Some(crate::early_campaign::StoryWorldSfxEvent {
            event_name,
            position_uu: bark.position_uu,
            gain,
            max_distance_uu,
        })
    }

    /// Forwards a batch of [`crate::ai::EnemyCombatBarkEvent`]s into spatialized world vocal SFX
    /// triggers, prioritizing highest-tier callouts, strictly bounding per-tick volume to
    /// `MAX_COMBAT_BARKS_PER_TICK`, and deduplicating same-tick co-located events (Wave 9C `#1333`;
    /// **UNVERIFIED**).
    pub fn forward_combat_bark_events(
        &mut self,
        barks: &[crate::ai::EnemyCombatBarkEvent],
    ) -> usize {
        if barks.is_empty() {
            return 0;
        }
        let mut ordered: Vec<&crate::ai::EnemyCombatBarkEvent> = barks.iter().collect();
        ordered.sort_by(|a, b| b.priority.cmp(&a.priority));
        let mut emitted = 0usize;
        for bark in ordered {
            if emitted >= MAX_COMBAT_BARKS_PER_TICK {
                break;
            }
            let Some(sfx) = Self::combat_bark_to_world_sfx(bark) else {
                continue;
            };
            let duplicate = self.pending_world_sfx_events.iter().any(|existing| {
                if !existing.event_name.eq_ignore_ascii_case(sfx.event_name) {
                    return false;
                }
                let dx = existing.position_uu[0] - sfx.position_uu[0];
                let dy = existing.position_uu[1] - sfx.position_uu[1];
                let dz = existing.position_uu[2] - sfx.position_uu[2];
                let d2 = dx * dx + dy * dy + dz * dz;
                d2.is_finite() && d2 <= 32.0 * 32.0
            });
            if duplicate {
                continue;
            }
            self.pending_world_sfx_events.push(sfx);
            emitted += 1;
        }
        emitted
    }

    /// Drains any queued enemy combat vocal barks from `self.world_encounters` and forwards them
    /// into spatialized vocal SFX triggers on `self.pending_world_sfx_events` (Wave 9C `#1333`;
    /// **UNVERIFIED**).
    pub fn drain_and_forward_director_combat_barks(&mut self) -> usize {
        let Some(barks) = self
            .world_encounters
            .as_mut()
            .map(WorldEncounterDirector::drain_pending_combat_barks)
        else {
            return 0;
        };
        self.forward_combat_bark_events(&barks)
    }

    /// Checks `ReticleFeedbackState::dry_fire_clicked` rising edges on `self.gun` and forwards
    /// each fresh empty-magazine trigger pull once into `PlayAudioCue::WeaponDryFire` without
    /// spamming while the trigger stays held (Wave 9C `#1335`; **UNVERIFIED**).
    pub fn sync_reticle_dry_fire_audio(&mut self) -> bool {
        let reticle = self.gun.reticle_feedback_with_ads(&self.ads_state);
        let click_count = self.gun.dry_fire_click_count();
        let key = Rc::as_ptr(&self.stats) as usize;
        let map = LAST_DRY_FIRE_CLICK_COUNTS.get_or_init(|| Mutex::new(BTreeMap::new()));
        let mut rising_edge = false;
        if let Ok(mut guard) = map.lock() {
            if !guard.contains_key(&key) && guard.len() >= MAX_WAVE9C_WORLD_SIDE_ENTRIES
                && let Some(&oldest) = guard.keys().next()
            {
                guard.remove(&oldest);
            }
            let prev = guard.get(&key).copied().unwrap_or(0);
            if click_count < prev {
                // Weapon swap or fresh gun reset its click counter.
                guard.insert(key, click_count);
                rising_edge = reticle.dry_fire_clicked && click_count > 0;
            } else if click_count > prev {
                guard.insert(key, click_count);
                rising_edge = true;
            }
        } else {
            rising_edge = reticle.dry_fire_clicked;
        }
        if rising_edge {
            if !self
                .pending_extra_audio_cues
                .contains(&PlayAudioCue::WeaponDryFire)
            {
                self.pending_extra_audio_cues
                    .push(PlayAudioCue::WeaponDryFire);
            }
            true
        } else {
            false
        }
    }

    /// Synchronizes Maya's live Phaselock active state into [`HostPlayDownRuntime`] and publishes
    /// the resulting [`crate::down::ElementalScreenFxState`] across [`ActionBridge`] for
    /// [`PlayDrawer`] overlay composition (Wave 9C `#1336`; **UNVERIFIED**).
    pub fn sync_and_publish_elemental_screen_fx(&mut self) -> crate::down::ElementalScreenFxState {
        let (pl_active, pl_rem_frac) = if self.phaselock_play.is_active() {
            let dur = if self.phaselock_play.duration.is_finite()
                && self.phaselock_play.duration > 1e-4
            {
                self.phaselock_play.duration
            } else {
                5.0
            };
            (
                true,
                Some((self.phaselock_play.active_remaining / dur).clamp(0.0, 1.0)),
            )
        } else if self.front_end_menu.selected_class == VaultHunterClass::Siren
            && self.skill_runtime.phase() == crate::skill_effects::ActionSkillPhase::Active
        {
            let rem = self.skill_runtime.active_remaining_sec();
            (true, Some((rem / 5.0).clamp(0.0, 1.0)))
        } else if self
            .last_hud
            .as_ref()
            .and_then(|h| h.phaselock.as_ref())
            .is_some_and(|p| p.active_target.is_some())
        {
            (true, Some(1.0))
        } else {
            (false, None)
        };
        if self.host_down.phase() == DownPhase::Alive {
            self.host_down
                .combat_feedback_mut()
                .set_phaselock_active(pl_active, pl_rem_frac);
        }
        let fx = self
            .host_down
            .elemental_screen_fx_state()
            .with_time_sec(self.sim_time_sec)
            .sanitized();
        if let Some(bridge) = self.action_bridge.as_ref() {
            publish_bridged_elemental_screen_fx(bridge, fx);
        }
        fx
    }

    /// Applies sanitized [`HostUserOptions`] live onto horizontal FOV, respawn speed mode,
    /// `ActionBridge::set_user_options` (mouse sensitivity, Invert Y, Toggle Crouch, Toggle ADS),
    /// and the Wave 5 `PlayDrawer` audio/FOV side-channel (Wave 5 P5-04 / P5-19; **UNVERIFIED**).
    pub fn apply_user_options(&mut self, options: HostUserOptions) {
        let sanitized = options.sanitized();
        self.user_options = sanitized;
        self.fov_deg = f64::from(sanitized.fov_deg).clamp(MIN_FOV_DEG, MAX_FOV_DEG);
        self.user_options_fov_override = true;
        let speed_mode = if sanitized.fast_warp_respawn {
            RespawnSpeedMode::FastWarp
        } else {
            RespawnSpeedMode::ClassicBl2
        };
        self.host_down.set_speed_mode(speed_mode);
        self.pause_menu.fast_warp_respawn = sanitized.fast_warp_respawn;
        self.pause_options_menu.set_options(sanitized);
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_user_options(&sanitized);
            let _ = publish_wave5_user_options(bridge, sanitized);
        }
    }

    /// Applies sanitized [`HostUserOptions`] live onto both [`PlayWorld`] (FOV + `ActionBridge`
    /// input settings) and an optional [`PlayAudioBridge`] (4-bus Master/SFX/Music/Dialogue
    /// volumes; Wave 5 P5-04 / P5-13 / P5-19).
    pub fn apply_user_options_with_audio(
        &mut self,
        options: HostUserOptions,
        audio: Option<&mut PlayAudioBridge>,
    ) {
        self.apply_user_options(options);
        if let Some(audio_bridge) = audio {
            audio_bridge.apply_user_options(&self.user_options);
        }
    }

    /// Builder attaching initial [`HostUserOptions`] live onto [`PlayWorld`] (Wave 5 P5-04 / P5-19).
    pub fn with_user_options(mut self, options: HostUserOptions) -> Self {
        self.apply_user_options(options);
        self
    }

    /// Loads [`HostUserOptions`] from `path` (binding `path` for persistence on edits) and applies
    /// them live onto FOV, input settings, and the Wave 5 audio/FOV bridge.
    pub fn load_user_options_from_path(&mut self, path: &Path) -> HostUserOptions {
        let loaded = HostUserOptions::load_from_path(path);
        self.pause_options_menu.config_path = Some(path.to_path_buf());
        self.apply_user_options(loaded);
        self.user_options
    }

    /// Loads [`HostUserOptions`] from [`HostUserOptions::default_config_path`] and applies them live.
    pub fn load_user_options_from_default_config(&mut self) -> HostUserOptions {
        let path = HostUserOptions::default_config_path();
        self.load_user_options_from_path(&path)
    }

    /// Active sanitized [`HostUserOptions`].
    pub fn user_options(&self) -> &HostUserOptions {
        &self.user_options
    }

    /// Read-only view of the interactive Pause -> Options submenu state.
    pub fn pause_options_menu(&self) -> &OptionsMenuState {
        &self.pause_options_menu
    }

    /// Mutable access to the interactive Pause -> Options submenu state (changes made here are
    /// drained automatically on the next [`PlayWorld::step`] via `take_options_changed`).
    pub fn pause_options_menu_mut(&mut self) -> &mut OptionsMenuState {
        &mut self.pause_options_menu
    }

    /// True while the Pause -> Options submenu is currently active inside the Pause Menu.
    pub const fn is_pause_options_open(&self) -> bool {
        self.pause_menu.open && self.pause_options_open
    }

    /// Opens the Pause -> Options submenu (opening the Pause Menu if closed).
    pub fn open_pause_options(&mut self) {
        self.pause_menu.open = true;
        self.pause_options_open = true;
        self.pause_options_menu.set_options(self.user_options);
        self.refresh_pause_options_status_note();
    }

    /// Closes the Pause -> Options submenu back to the root Pause Menu.
    pub fn close_pause_options(&mut self) {
        self.pause_options_open = false;
        self.pause_menu.status_note = None;
    }

    pub(super) fn refresh_pause_options_status_note(&mut self) {
        let cat = self.pause_options_menu.category.header_title();
        let row = self.pause_options_menu.selected_row();
        let row_caption = self.pause_options_menu.format_row_label(row);
        self.pause_menu.status_note = Some(format!(
            "{cat}  |  {row_caption}  |  [A/D] Adjust  [Tab] Category  [Esc] Back"
        ));
    }

    /// Read-only view of the live `Menumap` camera rig constructed via
    /// [`rerez_maya::MenumapCameraRig::from_stage`], if a `MenuStageLayout` is attached.
    pub fn menumap_camera_pose(&self) -> Option<([f32; 3], Rotator, f32)> {
        self.menumap_camera_rig.as_ref().map(|rig| {
            let p = rig.pose();
            (p.eye, p.rotation, p.fov_deg)
        })
    }

    /// Applies manual orbital camera yaw/pitch deltas (degrees) onto `Menumap`'s orbital rig.
    pub fn apply_menumap_orbit(&mut self, delta_yaw_deg: f32, delta_pitch_deg: f32) {
        if let Some(rig) = self.menumap_camera_rig.as_mut() {
            rig.apply_manual_orbit(delta_yaw_deg, delta_pitch_deg);
        }
    }

    /// Advances `Menumap`'s orbital camera rig by `dt_secs` (useful for tests & vista captures).
    pub fn advance_menumap_camera(&mut self, dt_secs: f32) -> Option<([f32; 3], Rotator, f32)> {
        self.menumap_camera_rig.as_mut().map(|rig| {
            let p = rig.advance(dt_secs);
            (p.eye, p.rotation, p.fov_deg)
        })
    }

    /// Installs a pre-hydrated [`CampaignMissionRunner`] built off the main thread during map
    /// preparation and records arrival on the current map.
    pub fn with_prehydrated_campaign_missions(mut self, mut runner: CampaignMissionRunner) -> Self {
        let _ = runner.record_map_arrival(&self.map_label);
        self.campaign_missions = runner;
        self
    }

    /// Read-only access to the data-driven [`CampaignMissionRunner`].
    pub fn campaign_missions(&self) -> &CampaignMissionRunner {
        &self.campaign_missions
    }

    /// Mutable access to the data-driven [`CampaignMissionRunner`].
    pub fn campaign_missions_mut(&mut self) -> &mut CampaignMissionRunner {
        &mut self.campaign_missions
    }

    /// Read-only access to the 6-Vault-Hunter [`crate::skill_effects::ActionSkillRuntime`].
    pub fn skill_runtime(&self) -> &SkillEffectsActionSkillRuntime {
        &self.skill_runtime
    }

    /// Mutable access to the 6-Vault-Hunter [`crate::skill_effects::ActionSkillRuntime`].
    pub fn skill_runtime_mut(&mut self) -> &mut SkillEffectsActionSkillRuntime {
        &mut self.skill_runtime
    }

    /// Replaces the map's [`VehicleWorldManager`] (lane PHASE-BC-LIVE-WIRE; **UNVERIFIED**).
    pub fn with_vehicles(mut self, manager: VehicleWorldManager) -> Self {
        self.vehicles = manager;
        self
    }

    /// Read-only access to the map's [`VehicleWorldManager`].
    pub fn vehicles(&self) -> &VehicleWorldManager {
        &self.vehicles
    }

    /// Mutable access to the map's [`VehicleWorldManager`].
    pub fn vehicles_mut(&mut self) -> &mut VehicleWorldManager {
        &mut self.vehicles
    }

    /// Locks all Catch-A-Ride stations on the current map (`Ice_P`) until the Power Core is socketed
    /// (`UNVERIFIED` live).
    pub fn lock_catch_a_ride_for_power_core(&mut self, reason: impl Into<String>) {
        self.vehicles.lock_stations_for_power_core(reason);
    }

    /// Sockets the Reiss Power Core, unlocking all locked Catch-A-Ride stations on `Ice_P` and
    /// returning how many stations transitioned to unlocked (`UNVERIFIED` live).
    pub fn socket_catch_a_ride_power_core(&mut self) -> usize {
        let unlocked = self.vehicles.socket_power_core();
        if unlocked > 0 {
            self.set_status_toast("Catch-A-Ride Online — Power Core Installed!");
        }
        unlocked
    }

    /// Exits the actively driven vehicle via `#1494`'s collision-validated
    /// [`crate::vehicles::VehicleInstance::exit_driver_with_collision`] (avoiding walls/cliffs
    /// with roof-top fallback), updates the player [`Mover`], and returns the resolved exit
    /// telemetry (`None` when not driving; `UNVERIFIED` live).
    pub fn exit_active_vehicle_with_collision(
        &mut self,
    ) -> Option<crate::vehicles::VehicleSafeExitResult> {
        let idx = self.vehicles.active_vehicle_idx?;
        let res = self
            .vehicles
            .vehicles
            .get_mut(idx)?
            .exit_driver_with_collision(Some(&self.world));
        self.vehicles.active_vehicle_idx = None;
        if res.position.iter().all(|c| c.is_finite()) {
            self.mover.location = res.position;
        }
        self.mover.velocity = ZERO;
        let _ = self.mover.lift_out_of_solid(&self.world);
        self.prev_location = self.mover.location;
        self.prev_eye = self.mover.eye();
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.clear_crouch_toggle();
        }
        self.set_status_toast("Exited Vehicle");
        Some(res)
    }

    /// Applies damage to the actively driven vehicle via `#1494`'s
    /// [`VehicleWorldManager::damage_active_vehicle_with_collision`]. When the hit destroys the
    /// vehicle, performs collision-validated safe emergency eject, drains & applies explosion
    /// VFX/audio/radial blast once, strips occupant shield + applies the cooked `40%` max-HP
    /// eject penalty, and triggers the FFYL transition hook when lethal (`UNVERIFIED` live).
    pub fn damage_active_vehicle_with_collision(
        &mut self,
        amount: f32,
    ) -> Option<crate::vehicles::VehicleEmergencyEjectOutcome> {
        if !amount.is_finite() || amount <= 0.0 {
            return None;
        }
        let active_idx = self.vehicles.active_vehicle_idx?;
        let mut outcome = self.vehicles.damage_active_vehicle_with_collision(
            amount,
            self.host_health,
            self.host_shield,
            Some(&self.world),
        )?;

        // Drain detonation events now so the next `PlayWorld::step` will not double-apply
        // occupant blast penalties or explosion VFX.
        let detonations = self.vehicles.drain_detonation_events();
        let mut explosion_pos = outcome.safe_exit.position;
        for (veh_idx, det) in detonations {
            let pos = if det.position.iter().all(|c| c.is_finite()) {
                det.position
            } else {
                self.mover.location
            };
            if veh_idx == active_idx {
                explosion_pos = pos;
            }
            let radius_uu = if det.explosion_radius_uu.is_finite() && det.explosion_radius_uu > 0.0
            {
                det.explosion_radius_uu.clamp(0.0, 1_024.0)
            } else {
                crate::vehicles::COOKED_VEHICLE_EXPLOSION_RADIUS_UU
            };
            let exp_dmg = if det.explosion_damage.is_finite() && det.explosion_damage > 0.0 {
                det.explosion_damage.clamp(0.0, 100_000.0)
            } else {
                0.0
            };
            let pos_f32 = [pos[0] as f32, pos[1] as f32, pos[2] as f32];
            if self.pending_elemental_bursts.len() < combat::MAX_PENDING_ELEMENTAL_BURSTS {
                self.pending_elemental_bursts
                    .push((pos_f32, VfxElement::Explosive, radius_uu));
            }
            let _ = self.trigger_explosion_camera_shake(pos, (radius_uu * 3.0).max(1_500.0), 0.85);
            self.push_audio_cue(PlayAudioCue::GrenadeExplosion);
            if radius_uu > 0.0 && exp_dmg > 0.0 {
                self.damage_enemies_in_radius(pos, f64::from(radius_uu), exp_dmg, None);
            }
        }

        if outcome.occupant_ejected {
            if outcome.safe_exit.position.iter().all(|c| c.is_finite()) {
                self.mover.location = outcome.safe_exit.position;
            }
            self.mover.velocity = [0.0, 0.0, 140.0];
            let _ = self.mover.lift_out_of_solid(&self.world);
            self.prev_location = self.mover.location;
            self.prev_eye = self.mover.eye();
            if let Some(bridge) = self.action_bridge.as_ref() {
                bridge.clear_crouch_toggle();
                bridge.clear_ads_toggle();
            }

            let prev_shield = self.host_shield;
            let remaining_shield = outcome
                .occupant_penalty
                .map_or(0.0, |p| p.remaining_shield)
                .clamp(0.0, self.host_max_shield.max(0.0));
            self.host_shield = remaining_shield;
            self.host_shield_delay_timer = self.host_shield_recharge_delay;
            self.on_player_shield_damaged(prev_shield);

            if self.host_down.phase() == DownPhase::Alive
                && !self.is_player_downed_by_vm()
                && !self.is_in_respawn_cinematic()
            {
                let max_hp = if self.host_max_health.is_finite() && self.host_max_health > 0.0 {
                    self.host_max_health
                } else {
                    100.0
                };
                let cur_hp = if self.host_health.is_finite() && self.host_health > 0.0 {
                    self.host_health
                } else {
                    0.0
                };
                let max_hp_penalty = (max_hp
                    * crate::vehicles::COOKED_PLAYER_HEALTH_DAMAGE_PCT_ON_VEHICLE_DEATH)
                    .clamp(0.0, max_hp);
                let penalty_dmg = outcome
                    .occupant_penalty
                    .map_or(max_hp_penalty, |p| p.health_damage_taken.max(max_hp_penalty))
                    .clamp(0.0, max_hp);
                let lethal_eject = outcome.triggers_ffyl || cur_hp <= penalty_dmg;
                if lethal_eject {
                    let lethal_amt = cur_hp.max(penalty_dmg).max(1.0);
                    let ev = self.host_down.apply_incoming_damage(
                        lethal_amt,
                        &mut self.host_shield,
                        &mut self.host_health,
                        max_hp,
                    );
                    self.host_down_health_override = true;
                    let _ = self.action_skill.on_player_damaged(lethal_amt);
                    self.push_directional_damage_arc(explosion_pos, false);
                    outcome.triggers_ffyl = outcome.triggers_ffyl || ev.entered_ffyl;
                    if ev.entered_ffyl {
                        if let Some(hud) = self.last_hud.as_mut() {
                            hud.down_phase = DownPhase::Downed;
                        }
                        self.set_status_toast("FIGHT FOR YOUR LIFE!");
                    } else {
                        self.set_status_toast("VEHICLE DESTROYED!");
                    }
                } else if penalty_dmg > 0.0 {
                    self.host_health = (cur_hp - penalty_dmg).clamp(1.0, max_hp);
                    self.host_down_health_override = true;
                    let _ = self.action_skill.on_player_damaged(penalty_dmg);
                    self.push_directional_damage_arc(explosion_pos, false);
                    self.set_status_toast("VEHICLE DESTROYED!");
                } else {
                    self.set_status_toast("VEHICLE DESTROYED!");
                }
                if let Some(hud) = self.last_hud.as_mut() {
                    hud.health = Some(self.host_health);
                    hud.max_health = Some(max_hp);
                    hud.shield = Some(self.host_shield);
                    hud.max_shield = Some(self.host_max_shield);
                }
            }
        }
        Some(outcome)
    }

    /// Safely teleports the player into deployed vehicle `vehicle_idx` via `#1494`'s
    /// [`VehicleWorldManager::teleport_to_vehicle_checked`], rejecting out-of-bounds, destroyed,
    /// or non-finite-position vehicles (`UNVERIFIED` live).
    pub fn teleport_to_vehicle_checked(
        &mut self,
        vehicle_idx: usize,
    ) -> Option<VehicleSeatTransition> {
        let transition = self.vehicles.teleport_to_vehicle_checked(vehicle_idx)?;
        if let VehicleSeatTransition::Entered(v_idx) = transition
            && let Some(v) = self.vehicles.vehicles.get(v_idx)
        {
            if v.position.iter().all(|c| c.is_finite()) {
                self.mover.location = v.position;
            }
            if v.velocity.iter().all(|c| c.is_finite()) {
                self.mover.velocity = v.velocity;
            }
            self.prev_location = self.mover.location;
            self.prev_eye = self.mover.eye();
            if let Some(ec) = self.early_campaign.as_mut() {
                ec.notify_vehicle_entered();
            }
            if let Some(bridge) = self.action_bridge.as_ref() {
                bridge.clear_crouch_toggle();
                bridge.clear_ads_toggle();
            }
            let label = v.chassis.label();
            self.set_status_toast(format!("Teleported to {label}"));
        }
        Some(transition)
    }

    /// Reclaims destroyed vehicle wrecks whose linger/respawn timer has expired via `#1494`'s
    /// [`VehicleWorldManager::reclaim_expired_wrecks`] (`UNVERIFIED` live).
    pub fn reclaim_expired_vehicle_wrecks(&mut self) -> usize {
        self.vehicles.reclaim_expired_wrecks()
    }

    /// Smoothly slews the actively driven vehicle's turret toward `(desired_yaw_rad,
    /// desired_pitch_rad)` via `#1494`'s
    /// [`crate::vehicles::VehicleInstance::slew_turret_aim_toward`] (`UNVERIFIED` live).
    pub fn slew_active_vehicle_turret_toward(
        &mut self,
        desired_yaw_rad: f64,
        desired_pitch_rad: f64,
        dt_sec: f32,
    ) -> Option<(f64, f64)> {
        let veh = self.vehicles.active_vehicle_mut()?;
        let seat = veh.active_seat().unwrap_or(VehicleSeatRole::Driver);
        Some(veh.slew_turret_aim_toward(seat, desired_yaw_rad, desired_pitch_rad, dt_sec))
    }

    /// Executes **Refill All Ammo** on the currently open vending machine via
    /// [`VendorsState::confirm_refill_all_ammo`], syncing reserves onto equipped slots (`UNVERIFIED`).
    pub fn trigger_vendor_refill_all_ammo(
        &mut self,
    ) -> Option<crate::vendors::VendorConfirmOutcome> {
        let mut audio_cues = Vec::new();
        self.refill_all_open_vendor_ammo(&mut audio_cues)
    }

    pub(super) fn refill_all_open_vendor_ammo(
        &mut self,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
    ) -> Option<crate::vendors::VendorConfirmOutcome> {
        if !self.vendors.is_open() || self.is_open_vendor_black_market() {
            return None;
        }
        let mut ctx = VendorTransactionContext {
            player_money: &mut self.player_money,
            player_eridium: &mut self.player_eridium,
            ammo_reserves: &mut self.ammo_reserves,
            ammo_caps: &self.ammo_caps,
            player_health: &mut self.host_health,
            player_max_health: self.host_max_health,
            loadout: self.loadout.as_mut(),
            inventory: Some(&mut self.inventory),
        };
        let outcome = self.vendors.confirm_refill_all_ammo(&mut ctx)?;
        frame_world_audio_cues.push(outcome.audio_cue);
        if outcome.succeeded {
            for fam in [
                WeaponFamily::Pistol,
                WeaponFamily::AssaultRifle,
                WeaponFamily::Smg,
                WeaponFamily::Shotgun,
                WeaponFamily::SniperRifle,
                WeaponFamily::Launcher,
            ] {
                self.apply_ammo_reserve_to_loadout(fam);
            }
        }
        self.set_status_toast(outcome.toast.clone());
        Some(outcome)
    }

    /// Builds the rich [`crate::hud_movie::VehicleHudState`] for the actively driven vehicle
    /// (Outrunner health, boost bar, turret heat, seat role, and exit/switch-seat prompts; `UNVERIFIED`).
    pub fn active_vehicle_hud_state(&self) -> Option<crate::hud_movie::VehicleHudState> {
        let veh = self.vehicles.active_vehicle()?;
        let seat = match veh.active_seat().unwrap_or(VehicleSeatRole::Driver) {
            VehicleSeatRole::Driver => crate::hud_movie::VehicleSeatKind::Driver,
            VehicleSeatRole::Gunner => crate::hud_movie::VehicleSeatKind::Gunner,
            VehicleSeatRole::RearPassengerLeft | VehicleSeatRole::RearPassengerRight => {
                crate::hud_movie::VehicleSeatKind::Passenger
            }
        };
        let mut hud = crate::hud_movie::VehicleHudState::new_outrunner(
            veh.health,
            veh.max_health,
            veh.boost_fraction(),
            veh.boost_active,
            seat,
        );
        hud.vehicle_name = veh.chassis.label().to_ascii_uppercase();
        let active_wpn = veh.active_weapon_state();
        hud.turret_heat_frac = active_wpn.heat.clamp(0.0, 1.0);
        hud.turret_overheated = active_wpn.overheated;
        Some(hud)
    }

    /// Computes the live [`crate::hud_movie::ActionSkillHudCue`] (`[F] Phaselock`, active bar,
    /// cooldown percentage, or `LOCKED (LV 5)` below Level 5; `UNVERIFIED`).
    pub fn active_action_skill_hud_cue(&self) -> crate::hud_movie::ActionSkillHudCue {
        let class = self.front_end_menu.selected_class;
        let class_icon = vault_hunter_to_hud_icon(class);
        let (cd_rem, active_rem) = if class == VaultHunterClass::Siren {
            if self.phaselock_play.is_active() && self.phaselock_play.duration > 0.0 {
                let frac = (self.phaselock_play.active_remaining / self.phaselock_play.duration)
                    .clamp(0.0, 1.0);
                (1.0_f32, Some(frac))
            } else if self.phaselock_play.is_on_cooldown() && self.phaselock_play.cooldown > 0.0 {
                (
                    (self.phaselock_play.cooldown_remaining / self.phaselock_play.cooldown)
                        .clamp(0.0, 1.0),
                    None,
                )
            } else if self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Active {
                (1.0, Some(self.skill_runtime.active_fraction()))
            } else if self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Cooldown {
                (self.skill_runtime.cooldown_fraction(), None)
            } else {
                (0.0, None)
            }
        } else if self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Active {
            (1.0, Some(self.skill_runtime.active_fraction()))
        } else if self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Cooldown {
            (self.skill_runtime.cooldown_fraction(), None)
        } else {
            (0.0, self.action_skill.active_fraction())
        };
        crate::hud_movie::action_skill_hud_cue(class_icon, self.player_level, cd_rem, active_rem)
    }

    /// Computes the active [`crate::missions_movie::MissionTurnInBanner`] when a tracked mission
    /// is in `TurnIn` or `Complete` status (`UNVERIFIED`).
    pub fn active_mission_turn_in_banner(&self) -> Option<crate::missions_movie::MissionTurnInBanner> {
        let log = self
            .sanctuary_mission
            .as_ref()
            .map(SanctuaryFireMissionState::to_mission_log_view)
            .or_else(|| self.build_generic_mission_log_view(None))?;
        let mut records = crate::missions_movie::mission_records_from_tab_view(&log);
        let sanctuary_ready = self
            .sanctuary_mission
            .as_ref()
            .is_some_and(|m| m.stage() == SanctuaryFireMissionStage::ReadyToTurnIn);
        for rec in &mut records {
            if rec.status == crate::missions_movie::MissionStatus::Active {
                let has_turn_in_obj = rec.objectives.iter().any(|o| {
                    !o.done && o.text.to_ascii_lowercase().starts_with("turn in")
                });
                if (sanctuary_ready && rec.tracked) || has_turn_in_obj {
                    rec.status = crate::missions_movie::MissionStatus::TurnIn;
                    if rec.turn_in.is_empty()
                        && let Some(obj) = rec.objectives.iter().find(|o| {
                            !o.done && o.text.to_ascii_lowercase().starts_with("turn in")
                        })
                    {
                        rec.turn_in = obj.text.clone();
                    }
                }
            }
        }
        let m = records.iter().find(|m| {
            matches!(
                m.status,
                crate::missions_movie::MissionStatus::TurnIn
                    | crate::missions_movie::MissionStatus::Complete
            )
        })?;
        let reward = crate::missions_movie::MissionRewardPreview::from_mission(m);
        crate::missions_movie::build_mission_turn_in_banner(m, &reward)
    }

    /// Computes the live [`crate::vendor_movie::VendorAmmoRefillCue`] for the currently open ammo
    /// vending machine, deriving exact pool count, cost, and affordability directly from
    /// [`crate::vendors::VendorsState::refill_all_ammo_quote`] so the HUD cue always matches
    /// [`crate::vendors::VendorsState::confirm_refill_all_ammo`] (`UNVERIFIED`).
    pub fn open_vendor_ammo_refill_cue(&self) -> Option<crate::vendor_movie::VendorAmmoRefillCue> {
        if !self.vendors.is_open() || self.is_open_vendor_black_market() {
            return None;
        }
        let quote = self.vendors.refill_all_ammo_quote(
            self.player_money,
            &self.ammo_reserves,
            &self.ammo_caps,
        )?;
        // Populate only stocked non-grenade ammo families into the panel snapshot so unstocked
        // pools and grenades never inflate `total_missing_rounds` or skew cue pricing.
        let mut stocked = [false; 6];
        if let Some(machine) = self
            .vendors
            .open_machine_index()
            .and_then(|idx| self.vendors.machines().get(idx))
        {
            for item in &machine.stock {
                if item.sold_out || item.title.to_ascii_lowercase().contains("grenade") {
                    continue;
                }
                if let crate::vendors::VendorItemKind::Ammo { family, .. } = item.kind {
                    stocked[family_index(family)] = true;
                }
            }
        }
        let pool_entry = |family: WeaponFamily| -> VendorAmmoPoolEntry {
            let fi = family_index(family);
            let max = self.ammo_caps[fi];
            let current = if stocked[fi] { self.ammo_reserves[fi] } else { max };
            VendorAmmoPoolEntry { current, max }
        };
        let grenade_cap = i32::try_from(self.grenade_max).unwrap_or(3);
        let panel = VendorAmmoPanelSnapshot {
            pistol: pool_entry(WeaponFamily::Pistol),
            ar: pool_entry(WeaponFamily::AssaultRifle),
            shotgun: pool_entry(WeaponFamily::Shotgun),
            smg: pool_entry(WeaponFamily::Smg),
            sniper: pool_entry(WeaponFamily::SniperRifle),
            launcher: pool_entry(WeaponFamily::Launcher),
            grenade: VendorAmmoPoolEntry { current: grenade_cap, max: grenade_cap },
            highlighted: None,
        };
        let zero_unit = i32::default();
        let base_cue = crate::vendor_movie::compute_ammo_refill_cue(&panel, self.player_money, zero_unit);
        let estimated_cost = i32::try_from(quote.total_cost).unwrap_or(i32::MAX);
        let affordable = quote.all_full || quote.can_afford_all;
        let label = if quote.all_full || quote.pools_missing == 0 {
            "ALL AMMO FULL".to_string()
        } else if quote.can_afford_all {
            format!("[R] Refill All Ammo (${estimated_cost})")
        } else {
            format!("[R] Refill All Ammo (${estimated_cost}) - Insufficient Funds")
        };
        Some(crate::vendor_movie::VendorAmmoRefillCue {
            pools_needing_refill: quote.pools_missing,
            total_missing_rounds: if quote.all_full { 0 } else { base_cue.total_missing_rounds },
            estimated_cost,
            affordable,
            label,
        })
    }

    /// Formats the unspent skill points badge (`"1 UNSPENT POINT"` / `"N UNSPENT POINTS"`) from
    /// live unspent points (`UNVERIFIED`).
    pub fn unspent_skill_points_badge(&self) -> Option<String> {
        crate::skills_movie::format_unspent_points_badge(self.saved_skill_points_unspent)
    }

    /// Resolves the canonical equipped gear cell index (`4..=7`: Shield->4, GrenadeMod->5,
    /// ClassMod->6, Relic->7) for the currently selected Inventory item via
    /// [`crate::inventory_movie::resolve_compare_equipped_cell_index`] (`UNVERIFIED`).
    pub fn resolve_inventory_compare_equipped_cell(&self) -> Option<usize> {
        let view = self.inventory.build_overlay_view(
            self.loadout.as_ref(),
            self.player_money,
            self.player_eridium,
            self.player_level,
            &self.ammo_reserves,
            &self.ammo_caps,
        )?;
        let card = view.selected_card.as_ref()?;
        crate::inventory_movie::resolve_compare_equipped_cell_index(card)
    }

    /// Validates and attempts to drop the currently selected Inventory item, enforcing Favorite-star
    /// drop protection via [`crate::inventory_movie::format_drop_feedback`] (`UNVERIFIED`).
    pub fn try_drop_selected_inventory_item(
        &mut self,
    ) -> Option<crate::inventory_movie::InventoryDropFeedback> {
        let mut audio_cues = Vec::new();
        let mut arms_action = None;
        self.drop_selected_inventory_item_guarded(&mut audio_cues, &mut arms_action)
    }

    pub(super) fn drop_selected_inventory_item_guarded(
        &mut self,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
        frame_arms_action: &mut Option<ArmsAction>,
    ) -> Option<crate::inventory_movie::InventoryDropFeedback> {
        if !self.inventory.is_open() {
            return None;
        }
        let view = self.inventory.build_overlay_view(
            self.loadout.as_ref(),
            self.player_money,
            self.player_eridium,
            self.player_level,
            &self.ammo_reserves,
            &self.ammo_caps,
        )?;
        let card = view.selected_card.as_ref()?;
        let feedback = crate::inventory_movie::format_drop_feedback(
            card.id,
            &card.title,
            card.mark,
            card.equipped,
        );
        if !feedback.allowed {
            self.inventory.set_toast(feedback.toast_text.clone(), true);
            self.set_status_toast(feedback.toast_text.clone());
            frame_world_audio_cues.push(WorldAudioCue::VendorDenied);
            return Some(feedback);
        }
        if let Some((dropped, loadout_changed)) = self.inventory.drop_selected(&mut self.loadout) {
            let title = dropped.title();
            let [fwd, _, _] = rotator_axes(self.mover.view);
            let eye = self.mover.eye();
            match dropped {
                DroppedInventoryItem::Weapon(slot) => {
                    self.loot.spawn_dropped_weapon(*slot, eye, fwd, &self.world);
                }
                DroppedInventoryItem::Gear(gear) => {
                    self.loot.spawn_dropped_gear(gear, eye, fwd, &self.world);
                }
            }
            self.inventory.set_toast(feedback.toast_text.clone(), false);
            self.set_status_toast(feedback.toast_text.clone());
            frame_world_audio_cues.push(WorldAudioCue::InventoryDrop);
            if loadout_changed {
                self.sync_loadout_mutation(frame_arms_action);
            }
            if self.echo {
                println!("inventory: dropped {title} to ground");
            }
            Some(feedback)
        } else {
            None
        }
    }

    /// Synchronizes `skill_runtime` with the selected [`VaultHunterClass`], level, max health,
    /// shield amount, and [`LiveMayaSkillModifiers`] (lane PHASE-BC-LIVE-WIRE; **UNVERIFIED**).
    pub(super) fn sync_skill_runtime_profile(&mut self) {
        let class = self.front_end_menu.selected_class;
        let base_profile = VaultHunterCombatProfile::for_class(class);
        let mut profile = if class == VaultHunterClass::Siren {
            let mut p = base_profile.with_maya_skill_modifiers(&self.live_skill_mods);
            // Fleet's shield-depleted move bonus is applied dynamically inside
            // `skill_runtime.live_move_speed_multiplier()` from `cached_maya_mods.active_fleet_move_bonus`,
            // so keep `profile.move_speed_scale` at the Siren baseline to avoid double-applying Fleet.
            p.move_speed_scale = base_profile.move_speed_scale;
            p
        } else {
            base_profile
        };
        if self.equipped_gear_stats.cooldown_rate_bonus.is_finite()
            && self.equipped_gear_stats.cooldown_rate_bonus != 0.0
        {
            let cd_mult = (1.0 / (1.0 + self.equipped_gear_stats.cooldown_rate_bonus).max(0.25))
                .clamp(0.25, 2.0);
            profile.base_action_cooldown_sec =
                (profile.base_action_cooldown_sec * cd_mult).clamp(0.5, 300.0);
        }
        let class_changed = self.skill_runtime.class() != class;
        self.skill_runtime.set_profile(profile);
        if class_changed {
            self.skill_damage_taken_mult = 1.0;
        }
        self.skill_runtime
            .set_player_level(self.player_level.clamp(1, 80) as u8);
        self.skill_runtime
            .set_player_max_health(self.host_max_health.max(1.0));
        self.skill_runtime.set_shield_current(self.host_shield);
        self.skill_runtime.set_maya_modifiers(self.live_skill_mods);
    }

    /// Configures the optional OWSV v1 save slot index for session persistence (lane WAB-INT; **UNVERIFIED**).
    pub fn with_save_slot(mut self, slot_id: Option<u32>) -> Self {
        self.save_slot_id = slot_id;
        self
    }

    /// Attaches a package-extracted `Menumap.upk` Front-End stage layout (camera rig & `PlayerStandIn`
    /// podium; lane WE-INT / WE3 / P5-02B / P5-19; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn with_menu_stage(mut self, stage: Option<MenuStageLayout>) -> Self {
        self.menumap_camera_rig = stage
            .as_ref()
            .map(rerez_maya::MenumapCameraRig::from_stage);
        self.menu_stage = stage;
        self
    }

    /// Read-only view of the attached `Menumap` Front-End stage layout, if any (lane WE-INT).
    pub fn menu_stage(&self) -> Option<&MenuStageLayout> {
        self.menu_stage.as_ref()
    }

    /// Configures initial Front-End Main Menu state (`--front-end`; lane WAB-INT; **UNVERIFIED**).
    pub fn with_front_end_open(
        mut self,
        open: bool,
        has_saved_session: bool,
        saved_slot_id: u32,
        saved_summary: Option<String>,
    ) -> Self {
        let prev_mods = self.front_end_menu.loaded_mods_count;
        let prev_labels = std::mem::take(&mut self.front_end_menu.localized_labels);
        let mut fe = FrontEndMenuState::new(has_saved_session);
        fe.open = open;
        fe.loaded_mods_count = prev_mods;
        fe.localized_labels = prev_labels;
        if has_saved_session {
            fe.saved_slot_id = saved_slot_id;
            if let Some(summary) = saved_summary.filter(|s| !s.trim().is_empty()) {
                fe.saved_character_summary = summary;
            }
        }
        fe.fast_warp_respawn = self.host_down.speed_mode() == RespawnSpeedMode::FastWarp;
        self.front_end_menu = fe;
        if open {
            self.entered_live_play = false;
            if let Some(bridge) = self.action_bridge.as_ref() {
                bridge.set_modal_open(true);
            }
        }
        self
    }

    /// Stashes a loaded `OWSV` v1 save to apply only if the player selects `Continue` in the Front-End
    /// menu (lane WAB-INT; **UNVERIFIED**).
    pub fn with_pending_continue_save(mut self, save: Option<PlayerSaveGame>) -> Self {
        if let Some(ref s) = save {
            let mission = s
                .missions
                .iter()
                .find(|m| m.active_tracked)
                .or_else(|| s.missions.first())
                .map(|m| m.mission_path.trim())
                .filter(|m| !m.is_empty())
                .map(|m| m.rsplit('.').next().unwrap_or(m).replace('_', " "))
                .or_else(|| {
                    let map_m = s.world.last_map_name.trim();
                    (!map_m.is_empty() && !is_front_end_menu_map(map_m)).then(|| {
                        if map_m.eq_ignore_ascii_case("Glacial_P") {
                            "Windshear Waste".to_string()
                        } else if map_m.eq_ignore_ascii_case("Sanctuary_P") {
                            "Sanctuary".to_string()
                        } else {
                            map_m.to_string()
                        }
                    })
                });
            if let Some(m) = mission {
                self.front_end_menu.active_mission_name = m;
            }
        }
        self.pending_continue_save = save;
        self
    }

    /// Updates the loaded mod count displayed on the Front-End `MODS` menu entry.
    pub fn with_loaded_mods_count(mut self, count: usize) -> Self {
        self.front_end_menu.loaded_mods_count = count;
        self
    }

    /// Attaches discovered installed Fast Travel destinations and `CookedPCConsole` root for real
    /// multi-map Fast Travel planning (lane WAB-INT, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED**).
    pub fn with_installed_travel_destinations(
        mut self,
        destinations: Vec<InstalledTravelDestination>,
        cooked_dir: Option<PathBuf>,
    ) -> Self {
        self.installed_travel_destinations = destinations;
        if let Some(ref dir) = cooked_dir {
            self.try_init_angel_vog_from_cooked(dir);
            let loc = crate::pause_movie::load_front_end_labels_from_cooked(dir);
            if !loc.is_empty() {
                self.front_end_menu.localized_labels = loc;
            }
        }
        self.cooked_dir = cooked_dir;
        if let Some(dir) = self.cooked_dir.as_deref() {
            let zone_profile = map_zone_profile_for(&self.map_label);
            if zone_profile.supports_vehicles {
                self.vehicles =
                    VehicleWorldManager::for_map_with_cooked_dir(&self.map_label, true, Some(dir));
            }
        }
        self
    }

    /// Read-only view of the interactive Front-End Title Menu state (lane WAB-INT; **UNVERIFIED**).
    pub fn front_end_menu(&self) -> &FrontEndMenuState {
        &self.front_end_menu
    }

    /// Queues a Front-End Title Menu click action directly (for host tests without a window).
    pub fn push_front_end_action(&mut self, action: FrontEndMenuAction) {
        self.pending_front_end_actions.push(action);
    }

    /// Active pending cross-map Fast Travel transition request, if any (lane WAB-INT / WFG-INT; **UNVERIFIED**).
    pub fn pending_map_transition(&self) -> Option<&MapTransitionRequest> {
        self.pending_map_transition
            .as_ref()
            .or_else(|| self.fast_travel_warp.pending_request())
    }

    /// Read-only view of the live [`FastTravelWarpState`] warp-tunnel state machine (lane WFG-INT / WG1;
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn fast_travel_warp(&self) -> &FastTravelWarpState {
        &self.fast_travel_warp
    }

    /// Completed cross-map [`MapTransitionRequest`] emitted ONLY after the Fast Travel warp tunnel
    /// finishes ramping (or directly from Menumap; lane WFG-INT / WG1; **UNVERIFIED**).
    pub fn completed_map_transition(&self) -> Option<&MapTransitionRequest> {
        self.pending_map_transition.as_ref()
    }

    /// Active NPC dialog subtitle banner, if any (lane WAB-INT; **UNVERIFIED** host stand-in).
    pub fn dialog_subtitle(&self) -> Option<&DialogSubtitleView> {
        self.dialog_subtitle.as_ref()
    }

    /// Host-tracked player level persisted in OWSV v1 saves (lane WAB-INT; **UNVERIFIED**).
    pub const fn player_level(&self) -> u32 {
        self.player_level
    }

    /// Configures player level and matching earned unspent skill points for live play & tests
    /// (`UNVERIFIED` host builder).
    pub fn with_player_level(mut self, level: u32) -> Self {
        let clamped = level.clamp(1, 80);
        self.player_level = clamped;
        self.saved_skill_points_unspent = earned_points_for_level(clamped);
        self.sync_skill_runtime_profile();
        self
    }

    /// Host-tracked player experience points persisted in OWSV v1 saves (lane WAB-INT; **UNVERIFIED**).
    pub const fn player_experience(&self) -> i64 {
        self.player_experience
    }

    /// Visited Fast Travel teleporter identifiers persisted in OWSV v1 saves (lane WAB-INT; **UNVERIFIED**).
    pub fn visited_teleporters(&self) -> &[String] {
        &self.visited_teleporters
    }


    /// Attaches the interactive Sanctuary Fire Mission controller (lane SL3; **UNVERIFIED** host stand-in).
    pub fn with_sanctuary_mission(mut self, mission: SanctuaryFireMissionState) -> Self {
        self.sanctuary_mission = Some(mission);
        self.sanctuary_mission_synced_rev = 0;
        self
    }

    /// Attaches the interactive Sanctuary firing-range combatant state (lane SL3; **UNVERIFIED** host stand-in).
    pub fn with_sanctuary_range(mut self, range: SanctuaryRangeCombatState) -> Self {
        self.sanctuary_range = range;
        self
    }

    /// Attaches the standalone interactive FFYL / Second Wind / New-U respawn runtime (lane SL3; **UNVERIFIED**).
    pub fn with_host_down_runtime(mut self, runtime: HostPlayDownRuntime) -> Self {
        self.host_down = runtime;
        self
    }

    /// Configures the live respawn & voluntary Fast Travel timing mode (`ClassicBl2` vs `FastWarp`;
    /// Wave 2 Q4, AI-assisted (Antigravity / Gemini 4 Neon); `FastWarp` timings are **UNVERIFIED**).
    pub fn with_respawn_speed_mode(mut self, mode: RespawnSpeedMode) -> Self {
        self.host_down.set_speed_mode(mode);
        self
    }

    /// Returns the currently active respawn & Fast Travel timing mode (`ClassicBl2` vs `FastWarp`).
    pub fn respawn_speed_mode(&self) -> RespawnSpeedMode {
        self.host_down.speed_mode()
    }

    /// Read-only view of the interactive Sanctuary Fire Mission controller, if attached.
    pub fn sanctuary_mission(&self) -> Option<&SanctuaryFireMissionState> {
        self.sanctuary_mission.as_ref()
    }

    /// Read-only view of the interactive Sanctuary firing-range combat state.
    pub fn sanctuary_range(&self) -> &SanctuaryRangeCombatState {
        &self.sanctuary_range
    }

    /// Read-only view of the standalone interactive FFYL / Second Wind / New-U runtime.
    pub fn host_down(&self) -> &HostPlayDownRuntime {
        &self.host_down
    }

    /// Mutable access to the standalone interactive FFYL / Second Wind / New-U runtime (Wave 9C).
    pub fn host_down_mut(&mut self) -> &mut HostPlayDownRuntime {
        &mut self.host_down
    }

    /// Configures the horizontal world field of view in degrees at 16:9 (`MIN_FOV_DEG..=MAX_FOV_DEG`, default
    /// [`PLAY_DEFAULT_FOV_DEG`]; lane F2).
    pub fn with_fov_deg(mut self, fov_deg: f64) -> PlayWorld {
        if fov_deg.is_finite() {
            let clamped = fov_deg.clamp(MIN_FOV_DEG, MAX_FOV_DEG);
            self.fov_deg = clamped;
            self.user_options.fov_deg = (clamped as f32).clamp(
                crate::pause_movie::HOST_OPTION_FOV_MIN_DEG,
                crate::pause_movie::HOST_OPTION_FOV_MAX_DEG,
            );
            self.pause_options_menu.set_options(self.user_options);
        }
        self
    }

    /// Active horizontal world field of view in degrees at 16:9.
    pub fn fov_deg(&self) -> f64 {
        self.fov_deg
    }

    /// Applies an exact `[x, y, z, pitch_deg, yaw_deg, roll_deg]` camera eye pose to this world
    /// (converting eye Z to pawn cylinder center Z via standing `BaseEyeHeight` and updating the
    /// active fly camera if enabled; Wave 7 W7-6 `--camera` / `--live-tune` teleport;
    /// **UNVERIFIED** host dev tooling).
    ///
    /// Returns `false` and leaves state unchanged if any component is non-finite.
    pub fn apply_camera_pose_deg(&mut self, pose_deg: [f32; 6]) -> bool {
        if !pose_deg.iter().all(|v| v.is_finite()) {
            return false;
        }
        let eye_height = self.standing_params.base_eye_height;
        let raw_rot = rotator_from_deg(pose_deg[3], pose_deg[4], pose_deg[5]);
        let pitch = raw_rot
            .pitch
            .clamp(self.standing_params.view_pitch_min, self.standing_params.view_pitch_max);
        let rot = Rotator::new(
            pitch,
            frame::normalize_axis(raw_rot.yaw),
            frame::normalize_axis(raw_rot.roll),
        );
        let loc = [
            f64::from(pose_deg[0]),
            f64::from(pose_deg[1]),
            f64::from(pose_deg[2]) - eye_height,
        ];
        self.mover = Mover::spawn(self.standing_params, loc, rot);
        self.mover.velocity = ZERO;
        self.mover.physics = Physics::Walking;
        self.prev_location = self.mover.location;
        self.prev_eye = self.mover.eye();
        self.turn = (0, 0);
        self.stats.borrow_mut().end = self.mover.location;
        if self.fly.is_some() {
            self.fly = Some(FlyCamera::at([pose_deg[0], pose_deg[1], pose_deg[2]], rot));
        }
        true
    }

    /// Builder form of [`Self::apply_camera_pose_deg`] for exact `--camera` / `--camera-u16`
    /// launch poses (Wave 7 W7-6; **UNVERIFIED** host dev tooling).
    pub fn with_camera_pose_deg(mut self, pose_deg: [f32; 6]) -> PlayWorld {
        let _ = self.apply_camera_pose_deg(pose_deg);
        self
    }

    /// Seeds initial world pawn snapshots (useful for host-side tests without a live `GameplayWorld`; lane F2).
    pub fn with_pawn_snapshots(mut self, snapshots: Vec<WorldPawnSnapshot>) -> PlayWorld {
        self.last_pawn_snapshots = Some(snapshots);
        self
    }

    /// Attaches interactive doors discovered from the loaded scene (lane I1; UNVERIFIED host stand-in).
    pub fn with_doors(mut self, doors: DoorsState) -> PlayWorld {
        self.doors = doors;
        self
    }

    /// Read-only view of the interactive door controller.
    pub fn doors(&self) -> &DoorsState {
        &self.doors
    }

    /// Mutable access to the interactive door controller.
    pub fn doors_mut(&mut self) -> &mut DoorsState {
        &mut self.doors
    }

    /// Attaches interactive Sanctuary loot containers and 3D ground pickups (lane I2; UNVERIFIED host stand-in).
    pub fn with_loot(mut self, loot: LootWorldState) -> PlayWorld {
        self.loot = loot;
        self
    }

    /// Read-only view of the interactive loot container & pickup controller.
    pub fn loot(&self) -> &LootWorldState {
        &self.loot
    }

    /// Attaches a WD2 [`LootContainerRegistry`] for interactive chests, ammo crates, and lockers
    /// (lane WD-INT / WD2; **UNVERIFIED** host stand-in).
    pub fn with_loot_containers(mut self, containers: LootContainerRegistry) -> PlayWorld {
        self.loot_containers = containers;
        self
    }

    /// Read-only view of the WD2 interactive loot container registry (lane WD-INT / WD2).
    pub fn loot_containers(&self) -> &LootContainerRegistry {
        &self.loot_containers
    }

    /// Attaches a lightweight CPU-only cooked [`crate::loot_meshes::ContainerSocketPoseTable`] for
    /// tracking perched loot pickups across unfolding container trays (lane W6B-INT-WIRE-ALL;
    /// **UNVERIFIED**).
    pub fn with_container_socket_poses(
        mut self,
        poses: crate::loot_meshes::ContainerSocketPoseTable,
    ) -> PlayWorld {
        self.container_socket_poses = poses;
        self
    }

    /// Read-only view of the CPU-only cooked container socket pose table (lane W6B-INT-WIRE-ALL).
    pub fn container_socket_poses(&self) -> &crate::loot_meshes::ContainerSocketPoseTable {
        &self.container_socket_poses
    }

    /// Current player grenade count (lane WD-INT / WD1; **UNVERIFIED**).
    pub const fn grenade_count(&self) -> u32 {
        self.grenade_count
    }

    /// Maximum player grenade capacity (lane WD-INT / WD1; **UNVERIFIED**).
    pub const fn grenade_max(&self) -> u32 {
        self.grenade_max
    }

    /// Read-only view of live thrown grenades (lane WD-INT / WD1).
    pub fn grenade_pool(&self) -> &GrenadePool {
        &self.grenade_pool
    }

    /// Read-only view of the smooth Aim Down Sights controller (lane WD-INT / WD1).
    pub fn ads_state(&self) -> &AdsState {
        &self.ads_state
    }

    /// Marks whether native cooked `.upk` first-person arms clips are active so procedural
    /// `WeaponFeel` reload/equip dip offsets are suppressed and native reload clips stay visible
    /// (lane W5-INT / W5-2; **UNVERIFIED**).
    pub fn set_native_arms_active(&mut self, active: bool) {
        self.weapon_feel.set_native_arms_active(active);
    }

    /// Effective horizontal camera FOV in degrees after Outrunner turbo-boost chase FOV kick,
    /// ADS zoom (`evaluate_ads_viewmodel_lerp`), and sprint FOV interpolation (lane WD-INT / Wave 2;
    /// **UNVERIFIED** live).
    pub fn effective_fov_deg(&self) -> f32 {
        let base_fov = self.fov_deg as f32;
        if let Some(veh_fov) = self.vehicles.active_chase_fov_deg(base_fov) {
            return veh_fov.clamp(MIN_FOV_DEG as f32, MAX_FOV_DEG as f32);
        }
        if self.ads_state.blend > 1e-4 {
            let (w, h) = self.viewport;
            let aspect = if w > 0 && h > 0 {
                w as f32 / h.max(1) as f32
            } else {
                16.0 / 9.0
            };
            let lerp = crate::viewmodel::evaluate_ads_viewmodel_lerp(
                self.active_weapon_family(),
                self.ads_state.blend,
                base_fov,
                self.ads_state.zoom_fov_deg,
                aspect,
            );
            lerp.effective_fov_deg
        } else if self.sprint_blend > 1e-4 {
            (base_fov + self.sprint_blend * SPRINT_FOV_BOOST_DEG).clamp(MIN_FOV_DEG as f32, MAX_FOV_DEG as f32)
        } else {
            base_fov
        }
    }

    /// True while the player pawn is actively sprinting (`Shift` + forward movement; **UNVERIFIED** live).
    pub fn is_sprinting(&self) -> bool {
        self.sprint_active
    }

    /// Read-only view of the first-person melee strike state machine (lane WD-INT / WD1).
    pub fn melee_state(&self) -> &MeleeState {
        &self.melee_state
    }

    /// Read-only view of the 6-Vault-Hunter action skill runtime (lane WD-INT / WD5).
    pub fn action_skill(&self) -> &ActionSkillRuntime {
        &self.action_skill
    }

    /// Read-only view of the live aggregated non-weapon gear combat stats (lane WD-INT / WD6).
    pub fn equipped_gear_stats(&self) -> &EquippedGearCombatStats {
        &self.equipped_gear_stats
    }

    /// Read-only view of the toggleable Badass Rank combat profile (lane WD-INT / WD6).
    pub fn badass_rank(&self) -> &BadassRankProfile {
        &self.badass_rank
    }

    /// Configures the account-wide Badass Rank combat profile and recomputes live gear stats
    /// (lane WD-INT / WD6; **UNVERIFIED** host stand-in).
    pub fn with_badass_rank(mut self, profile: BadassRankProfile) -> PlayWorld {
        self.badass_rank = profile;
        self.recompute_equipped_gear_stats(true);
        self
    }

    /// Replaces the Badass Rank combat profile at runtime and recomputes live gear stats.
    pub fn set_badass_rank(&mut self, profile: BadassRankProfile) {
        self.badass_rank = profile;
        self.recompute_equipped_gear_stats(true);
    }

    /// Currently selected Vault Hunter class (`Siren` / Maya by default; lane WD-INT).
    pub const fn selected_vault_hunter(&self) -> VaultHunterClass {
        self.front_end_menu.selected_class
    }

    /// Switches the active Vault Hunter class, resetting the action skill runtime to the matching
    /// class skill and notifying `PlayDrawer` / `WindowedUiLayer` to refresh the Skills tab when
    /// installed class packages exist (lane WD-INT / WD4 / WD5 / WD7; **UNVERIFIED** host stand-in).
    pub fn select_vault_hunter(&mut self, class: VaultHunterClass) {
        self.front_end_menu.selected_class = class;
        let kind = vault_hunter_to_action_skill(class);
        if self.action_skill.kind != kind {
            self.action_skill = ActionSkillRuntime::new(kind);
            self.gunzerk_ammo_accum = 0.0;
        }
        self.sync_skill_runtime_profile();
        self.sync_active_weapon_skill_modifiers();
        self.sync_fleet_move_speed();
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_selected_vault_hunter(vault_hunter_to_asset_id(class));
        }
        self.front_end_menu.status_hint = Some(format!(
            "Selected {} ({} - {})",
            class.display_name(),
            class.class_title(),
            class.action_skill_name(),
        ));
    }

    /// Attaches interactive Sanctuary vending machines (lane I2; UNVERIFIED host stand-in).
    pub fn with_vendors(mut self, vendors: VendorsState) -> PlayWorld {
        self.vendors = vendors;
        self
    }

    /// Read-only view of the interactive vending machine controller.
    pub fn vendors(&self) -> &VendorsState {
        &self.vendors
    }

    /// Overrides the starting `$` wallet balance (default [`DEFAULT_STARTING_MONEY`] = `$250`).
    pub fn with_money(mut self, money: u32) -> PlayWorld {
        self.player_money = money;
        self
    }

    /// Current `$` Credits wallet balance.
    pub fn player_money(&self) -> u32 {
        self.player_money
    }

    /// Applies a per-chapter [`CampaignStartProfile`] (`Glacial_P`, `SouthernShelf_P`, `Ice_P`,
    /// or `Sanctuary_P`) to player level, skill points, melee scaling, grenades, currencies,
    /// health, shield, and HUD vitals so HUD display matches the map's rolled weapon level &
    /// profile (including `Sanctuary_P`'s Lv 8 / 213 HP sandbox profile). Bare [`PlayWorld::new`]
    /// callers (`--slice-gate`, `--walk`, and synthetic tests that do not apply a campaign
    /// profile) remain 100% untouched (lanes PARITY-WIRE / PERF-4, AI-assisted (Antigravity /
    /// Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub fn apply_campaign_start_profile(&mut self, profile: &CampaignStartProfile) {
        self.campaign_start_profile = Some(profile.clone());

        let level = profile.level.clamp(1, 80);
        self.player_level = level;
        self.saved_skill_points_unspent = profile.starting_skill_points();
        self.melee_state = MeleeState::new(level as u8);

        self.grenade_count = profile.starting_grenades;
        self.grenade_max = profile.starting_grenades;
        let g_i32 = i32::try_from(profile.starting_grenades).unwrap_or(0);
        self.inventory.set_grenades(g_i32, g_i32);

        self.player_money = profile.starting_money;
        self.player_eridium = profile.starting_eridium;

        let max_hp = if profile.max_health.is_finite() && profile.max_health > 0.0 {
            profile.max_health
        } else {
            crate::loadout::bl2_player_max_health_for_level(level)
        };
        self.host_max_health = max_hp;
        self.host_health = max_hp;
        self.host_heal_bonus = 0.0;

        if !profile.equip_starter_shield
            && self.inventory.equipped_gear[GearSlotKind::Shield.index()].is_none()
        {
            self.last_equipped_shield_id = None;
            self.host_base_max_shield = 0.0;
            self.host_max_shield = 0.0;
            self.host_shield = 0.0;
            self.host_shield_delay_timer = 0.0;
        } else {
            self.sync_equipped_shield_base_stats(true);
            self.recompute_equipped_gear_stats(true);
        }

        if let Some(director) = self.world_encounters.as_mut() {
            director.set_enemy_level(level);
        }
        // Pre-roll the Chapter 1 starter pistol at startup when `cooked_dir` is already attached and
        // no pre-rolled slot was supplied yet so looting `Ep1_WeaponLocker` never hitches synchronously.
        if profile.starts_unarmed
            && self.pre_rolled_starter_pistol.is_none()
            && let Some(cooked) = self.cooked_dir.as_deref()
            && let Ok(slot) = crate::loadout::roll_bl2_starter_pistol(
                cooked,
                level,
                crate::loadout::DEFAULT_LOADOUT_SEED,
            )
        {
            let mut single = PlayLoadout::new(vec![slot]);
            populate_loadout_firing_profiles(
                &mut single,
                cooked,
                crate::loadout::WeaponRegistryScope::BaseStartupOnly,
                None,
            );
            self.pre_rolled_starter_pistol = single.slots.into_iter().next();
        }
        self.sync_skill_runtime_profile();
        if let Some(mut hud) = self.last_hud.take() {
            self.apply_campaign_vitals_to_hud(&mut hud);
            self.last_hud = Some(hud);
        }
    }

    /// Builder wrapper around [`Self::apply_campaign_start_profile`] (lanes PARITY-WIRE / PERF-4,
    /// **UNVERIFIED**).
    pub fn with_campaign_start_profile(mut self, profile: &CampaignStartProfile) -> PlayWorld {
        self.apply_campaign_start_profile(profile);
        self
    }

    /// Active [`CampaignStartProfile`], if one was applied (`None` on bare `PlayWorld::new`).
    pub fn campaign_start_profile(&self) -> Option<&CampaignStartProfile> {
        self.campaign_start_profile.as_ref()
    }

    /// Synchronizes authoritative campaign-profile host vitals & player level onto `hud` when a
    /// [`CampaignStartProfile`] is active (complete no-op on bare `PlayWorld::new` / `--slice-gate`).
    pub(super) fn apply_campaign_vitals_to_hud(&self, hud: &mut HudSnapshot) {
        if self.campaign_start_profile.is_none() {
            return;
        }
        hud.health = Some(self.host_health);
        hud.max_health = Some(self.host_max_health);
        hud.shield = Some(self.host_shield);
        hud.max_shield = Some(self.host_max_shield);
        hud.exp_level = Some(i32::try_from(self.player_level.clamp(1, 80)).unwrap_or(1));
        if let Some(ammo) = self.gun.ammo() {
            hud.ammo_in_clip = Some(ammo.in_clip);
            hud.ammo_clip_size = Some(ammo.clip_size);
            hud.ammo_total = ammo.total_ammo;
        }
        hud.reloading = self.gun.is_reloading();
    }

    /// Builds a one-off initial [`InventoryOverlayView`] matching [`PlayWorld::step`]'s starting loadout,
    /// wallet, eridium, and ammo pools so `PlayDrawer`'s idle pre-warm can warm `StatusMenu.swf` before
    /// the player ever presses `Tab`/`I` with zero diff on first open (lane T1-WIRE).
    pub fn build_prewarm_inventory_view(&self) -> Option<InventoryOverlayView> {
        let mut inv = self.inventory.clone();
        let active_slot = self.loadout.as_ref().map(PlayLoadout::active_index);
        let _ = inv.open(active_slot);
        inv.build_overlay_view(
            self.loadout.as_ref(),
            self.player_money,
            self.player_eridium,
            self.player_level,
            &self.ammo_reserves,
            &self.ammo_caps,
        )
    }

    pub fn with_inventory(mut self, inventory: InventoryState) -> PlayWorld {
        self.inventory = inventory;
        if self.inventory.equipped_gear[GearSlotKind::Shield.index()].is_none() {
            self.last_equipped_shield_id = None;
            self.host_base_max_shield = 0.0;
            self.host_max_shield = 0.0;
            self.host_shield = 0.0;
            self.host_shield_delay_timer = 0.0;
        } else {
            self.sync_equipped_shield_base_stats(true);
        }
        self.recompute_equipped_gear_stats(true);
        self
    }

    /// Read-only view of Maya's inventory and backpack state.
    pub fn inventory(&self) -> &InventoryState {
        &self.inventory
    }

    /// Mutable access to Maya's interactive inventory state.
    pub fn inventory_mut(&mut self) -> &mut InventoryState {
        &mut self.inventory
    }

    /// Currently active `UI_StatusMenu` tab (`Inventory` by default; lane A6, **UNVERIFIED**).
    pub const fn active_status_tab(&self) -> StatusMenuTab {
        self.active_status_tab
    }

    /// Ordered [`StatusMenuAction`] commands emitted during the most recent simulation frame (lane A6).
    pub fn last_status_menu_actions(&self) -> &[StatusMenuAction] {
        &self.last_status_menu_actions
    }

    /// Overrides the starting Eridium balance (default [`DEFAULT_STARTING_ERIDIUM`] = `8`).
    pub fn with_eridium(mut self, eridium: u32) -> PlayWorld {
        self.player_eridium = eridium;
        self
    }

    /// Current Eridium balance.
    pub fn player_eridium(&self) -> u32 {
        self.player_eridium
    }

    /// Overrides host-tracked player health / max health (useful for testing Health Vial / Dr. Zed healing).
    pub fn with_host_health(mut self, health: f32, max_health: f32) -> PlayWorld {
        if max_health.is_finite() && max_health > 0.0 {
            self.host_max_health = max_health;
            self.host_health = if health.is_finite() {
                health.clamp(0.0, max_health)
            } else {
                max_health
            };
        }
        self
    }

    /// Current host-tracked player health.
    pub fn host_health(&self) -> f32 {
        self.host_health
    }

    /// Overrides host-tracked player shield pool & recharge parameters (useful for Ward / Fleet tests; **UNVERIFIED**).
    pub fn with_host_shield(
        mut self,
        shield: f32,
        max_shield: f32,
        recharge_delay: f32,
        recharge_rate: f32,
    ) -> PlayWorld {
        if max_shield.is_finite() && max_shield > 0.0 {
            self.host_base_max_shield = max_shield;
            let eff_max = (max_shield * self.live_skill_mods.shield_capacity_multiplier()).max(1.0);
            self.host_max_shield = eff_max;
            self.host_shield = if shield.is_finite() {
                shield.clamp(0.0, eff_max)
            } else {
                eff_max
            };
        }
        if recharge_delay.is_finite() && recharge_delay > 0.0 {
            self.host_base_shield_delay = recharge_delay;
            self.host_shield_recharge_delay =
                (recharge_delay * self.live_skill_mods.shield_recharge_delay_multiplier()).max(0.1);
        }
        if recharge_rate.is_finite() && recharge_rate > 0.0 {
            self.host_base_shield_rate = recharge_rate;
            self.host_shield_recharge_rate =
                (recharge_rate * self.live_skill_mods.shield_recharge_rate_multiplier()).max(1.0);
        }
        self
    }

    /// Current host-tracked player shield charge.
    pub fn host_shield(&self) -> f32 {
        self.host_shield
    }

    /// Current host-tracked player maximum shield capacity (after live skill multipliers).
    pub fn host_max_shield(&self) -> f32 {
        self.host_max_shield
    }

    /// Current host-tracked player shield recharge delay in seconds (after live skill multipliers).
    pub fn host_shield_recharge_delay(&self) -> f32 {
        self.host_shield_recharge_delay
    }

    /// Current host-tracked player shield recharge rate per second (after live skill multipliers).
    pub fn host_shield_recharge_rate(&self) -> f32 {
        self.host_shield_recharge_rate
    }

    /// Applies host-side shield damage and resets the shield recharge delay timer (**UNVERIFIED** host stand-in).
    pub fn damage_host_shield(&mut self, amount: f32) {
        if amount.is_finite() && amount > 0.0 {
            let prev = self.host_shield;
            self.host_shield = (self.host_shield - amount).max(0.0);
            self.host_shield_delay_timer = self.host_shield_recharge_delay;
            self.on_player_shield_damaged(prev);
        }
    }
}
