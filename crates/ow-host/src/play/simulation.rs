use super::*;
use crate::bink_video::{IntroVideoSkipKey, IntroVideoTransitionState};

// ---------------------------------------------------------------------------------------------
// Wave 12: Smooth Crouch Eye-Height Lerp & Damped Landing Camera Dip (**UNVERIFIED** host feel)
//
// AI-assisted (Antigravity / Gemini Helium).
// Deterministic, dt-rate-independent (closed-form exponential lerp + critically damped spring),
// safe across 60 / 144 / 240 Hz, NaN/Inf guarded, and zero fall damage (preserving BL2 parity).
// ---------------------------------------------------------------------------------------------

/// Exponential smoothing rate (1/s) for crouching/standing eye-height blend (`~95%` settled in
/// `~0.25 s`; **UNVERIFIED** host feel).
pub const CROUCH_EYE_LERP_RATE: f64 = 12.0;

/// Vertical eye offset (uu) when fully crouched (`crouch_eye_blend == 1.0`, shifting Maya's
/// `70.0 uu` standing eye down to `44.0 uu`; **UNVERIFIED** host feel).
pub const CROUCH_EYE_OFFSET_UU: f64 = -26.0;

/// Minimum downward impact velocity `vz` (uu/s) required to trigger a landing camera dip
/// (**UNVERIFIED** host feel).
pub const LANDING_DIP_MIN_VZ_UU_S: f64 = -220.0;

/// Downward impact velocity `vz` (uu/s) where landing dip saturates at [`LANDING_DIP_MAX_UU`]
/// (**UNVERIFIED** host feel).
pub const LANDING_DIP_MAX_VZ_UU_S: f64 = -1200.0;

/// Maximum downward landing camera dip in uu (strictly negative; **UNVERIFIED** host feel).
pub const LANDING_DIP_MAX_UU: f64 = -18.0;

/// Natural angular frequency `omega` (rad/s) for the critically damped landing recovery spring
/// (`zeta = 1.0`, recovering `~96%` within `0.25 s` with zero overshoot; **UNVERIFIED** host feel).
pub const LANDING_DIP_SPRING_OMEGA: f64 = 20.0;

/// Minimum safe camera eye height (uu) after applying crouch + landing dip offsets.
const MIN_COMBINED_EYE_HEIGHT_UU: f64 = 20.0;

/// Per-`PlayWorld` state for smooth crouch eye-height interpolation and critically damped landing
/// camera dip (**UNVERIFIED** host feel; zero fall damage).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MoveCameraFeelState {
    /// Smoothly interpolated crouch blend in `0.0` (standing) ..= `1.0` (crouched).
    pub crouch_eye_blend: f64,
    /// Current damped downward landing camera offset in uu (`LANDING_DIP_MAX_UU..=0.0`).
    pub landing_dip_uu: f64,
    /// Velocity term (uu/s) of the critically damped landing camera recovery spring.
    pub landing_dip_vel_uu_s: f64,
    /// Last `sim_time_sec` observed for automatic reset on time rewind / map reload.
    prev_sim_time_sec: f32,
    /// FNV-1a hash of the active `map_label` for automatic reset on map transition.
    map_label_hash: u64,
}

impl MoveCameraFeelState {
    /// Resets crouch blend and landing camera dip immediately to neutral standing (`0.0`).
    pub fn reset(&mut self) {
        self.crouch_eye_blend = 0.0;
        self.landing_dip_uu = 0.0;
        self.landing_dip_vel_uu_s = 0.0;
    }

    /// Triggers a bounded downward landing camera dip proportional to `impact_vz_uu_s` when
    /// `impact_vz_uu_s < LANDING_DIP_MIN_VZ_UU_S`. Returns the dip amplitude applied (`<= 0.0`).
    /// Never applies fall damage (**UNVERIFIED** host feel).
    pub fn trigger_landing_dip(&mut self, impact_vz_uu_s: f64) -> f64 {
        if !impact_vz_uu_s.is_finite() || impact_vz_uu_s >= LANDING_DIP_MIN_VZ_UU_S {
            return 0.0;
        }
        let span = (LANDING_DIP_MIN_VZ_UU_S - LANDING_DIP_MAX_VZ_UU_S).max(1.0);
        let t = ((LANDING_DIP_MIN_VZ_UU_S - impact_vz_uu_s) / span).clamp(0.0, 1.0);
        let dip = (LANDING_DIP_MAX_UU * t).clamp(LANDING_DIP_MAX_UU, 0.0);
        if dip.is_finite() && dip < 0.0 {
            let current = if self.landing_dip_uu.is_finite() {
                self.landing_dip_uu.clamp(LANDING_DIP_MAX_UU, 0.0)
            } else {
                0.0
            };
            self.landing_dip_uu = current.min(dip).clamp(LANDING_DIP_MAX_UU, 0.0);
            self.landing_dip_vel_uu_s = 0.0;
            return dip;
        }
        0.0
    }

    /// Advances `crouch_eye_blend` (exact exponential lerp) and `landing_dip_uu` (exact closed-form
    /// critically damped spring recovery) by `dt_sec`. Rate-independent across 60 / 144 / 240 Hz
    /// and guarded against NaN/Inf or non-positive `dt_sec` (**UNVERIFIED** host feel).
    pub fn step(&mut self, target_crouched: bool, dt_sec: f64) {
        if !self.crouch_eye_blend.is_finite() {
            self.crouch_eye_blend = 0.0;
        }
        if !self.landing_dip_uu.is_finite() {
            self.landing_dip_uu = 0.0;
        }
        if !self.landing_dip_vel_uu_s.is_finite() {
            self.landing_dip_vel_uu_s = 0.0;
        }
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        let dt = dt_sec.min(0.25);

        let target = if target_crouched { 1.0 } else { 0.0 };
        let alpha = (1.0 - ow_core::num::exp_f64(-CROUCH_EYE_LERP_RATE * dt)).clamp(0.0, 1.0);
        if alpha.is_finite() {
            let next_blend = (self.crouch_eye_blend + (target - self.crouch_eye_blend) * alpha)
                .clamp(0.0, 1.0);
            self.crouch_eye_blend = if (next_blend - target).abs() < 1e-4 {
                target
            } else {
                next_blend
            };
        }

        if self.landing_dip_uu.abs() > 0.0 || self.landing_dip_vel_uu_s.abs() > 0.0 {
            let w = LANDING_DIP_SPRING_OMEGA;
            let e = ow_core::num::exp_f64(-w * dt);
            let x0 = self.landing_dip_uu.clamp(LANDING_DIP_MAX_UU, 0.0);
            let v0 = self.landing_dip_vel_uu_s;
            let c = v0 + w * x0;
            let next_x = (x0 + c * dt) * e;
            let next_v = (v0 - c * w * dt) * e;
            if next_x.is_finite() && next_v.is_finite() {
                if next_x.abs() < 1e-4 && next_v.abs() < 1e-2 {
                    self.landing_dip_uu = 0.0;
                    self.landing_dip_vel_uu_s = 0.0;
                } else {
                    self.landing_dip_uu = next_x.clamp(LANDING_DIP_MAX_UU, 0.0);
                    self.landing_dip_vel_uu_s = next_v;
                }
            } else {
                self.landing_dip_uu = 0.0;
                self.landing_dip_vel_uu_s = 0.0;
            }
        }
    }

    /// Combined vertical camera eye offset in uu (`<= 0.0`, clamped and finite-guarded).
    pub fn combined_eye_offset_uu(&self) -> f64 {
        let blend = if self.crouch_eye_blend.is_finite() {
            self.crouch_eye_blend.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let dip = if self.landing_dip_uu.is_finite() {
            self.landing_dip_uu.clamp(LANDING_DIP_MAX_UU, 0.0)
        } else {
            0.0
        };
        (blend * CROUCH_EYE_OFFSET_UU + dip)
            .clamp(CROUCH_EYE_OFFSET_UU + LANDING_DIP_MAX_UU, 0.0)
    }
}

fn fnv1a_hash_str(s: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

struct MoveCameraFeelEntry {
    owner: std::rc::Weak<RefCell<crate::missions_movie::MissionTurnInState>>,
    state: MoveCameraFeelState,
}

impl MoveCameraFeelEntry {
    fn is_live_for(&self, handle: &MissionTurnInHandle) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(handle))
    }
}

thread_local! {
    static MOVE_CAMERA_FEEL_MAP: RefCell<std::collections::BTreeMap<usize, MoveCameraFeelEntry>> =
        const { RefCell::new(std::collections::BTreeMap::new()) };
}

// ---------------------------------------------------------------------------------------------
// Wave 12C: Captain Flynt Burning Deck-Grate Floor Hazard Live State & Vehicle Telemetry/Detonation
//
// AI-assisted (Antigravity / Gemini 4 Neon).
// Uses `Weak`-liveness-pruned ABA-safe `thread_local!` keyed to `self.mission_turn_in` so dropped
// `PlayWorld` instances never leak state or poison stack-reused worlds (`UNVERIFIED` host tunings).
// ---------------------------------------------------------------------------------------------

struct FlyntDeckGrateEntry {
    owner: std::rc::Weak<RefCell<crate::missions_movie::MissionTurnInState>>,
    map_label_hash: u64,
    prev_sim_time_sec: f32,
    state: crate::early_campaign::FlyntDeckGrateHazardState,
    last_eval: Option<crate::early_campaign::FlyntDeckGrateHazardEval>,
}

impl FlyntDeckGrateEntry {
    fn is_live_for(&self, handle: &MissionTurnInHandle) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(handle))
    }
}

thread_local! {
    static FLYNT_DECK_GRATE_MAP: RefCell<std::collections::BTreeMap<usize, FlyntDeckGrateEntry>> =
        const { RefCell::new(std::collections::BTreeMap::new()) };
}

impl PlayWorld {
    /// Returns the most recent live [`crate::early_campaign::FlyntDeckGrateHazardEval`] evaluated
    /// for this world during Southern Shelf Captain Flynt combat (`None` before evaluation or on
    /// dropped/reset worlds; `UNVERIFIED` host stand-in).
    pub fn flynt_deck_grate_hazard_eval(
        &self,
    ) -> Option<crate::early_campaign::FlyntDeckGrateHazardEval> {
        let key = self as *const PlayWorld as usize;
        let map_hash = fnv1a_hash_str(&self.map_label);
        FLYNT_DECK_GRATE_MAP.with(|map| {
            let guard = map.borrow();
            match guard.get(&key) {
                Some(entry)
                    if entry.is_live_for(&self.mission_turn_in)
                        && entry.map_label_hash == map_hash
                        && self.sim_time_sec >= entry.prev_sim_time_sec =>
                {
                    entry.last_eval.clone()
                }
                _ => None,
            }
        })
    }

    /// Returns the live [`crate::early_campaign::FlyntDeckGrateHazardState`] tracked for this
    /// world, if initialized (`UNVERIFIED` host stand-in).
    pub fn flynt_deck_grate_hazard_state(
        &self,
    ) -> Option<crate::early_campaign::FlyntDeckGrateHazardState> {
        let key = self as *const PlayWorld as usize;
        let map_hash = fnv1a_hash_str(&self.map_label);
        FLYNT_DECK_GRATE_MAP.with(|map| {
            let guard = map.borrow();
            match guard.get(&key) {
                Some(entry)
                    if entry.is_live_for(&self.mission_turn_in)
                        && entry.map_label_hash == map_hash
                        && self.sim_time_sec >= entry.prev_sim_time_sec =>
                {
                    Some(entry.state.clone())
                }
                _ => None,
            }
        })
    }

    /// Returns the number of live (non-dropped) per-world Flynt deck-grate hazard entries tracked
    /// on the current thread after pruning dead `Weak` owners (`UNVERIFIED` diagnostic helper).
    pub fn live_flynt_deck_grate_hazard_entries() -> usize {
        FLYNT_DECK_GRATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            guard.len()
        })
    }

    /// Active vehicle damage, burning, eject-warning, and boost FOV kick telemetry while driving
    /// (`None` when on foot or destroyed; `UNVERIFIED` live).
    pub fn active_vehicle_damage_telemetry(
        &self,
    ) -> Option<crate::vehicles::VehicleDamageTelemetry> {
        self.vehicles.active_damage_telemetry()
    }

    /// Active vehicle turbo-boost FOV kick in degrees forwarded from
    /// [`crate::vehicles::VehicleDamageTelemetry::boost_fov_kick_deg`] (`0.0` when on foot, not
    /// boosting, or non-finite; `UNVERIFIED` live).
    pub fn active_vehicle_boost_fov_kick_deg(&self) -> f32 {
        self.vehicles
            .active_damage_telemetry()
            .map(|t| {
                if t.boost_fov_kick_deg.is_finite() && t.boost_fov_kick_deg > 0.0 {
                    t.boost_fov_kick_deg.clamp(0.0, 30.0)
                } else {
                    0.0
                }
            })
            .unwrap_or(0.0)
    }

    /// Drains rising-edge [`crate::vehicles::VehicleDamageStageTransition`] and one-shot
    /// [`crate::vehicles::VehicleDetonationEvent`] queues from `self.vehicles`, applying live
    /// smoke/burning cues, safe player ejection to `safe_eject_pos`, cooked `100%` shield strip +
    /// `40%` max-HP eject damage penalty (never dropping below `1.0 HP` if survived, or cleanly
    /// entering FFYL if lethal), and bounded `512 uu` radial blast damage to nearby hostiles
    /// (`UNVERIFIED` host live integration).
    fn drain_and_apply_vehicle_damage_events(
        &mut self,
        occupied_veh_idx: Option<usize>,
        frame_visuals: &mut ProjectileVisualFrame,
    ) {
        let transitions = self.vehicles.drain_damage_stage_transitions();
        for (veh_idx, tr) in transitions {
            let is_player_vehicle =
                occupied_veh_idx == Some(veh_idx) || self.vehicles.active_vehicle_idx == Some(veh_idx);
            let pos_f32 = tr
                .position
                .iter()
                .all(|c| c.is_finite())
                .then_some([tr.position[0] as f32, tr.position[1] as f32, tr.position[2] as f32]);
            match tr.to {
                crate::vehicles::VehicleDamageStage::HeavySmokeBurning => {
                    if let Some(p) = pos_f32
                        && self.pending_elemental_bursts.len() < combat::MAX_PENDING_ELEMENTAL_BURSTS
                    {
                        self.pending_elemental_bursts
                            .push((p, VfxElement::Fire, 110.0));
                    }
                    if is_player_vehicle {
                        self.set_status_toast("VEHICLE BURNING!");
                    }
                }
                crate::vehicles::VehicleDamageStage::CriticalEjectWarning => {
                    if let Some(p) = pos_f32
                        && self.pending_elemental_bursts.len() < combat::MAX_PENDING_ELEMENTAL_BURSTS
                    {
                        self.pending_elemental_bursts
                            .push((p, VfxElement::Fire, 150.0));
                    }
                    if is_player_vehicle {
                        self.set_status_toast("VEHICLE CRITICAL — EJECT!");
                        self.push_audio_cue(PlayAudioCue::ShieldDepleted);
                    }
                }
                crate::vehicles::VehicleDamageStage::Healthy
                | crate::vehicles::VehicleDamageStage::LightSmoke
                | crate::vehicles::VehicleDamageStage::Destroyed => {}
            }
        }

        let detonations = self.vehicles.drain_detonation_events();
        for (veh_idx, det) in detonations {
            let pos = if det.position.iter().all(|c| c.is_finite()) {
                det.position
            } else {
                self.mover.location
            };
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
            frame_visuals
                .explosions
                .push(crate::projectiles::ExplosionVfxEvent {
                    origin: pos,
                    normal: [0.0, 0.0, 1.0],
                    radius: f64::from(radius_uu),
                    element: DamageElement::Explosive,
                    kind: crate::projectiles::ProjectileKind::Rocket,
                });
            let _ = self.trigger_explosion_camera_shake(pos, (radius_uu * 3.0).max(1_500.0), 0.85);
            self.push_audio_cue(PlayAudioCue::GrenadeExplosion);

            if radius_uu > 0.0 && exp_dmg > 0.0 {
                self.damage_enemies_in_radius(pos, f64::from(radius_uu), exp_dmg, None);
            }

            let was_occupant =
                occupied_veh_idx == Some(veh_idx) || self.vehicles.active_vehicle_idx == Some(veh_idx);
            if was_occupant {
                if self.vehicles.active_vehicle_idx == Some(veh_idx) {
                    self.vehicles.active_vehicle_idx = None;
                }
                let collision_eject = if !self.world.brushes().is_empty()
                    && let Some(veh) = self.vehicles.vehicles.get_mut(veh_idx)
                {
                    Some(veh.exit_driver_with_collision(Some(&self.world)).position)
                } else {
                    None
                };
                let eject_pos = if let Some(p) = collision_eject
                    && p.iter().all(|c| c.is_finite())
                {
                    p
                } else if det.safe_eject_pos.iter().all(|c| c.is_finite()) {
                    det.safe_eject_pos
                } else {
                    [pos[0], pos[1], pos[2] + 64.0]
                };
                self.mover.location = eject_pos;
                self.mover.velocity = [0.0, 0.0, 140.0];
                let _ = self.mover.lift_out_of_solid(&self.world);
                self.prev_location = self.mover.location;
                self.prev_eye = self.mover.eye();
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.clear_crouch_toggle();
                    bridge.clear_ads_toggle();
                }

                if det.occupant_shield_depleted {
                    let prev_shield = self.host_shield;
                    self.host_shield = 0.0;
                    self.host_shield_delay_timer = self.host_shield_recharge_delay;
                    self.on_player_shield_damaged(prev_shield);
                }

                if self.host_down.phase() == DownPhase::Alive
                    && !self.is_player_downed_by_vm()
                    && !self.is_in_respawn_cinematic()
                {
                    let max_hp = if self.host_max_health.is_finite() && self.host_max_health > 0.0
                    {
                        self.host_max_health
                    } else {
                        100.0
                    };
                    let cur_hp = if self.host_health.is_finite() && self.host_health > 0.0 {
                        self.host_health
                    } else {
                        0.0
                    };
                    let frac = if det.occupant_hp_fraction_penalty.is_finite() {
                        det.occupant_hp_fraction_penalty.clamp(0.0, 1.0)
                    } else {
                        0.40
                    };
                    let hp_penalty = (max_hp * frac).clamp(0.0, max_hp);
                    if hp_penalty > 0.0 {
                        if cur_hp > hp_penalty {
                            self.host_health = (cur_hp - hp_penalty).max(1.0);
                            self.host_down_health_override = true;
                            let _ = self.action_skill.on_player_damaged(hp_penalty);
                            self.push_directional_damage_arc(pos, false);
                            self.set_status_toast("VEHICLE DESTROYED!");
                            combat::trace_incoming_combat_damage(
                                f64::from(self.sim_time_sec),
                                "vehicle_detonation",
                                "vehicle",
                                hp_penalty,
                                self.host_health,
                                max_hp,
                                self.host_shield,
                                false,
                            );
                        } else {
                            let ev = self.host_down.apply_incoming_damage(
                                hp_penalty,
                                &mut self.host_shield,
                                &mut self.host_health,
                                max_hp,
                            );
                            self.host_down_health_override = true;
                            let _ = self.action_skill.on_player_damaged(hp_penalty);
                            self.push_directional_damage_arc(pos, false);
                            combat::trace_incoming_combat_damage(
                                f64::from(self.sim_time_sec),
                                "vehicle_detonation",
                                "vehicle",
                                hp_penalty,
                                self.host_health,
                                max_hp,
                                self.host_shield,
                                ev.entered_ffyl,
                            );
                            if ev.entered_ffyl {
                                if let Some(hud) = self.last_hud.as_mut() {
                                    hud.down_phase = DownPhase::Downed;
                                }
                                self.set_status_toast("FIGHT FOR YOUR LIFE!");
                            } else {
                                self.set_status_toast("VEHICLE DESTROYED!");
                            }
                        }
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
        }
    }

    /// Evaluates Captain Flynt's burning deck-grate floor hazard during Southern Shelf combat
    /// ticks via [`EarlyCampaignController::evaluate_flynt_deck_grate_hazard`], applying Fire
    /// hazard ticks only when the player stands grounded inside the active grate bounds (0 damage
    /// when jumping clear, outside bounds, or after Flynt dies; `UNVERIFIED` host stand-in).
    fn step_flynt_deck_grate_hazard(&mut self, dt_sec: f32) {
        if self.early_campaign.is_none()
            || self.front_end_menu.open
            || self.pause_menu.open
            || self.fly.is_some()
            || self.quit_requested
            || self.is_boss_intro_freeze_active()
            || !dt_sec.is_finite()
            || dt_sec <= 0.0
        {
            return;
        }
        let half_h = self.player_capsule_half_height();
        let player_feet = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            (self.mover.location[2] - half_h) as f32,
        ];
        let key = self as *const PlayWorld as usize;
        let map_hash = fnv1a_hash_str(&self.map_label);
        let owner = Rc::downgrade(&self.mission_turn_in);
        let sim_time = self.sim_time_sec;

        let Some((eval, grate_center)) = self.early_campaign.as_ref().map(|ec| {
            FLYNT_DECK_GRATE_MAP.with(|map| {
                let mut guard = map.borrow_mut();
                guard.retain(|_, entry| entry.owner.strong_count() > 0);
                let entry = guard.entry(key).or_insert_with(|| FlyntDeckGrateEntry {
                    owner: owner.clone(),
                    map_label_hash: map_hash,
                    prev_sim_time_sec: sim_time,
                    state: ec.new_flynt_deck_grate_hazard_state(),
                    last_eval: None,
                });
                if !entry.is_live_for(&self.mission_turn_in)
                    || entry.map_label_hash != map_hash
                    || sim_time < entry.prev_sim_time_sec
                {
                    entry.owner = owner;
                    entry.map_label_hash = map_hash;
                    entry.state = ec.new_flynt_deck_grate_hazard_state();
                    entry.last_eval = None;
                }
                entry.prev_sim_time_sec = sim_time;
                let eval = ec.evaluate_flynt_deck_grate_hazard(&mut entry.state, player_feet, dt_sec);
                let center = entry.state.grate_center_uu;
                entry.last_eval = Some(eval.clone());
                (eval, center)
            })
        }) else {
            return;
        };

        let grate_live = eval.is_burning || eval.audio_fire_loop_active;
        self.notify_flynt_flame_grate_active(grate_live, grate_center);

        let dmg = eval.fire_damage_this_tick;
        if !dmg.is_finite() || dmg <= 0.0 {
            return;
        }
        if self.host_down.phase() != DownPhase::Alive
            || self.is_player_downed_by_vm()
            || self.is_in_respawn_cinematic()
            || self.inventory.is_open()
            || self.vendors.is_open()
            || self.fast_travel_menu.open
            || self.is_quick_change_menu_open()
        {
            return;
        }

        let prev_shield = self.host_shield;
        let hp_before = self.host_health;
        let ev = self.host_down.apply_incoming_damage(
            dmg,
            &mut self.host_shield,
            &mut self.host_health,
            self.host_max_health,
        );
        combat::trace_incoming_combat_damage(
            f64::from(self.sim_time_sec),
            "flynt_deck_grate",
            "captain_flynt",
            dmg,
            self.host_health,
            self.host_max_health,
            self.host_shield,
            ev.entered_ffyl,
        );
        self.host_shield_delay_timer = self.host_shield_recharge_delay;
        self.on_player_shield_damaged(prev_shield);
        let _ = self.action_skill.on_player_damaged(dmg);
        if grate_center.iter().all(|c| c.is_finite()) {
            let is_shield_hit = prev_shield > 0.0 && self.host_health >= hp_before;
            self.push_directional_damage_arc(
                [
                    f64::from(grate_center[0]),
                    f64::from(grate_center[1]),
                    f64::from(grate_center[2]),
                ],
                is_shield_hit,
            );
            self.add_wave14_damage_flinch(
                [
                    f64::from(grate_center[0]),
                    f64::from(grate_center[1]),
                    f64::from(grate_center[2]),
                ],
                (dmg / self.host_max_health.max(40.0)).clamp(0.15, 0.8),
            );
        }
        if self.pending_elemental_bursts.len() < combat::MAX_PENDING_ELEMENTAL_BURSTS {
            self.pending_elemental_bursts
                .push((player_feet, VfxElement::Fire, 72.0));
        }
        if self.host_health < hp_before || ev.entered_ffyl {
            self.host_down_health_override = true;
        }
        if let Some(hud) = self.last_hud.as_mut() {
            hud.health = Some(self.host_health);
            hud.max_health = Some(self.host_max_health);
            hud.shield = Some(self.host_shield);
            hud.max_shield = Some(self.host_max_shield);
            if ev.entered_ffyl {
                hud.down_phase = DownPhase::Downed;
            }
        }
        if ev.entered_ffyl {
            self.set_status_toast("FIGHT FOR YOUR LIFE!");
        }
    }
}

impl PlayWorld {
    /// Reads the current smooth crouch eye-height blend & damped landing camera dip state for
    /// this world (**UNVERIFIED** host feel).
    pub fn move_camera_feel(&self) -> MoveCameraFeelState {
        let key = self as *const PlayWorld as usize;
        let map_hash = fnv1a_hash_str(&self.map_label);
        MOVE_CAMERA_FEEL_MAP.with(|map| {
            let guard = map.borrow();
            match guard.get(&key) {
                Some(entry)
                    if entry.is_live_for(&self.mission_turn_in)
                        && entry.state.map_label_hash == map_hash
                        && self.sim_time_sec >= entry.state.prev_sim_time_sec =>
                {
                    entry.state
                }
                _ => MoveCameraFeelState {
                    map_label_hash: map_hash,
                    prev_sim_time_sec: self.sim_time_sec,
                    ..MoveCameraFeelState::default()
                },
            }
        })
    }

    /// Resets crouch eye-height blend and landing camera dip cleanly to neutral (`0.0`).
    pub fn reset_move_camera_feel(&mut self) {
        let key = self as *const PlayWorld as usize;
        let map_hash = fnv1a_hash_str(&self.map_label);
        let owner = Rc::downgrade(&self.mission_turn_in);
        MOVE_CAMERA_FEEL_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            guard.insert(
                key,
                MoveCameraFeelEntry {
                    owner,
                    state: MoveCameraFeelState {
                        map_label_hash: map_hash,
                        prev_sim_time_sec: self.sim_time_sec,
                        ..MoveCameraFeelState::default()
                    },
                },
            );
        });
    }

    /// Triggers a bounded landing camera dip for downward impact velocity `impact_vz_uu_s`
    /// (`vz < -220 uu/s`, max `-18 uu`, zero fall damage; **UNVERIFIED** host feel).
    pub fn trigger_landing_camera_dip(&mut self, impact_vz_uu_s: f64) -> f64 {
        let key = self as *const PlayWorld as usize;
        let map_hash = fnv1a_hash_str(&self.map_label);
        let owner = Rc::downgrade(&self.mission_turn_in);
        MOVE_CAMERA_FEEL_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            let entry = guard.entry(key).or_insert_with(|| MoveCameraFeelEntry {
                owner: owner.clone(),
                state: MoveCameraFeelState {
                    map_label_hash: map_hash,
                    prev_sim_time_sec: self.sim_time_sec,
                    ..MoveCameraFeelState::default()
                },
            });
            if !entry.is_live_for(&self.mission_turn_in) {
                entry.owner = owner;
                entry.state = MoveCameraFeelState {
                    map_label_hash: map_hash,
                    prev_sim_time_sec: self.sim_time_sec,
                    ..MoveCameraFeelState::default()
                };
            } else if entry.state.map_label_hash != map_hash
                || self.sim_time_sec < entry.state.prev_sim_time_sec
            {
                entry.state.reset();
                entry.state.map_label_hash = map_hash;
            }
            entry.state.prev_sim_time_sec = self.sim_time_sec;
            entry.state.trigger_landing_dip(impact_vz_uu_s)
        })
    }

    /// Advances smooth crouch eye-height interpolation and damped landing camera dip by `dt_sec`
    /// (**UNVERIFIED** host feel).
    pub fn step_move_camera_feel(
        &mut self,
        target_crouched: bool,
        dt_sec: f64,
    ) -> MoveCameraFeelState {
        let key = self as *const PlayWorld as usize;
        let map_hash = fnv1a_hash_str(&self.map_label);
        let owner = Rc::downgrade(&self.mission_turn_in);
        MOVE_CAMERA_FEEL_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            let entry = guard.entry(key).or_insert_with(|| MoveCameraFeelEntry {
                owner: owner.clone(),
                state: MoveCameraFeelState {
                    map_label_hash: map_hash,
                    prev_sim_time_sec: self.sim_time_sec,
                    ..MoveCameraFeelState::default()
                },
            });
            if !entry.is_live_for(&self.mission_turn_in) {
                entry.owner = owner;
                entry.state = MoveCameraFeelState {
                    map_label_hash: map_hash,
                    prev_sim_time_sec: self.sim_time_sec,
                    ..MoveCameraFeelState::default()
                };
            } else if entry.state.map_label_hash != map_hash
                || self.sim_time_sec < entry.state.prev_sim_time_sec
            {
                entry.state.reset();
                entry.state.map_label_hash = map_hash;
            }
            entry.state.prev_sim_time_sec = self.sim_time_sec;
            entry.state.step(target_crouched, dt_sec);
            entry.state
        })
    }

    /// Combined vertical camera eye offset in uu (`crouch_eye_blend * -26.0 + landing_dip_uu`),
    /// `0.0` when standing settled (**UNVERIFIED** host feel).
    pub fn combined_move_eye_offset_uu(&self) -> f64 {
        self.move_camera_feel().combined_eye_offset_uu()
    }
}

impl PlayWorld {
    /// Configures an optional dirty-tracked options persistence path (`None` disables disk flush)
    /// without touching disk or marking options dirty. Edits made in Pause/Front-End Options or
    /// applied via [`Self::apply_user_options_and_flush`] persist atomically through
    /// [`HostUserOptions::save_to_path`] on Apply, Reset-Defaults, or leaving Pause/Options
    /// (**UNVERIFIED** host persistence wiring; AI-assisted (Antigravity / remote zuhuPC worker)).
    pub fn set_options_persist_path(&mut self, path: Option<PathBuf>) {
        self.pause_options_menu.set_options_persist_path(path);
    }

    /// Returns the currently configured options persistence path, if any.
    pub fn options_persist_path(&self) -> Option<&Path> {
        self.pause_options_menu.options_persist_path()
    }

    /// Returns `true` when unsaved option edits are awaiting persistence to disk.
    pub const fn is_options_persist_dirty(&self) -> bool {
        self.pause_options_menu.is_persist_dirty()
    }

    /// Flushes dirty [`HostUserOptions`] atomically via [`HostUserOptions::save_to_path`] only
    /// when dirty and a persistence path is configured.
    ///
    /// Returns `Ok(false)` with zero disk writes when clean or unset, `Ok(true)` after writing
    /// cleanly (clearing the dirty flag), and `Err(io::Error)` without panicking if the target
    /// path is unwritable.
    pub fn flush_options_if_dirty(&mut self) -> std::io::Result<bool> {
        if let Some(changed) = self.pause_options_menu.take_options_changed() {
            self.apply_user_options(changed);
        }
        self.pause_options_menu.flush_options_if_dirty()
    }

    /// Best-effort persistence flush used on Pause/Options close and shutdown transitions:
    /// gracefully ignores unset or unwritable paths with zero panics and zero I/O when clean.
    pub fn flush_options_best_effort(&mut self) -> bool {
        if let Some(changed) = self.pause_options_menu.take_options_changed() {
            self.apply_user_options(changed);
        }
        self.pause_options_menu.flush_options_best_effort()
    }

    /// Applies sanitized [`HostUserOptions`] live, marks persistence dirty if any field changed,
    /// and flushes once cleanly via [`Self::flush_options_if_dirty`] (no disk write when unchanged
    /// or when no persistence path is configured; **UNVERIFIED**).
    pub fn apply_user_options_and_flush(
        &mut self,
        options: HostUserOptions,
    ) -> std::io::Result<bool> {
        let sanitized = options.sanitized();
        let changed = sanitized != self.user_options.sanitized();
        self.apply_user_options(sanitized);
        if changed {
            self.pause_options_menu.mark_persist_dirty();
        }
        self.pause_options_menu.flush_options_if_dirty()
    }

    /// Read-only view of the non-blocking New Game intro-video transition state
    /// (`Idle` / `Playing` / `Skipped` / `Completed` / `FallbackUnavailable`; **UNVERIFIED**).
    pub fn intro_video_transition(&self) -> &IntroVideoTransitionState {
        &self.front_end_menu.intro_transition
    }

    fn resolve_new_game_intro_target_map(&self) -> String {
        if let Some(cooked) = self.cooked_dir.as_deref() {
            if ow_core::install::resolve(cooked, &format!("{NEW_GAME_OPENING_MAP_NAME}.upk"))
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
        }
    }

    fn complete_intro_video_handoff(&mut self) {
        if !self.front_end_menu.intro_transition.is_ready_for_gameplay() {
            return;
        }
        if is_front_end_menu_map(&self.map_label) {
            if self.pending_map_transition.is_none() {
                let class = self.front_end_menu.selected_class;
                self.execute_front_end_action(FrontEndMenuAction::StartNewGame { class });
            }
        } else {
            self.front_end_menu.open = false;
            self.front_end_menu.status_hint = None;
            self.entered_live_play = true;
            self.held = PlayInput::default();
            self.jump = false;
            self.fire = false;
            self.fire_latched = false;
            self.turn = (0, 0);
            self.ads_held = false;
            self.interact_held = false;
            self.reset_hold_interact();
            if let Some(bridge) = self.action_bridge.as_ref() {
                bridge.request_grab_restore();
            }
        }
    }

    /// Starts an active New Game intro-video handoff targeting `Glacial_P` with a finite clamped
    /// safety timeout (`UNVERIFIED` host flow bridge).
    pub fn begin_new_game_intro_video_playing(
        &mut self,
        movie_stem: impl Into<String>,
        max_duration_sec: f32,
    ) {
        let target_map = self.resolve_new_game_intro_target_map();
        self.front_end_menu
            .intro_transition
            .begin_playing(movie_stem, &target_map, max_duration_sec);
        if self.user_options.skip_intro_movies {
            let _ = self
                .front_end_menu
                .intro_transition
                .handle_skip_key(IntroVideoSkipKey::Escape);
            self.complete_intro_video_handoff();
        }
    }

    /// Non-blockingly probes `movie_path` (header + `ffmpeg` / `bink2_bridge` availability, zero
    /// subprocess spawns on the main thread). Enters `Playing` (`true`) when playable, or falls
    /// back immediately to `FallbackUnavailable` and hands off cleanly to `Glacial_P` (`false`).
    pub fn begin_new_game_intro_video_from_path(
        &mut self,
        movie_path: &Path,
        max_duration_sec: Option<f32>,
    ) -> bool {
        self.begin_new_game_intro_video_from_path_with_overrides(
            movie_path,
            max_duration_sec,
            None,
            None,
        )
    }

    /// Pure testable variant of [`Self::begin_new_game_intro_video_from_path`] with explicit
    /// `ffmpeg` / `bink2_bridge` availability overrides (no global env mutation).
    pub fn begin_new_game_intro_video_from_path_with_overrides(
        &mut self,
        movie_path: &Path,
        max_duration_sec: Option<f32>,
        ffmpeg_available: Option<bool>,
        bink2_bridge_override: Option<&std::ffi::OsStr>,
    ) -> bool {
        let target_map = self.resolve_new_game_intro_target_map();
        if self.user_options.skip_intro_movies {
            let stem = movie_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Intro");
            self.front_end_menu.intro_transition.begin_playing(
                stem,
                &target_map,
                max_duration_sec.unwrap_or(1.0),
            );
            let _ = self
                .front_end_menu
                .intro_transition
                .handle_skip_key(IntroVideoSkipKey::Escape);
            self.complete_intro_video_handoff();
            return false;
        }
        let playable = self
            .front_end_menu
            .intro_transition
            .begin_from_path_with_overrides(
                movie_path,
                &target_map,
                max_duration_sec,
                ffmpeg_available,
                bink2_bridge_override,
            );
        if !playable {
            self.complete_intro_video_handoff();
        }
        playable
    }

    /// Non-blockingly resolves `movie_stem` under `install_root` and starts New Game intro video
    /// playback, or falls back immediately into `Glacial_P` gameplay when missing/unavailable.
    pub fn begin_new_game_intro_video_from_install(
        &mut self,
        install_root: &Path,
        movie_stem: &str,
        max_duration_sec: Option<f32>,
    ) -> bool {
        let target_map = self.resolve_new_game_intro_target_map();
        if self.user_options.skip_intro_movies {
            self.front_end_menu.intro_transition.begin_playing(
                movie_stem,
                &target_map,
                max_duration_sec.unwrap_or(1.0),
            );
            let _ = self
                .front_end_menu
                .intro_transition
                .handle_skip_key(IntroVideoSkipKey::Escape);
            self.complete_intro_video_handoff();
            return false;
        }
        let playable = self.front_end_menu.intro_transition.begin_from_install(
            install_root,
            movie_stem,
            &target_map,
            max_duration_sec,
        );
        if !playable {
            self.complete_intro_video_handoff();
        }
        playable
    }

    /// Handles an instant `[Esc]` / `[Space]` / `[Enter]` skip key during an active intro video,
    /// transitioning immediately into `Skipped` and handing off to `Glacial_P` gameplay.
    pub fn handle_intro_video_skip_key(&mut self, key: IntroVideoSkipKey) -> bool {
        if self.front_end_menu.intro_transition.handle_skip_key(key) {
            self.complete_intro_video_handoff();
            true
        } else {
            false
        }
    }

    /// Advances an active intro-video transition by `dt_sec` (safely ignoring `NaN` / `±Inf` /
    /// non-positive deltas) and completes the handoff into `Glacial_P` when finished.
    pub fn advance_intro_video_transition(&mut self, dt_sec: f32) -> bool {
        let completed = self.front_end_menu.intro_transition.advance(dt_sec);
        if completed {
            self.complete_intro_video_handoff();
        }
        completed
    }
}

impl Simulation for PlayWorld {
    fn step(&mut self, commands: &[HostCommand], real_dt: Duration) -> Result<Snapshot, SimError> {
        let mut saw_play_input = false;
        let mut saw_action_ads = false;
        let mut saw_raw_space_skip = false;
        for command in commands {
            match command {
                HostCommand::Resized { width, height } => self.viewport = (*width, *height),
                HostCommand::CloseRequested => {
                    let _ = self.flush_options_best_effort();
                    if self.entered_live_play
                        && !is_front_end_menu_map(&self.map_label)
                        && let Some(bridge) = self.action_bridge.as_ref()
                    {
                        let save =
                            self.export_host_save(self.save_slot_id.unwrap_or(0), &self.map_label);
                        bridge.set_session_save(save);
                    }
                }
                HostCommand::Play(input) => {
                    saw_play_input = true;
                    if input.jump {
                        saw_raw_space_skip = true;
                    }
                    self.hear(input);
                }
                HostCommand::PlayActions(actions) => {
                    if actions.ads_held.is_some() {
                        saw_action_ads = true;
                    }
                    self.hear_actions(*actions);
                }
            }
        }
        if let Some(teleport_pose) = self
            .action_bridge
            .as_ref()
            .and_then(take_live_tune_camera_teleport)
        {
            let _ = self.apply_camera_pose_deg(teleport_pose);
        }
        if let Some(bridge) = self.action_bridge.as_ref() {
            let bridged = bridge.take();
            let mouse_cmds = bridge.take_inventory_mouse();
            let vendor_clicks = bridge.take_vendor_clicks();
            let pause_clicks = bridge.take_pause_clicks();
            let pause_hover = bridge.take_pause_hover();
            let fe_actions = bridge.take_front_end_actions();
            let fe_hover = bridge.take_front_end_hover();
            let ft_actions = bridge.take_fast_travel_actions();
            let ft_hover = bridge.take_fast_travel_hover();
            let skill_mods = bridge.take_skill_modifiers();
            if let Some((unspent, allocs)) = bridge.take_skill_allocations_from_ui() {
                self.saved_skill_points_unspent = unspent;
                self.saved_skill_allocations = allocs;
            }
            if self.fly.is_none() && self.script.is_none() {
                let modal_open = self.front_end_menu.open
                    || self.front_end_menu.intro_transition.is_playing()
                    || self.vendors.is_open()
                    || self.inventory.is_open()
                    || self.pause_menu.open
                    || self.fast_travel_menu.open
                    || self.is_quick_change_menu_open()
                    || self.is_in_respawn_cinematic();
                if self.script_ads_override.is_none() {
                    if modal_open {
                        self.ads_held = false;
                    } else if !saw_action_ads {
                        self.ads_held = bridge.is_ads_held();
                    }
                }
                if modal_open {
                    self.interact_held = false;
                } else if !saw_play_input {
                    self.interact_held = bridge.is_interact_held();
                } else {
                    self.interact_held = self.interact_held || bridge.is_interact_held();
                }
                let crouch_req = !modal_open
                    && !self.vehicles.is_driving()
                    && self.host_down.phase() == DownPhase::Alive
                    && bridge.crouch_wanted();
                let stand_clear = self.mover.has_stand_clearance(&self.world);
                self.mover.set_crouch_requested(crouch_req, stand_clear);
            }
            if bridged.any() {
                self.hear_actions(bridged);
            }
            if !mouse_cmds.is_empty() && self.fly.is_none() && self.script.is_none() {
                self.pending_inv_mouse.extend(mouse_cmds);
            }
            if !vendor_clicks.is_empty() && self.fly.is_none() {
                self.pending_vendor_clicks.extend(vendor_clicks);
            }
            if !pause_clicks.is_empty() && self.fly.is_none() {
                self.pending_pause_clicks.extend(pause_clicks);
            }
            if !fe_actions.is_empty() && self.fly.is_none() {
                self.pending_front_end_actions.extend(fe_actions);
            }
            if let Some(hover_idx) = fe_hover && self.fly.is_none() {
                if self.front_end_menu.open {
                    if self.front_end_menu.page == FrontEndPage::Options {
                        if hover_idx < self.pause_options_menu.row_count() {
                            self.pause_options_menu.selected = hover_idx;
                        }
                    } else if hover_idx < self.front_end_menu.entry_count()
                        && !self.front_end_menu.is_entry_disabled(hover_idx)
                    {
                        self.front_end_menu.selected_index = hover_idx;
                    }
                } else if self.pause_menu.open
                    && self.pause_options_open
                    && hover_idx < self.pause_options_menu.row_count()
                {
                    self.pause_options_menu.selected = hover_idx;
                }
            }
            if let Some(hover_idx) = pause_hover
                && self.pause_menu.open
                && !self.pause_options_open
                && self.fly.is_none()
                && hover_idx < self.pause_menu.entries.len()
            {
                self.pause_menu.selected = hover_idx;
            }
            if !ft_actions.is_empty() && self.fly.is_none() {
                self.pending_fast_travel_actions.extend(ft_actions);
            }
            if let Some(hover_idx) = ft_hover
                && self.fast_travel_menu.open
                && self.fly.is_none()
            {
                let vis_len = self.fast_travel_menu.locations.len();
                if hover_idx < vis_len {
                    self.fast_travel_menu.selected = hover_idx;
                }
            }
            if let Some(mods) = skill_mods {
                self.last_synced_skill_allocations = self.saved_skill_allocations.clone();
                self.apply_skill_modifiers(mods);
            }
        }
        // Automatically synchronize `LiveMayaSkillModifiers` whenever `saved_skill_allocations`
        // changed via save-load (`import_host_save`), UI spend, or respec without clobbering
        // direct `apply_skill_modifiers(...)` overrides when allocations are unchanged (Wave 6).
        if self.saved_skill_allocations != self.last_synced_skill_allocations {
            let _ = self.sync_skill_modifiers_from_allocations();
        }
        self.poll_pending_gameplay_world();
        let dt = step_seconds();
        self.sim_time = self.sim_time.saturating_add(real_dt);
        self.accumulator += real_dt.as_secs_f64();
        let mut taken = 0u32;
        let shots_before = self.stats.borrow().shots.len();
        let mut frame_arms_action: Option<ArmsAction> = None;
        let mut starter_pistol_granted_this_step = false;
        let mut frame_diagnostics: Vec<GameplayStop> = Vec::new();
        let mut frame_shot_vfx: Vec<ShotVfxEvent> = Vec::new();
        let mut frame_projectile_visuals = ProjectileVisualFrame::default();
        let mut frame_door_updates: Vec<DoorTransformUpdate> = Vec::new();
        let mut frame_door_audio_cues: Vec<DoorAudioCue> = Vec::new();
        let mut frame_world_audio_cues: Vec<WorldAudioCue> = Vec::new();
        let mut frame_loot_updates: Vec<LootTransformUpdate> = Vec::new();
        let mut frame_status_menu_actions: Vec<StatusMenuAction> = Vec::new();
        let mut ec_accum = EarlyCampaignFrameAccum::default();
        let mut early_campaign_dirty_after_step = false;
        let mut pending_qc_actions = if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.take_quick_change_actions()
        } else {
            Vec::new()
        };
        while self.accumulator >= dt && taken < MAX_STEPS_PER_FRAME && !self.finished() {
            let Some((segment, mut input)) = self.next_input() else { break };
            // Segments the cursor passed without a tick end where the previous one did.
            if let Some(segment) = segment {
                self.report_segments_before(segment);
            }
            let (mut actions, mut slot_cycle) = self.step_actions(segment);
            let mut held = self.trigger(segment);
            let ui_nav = std::mem::take(&mut self.ui_nav_latched).saturating_add(actions.inv_nav);
            let ui_nav_x = std::mem::take(&mut self.ui_nav_x_latched);
            let ui_tab_toggle = std::mem::take(&mut self.ui_tab_toggle_latched);
            let ui_confirm = std::mem::take(&mut self.ui_confirm_latched) || actions.inv_equip;
            let ui_cancel = std::mem::take(&mut self.ui_cancel_latched);
            let ui_inventory_toggle =
                std::mem::take(&mut self.ui_inventory_toggle_latched) || actions.inventory_toggle;
            let ui_panel_switch = std::mem::take(&mut self.ui_panel_switch_latched);
            let ui_panel_dir = actions.inv_panel_dir;
            let ui_compare = std::mem::take(&mut self.ui_compare_latched) || actions.inv_compare;
            let ui_sort = std::mem::take(&mut self.ui_sort_latched).saturating_add(actions.inv_sort);
            let ui_drop = std::mem::take(&mut self.ui_drop_latched);
            let ui_unequip = std::mem::take(&mut self.ui_unequip_latched) || actions.inv_unequip;
            let ui_inspect = std::mem::take(&mut self.ui_inspect_latched) || actions.inv_inspect;
            let ui_zoom = std::mem::take(&mut self.ui_zoom_latched);
            let ui_mark_fav = std::mem::take(&mut self.ui_mark_fav_latched);
            let ui_mark_junk = std::mem::take(&mut self.ui_mark_junk_latched);
            let ui_status_tab_hotkey = self.ui_status_tab_hotkey_latched.take();
            let ui_status_tab_cycle = std::mem::take(&mut self.ui_status_tab_cycle_latched);
            let ui_skill_confirm = std::mem::take(&mut self.ui_skill_confirm_latched);
            let ui_skill_overview = std::mem::take(&mut self.ui_skill_overview_latched);
            let script_status_tab = actions.status_tab;
            let script_skill_spend = actions.skill_spend;
            let script_skill_respec = actions.skill_respec;
            let script_skill_overview = actions.skill_overview;
            let script_skill_tree = actions.skill_tree;
            let script_skill_cursor = actions.skill_cursor;
            let inv_mouse_cmds = std::mem::take(&mut self.pending_inv_mouse);
            let vendor_clicks = std::mem::take(&mut self.pending_vendor_clicks);
            let pause_clicks = std::mem::take(&mut self.pending_pause_clicks);
            let fe_actions = std::mem::take(&mut self.pending_front_end_actions);
            let ft_actions = std::mem::take(&mut self.pending_fast_travel_actions);

            // Interaction priority #-2: active non-blocking New Game intro-video handoff pauses
            // menu & world simulation cleanly, honors instant `[Esc]` / `[Space]` / `[Enter]` skip,
            // and transitions cleanly into `Glacial_P` gameplay upon skip or natural end
            // (**UNVERIFIED** host flow bridge).
            if self.front_end_menu.intro_transition.is_playing() && self.fly.is_none() {
                self.cancel_sprint_immediately();
                self.held = PlayInput::default();
                let skip_key = if ui_cancel {
                    Some(IntroVideoSkipKey::Escape)
                } else if ui_confirm || ui_skill_confirm {
                    Some(IntroVideoSkipKey::Enter)
                } else if saw_raw_space_skip || self.jump || input.jump {
                    Some(IntroVideoSkipKey::Space)
                } else {
                    None
                };
                saw_raw_space_skip = false;
                self.jump = false;
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.grenade_throw_latched = false;
                self.melee_latched = false;
                self.interact_held = false;
                self.reset_hold_interact();
                if let Some(key) = skip_key {
                    let _ = self.handle_intro_video_skip_key(key);
                } else {
                    let _ = self.advance_intro_video_transition(DEFAULT_STEP_SECONDS);
                }
                self.accumulator -= dt;
                taken += 1;
                if let (Some(segment), Some(cursor)) = (segment, &self.script)
                    && cursor.at_segment_end()
                {
                    self.report_segments_before(segment.saturating_add(1));
                }
                continue;
            }

            if actions.front_end_open && self.fly.is_none() {
                self.pause_menu.open = false;
                self.fast_travel_menu.open = false;
                if self.vendors.is_open() {
                    let _ = self.vendors.close();
                }
                if self.inventory.is_open() {
                    let _ = self.inventory.close();
                }
                self.front_end_menu.open = true;
                self.front_end_menu.page = FrontEndPage::Main;
                self.front_end_menu.move_selection(0);
            }

            // Interaction priority #-1: Front-End Main Menu / Character Select (`TitleMenusClik.swf`)
            // pauses live play cleanly and routes Up/Down/W/S/Enter/Escape + mouse clicks (lane WAB-INT; UNVERIFIED).
            if self.front_end_menu.open && self.fly.is_none() {
                self.cancel_sprint_immediately();
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.grenade_throw_latched = false;
                self.melee_latched = false;
                self.interact_held = false;
                self.reset_hold_interact();
                if let Some(class) = actions.select_class {
                    self.select_vault_hunter(class);
                }
                for fe_act in fe_actions {
                    if !self.front_end_menu.open {
                        break;
                    }
                    self.execute_front_end_action(fe_act);
                }
                if self.front_end_menu.open {
                    let mut loaded_character_this_tick = false;
                    if let Some(loaded_entry) = self
                        .action_bridge
                        .as_ref()
                        .and_then(take_loaded_character_selection)
                    {
                        self.apply_loaded_character_entry(loaded_entry);
                        loaded_character_this_tick = true;
                    }
                    let load_char_owns_input = self.front_end_menu.page
                        == FrontEndPage::SelectCharacter
                        && self
                            .action_bridge
                            .as_ref()
                            .is_some_and(is_load_character_active);
                    // Always drain queued Options actions so stale clicks cannot leak into a
                    // future Options open, and only apply them while `FrontEndPage::Options` is
                    // active.
                    let pending_opts_actions = self
                        .action_bridge
                        .as_ref()
                        .map(take_front_end_options_actions)
                        .unwrap_or_default();
                    let mut exited_options_this_tick = false;
                    if self.front_end_menu.page == FrontEndPage::Options {
                        for opt_act in pending_opts_actions {
                            match opt_act {
                                OptionsMenuAction::OptionsChanged(opts) => {
                                    let changed =
                                        opts.sanitized() != self.user_options.sanitized();
                                    self.apply_user_options(opts);
                                    if changed {
                                        self.pause_options_menu.mark_persist_dirty();
                                    }
                                }
                                OptionsMenuAction::SwitchedCategory(cat) => {
                                    self.pause_options_menu.set_category(cat);
                                }
                                OptionsMenuAction::Back => {
                                    let _ = self.flush_options_best_effort();
                                    if let Some(act) = self.front_end_menu.back() {
                                        self.execute_front_end_action(act);
                                        exited_options_this_tick = true;
                                        break;
                                    }
                                }
                            }
                        }
                    }

                    if exited_options_this_tick || loaded_character_this_tick || load_char_owns_input
                    {
                        // Do not fall through into Main Menu / TitleMenusClik keyboard navigation
                        // on the tick Options or LoadCharacter closed, or while Track 1's
                        // `LoadCharacterMovieStage` owns keyboard/mouse input.
                    } else if self.front_end_menu.page == FrontEndPage::Options {
                        if ui_cancel {
                            let _ = self.flush_options_best_effort();
                            if let Some(act) = self.front_end_menu.back() {
                                self.execute_front_end_action(act);
                            }
                        } else {
                            if (ui_tab_toggle && ui_nav_x == 0) || ui_sort != 0 {
                                let delta = if ui_sort != 0 { ui_sort } else { 1 };
                                let _ = self.pause_options_menu.cycle_category(delta);
                            }
                            if ui_nav != 0 {
                                let key = if ui_nav < 0 {
                                    PauseMenuKey::Up
                                } else {
                                    PauseMenuKey::Down
                                };
                                for _ in 0..ui_nav.unsigned_abs().min(4) {
                                    let _ = self.pause_options_menu.handle_key_input(key);
                                }
                            }
                            if ui_nav_x != 0 {
                                let key = if ui_nav_x < 0 {
                                    PauseMenuKey::Left
                                } else {
                                    PauseMenuKey::Right
                                };
                                for _ in 0..ui_nav_x.unsigned_abs().min(4) {
                                    let _ = self.pause_options_menu.handle_key_input(key);
                                }
                            }
                            if (ui_confirm || ui_skill_confirm)
                                && matches!(
                                    self.pause_options_menu.handle_key_input(PauseMenuKey::Enter),
                                    Some(OptionsMenuAction::Back)
                                )
                            {
                                let _ = self.flush_options_best_effort();
                                if let Some(act) = self.front_end_menu.back() {
                                    self.execute_front_end_action(act);
                                }
                            }
                            if let Some(changed) = self.pause_options_menu.take_options_changed() {
                                self.apply_user_options(changed);
                            }
                            if self.front_end_menu.page == FrontEndPage::Options {
                                self.front_end_menu.selected_index =
                                    self.pause_options_menu.selected;
                            }
                        }
                    } else if ui_cancel {
                        if let Some(act) = self.front_end_menu.back() {
                            self.execute_front_end_action(act);
                        }
                    } else if self.front_end_menu.page == FrontEndPage::Main && ui_compare {
                        self.execute_front_end_action(FrontEndMenuAction::OpenSelectCharacter);
                    } else {
                        if ui_nav != 0 {
                            self.front_end_menu.move_selection(ui_nav);
                        }
                        if (ui_confirm || ui_skill_confirm)
                            && let Some(act) = self.front_end_menu.activate_selected()
                        {
                            self.execute_front_end_action(act);
                        }
                    }
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        let published_opts = if self.front_end_menu.open
                            && self.front_end_menu.page == FrontEndPage::Options
                        {
                            Some(self.pause_options_menu.clone())
                        } else {
                            None
                        };
                        publish_front_end_options_menu(bridge, published_opts);
                    }
                    let (orbit_dyaw, orbit_dpitch) = self
                        .action_bridge
                        .as_ref()
                        .map(take_menumap_orbit_delta)
                        .unwrap_or((0.0, 0.0));
                    if let Some(rig) = self.menumap_camera_rig.as_mut() {
                        if orbit_dyaw.abs() > 1e-4 || orbit_dpitch.abs() > 1e-4 {
                            rig.apply_manual_orbit(orbit_dyaw, orbit_dpitch);
                        }
                        let target_view = match self.front_end_menu.page {
                            FrontEndPage::Main
                            | FrontEndPage::NetworkOptions
                            | FrontEndPage::Extras
                            | FrontEndPage::Mods => rerez_maya::MenumapCameraView::TitleMain,
                            FrontEndPage::SelectCharacter => {
                                rerez_maya::MenumapCameraView::CharacterSelect
                            }
                            FrontEndPage::Options => rerez_maya::MenumapCameraView::Options,
                        };
                        rig.set_view(target_view);
                        let _ = rig.advance(DEFAULT_STEP_SECONDS);
                    }
                }
                self.accumulator -= dt;
                taken += 1;
                if let (Some(segment), Some(cursor)) = (segment, &self.script)
                    && cursor.at_segment_end()
                {
                    self.report_segments_before(segment.saturating_add(1));
                }
                continue;
            }

            // Drain any pending Pause -> Options edits made directly via `pause_options_menu_mut`
            // so FOV, 4-bus audio, and input sensitivity/invert-Y/toggles stay live. When menus
            // are closed, flush any dirty changes once cleanly without per-frame disk spam.
            if let Some(changed) = self.pause_options_menu.take_options_changed() {
                self.apply_user_options(changed);
                if !self.pause_menu.open && !self.front_end_menu.open {
                    let _ = self.flush_options_best_effort();
                }
            }

            // Interaction priority #0: Pause Menu pauses combat, movement, and FFYL stepping cleanly
            // while still consuming Escape/W/S/Up/Down/Enter/Space/clicks and scripted `pause` toggles.
            if self.pause_menu.open && self.fly.is_none() {
                self.cancel_sprint_immediately();
                self.held = PlayInput::default();
                self.jump = false;
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.grenade_throw_latched = false;
                self.melee_latched = false;
                self.interact_held = false;
                self.reset_hold_interact();
                if self.pause_options_open {
                    let mouse_opts_actions = self
                        .action_bridge
                        .as_ref()
                        .map(take_front_end_options_actions)
                        .unwrap_or_default();
                    let mut closed_by_click = false;
                    for act in mouse_opts_actions {
                        match act {
                            OptionsMenuAction::SwitchedCategory(cat) => {
                                self.pause_options_menu.set_category(cat);
                            }
                            OptionsMenuAction::OptionsChanged(changed) => {
                                let mutated =
                                    changed.sanitized() != self.user_options.sanitized();
                                self.apply_user_options(changed);
                                if mutated {
                                    self.pause_options_menu.mark_persist_dirty();
                                }
                            }
                            OptionsMenuAction::Back => {
                                let _ = self.flush_options_best_effort();
                                self.close_pause_options();
                                closed_by_click = true;
                            }
                        }
                    }
                    if closed_by_click {
                        // Already closed via mouse click on BACK.
                    } else if ui_cancel || actions.pause_toggle {
                        let _ = self.flush_options_best_effort();
                        self.close_pause_options();
                    } else {
                        if (ui_tab_toggle && ui_nav_x == 0) || ui_sort != 0 {
                            let delta = if ui_sort != 0 { ui_sort } else { 1 };
                            let _ = self.pause_options_menu.cycle_category(delta);
                        }
                        if ui_nav != 0 {
                            let key = if ui_nav < 0 {
                                PauseMenuKey::Up
                            } else {
                                PauseMenuKey::Down
                            };
                            for _ in 0..ui_nav.unsigned_abs().min(4) {
                                let _ = self.pause_options_menu.handle_key_input(key);
                            }
                        }
                        if ui_nav_x != 0 {
                            let key = if ui_nav_x < 0 {
                                PauseMenuKey::Left
                            } else {
                                PauseMenuKey::Right
                            };
                            for _ in 0..ui_nav_x.unsigned_abs().min(4) {
                                let _ = self.pause_options_menu.handle_key_input(key);
                            }
                        }
                        if (ui_confirm || ui_skill_confirm)
                            && matches!(
                                self.pause_options_menu.handle_key_input(PauseMenuKey::Enter),
                                Some(OptionsMenuAction::Back)
                            )
                        {
                            let _ = self.flush_options_best_effort();
                            self.close_pause_options();
                        }
                        if let Some(changed) = self.pause_options_menu.take_options_changed() {
                            self.apply_user_options(changed);
                        }
                        if self.pause_options_open {
                            self.refresh_pause_options_status_note();
                        }
                    }
                } else if ui_cancel || actions.pause_toggle {
                    let _ = self.flush_options_best_effort();
                    self.handle_pause_action(PauseMenuAction::Resume);
                } else {
                    if ui_nav != 0 {
                        self.pause_menu.move_selection(ui_nav);
                    }
                    let mut clicked_action = None;
                    for idx in pause_clicks {
                        if idx < self.pause_menu.entries.len() {
                            self.pause_menu.selected = idx;
                            clicked_action = self.pause_menu.activate_selected();
                        }
                    }
                    if let Some(act) = clicked_action {
                        if !matches!(act, PauseMenuAction::ToggleOptionsHint) {
                            let _ = self.flush_options_best_effort();
                        }
                        self.handle_pause_action(act);
                    } else if (ui_confirm || ui_skill_confirm)
                        && let Some(act) = self.pause_menu.activate_selected()
                    {
                        if !matches!(act, PauseMenuAction::ToggleOptionsHint) {
                            let _ = self.flush_options_best_effort();
                        }
                        self.handle_pause_action(act);
                    }
                }
                self.accumulator -= dt;
                taken += 1;
                if let (Some(segment), Some(cursor)) = (segment, &self.script)
                    && cursor.at_segment_end()
                {
                    self.report_segments_before(segment.saturating_add(1));
                }
                continue;
            }

            if actions.vendor_open_health && self.fly.is_none() {
                self.open_nearest_vendor_of_kind(
                    ow_mission::vendors::ShopKind::Health,
                    &mut frame_world_audio_cues,
                );
            } else if actions.vendor_open_weapons && self.fly.is_none() {
                self.open_nearest_vendor_of_kind(
                    ow_mission::vendors::ShopKind::Weapons,
                    &mut frame_world_audio_cues,
                );
            } else if actions.vendor_open && self.fly.is_none() {
                self.open_nearest_vendor(&mut frame_world_audio_cues);
            }
            if let Some(vtab) = actions.vendor_tab
                && self.vendors.is_open()
            {
                let target = match vtab {
                    VendorMovieTab::Buy => VendorPage::Buy,
                    VendorMovieTab::BuyBack => VendorPage::BuyBack,
                    VendorMovieTab::Sell => VendorPage::Sell,
                };
                self.vendors.set_page(target);
            }

            if let Some((_, rem)) = self.status_toast.as_mut() {
                *rem -= DEFAULT_STEP_SECONDS;
                if !rem.is_finite() || *rem <= 0.0 {
                    self.status_toast = None;
                }
            }
            if let Some(sub) = self.dialog_subtitle.as_mut() {
                sub.remaining_sec -= DEFAULT_STEP_SECONDS;
                if !sub.remaining_sec.is_finite() || sub.remaining_sec <= 0.0 {
                    self.dialog_subtitle = self
                        .dialog_subtitle_queue
                        .pop_front()
                        .map(|(sp, ln, dur)| DialogSubtitleView::new(sp, ln, dur));
                }
            } else if let Some((sp, ln, dur)) = self.dialog_subtitle_queue.pop_front() {
                self.dialog_subtitle = Some(DialogSubtitleView::new(sp, ln, dur));
            }

            self.inventory.step(DEFAULT_STEP_SECONDS);
            let _ = self.tick_quick_change_death_guard();
            if let Some((_, rem)) = self.turn_in_hud_bootup_override.as_mut() {
                *rem -= DEFAULT_STEP_SECONDS;
                if !rem.is_finite() || *rem <= 0.0 {
                    self.turn_in_hud_bootup_override = None;
                }
            }

            // Interaction priority #1a0: Real BL2 Mission Turn-In / Accept modal (`UI_Mission.MissionInterface`,
            // Wave 6 W6-11 / W6-9).
            let mission_turn_in_was_open =
                self.mission_turn_in.borrow().is_open() && self.fly.is_none();
            if mission_turn_in_was_open {
                input = MoveInput::default();
                held = false;
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.interact_held = false;
                self.reset_hold_interact();
                actions.reload = false;
                actions.slot_select = None;
                slot_cycle = 0;

                if ui_nav != 0 {
                    let delta = ui_nav.saturating_mul(crate::missions_movie::MISSION_DESC_SCROLL_STEP);
                    let _ = self.mission_turn_in.borrow_mut().on_scroll(delta);
                }
                if ui_sort != 0 {
                    let delta = ui_sort.saturating_mul(crate::missions_movie::MISSION_DESC_SCROLL_STEP);
                    let _ = self.mission_turn_in.borrow_mut().on_scroll(delta);
                }
                if ui_inspect || actions.phaselock {
                    let _ = self.mission_turn_in.borrow_mut().on_inspect();
                }
                let modal_action = if ui_confirm || ui_skill_confirm {
                    self.mission_turn_in.borrow_mut().on_confirm()
                } else if ui_cancel {
                    // Escape cancels Page 1 (`ReviewTurnIn`), and is strictly a no-op on Page 2
                    // (`RewardsConfirm`) per `ORACLE-LIVE-2` `mission_turnin_truth.json`.
                    self.mission_turn_in.borrow_mut().on_cancel()
                } else {
                    crate::missions_movie::MissionTurnInAction::None
                };
                match modal_action {
                    crate::missions_movie::MissionTurnInAction::AdvanceToRewards => {
                        self.push_audio_cue(PlayAudioCue::MissionComplete);
                    }
                    crate::missions_movie::MissionTurnInAction::AcceptAndComplete => {
                        if let Some(pending) = self.pending_mission_turn_in.take() {
                            self.commit_pending_mission_turn_in(
                                pending,
                                &mut frame_arms_action,
                                &mut starter_pistol_granted_this_step,
                                &mut early_campaign_dirty_after_step,
                            );
                        }
                    }
                    crate::missions_movie::MissionTurnInAction::Cancel => {
                        self.pending_mission_turn_in = None;
                    }
                    crate::missions_movie::MissionTurnInAction::InspectReward
                    | crate::missions_movie::MissionTurnInAction::None => {}
                }
                actions.interact = false;
                actions.phaselock = false;
            }

            // Interaction priority #1a: Fast Travel Station modal (`UI_FastTravelStation`).
            let fast_travel_was_open =
                !mission_turn_in_was_open && self.fast_travel_menu.open && self.fly.is_none();
            if fast_travel_was_open {
                input = MoveInput::default();
                held = false;
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.interact_held = false;
                self.reset_hold_interact();
                actions.reload = false;
                actions.phaselock = false;
                actions.slot_select = None;
                slot_cycle = 0;

                for ft_act in ft_actions {
                    if !self.fast_travel_menu.open {
                        break;
                    }
                    self.execute_fast_travel_action(ft_act);
                }
                if self.fast_travel_menu.open {
                    if ui_cancel || ui_inventory_toggle {
                        self.execute_fast_travel_action(FastTravelAction::Close);
                    } else {
                        if ui_nav != 0 {
                            self.fast_travel_menu.move_selection(ui_nav);
                        }
                        if ui_skill_overview || ui_drop || ui_sort != 0 {
                            let _ = self.fast_travel_menu.cycle_sort_mode();
                        }
                        if (ui_confirm || actions.interact)
                            && let Some(act) = self.fast_travel_menu.activate_selected()
                        {
                            self.execute_fast_travel_action(act);
                        }
                    }
                }
                actions.interact = false;
            }

            // Interaction priority #1a1: Live Quick-Change Station modal (`#1497` / Wave 36; UNVERIFIED).
            let quick_change_was_open = !mission_turn_in_was_open
                && !fast_travel_was_open
                && self.is_quick_change_menu_open()
                && self.fly.is_none();
            if quick_change_was_open {
                let qc_respec_key = actions.reload || ui_skill_overview;
                input = MoveInput::default();
                held = false;
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.interact_held = false;
                self.reset_hold_interact();
                actions.reload = false;
                actions.phaselock = false;
                actions.slot_select = None;
                slot_cycle = 0;

                for qc_act in std::mem::take(&mut pending_qc_actions) {
                    if !self.is_quick_change_menu_open() {
                        break;
                    }
                    let _ = self.execute_quick_change_action(qc_act);
                }
                if self.is_quick_change_menu_open() {
                    if ui_cancel {
                        let _ = self.handle_quick_change_escape();
                    } else if let Some(view) = self.quick_change_menu_view()
                        && let Some(routed) = InputCollector::route_quick_change_modal_inputs(
                            view.active_tab,
                            view.respec_confirm_pending,
                            ui_nav,
                            ui_nav_x,
                            ui_tab_toggle,
                            ui_status_tab_cycle,
                            ui_confirm,
                            false,
                            actions.interact,
                            qc_respec_key,
                            ui_unequip,
                        )
                    {
                        let _ = self.execute_quick_change_action(routed);
                    }
                }
                actions.interact = false;
            } else {
                pending_qc_actions.clear();
            }

            // Interaction priority #1: when the interactive vendor menu is open, pause movement/mouselook/firing
            // and consume W/S/Up/Down, Tab/A/D/Left/Right, Enter/E, mouse clicks, and Esc exclusively for the shop!
            let vendor_was_open = !mission_turn_in_was_open
                && !fast_travel_was_open
                && !quick_change_was_open
                && self.vendors.is_open()
                && self.fly.is_none();
            if vendor_was_open {
                let vendor_refill_all_pressed = actions.reload;
                input = MoveInput::default();
                held = false;
                actions.reload = false;
                actions.phaselock = false;
                actions.slot_select = None;
                slot_cycle = 0;

                if ui_cancel {
                    if let Some(cue) = self.vendors.close() {
                        frame_world_audio_cues.push(cue);
                    }
                    self.black_market_toast = None;
                } else {
                    let is_black_market = self.is_open_vendor_black_market();
                    let bm_len = self.black_market.rows.len();
                    let sell_len = self.loadout.as_ref().map_or(0, PlayLoadout::len) + self.inventory.used();
                    for click in vendor_clicks {
                        if !self.vendors.is_open() {
                            break;
                        }
                        match click {
                            VendorClickAction::Close => {
                                if let Some(cue) = self.vendors.close() {
                                    frame_world_audio_cues.push(cue);
                                }
                                self.black_market_toast = None;
                            }
                            VendorClickAction::SelectTab(tab) => {
                                if !is_black_market {
                                    let target = match tab {
                                        VendorMovieTab::Buy => VendorPage::Buy,
                                        VendorMovieTab::BuyBack => VendorPage::BuyBack,
                                        VendorMovieTab::Sell => VendorPage::Sell,
                                    };
                                    self.vendors.set_page(target);
                                }
                            }
                            VendorClickAction::SelectRow(row_idx) => {
                                if is_black_market {
                                    let clamped = row_idx.min(bm_len.saturating_sub(1));
                                    if self.black_market_selected_index == clamped {
                                        self.confirm_open_vendor(
                                            &mut frame_world_audio_cues,
                                            &mut frame_arms_action,
                                        );
                                    } else {
                                        self.black_market_selected_index = clamped;
                                        self.black_market_toast = None;
                                    }
                                } else if self.vendors.selected_index() == row_idx {
                                    self.confirm_open_vendor(
                                        &mut frame_world_audio_cues,
                                        &mut frame_arms_action,
                                    );
                                } else {
                                    let delta = (row_idx as i32)
                                        .saturating_sub(self.vendors.selected_index() as i32);
                                    self.vendors.move_selection(delta, sell_len);
                                }
                            }
                            VendorClickAction::SelectFeatured => {
                                if !is_black_market
                                    && self.vendors.page() == VendorPage::Buy
                                    && let Some(feat_idx) = self
                                        .vendors
                                        .open_machine_index()
                                        .and_then(|mi| self.vendors.machines().get(mi))
                                        .and_then(|m| m.stock.iter().position(|it| it.featured))
                                {
                                    if self.vendors.selected_index() == feat_idx {
                                        self.confirm_open_vendor(
                                            &mut frame_world_audio_cues,
                                            &mut frame_arms_action,
                                        );
                                    } else {
                                        let delta = (feat_idx as i32)
                                            .saturating_sub(self.vendors.selected_index() as i32);
                                        self.vendors.move_selection(delta, sell_len);
                                    }
                                }
                            }
                        }
                    }
                    if self.vendors.is_open() {
                        if ui_tab_toggle && !is_black_market {
                            let delta = if ui_nav_x < 0 { -1 } else { 1 };
                            self.vendors.cycle_tab(delta);
                        }
                        if ui_nav != 0 {
                            if is_black_market && bm_len > 0 {
                                let next = (self.black_market_selected_index as i32 + ui_nav)
                                    .rem_euclid(bm_len as i32)
                                    as usize;
                                self.black_market_selected_index = next;
                                self.black_market_toast = None;
                            } else {
                                self.vendors.move_selection(ui_nav, sell_len);
                            }
                        }
                        if ui_confirm || actions.interact {
                            self.confirm_open_vendor(
                                &mut frame_world_audio_cues,
                                &mut frame_arms_action,
                            );
                        } else if ui_unequip && !is_black_market {
                            let _ = self.handle_vendor_sell_trash_key();
                        } else if vendor_refill_all_pressed
                            && !is_black_market
                            && self.vendors.page() == crate::vendors::VendorPage::Buy
                        {
                            let _ = self.refill_all_open_vendor_ammo(&mut frame_world_audio_cues);
                        }
                    }
                }
                actions.interact = false;
            }

            // Ensure early_campaign is initialized BEFORE the pre-ECHO menu gate so Frame 1
            // on fresh Glacial_P always blocks ECHO hotkeys (`Tab`/`I`/`K`/`M`/`L`/`B`) until `hud_booted`.
            self.ensure_early_campaign_initialized();
            // Interaction priority #1b: StatusMenu multi-tab & Inventory ECHO menu (mutually exclusive with Vendor, Fast Travel & Respawn cinematics).
            // Pre-ECHO menu gate: block Echo menu hotkeys (`Tab`/`I`/`K`/`M`/`L`/`B`) until `hud_booted`!
            let echo_hud_booted = self
                .early_campaign
                .as_ref()
                .map_or(true, |ec| ec.is_hud_booted());
            let mut inventory_was_open = false;
            if !fast_travel_was_open
                && !quick_change_was_open
                && !vendor_was_open
                && self.fly.is_none()
                && !self.is_in_respawn_cinematic()
            {
                let mut toggled_this_step = false;
                if let Some(target_tab) = script_status_tab {
                    if !self.inventory.is_open() {
                        toggled_this_step = true;
                        let active_slot = self.loadout.as_ref().map(PlayLoadout::active_index);
                        if let Some(cue) = self.inventory.open(active_slot) {
                            frame_world_audio_cues.push(cue);
                        }
                        self.fire = false;
                        self.fire_latched = false;
                        self.turn = (0, 0);
                    }
                    if !target_tab.is_inventory() {
                        self.inventory.close_inspect();
                    }
                    self.active_status_tab = target_tab;
                    frame_status_menu_actions.push(StatusMenuAction::SetTab(target_tab));
                } else if ui_inventory_toggle && (echo_hud_booted || self.inventory.is_open()) {
                    toggled_this_step = true;
                    let active_slot = self.loadout.as_ref().map(PlayLoadout::active_index);
                    let was_open = self.inventory.is_open();
                    let cue = self.inventory.toggle(active_slot);
                    if let Some(cue) = cue {
                        frame_world_audio_cues.push(cue);
                    }
                    if !was_open && self.inventory.is_open() {
                        // Opening from closed via Tab/I always resets active tab to Inventory.
                        self.active_status_tab = StatusMenuTab::Inventory;
                        frame_status_menu_actions.push(StatusMenuAction::SetTab(StatusMenuTab::Inventory));
                    }
                    self.fire = false;
                    self.fire_latched = false;
                    self.turn = (0, 0);
                } else if let Some(target_tab) = ui_status_tab_hotkey
                    && (echo_hud_booted || self.inventory.is_open())
                {
                    toggled_this_step = true;
                    let active_slot = self.loadout.as_ref().map(PlayLoadout::active_index);
                    if !self.inventory.is_open() {
                        if let Some(cue) = self.inventory.open(active_slot) {
                            frame_world_audio_cues.push(cue);
                        }
                        if !target_tab.is_inventory() {
                            self.inventory.close_inspect();
                        }
                        self.active_status_tab = target_tab;
                        frame_status_menu_actions.push(StatusMenuAction::SetTab(target_tab));
                    } else if self.active_status_tab == target_tab {
                        if let Some(cue) = self.inventory.close() {
                            frame_world_audio_cues.push(cue);
                        }
                    } else {
                        if !target_tab.is_inventory() {
                            self.inventory.close_inspect();
                        }
                        self.active_status_tab = target_tab;
                        frame_status_menu_actions.push(StatusMenuAction::SetTab(target_tab));
                    }
                    self.fire = false;
                    self.fire_latched = false;
                    self.turn = (0, 0);
                }

                if self.inventory.is_open() {
                    inventory_was_open = true;
                    input = MoveInput::default();
                    held = false;
                    self.fire = false;
                    self.fire_latched = false;
                    let reload_pressed = actions.reload;
                    actions.reload = false;
                    let inspect_pressed = ui_inspect || actions.phaselock;
                    actions.phaselock = false;
                    actions.slot_select = None;
                    slot_cycle = 0;

                    if !toggled_this_step {
                        // Process typed mouse interaction commands first (top-bar tab clicks & close work on any tab;
                        // Inventory cell hover/click/drag-drop/scroll/inspect run ONLY while on StatusMenuTab::Inventory).
                        for cmd in inv_mouse_cmds {
                            if !self.inventory.is_open() {
                                break;
                            }
                            match cmd {
                                InventoryMouseCommand::SelectStatusTab(tab) => {
                                    if !tab.is_inventory() {
                                        self.inventory.close_inspect();
                                    }
                                    self.active_status_tab = tab;
                                    frame_status_menu_actions.push(StatusMenuAction::SetTab(tab));
                                }
                                InventoryMouseCommand::Close => {
                                    if let Some(cue) = self.inventory.close() {
                                        frame_world_audio_cues.push(cue);
                                    }
                                }
                                _ if !self.active_status_tab.is_inventory() => {}
                                InventoryMouseCommand::HoverEquipped(slot) => {
                                    self.inventory.hover_equipped(slot);
                                }
                                InventoryMouseCommand::HoverBackpackRow(row) => {
                                    self.inventory.hover_backpack_row(row);
                                }
                                InventoryMouseCommand::ClickEquipped { slot, double_click } => {
                                    let outcome = self.inventory.click_equipped(
                                        slot,
                                        double_click,
                                        &mut self.loadout,
                                    );
                                    self.apply_inventory_outcome(
                                        outcome,
                                        &mut frame_world_audio_cues,
                                        &mut frame_arms_action,
                                    );
                                }
                                InventoryMouseCommand::ClickBackpackRow { row_idx, double_click } => {
                                    let outcome = self.inventory.click_backpack_row(
                                        row_idx,
                                        double_click,
                                        &mut self.loadout,
                                    );
                                    self.apply_inventory_outcome(
                                        outcome,
                                        &mut frame_world_audio_cues,
                                        &mut frame_arms_action,
                                    );
                                }
                                InventoryMouseCommand::ToggleFavorite(item_id) => {
                                    self.inventory.toggle_mark_by_id(
                                        item_id,
                                        true,
                                        self.loadout.as_ref(),
                                    );
                                }
                                InventoryMouseCommand::ToggleJunk(item_id) => {
                                    self.inventory.toggle_mark_by_id(
                                        item_id,
                                        false,
                                        self.loadout.as_ref(),
                                    );
                                }
                                InventoryMouseCommand::DragDrop { source, dest } => {
                                    let outcome = self.inventory.drag_drop_transfer(
                                        source,
                                        dest,
                                        &mut self.loadout,
                                    );
                                    self.apply_inventory_outcome(
                                        outcome,
                                        &mut frame_world_audio_cues,
                                        &mut frame_arms_action,
                                    );
                                }
                                InventoryMouseCommand::ScrollBackpack(delta) => {
                                    self.inventory.scroll_backpack(delta);
                                }
                                InventoryMouseCommand::SortCycle(delta) => {
                                    self.inventory.cycle_sort(delta);
                                }
                                InventoryMouseCommand::RightClick => {
                                    if self.inventory.is_transfer_active() {
                                        if let Some(cue) = self.inventory.cancel_or_close() {
                                            frame_world_audio_cues.push(cue);
                                        }
                                    } else {
                                        self.inventory.toggle_compare();
                                    }
                                }
                                InventoryMouseCommand::InspectOrbit {
                                    dyaw_tenths,
                                    dpitch_tenths,
                                } => {
                                    self.inventory.orbit_inspect(
                                        dyaw_tenths as f32 * 0.1,
                                        dpitch_tenths as f32 * 0.1,
                                    );
                                }
                                InventoryMouseCommand::InspectZoom { delta_thousandths } => {
                                    self.inventory
                                        .zoom_inspect(delta_thousandths as f32 * 0.001);
                                }
                            }
                        }

                        if self.inventory.is_open() && ui_status_tab_cycle != 0 {
                            let next_tab = self.active_status_tab.cycle(ui_status_tab_cycle as isize);
                            if next_tab != self.active_status_tab {
                                if !next_tab.is_inventory() {
                                    self.inventory.close_inspect();
                                }
                                self.active_status_tab = next_tab;
                                frame_status_menu_actions.push(StatusMenuAction::SetTab(next_tab));
                            }
                        }

                        if self.inventory.is_open() {
                            if ui_cancel {
                                let cue = if self.active_status_tab.is_inventory() {
                                    self.inventory.cancel_or_close()
                                } else {
                                    self.inventory.close()
                                };
                                if let Some(cue) = cue {
                                    frame_world_audio_cues.push(cue);
                                }
                            } else if self.active_status_tab.is_inventory() {
                                let lo_len = self.loadout.as_ref().map_or(0, PlayLoadout::len);
                                let active_slot = self.loadout.as_ref().map(PlayLoadout::active_index);
                                if inspect_pressed {
                                    self.inventory.toggle_inspect(self.loadout.as_ref());
                                } else if self.inventory.inspect_open {
                                    // Interactive 3D Inspect mode keyboard orbit (WASD / Arrows) + zoom (+/-) + scripted orbit.
                                    let script_yaw = actions.inv_orbit_yaw_deg as f32;
                                    let script_pitch = actions.inv_orbit_pitch_deg as f32;
                                    let key_yaw = ui_nav_x as f32 * 12.0;
                                    let key_pitch = ui_nav as f32 * 10.0;
                                    if (script_yaw + key_yaw).abs() > 1e-4
                                        || (script_pitch + key_pitch).abs() > 1e-4
                                    {
                                        self.inventory
                                            .orbit_inspect(script_yaw + key_yaw, script_pitch + key_pitch);
                                    }
                                    if ui_zoom != 0 {
                                        self.inventory.zoom_inspect(ui_zoom as f32 * 0.15);
                                    }
                                } else {
                                    let horiz = if ui_panel_dir != 0 { ui_panel_dir } else { ui_nav_x };
                                    if horiz < 0 {
                                        for _ in 0..horiz.unsigned_abs() {
                                            self.inventory.navigate(InventoryNavDir::Left, active_slot);
                                        }
                                    } else if horiz > 0 {
                                        for _ in 0..horiz.unsigned_abs() {
                                            self.inventory.navigate(InventoryNavDir::Right, active_slot);
                                        }
                                    } else if ui_panel_switch {
                                        self.inventory.switch_panel();
                                    }
                                    if ui_nav != 0 {
                                        let dir = if ui_nav < 0 {
                                            InventoryNavDir::Up
                                        } else {
                                            InventoryNavDir::Down
                                        };
                                        for _ in 0..ui_nav.unsigned_abs() {
                                            self.inventory.navigate(dir, active_slot);
                                        }
                                    }
                                    if ui_sort != 0 {
                                        self.inventory.cycle_sort(ui_sort);
                                    }
                                    if ui_compare {
                                        if self.inventory.is_transfer_active() {
                                            if let Some(cue) = self.inventory.cancel_or_close() {
                                                frame_world_audio_cues.push(cue);
                                            }
                                        } else {
                                            self.inventory.toggle_compare();
                                        }
                                    }
                                    if ui_mark_fav {
                                        self.inventory.cycle_mark(true, lo_len);
                                    }
                                    if ui_mark_junk {
                                        self.inventory.cycle_mark(false, lo_len);
                                    }
                                    if ui_unequip {
                                        let outcome = self.inventory.unequip_selected(&mut self.loadout);
                                        self.apply_inventory_outcome(
                                            outcome,
                                            &mut frame_world_audio_cues,
                                            &mut frame_arms_action,
                                        );
                                    }
                                    if ui_drop {
                                        let _ = self.drop_selected_inventory_item_guarded(
                                            &mut frame_world_audio_cues,
                                            &mut frame_arms_action,
                                        );
                                    }
                                    if ui_confirm || actions.interact {
                                        let outcome = self
                                            .inventory
                                            .confirm_action_for_level(&mut self.loadout, self.player_level);
                                        self.apply_inventory_outcome(
                                            outcome,
                                            &mut frame_world_audio_cues,
                                            &mut frame_arms_action,
                                        );
                                    }
                                }
                            } else if self.active_status_tab == StatusMenuTab::Skills {
                                // Maya Skills Tree keyboard navigation, allocation, and respec (never touches Inventory!).
                                if ui_nav_x != 0 {
                                    frame_status_menu_actions.push(StatusMenuAction::SkillCycleTree(
                                        ui_nav_x.clamp(-127, 127) as i8,
                                    ));
                                }
                                if ui_nav != 0 {
                                    frame_status_menu_actions.push(StatusMenuAction::SkillMoveCursor(
                                        ui_nav.clamp(-127, 127) as i8,
                                    ));
                                }
                                if ui_confirm || ui_skill_confirm {
                                    frame_status_menu_actions.push(StatusMenuAction::SkillSpend);
                                    self.push_audio_cue(PlayAudioCue::SkillSpend);
                                }
                                if reload_pressed {
                                    frame_status_menu_actions.push(StatusMenuAction::SkillRespec);
                                }
                                if ui_skill_overview {
                                    frame_status_menu_actions.push(StatusMenuAction::SkillToggleOverview);
                                }
                            } else if self.active_status_tab == StatusMenuTab::Map {
                                // Tactical Map keyboard pan, zoom (`+/-`/`PageUp`/`PageDown`), and `[Q]` legend toggle
                                // (completely isolated from Inventory & Skills).
                                if ui_nav_x != 0 || ui_nav != 0 {
                                    frame_status_menu_actions.push(StatusMenuAction::MapPan {
                                        dx: ui_nav_x.clamp(-127, 127) as i8,
                                        dy: ui_nav.clamp(-127, 127) as i8,
                                    });
                                }
                                // `+/-` (`ui_zoom`) and `PageDown`/`PageUp` (`ui_sort`) zoom Map (`map.js:124-125`).
                                let zoom_steps = ui_zoom.saturating_add(ui_sort);
                                if zoom_steps != 0 {
                                    frame_status_menu_actions.push(StatusMenuAction::MapZoom(
                                        zoom_steps.clamp(-127, 127) as i8,
                                    ));
                                }
                                if ui_nav_x != 0 || ui_nav != 0 || zoom_steps != 0 {
                                    let z = if zoom_steps > 0 {
                                        1.15
                                    } else if zoom_steps < 0 {
                                        0.85
                                    } else {
                                        1.0
                                    };
                                    let _ = self.update_echo_map_viewport(
                                        f64::from(ui_nav_x) * 32.0,
                                        f64::from(ui_nav) * 32.0,
                                        z,
                                    );
                                }
                                if ui_skill_overview {
                                    frame_status_menu_actions.push(StatusMenuAction::MapToggleLegend);
                                }
                            } else if self.active_status_tab == StatusMenuTab::MissionLog {
                                // Mission Log Up/Down selection, Enter tracking, and PageUp/PageDown description scroll.
                                if ui_nav != 0 {
                                    frame_status_menu_actions.push(StatusMenuAction::MissionMoveSelection(
                                        ui_nav.clamp(-127, 127) as i8,
                                    ));
                                }
                                if ui_confirm {
                                    frame_status_menu_actions.push(StatusMenuAction::MissionTrackSelected);
                                }
                                if ui_sort != 0 {
                                    let lines = ui_sort.saturating_mul(
                                        crate::missions_movie::MISSION_DESC_SCROLL_STEP,
                                    );
                                    frame_status_menu_actions.push(
                                        StatusMenuAction::MissionScrollDescription(
                                            lines.clamp(-127, 127) as i8,
                                        ),
                                    );
                                }
                            } else if self.active_status_tab == StatusMenuTab::BadassRank {
                                // Badass Rank `[Q]` bonus-stats toggle, Left/Right sub-panel focus toggle,
                                // and Up/Down/PageUp/PageDown Challenges list selection (Wave 2).
                                if ui_skill_overview {
                                    self.badass_rank.enabled = !self.badass_rank.enabled;
                                    self.recompute_equipped_gear_stats(true);
                                    frame_status_menu_actions.push(StatusMenuAction::BadassToggleBonusStats);
                                }
                                if ui_nav_x != 0 {
                                    frame_status_menu_actions.push(StatusMenuAction::ChallengesTogglePanel);
                                }
                                if ui_nav != 0 {
                                    frame_status_menu_actions.push(StatusMenuAction::ChallengesMoveSelection(
                                        ui_nav.clamp(-127, 127) as i8,
                                    ));
                                }
                                if ui_sort != 0 {
                                    let page_delta = ui_sort.saturating_mul(8).clamp(-127, 127) as i8;
                                    frame_status_menu_actions.push(StatusMenuAction::ChallengesMoveSelection(
                                        page_delta,
                                    ));
                                }
                            }
                        }
                    }
                    actions.interact = false;
                }

                // Explicit `--play-script` Skills Tree directives (`skill_tree`, `skill_cursor`, `skill_spend`, `skill_respec`, `skill_overview`).
                if let Some(tree_idx) = script_skill_tree {
                    frame_status_menu_actions.push(StatusMenuAction::SkillSelectTree(tree_idx));
                }
                if script_skill_cursor != 0 {
                    frame_status_menu_actions.push(StatusMenuAction::SkillMoveCursor(
                        script_skill_cursor.clamp(-127, 127) as i8,
                    ));
                }
                if script_skill_spend {
                    frame_status_menu_actions.push(StatusMenuAction::SkillSpend);
                    self.push_audio_cue(PlayAudioCue::SkillSpend);
                }
                if script_skill_respec {
                    frame_status_menu_actions.push(StatusMenuAction::SkillRespec);
                }
                if script_skill_overview {
                    frame_status_menu_actions.push(StatusMenuAction::SkillToggleOverview);
                }
            }

            // Interaction priority #1c: Escape (when neither Mission Turn-In, Fast Travel, Vendor nor Inventory/StatusMenu is open)
            // or scripted `pause` opens the Pause Menu cleanly and pauses this step!
            if !mission_turn_in_was_open
                && !fast_travel_was_open
                && !quick_change_was_open
                && !vendor_was_open
                && !inventory_was_open
                && self.fly.is_none()
                && (ui_cancel || actions.pause_toggle)
            {
                self.pause_menu.open = true;
                self.pause_menu.selected = 0;
                self.pause_menu.status_note = None;
                self.cancel_sprint_immediately();
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.grenade_throw_latched = false;
                self.melee_latched = false;
                self.interact_held = false;
                self.accumulator -= dt;
                taken += 1;
                if let (Some(segment), Some(cursor)) = (segment, &self.script)
                    && cursor.at_segment_end()
                {
                    self.report_segments_before(segment.saturating_add(1));
                }
                continue;
            }

            // Seed outdoor map encounters once at live play start on non-Sanctuary maps (lane WD-INT / WD5; UNVERIFIED).
            self.maybe_seed_outdoor_encounters();

            // Deterministic `--play-script` directives for Sanctuary Fire Mission, range targets, and HostPlayDownRuntime.
            self.apply_sanctuary_slice_script_directives(&actions);
            self.sync_host_down_constraints();

            // Advance cross-map Fast Travel blue warp tunnel (`FastTravelWarpState`, WG1) and emit
            // cross-map `MapTransitionRequest` handoff ONLY once the warp tunnel completes ramping.
            if self.fast_travel_warp.is_active() {
                self.fast_travel_warp.advance(DEFAULT_STEP_SECONDS);
                if let Some(req) = self.fast_travel_warp.take_ready_request() {
                    if !self
                        .visited_teleporters
                        .iter()
                        .any(|t| t.eq_ignore_ascii_case(&req.target_station_id))
                    {
                        self.visited_teleporters.push(req.target_station_id.clone());
                    }
                    self.last_travel_station = req.target_station_id.clone();
                    let _ = self.clear_vendor_buyback_on_map_travel();
                    self.clear_live_phaselock_vfx_frame_sync();
                    self.clear_wave39_sidequest_live_state_on_travel();
                    let carryover = self.export_host_save(
                        self.save_slot_id.unwrap_or(0),
                        &req.target_map_name,
                    );
                    self.pending_map_transition = Some(req.clone());
                    self.reset_hold_interact();
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        queue_bridge_map_audio_switch(bridge, req.target_map_name.clone());
                        bridge.set_session_save(carryover);
                        bridge.set_map_transition(req);
                    }
                    self.quit_requested = true;
                }
            }

            // Advance same-map voluntary Fast Travel blue wormhole tunnel (`0.55 s` FastWarp or
            // `1.8 s` ClassicBl2 -> 3rd-person `ReMaterializing` at station; Wave 2 Q4 / WAB-INT, UNVERIFIED).
            if let Some(elapsed) = self.fast_travel_tunnel_sec.as_mut() {
                *elapsed += DEFAULT_STEP_SECONDS;
                let ft_dur = self.host_down.speed_mode().travel_tunnel_duration_sec();
                if *elapsed >= ft_dur {
                    self.fast_travel_tunnel_sec = None;
                    if let Some(req) = self.pending_map_transition.clone() {
                        if !self
                            .visited_teleporters
                            .iter()
                            .any(|t| t.eq_ignore_ascii_case(&req.target_station_id))
                        {
                            self.visited_teleporters.push(req.target_station_id.clone());
                        }
                        self.last_travel_station = req.target_station_id.clone();
                        let _ = self.clear_vendor_buyback_on_map_travel();
                        let carryover = self.export_host_save(
                            self.save_slot_id.unwrap_or(0),
                            &req.target_map_name,
                        );
                        if let Some(bridge) = self.action_bridge.as_ref() {
                            queue_bridge_map_audio_switch(bridge, req.target_map_name.clone());
                            bridge.set_session_save(carryover);
                            bridge.set_map_transition(req);
                        }
                        self.quit_requested = true;
                    } else {
                        let (station_loc, exit_loc, exit_rot) = self.select_respawn_exit_pose(
                            [
                                self.spawn_location[0] as f32,
                                self.spawn_location[1] as f32,
                                self.spawn_location[2] as f32,
                            ],
                            self.spawn_rotation,
                        );
                        self.teleport_to_rerez_exit(station_loc, exit_loc, exit_rot);
                        self.host_down.force_rerez_stage();
                    }
                }
            }
            if self.is_in_respawn_cinematic() && self.fly.is_none() {
                input = MoveInput::default();
                held = false;
                self.fire = false;
                self.fire_latched = false;
                actions.reload = false;
                actions.interact = false;
                actions.phaselock = false;
                actions.slot_select = None;
                slot_cycle = 0;
            }

            if self.down_constraints_active {
                self.mover.params = self.down_constraints.apply_to_movement_params(self.standing_params);
                input = self
                    .down_constraints
                    .gate_move_input(input)
                    .map_err(|e| SimError { message: e.to_string() })?;
                if !self.down_constraints.allow_fire {
                    held = false;
                    actions.reload = false;
                }
                if self.down_constraints.phase != DownPhase::Alive {
                    actions.interact = false;
                    actions.phaselock = false;
                }
            }
            self.step_sprint_state(input, held, DEFAULT_STEP_SECONDS);
            self.sync_fleet_move_speed();
            self.prev_location = self.mover.location;
            self.prev_eye = self.mover.eye();
            self.vehicle_ram_cooldown_sec =
                (self.vehicle_ram_cooldown_sec - DEFAULT_STEP_SECONDS).max(0.0);
            if !self.early_campaign_hit_flash_timers.is_empty() {
                self.early_campaign_hit_flash_timers.retain(|_, rem| {
                    *rem = (*rem - DEFAULT_STEP_SECONDS).max(0.0);
                    *rem > 0.0
                });
            }
            if self.last_damaged_early_actor_linger_sec > 0.0 {
                self.last_damaged_early_actor_linger_sec =
                    (self.last_damaged_early_actor_linger_sec - DEFAULT_STEP_SECONDS).max(0.0);
                if self.last_damaged_early_actor_linger_sec <= 0.0 {
                    self.last_damaged_early_actor_id = None;
                }
            }
            if self.last_damaged_early_boss_linger_sec > 0.0 {
                self.last_damaged_early_boss_linger_sec =
                    (self.last_damaged_early_boss_linger_sec - DEFAULT_STEP_SECONDS).max(0.0);
                if self.last_damaged_early_boss_linger_sec <= 0.0 {
                    self.last_damaged_early_boss_id = None;
                }
            }
            if !self.early_campaign_floating_damage.is_empty() {
                self.early_campaign_floating_damage.retain_mut(|ev| {
                    ev.age_sec += DEFAULT_STEP_SECONDS;
                    ev.age_sec < 0.90
                });
            }
            let shot_vfx_before_tick = frame_shot_vfx.len();
            let impacts_before_tick = frame_projectile_visuals.impacts.len();
            let explosions_before_tick = frame_projectile_visuals.explosions.len();
            let non_proj_shot_vfx_end;
            let non_proj_impacts_end;
            let non_proj_explosions_end;
            let occupied_veh_idx_before_step = self.vehicles.active_vehicle_idx;
            let driving_active = self.vehicles.is_driving()
                && self.fly.is_none()
                && !self.is_in_respawn_cinematic()
                && self.host_down.phase() == DownPhase::Alive;
            if driving_active {
                // Seat swap (`C` key while driving: Runner `Driver <-> Gunner`, Bandit Technical
                // 4-seat cycle; Wave 5B P5-18 / P5-19, `UNVERIFIED` live).
                if ui_compare
                    && !fast_travel_was_open
                    && !quick_change_was_open
                    && !vendor_was_open
                    && !inventory_was_open
                    && let Some(new_seat) = self.vehicles.swap_active_vehicle_seat()
                {
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        bridge.clear_crouch_toggle();
                    }
                    let seat_label = match new_seat {
                        VehicleSeatRole::Driver => "Driver Seat",
                        VehicleSeatRole::Gunner => "Turret Gunner Seat",
                        VehicleSeatRole::RearPassengerLeft => "Rear Left Seat",
                        VehicleSeatRole::RearPassengerRight => "Rear Right Seat",
                    };
                    self.set_status_toast(format!("Switched to {seat_label}"));
                }
                // Apply pending mouse turn to turret/chase camera aim while driving.
                if input.yaw != 0 || input.pitch != 0 {
                    self.mover.view.yaw = frame::normalize_axis(self.mover.view.yaw.wrapping_add(input.yaw));
                    let next_pitch = self.mover.view.pitch.wrapping_add(input.pitch);
                    self.mover.view.pitch = next_pitch.clamp(-14000, 14000);
                }
                let throttle = (if self.held.forward { 1.0 } else { 0.0 })
                    - (if self.held.back { 1.0 } else { 0.0 });
                let steer = (if self.held.right { 1.0 } else { 0.0 })
                    - (if self.held.left { 1.0 } else { 0.0 });
                let desired_turret_yaw_rad =
                    f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0;
                let desired_turret_pitch_rad =
                    f64::from(self.mover.view.pitch) * std::f64::consts::TAU / 65536.0;
                let (slewed_yaw_rad, slewed_pitch_rad) =
                    if let Some(v) = self.vehicles.active_vehicle_mut() {
                        let seat = v.active_seat().unwrap_or(VehicleSeatRole::Driver);
                        v.slew_turret_aim_toward(
                            seat,
                            desired_turret_yaw_rad,
                            desired_turret_pitch_rad,
                            DEFAULT_STEP_SECONDS,
                        )
                    } else {
                        (desired_turret_yaw_rad, desired_turret_pitch_rad)
                    };
                let veh_input = VehicleControlInput {
                    throttle,
                    steer,
                    handbrake: input.jump || self.held.jump,
                    boost: self.held.fast,
                    fire_turret: held,
                    turret_yaw_rad: slewed_yaw_rad as f32,
                    turret_pitch_rad: slewed_pitch_rad as f32,
                };
                let pre_step_veh_air = self
                    .vehicles
                    .active_vehicle()
                    .map(|v| (v.grounded, v.velocity[2]));
                // Query live collision ground Z & normal beneath the active vehicle (UNVERIFIED).
                let (ground_z, ground_normal) = if let Some(v) = self.vehicles.active_vehicle()
                    && !self.world.brushes().is_empty()
                {
                    const GROUND_PROBE: Shape = Shape::Cylinder { radius: 0.0, half_height: 0.0 };
                    let start = [v.position[0], v.position[1], v.position[2] + 80.0];
                    let end = [v.position[0], v.position[1], v.position[2] - 600.0];
                    let tr = self.world.trace(&GROUND_PROBE, start, end);
                    if tr.fraction < 1.0 && !tr.start_solid && tr.end[2].is_finite() {
                        (Some(tr.end[2]), Some(tr.normal))
                    } else {
                        (None, None)
                    }
                } else {
                    (None, None)
                };
                let veh_report = self.vehicles.step_all_with_collision(
                    veh_input,
                    ground_z,
                    ground_normal,
                    DEFAULT_STEP_SECONDS,
                    Some(&self.world),
                );
                self.step_wave21_vehicle_feel(veh_input, ground_normal, DEFAULT_STEP_SECONDS);
                if let (Some((was_grounded, pre_vz)), Some(v)) =
                    (pre_step_veh_air, self.vehicles.active_vehicle())
                    && !was_grounded
                    && v.grounded
                    && pre_vz.is_finite()
                    && pre_vz <= -120.0
                {
                    let already_shocked = self
                        .active_vehicle_suspension_telemetry()
                        .is_some_and(|t| t.landing_shock_01 > 1e-4);
                    if !already_shocked {
                        let _ = self.apply_active_vehicle_landing_shock(-pre_vz);
                    }
                    let _ = self.trigger_landing_camera_dip(pre_vz * 0.5);
                }
                if let Some(v) = self.vehicles.active_vehicle() {
                    self.mover.location = v.position;
                    self.mover.velocity = v.velocity;
                }
                if let Some(ref rep) = veh_report {
                    self.apply_vehicle_combat_step(rep, &mut frame_projectile_visuals);
                }
                // Suppress on-foot weapon trigger while LMB fires the vehicle mounted turret.
                held = false;
            } else {
                if !self.vehicles.vehicles.is_empty() {
                    let (parked_ground_z, parked_ground_normal) =
                        if let Some(v) = self.vehicles.vehicles.first()
                            && !self.world.brushes().is_empty()
                        {
                            const GROUND_PROBE: Shape =
                                Shape::Cylinder { radius: 0.0, half_height: 0.0 };
                            let start = [v.position[0], v.position[1], v.position[2] + 80.0];
                            let end = [v.position[0], v.position[1], v.position[2] - 600.0];
                            let tr = self.world.trace(&GROUND_PROBE, start, end);
                            if tr.fraction < 1.0 && !tr.start_solid && tr.end[2].is_finite() {
                                (Some(tr.end[2]), Some(tr.normal))
                            } else {
                                (None, None)
                            }
                        } else {
                            (None, None)
                        };
                    let _ = self.vehicles.step_all_with_collision(
                        VehicleControlInput::default(),
                        parked_ground_z,
                        parked_ground_normal,
                        DEFAULT_STEP_SECONDS,
                        Some(&self.world),
                    );
                    self.step_wave21_vehicle_feel(
                        VehicleControlInput::default(),
                        parked_ground_normal,
                        DEFAULT_STEP_SECONDS,
                    );
                }
                // Consume buffered Jump press from `InputBuffer` on the first grounded tick
                // (`play/input.rs` P5-04 / P5-19; interactive mode only).
                if self.script.is_none()
                    && self.fly.is_none()
                    && !mission_turn_in_was_open
                    && !fast_travel_was_open
                    && !quick_change_was_open
                    && !vendor_was_open
                    && !inventory_was_open
                    && self.mover.physics == Physics::Walking
                    && let Some(bridge) = self.action_bridge.as_ref()
                {
                    if input.jump {
                        let _ = bridge.consume_buffered_jump();
                    } else if bridge.consume_buffered_jump() {
                        input.jump = true;
                    }
                }
                // Feed jump input through `PlayerMovementController`'s pre-landing jump buffer
                // (`JUMP_BUFFER_WINDOW_SEC = 0.12 s`; Wave 6 live wire, **UNVERIFIED** host feel).
                let can_use_jump_buffer = self.script.is_none()
                    && self.fly.is_none()
                    && !mission_turn_in_was_open
                    && !fast_travel_was_open
                    && !quick_change_was_open
                    && !vendor_was_open
                    && !inventory_was_open
                    && self.host_down.phase() == DownPhase::Alive
                    && !self.is_player_downed_by_vm()
                    && !self.is_in_respawn_cinematic()
                    && !self.mover.is_crouched();
                let was_walking = self.mover.physics == Physics::Walking;
                let mut coyote_jump_triggered = false;
                if can_use_jump_buffer {
                    let assist_fired = self.update_wave14_jump_assist(was_walking, input.jump, dt);
                    if assist_fired {
                        if was_walking {
                            input.jump = true;
                        } else {
                            coyote_jump_triggered = true;
                        }
                        self.movement_controller.jump_buffer_remaining_sec = 0.0;
                    } else if was_walking && self.movement_controller.jump_buffer_remaining_sec > 0.0 {
                        input.jump = true;
                        self.movement_controller.jump_buffer_remaining_sec = 0.0;
                    } else if !was_walking
                        && self.mover.physics == Physics::Falling
                        && input.jump
                    {
                        self.movement_controller.jump_buffer_remaining_sec =
                            crate::movement::JUMP_BUFFER_WINDOW_SEC;
                    }
                } else {
                    self.movement_controller.jump_buffer_remaining_sec = 0.0;
                    self.reset_wave14_jump_assist();
                }
                if coyote_jump_triggered && self.mover.physics == Physics::Falling {
                    self.mover.velocity[2] = self.mover.params.jump_z;
                }
                let jumped_now =
                    (was_walking && input.jump && !self.mover.is_crouched()) || coyote_jump_triggered;
                let pre_tick_vz = self.mover.velocity[2];
                self.mover.tick(&self.world, &input, dt);
                let horiz_speed = sqrt_f64(
                    self.mover.velocity[0] * self.mover.velocity[0]
                        + self.mover.velocity[1] * self.mover.velocity[1],
                );
                let _ = self.step_wave14_footstep_cadence(
                    horiz_speed,
                    self.mover.physics == Physics::Walking && self.fly.is_none(),
                    dt,
                );
                let landed_now = !was_walking && self.mover.physics == Physics::Walking;
                if self.host_down.phase() != DownPhase::Alive || self.is_in_respawn_cinematic() {
                    self.reset_move_camera_feel();
                    self.reset_wave23_eye_height_spring();
                } else {
                    if landed_now {
                        let impact_vz = if self.mover.landing_impact_speed_uu_s > 0.0 {
                            -f64::from(self.mover.landing_impact_speed_uu_s)
                        } else {
                            pre_tick_vz
                        };
                        let _ = self.trigger_landing_camera_dip(impact_vz);
                    }
                    let _ = self.step_move_camera_feel(self.mover.is_crouched(), dt);
                    let _ = self.step_wave23_eye_height_spring(self.mover.is_crouched(), dt as f32);
                }
                if self.mover.physics == Physics::Walking {
                    if landed_now && can_use_jump_buffer {
                        self.movement_controller.jump_buffer_remaining_sec =
                            (self.movement_controller.jump_buffer_remaining_sec - dt).max(0.0);
                    } else {
                        self.movement_controller.jump_buffer_remaining_sec = 0.0;
                    }
                } else if jumped_now {
                    self.movement_controller.jump_buffer_remaining_sec = 0.0;
                } else if !input.jump {
                    self.movement_controller.jump_buffer_remaining_sec =
                        (self.movement_controller.jump_buffer_remaining_sec - dt).max(0.0);
                }
                self.movement_controller.mover = self.mover;
            }
            self.drain_and_apply_vehicle_damage_events(
                occupied_veh_idx_before_step,
                &mut frame_projectile_visuals,
            );
            let _ = self.vehicles.reclaim_expired_wrecks();
            let _ = self.step_and_collect_shield_boosters(DEFAULT_STEP_SECONDS);
            let _ = self.camera_impulses.tick(DEFAULT_STEP_SECONDS);
            let _ = self.tick_wave14_camera_trauma(DEFAULT_STEP_SECONDS);
            let _ = self.step_wave14_fov_blend(
                DEFAULT_STEP_SECONDS,
                self.active_vehicle_boost_fov_kick_deg(),
            );
            self.step_wave14_combat_reactions(DEFAULT_STEP_SECONDS);
            self.step_sanctuary_living_world(DEFAULT_STEP_SECONDS);
            self.step_wave17_20_systems(DEFAULT_STEP_SECONDS);
            self.hud_toast_queue.tick(DEFAULT_STEP_SECONDS);
            self.hud_damage_arcs.tick(DEFAULT_STEP_SECONDS);
            self.hud_damage_number_feed.tick(DEFAULT_STEP_SECONDS);
            self.update_active_new_u_checkpoint();
            self.last_weather_exposure = self.compute_weather_exposure();
            self.last_footstep_surface = if self.mover.ground_source().is_some() {
                self.compute_footstep_surface()
            } else {
                self.classify_surface_at(self.mover.location)
            };
            self.sim_time_sec += DEFAULT_STEP_SECONDS;
            self.accumulator -= dt;
            taken += 1;
            let mut stats = self.stats.borrow_mut();
            stats.steps = stats.steps.saturating_add(1);
            stats.digest.push(self.mover.location);
            stats.end = self.mover.location;
            if stats.steps.is_multiple_of(TRACE_EVERY) {
                let step = stats.steps;
                stats.trace.push((step, self.mover.location));
            }
            let step = stats.steps;
            drop(stats);

            // Handle weapon slot switching (1-4 keys, mouse wheel, or scripted `slot <1-4>`) before firing.
            if self.loadout.is_some() && (actions.slot_select.is_some() || slot_cycle != 0) {
                let cur_in_clip = self
                    .last_hud
                    .as_ref()
                    .and_then(|h| h.ammo_in_clip)
                    .or_else(|| self.gun.ammo().map(|a| a.in_clip));
                let cur_total_ammo = self
                    .last_hud
                    .as_ref()
                    .and_then(|h| h.ammo_total)
                    .or_else(|| self.gun.ammo().and_then(|a| a.total_ammo));
                self.sync_active_slot_ammo(cur_in_clip, cur_total_ammo);
                let switched = if let Some(loadout) = self.loadout.as_mut() {
                    if let Some(k) = actions.slot_select {
                        loadout.select_key(k)
                    } else {
                        loadout.cycle(slot_cycle)
                    }
                } else {
                    false
                };
                if switched {
                    self.weapon_feel.kick_equip();
                    self.viewmodel_sway.reset();
                    self.crosshair_bloom = 0.0;
                    self.projectile_pattern_index = 0;
                    if let Some(slot) = self.loadout.as_ref().and_then(PlayLoadout::active_slot) {
                        let switched_family = slot.weapon_type;
                        self.gun = slot.gun.clone();
                        self.pending_gun_swap = Some(slot.gun.clone());
                        if self.echo {
                            println!(
                                "equip [{}]: {} ({} {})",
                                self.loadout.as_ref().map_or(1, |l| l.active_index() + 1),
                                slot.formatted_title(),
                                slot.manufacturer,
                                slot.weapon_type.label()
                            );
                        }
                        self.on_wave14_weapon_switch(switched_family);
                        self.sync_ads_weapon_optic();
                        self.sync_active_weapon_skill_modifiers();
                    }
                    frame_arms_action = Some(ArmsAction::Equip);
                }
            }

            let unarmed_start_of_step = self.is_unarmed();
            let step_modal_open = mission_turn_in_was_open
                || quick_change_was_open
                || vendor_was_open
                || inventory_was_open;
            if let Some(script_ads) = self.script_ads_override {
                self.ads_held = script_ads;
            }
            if unarmed_start_of_step
                || step_modal_open
                || fast_travel_was_open
                || self.is_in_respawn_cinematic()
                || self.fly.is_some()
                || self.gun.is_reloading()
                || (self.down_constraints_active && !self.down_constraints.allow_fire)
            {
                self.ads_held = false;
            }
            let current_ads_key = self
                .loadout
                .as_ref()
                .map(|lo| (self.loadout_revision, lo.active_index()));
            if current_ads_key != self.last_ads_weapon_key {
                self.sync_ads_weapon_optic();
            } else {
                self.ads_state.set_weapon_family(self.active_weapon_family());
            }
            self.ads_state.set_aiming(self.ads_held);
            self.ads_state.step(DEFAULT_STEP_SECONDS);
            let bl2_fov_deg = self.ads_state.bl2_fov_angle_deg();
            let bl2_default_fov_deg = f64::from(crate::weapon::BL2_GLOBAL_DEFAULT_FOV_DEG);
            let ads_zoom_effect = f64::from(self.ads_state.zoom_effect());
            self.weapon_feel.set_fov_deg(bl2_fov_deg, bl2_default_fov_deg);
            self.weapon_feel.set_zoom_effect(ads_zoom_effect);
            self.gun.set_fov_deg(bl2_fov_deg, bl2_default_fov_deg);
            self.gun.set_zoom_effect(ads_zoom_effect);
            self.sync_fleet_move_speed();

            let grenade_pressed =
                std::mem::take(&mut self.grenade_throw_latched) || actions.grenade;
            let melee_pressed = std::mem::take(&mut self.melee_latched) || actions.melee;
            let combat_actions_allowed = !step_modal_open
                && !fast_travel_was_open
                && self.fly.is_none()
                && self.host_down.phase() == DownPhase::Alive
                && (!self.down_constraints_active || self.down_constraints.phase == DownPhase::Alive)
                && !self.is_in_respawn_cinematic();
            if combat_actions_allowed {
                if grenade_pressed {
                    let _ = self.throw_active_grenade();
                }
                if melee_pressed && self.trigger_melee_strike() {
                    frame_arms_action = Some(ArmsAction::Melee);
                }
                if actions.open_chest {
                    let _ = self.open_nearest_or_fallback_chest(&mut frame_world_audio_cues);
                }
            }
            self.step_grenades(DEFAULT_STEP_SECONDS);
            self.step_melee(DEFAULT_STEP_SECONDS);
            if !self.loot_containers.is_empty() {
                self.loot_containers.step(DEFAULT_STEP_SECONDS);
                let now_s = f64::from(self.sim_time_sec);
                let _ = self.loot_containers.step_at(now_s);
                self.sync_perched_container_pickups_at(now_s);
            }

            let boss_card_blocking_fire = self.last_boss_intro_card_id.is_some();
            let mut effective_fire_held =
                held && !unarmed_start_of_step && !boss_card_blocking_fire;
            let mut effective_reload =
                actions.reload && !unarmed_start_of_step && !boss_card_blocking_fire;
            // Consume buffered Fire & Reload presses from `InputBuffer` cleanly once ready,
            // including during FFYL (`DownPhase::Downed`) so the player can shoot & reload for
            // Second Wind (never while a modal is open, respawning, or driving; Wave 5 / G2-1).
            let fire_reload_buffer_allowed = !step_modal_open
                && !fast_travel_was_open
                && self.fly.is_none()
                && matches!(self.host_down.phase(), DownPhase::Alive | DownPhase::Downed)
                && (!self.down_constraints_active || self.down_constraints.allow_fire)
                && !self.is_in_respawn_cinematic();
            if self.script.is_none()
                && self.fly.is_none()
                && fire_reload_buffer_allowed
                && !driving_active
                && !unarmed_start_of_step
                && !boss_card_blocking_fire
                && let Some(bridge) = self.action_bridge.as_ref()
            {
                let can_fire_now = !self.gun.is_reloading()
                    && self.gun.ammo().is_none_or(|a| a.in_clip > 0);
                if can_fire_now {
                    if effective_fire_held {
                        let _ = bridge.consume_buffered_fire();
                    } else if bridge.consume_buffered_fire() {
                        effective_fire_held = true;
                    }
                }
                let can_reload_now = !self.gun.is_reloading()
                    && self
                        .gun
                        .ammo()
                        .is_some_and(|a| a.in_clip < a.clip_size && a.total_ammo.is_none_or(|t| t > 0));
                if can_reload_now {
                    if effective_reload {
                        let _ = bridge.consume_buffered_reload();
                    } else if bridge.consume_buffered_reload() {
                        effective_reload = true;
                    }
                }
            }
            let handle_gun_locally = self.gameplay.is_none()
                || gun_uses_projectile_pipeline(&self.gun)
                || (!self.sanctuary_range.combatants().is_empty() && self.gun.stats().is_ok());
            let mut gameplay_interact_used = false;
            // Ensure story-map stand-in state is initialized BEFORE tick 1 consumes live Kismet
            // replies so lazy initialization never clears tick 1's live dialog subtitle / dedup.
            self.ensure_early_campaign_initialized();
            let action_skill_unlocked = self.is_action_skill_unlocked();
            if actions.phaselock && !action_skill_unlocked && self.fly.is_none() {
                self.set_status_toast("Action Skill unlocks at Level 5");
            }
            let effective_phaselock_pressed = actions.phaselock && action_skill_unlocked;
            if let Some(mut gameplay) = self.gameplay.take() {
                if !self.opening_white_fade_seeded
                    && crate::ai::is_glacial_story_map(&self.map_label)
                    && self
                        .early_campaign
                        .as_ref()
                        .is_some_and(|ec| !ec.is_hud_booted())
                {
                    self.opening_white_fade_seeded = true;
                    let remaining_alpha = self
                        .early_campaign
                        .as_ref()
                        .map_or(0.0, EarlyCampaignController::opening_white_fade_alpha_raw);
                    if remaining_alpha > 0.0 {
                        gameplay.seed_white_camera_fade(remaining_alpha);
                    }
                }
                let req = GameplayStepRequest {
                    step,
                    dt: DEFAULT_STEP_SECONDS,
                    mover_location: self.mover.location,
                    mover_rotation: self.mover.view,
                    mover_velocity: self.mover.velocity,
                    eye: self.mover.eye(),
                    fire_held: if handle_gun_locally { false } else { effective_fire_held },
                    reload_pressed: if handle_gun_locally { false } else { effective_reload },
                    interact_pressed: actions.interact,
                    phaselock_pressed: effective_phaselock_pressed,
                    fly_active: self.fly.is_some(),
                    swap_gun: self.pending_gun_swap.take(),
                    collision_toggles: std::mem::take(&mut self.pending_collision_toggles),
                    host_projectile_hits: std::mem::take(&mut self.pending_vm_projectile_hits),
                };
                let reply = gameplay.step_gameplay(&req);
                gameplay_interact_used = reply.interact_used;
                self.gameplay = Some(gameplay);

                // Phase 4A: consume all 7 live VM-native Kismet + Matinee channels BEFORE stand-in
                // controllers, doors, and encounters run on this tick (UNVERIFIED in game).
                self.consume_live_kismet_reply(
                    &reply,
                    &mut ec_accum.story_dialog_requests,
                    &mut frame_door_audio_cues,
                );

                if self.host_down.phase() == DownPhase::Alive {
                    self.down_constraints = reply.down_constraints;
                    self.mover.params = self.down_constraints.apply_to_movement_params(self.standing_params);
                }
                if let Some(handoff) = reply.respawn_handoff {
                    handoff
                        .apply_to_mover(&mut self.mover, self.standing_params)
                        .map_err(|e| SimError { message: e.to_string() })?;
                    self.mover.lift_out_of_solid(&self.world);
                    self.prev_location = self.mover.location;
                    self.prev_eye = self.mover.eye();
                    let mut stats = self.stats.borrow_mut();
                    stats.respawns = stats.respawns.saturating_add(1);
                    stats.end = self.mover.location;
                } else if let Some((loc, rot)) = reply.authoritative_teleport
                    && loc.iter().all(|c| c.is_finite())
                {
                    let prev = self.mover.location;
                    let next = [f64::from(loc[0]), f64::from(loc[1]), f64::from(loc[2])];
                    let jump_dist = (next[0] - prev[0])
                        .abs()
                        .max((next[1] - prev[1]).abs())
                        .max((next[2] - prev[2]).abs());
                    self.mover.location = next;
                    self.mover.lift_out_of_solid(&self.world);
                    if jump_dist > 32.0 {
                        self.mover.velocity = ZERO;
                    }
                    let pitch = frame::normalize_axis(rot.pitch)
                        .clamp(self.mover.params.view_pitch_min, self.mover.params.view_pitch_max);
                    let yaw = frame::normalize_axis(rot.yaw);
                    self.mover.view = Rotator::new(pitch, yaw, 0);
                    self.prev_location = self.mover.location;
                    self.prev_eye = self.mover.eye();
                    self.stats.borrow_mut().end = self.mover.location;
                }

                if let Some(shot) = reply.shot {
                    let family = self.active_weapon_family();
                    if self.loadout.is_some() {
                        self.weapon_feel.kick_fire(family);
                        self.kick_crosshair_bloom(family);
                    }
                    if !reply.pellet_impacts.is_empty() {
                        for (idx, (end_point, hit_normal)) in reply.pellet_impacts.iter().enumerate() {
                            frame_shot_vfx.push(ShotVfxEvent {
                                end_point: *end_point,
                                hit_normal: *hit_normal,
                                weapon_family: family,
                                primary_pellet: idx == 0,
                            });
                        }
                    } else {
                        let end = shot
                            .hit
                            .map_or_else(|| add_v(shot.origin, shot.direction, shot.range), |h| h.point);
                        frame_shot_vfx.push(ShotVfxEvent {
                            end_point: [end[0] as f32, end[1] as f32, end[2] as f32],
                            hit_normal: shot.hit.map(|h| [h.normal[0] as f32, h.normal[1] as f32, h.normal[2] as f32]),
                            weapon_family: family,
                            primary_pellet: true,
                        });
                    }
                    self.record_shot(shot, reply.shot_label);
                }
                if let Some(trigger) = reply.arms_trigger {
                    frame_arms_action = Some(trigger);
                }
                if !reply.diagnostics.is_empty() {
                    frame_diagnostics.extend(reply.diagnostics.iter().cloned());
                    self.stats.borrow_mut().gameplay_stops.extend(reply.diagnostics);
                }
                let mut hud = reply.hud;
                if self.campaign_start_profile.is_some() {
                    if self.host_down.phase() != DownPhase::Alive {
                        self.host_health = 0.0;
                        hud.down_phase = self.host_down.phase();
                    } else {
                        self.host_health = self.host_health.clamp(0.0, self.host_max_health.max(1.0));
                    }
                    self.apply_campaign_vitals_to_hud(&mut hud);
                } else if let (Some(vm_hp), Some(vm_max)) = (hud.health, hud.max_health)
                    && vm_hp.is_finite()
                    && vm_max.is_finite()
                    && vm_max > 0.0
                {
                    self.host_max_health = vm_max;
                    if self.host_down.phase() != DownPhase::Alive {
                        self.host_health = 0.0;
                        hud.health = Some(0.0);
                        hud.down_phase = self.host_down.phase();
                    } else if self.host_down_health_override {
                        self.host_health = self.host_health.clamp(0.0, vm_max);
                        hud.health = Some(self.host_health);
                        if self.host_health >= vm_max {
                            self.host_down_health_override = false;
                        }
                    } else {
                        let effective_hp = (vm_hp + self.host_heal_bonus).min(vm_max).max(0.0);
                        self.host_health = effective_hp;
                        hud.health = Some(effective_hp);
                    }
                }
                self.last_pawn_snapshots = Some(reply.pawn_snapshots);
                self.sync_sanctuary_range_snapshots();
                if let Some(snaps) = self.last_pawn_snapshots.as_deref() {
                    let mut merged_health = reply.pawn_health;
                    merged_health.extend(self.sanctuary_range.pawn_health_table());
                    self.target_registry.sync_from_vm_snapshots(
                        snaps,
                        &merged_health,
                        &mut self.status_tracker,
                    );
                }
                self.sync_sanctuary_range_targets_into_registry();
                self.sync_early_campaign_targets_into_registry();
                let pawn_targets = self.target_registry.collect_pawn_targets();
                non_proj_shot_vfx_end = frame_shot_vfx.len();
                non_proj_impacts_end = frame_projectile_visuals.impacts.len();
                non_proj_explosions_end = frame_projectile_visuals.explosions.len();
                let dmg_log_before = self.projectile_damage_log.len();
                if handle_gun_locally {
                    self.step_local_gun_and_spawn_projectiles(
                        step,
                        dt,
                        effective_fire_held,
                        effective_reload,
                        &pawn_targets,
                        &mut frame_arms_action,
                        &mut frame_shot_vfx,
                        &mut frame_projectile_visuals,
                    );
                    if let Some(ammo) = self.gun.ammo() {
                        hud.ammo_in_clip = Some(ammo.in_clip);
                        hud.ammo_clip_size = Some(ammo.clip_size);
                        hud.ammo_total = ammo.total_ammo;
                    }
                    hud.reloading = self.gun.is_reloading();
                    if self.gun.is_reloading() {
                        self.ads_held = false;
                        self.ads_state.set_aiming(false);
                    }
                } else {
                    self.sync_active_slot_ammo(hud.ammo_in_clip, hud.ammo_total);
                }
                self.step_projectiles_and_statuses(step, dt, &pawn_targets, &mut frame_projectile_visuals);
                self.stagger_range_combatants_from_damage_log(dmg_log_before);
                let vm_lifted = hud.phaselock.as_ref().is_some_and(|p| p.lifted);
                let vm_busy = vm_lifted
                    || hud.phaselock.as_ref().is_some_and(|p| {
                        p.on_cooldown && p.state_name.as_deref() != Some("Fizzled")
                    });
                if self.loadout.is_some() {
                    let rel_progress = if handle_gun_locally {
                        self.gun.reload_state().map(|r| {
                            if r.duration > 0.0 && r.elapsed.is_finite() {
                                (r.elapsed / r.duration).clamp(0.0, 1.0) as f32
                            } else {
                                0.0
                            }
                        })
                    } else {
                        reply.reload_progress
                    };
                    self.weapon_feel.set_reload_progress(rel_progress);
                    self.phaselock_play.step(DEFAULT_STEP_SECONDS);
                    let mut host_pl_cast = false;
                    if effective_phaselock_pressed
                        && self.fly.is_none()
                        && !vm_busy
                        && self.front_end_menu.selected_class == VaultHunterClass::Siren
                    {
                        match self.trigger_host_phaselock(step) {
                            PhaselockCastResult::LockedEnemy { .. } => {
                                host_pl_cast = true;
                                frame_arms_action = Some(ArmsAction::PhaselockCast);
                                if self.echo {
                                    println!("phaselock: {}", self.phaselock_play.hud_label());
                                }
                            }
                            PhaselockCastResult::NoTarget => {
                                frame_arms_action = Some(ArmsAction::PhaselockMiss);
                                frame_world_audio_cues.push(WorldAudioCue::PhaselockMiss);
                                if self.echo {
                                    println!("phaselock: fizzled (no hostile target)");
                                }
                            }
                            PhaselockCastResult::Fizzling { .. }
                            | PhaselockCastResult::AlreadyActive
                            | PhaselockCastResult::OnCooldown { .. }
                            | PhaselockCastResult::InvalidInput => {}
                        }
                    }
                    self.sync_host_phaselock_lift(vm_lifted);
                    if !vm_busy
                        && (hud.phaselock.is_none()
                            || self.phaselock_play.is_active()
                            || self.phaselock_play.is_on_cooldown())
                    {
                        hud.phaselock = Some(self.phaselock_play.to_hud_state());
                    }
                    if host_pl_cast && !reply.phaselock_cast {
                        let mut stats = self.stats.borrow_mut();
                        stats.phaselock_casts = stats.phaselock_casts.saturating_add(1);
                    }
                }
                {
                    let mut stats = self.stats.borrow_mut();
                    if let Some(w) = stats.world.as_mut() {
                        w.record(step, reply.world_frame);
                    }
                    stats.combat_hits = stats.combat_hits.saturating_add(reply.combat_hits);
                    stats.combat_kills = stats.combat_kills.saturating_add(reply.combat_kills);
                    stats.interact_uses = stats.interact_uses.saturating_add(u64::from(reply.interact_used));
                    stats.phaselock_casts = stats.phaselock_casts.saturating_add(u64::from(reply.phaselock_cast));
                    stats.hud = Some(hud.clone());
                    if let Some(ref ui) = reply.ui {
                        stats.ui = Some(ui.clone());
                    }
                }
                if reply.combat_kills > 0 {
                    self.maybe_trigger_host_second_wind();
                }
                self.last_hud = Some(hud);
                if reply.ui.is_some() {
                    self.last_ui = reply.ui;
                }
            } else {
                if self.kismet_bridge_needs_clear {
                    let keep_planted_shovel = self.live_planted_shovel_visible
                        || self
                            .early_campaign
                            .as_ref()
                            .is_some_and(EarlyCampaignController::has_passed_glacial_shovel_detach);
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        clear_kismet_presentation(bridge);
                        if keep_planted_shovel {
                            publish_kismet_presentation(
                                bridge,
                                KismetPresentationBridgeUpdate {
                                    visibility_overrides: vec![(
                                        "TheWorld.PersistentLevel.InterpActor_30".to_string(),
                                        true,
                                    )],
                                    ..KismetPresentationBridgeUpdate::default()
                                },
                            );
                        }
                    }
                    self.kismet_bridge_needs_clear = false;
                }
                if let Some(world) = self.loaded.as_mut() {
                    let frame = world.tick(DEFAULT_STEP_SECONDS);
                    if let Some(w) = self.stats.borrow_mut().world.as_mut() {
                        w.record(step, frame);
                    }
                }
                self.sync_sanctuary_range_snapshots();
                let range_health = if !self.sanctuary_range.combatants().is_empty() {
                    let tbl = self.sanctuary_range.pawn_health_table();
                    self.target_registry.sync_range_health(&tbl);
                    Some(tbl)
                } else {
                    None
                };
                if let Some(snaps) = self.last_pawn_snapshots.as_deref_mut() {
                    self.target_registry.sync_from_pawn_snapshots(snaps);
                }
                if let Some(tbl) = range_health.as_deref() {
                    self.target_registry.sync_range_health(tbl);
                }
                self.sync_sanctuary_range_targets_into_registry();
                self.sync_world_encounters_snapshots_and_registry();
                self.sync_early_campaign_targets_into_registry();
                let pawn_targets = self.target_registry.collect_pawn_targets();
                non_proj_shot_vfx_end = frame_shot_vfx.len();
                non_proj_impacts_end = frame_projectile_visuals.impacts.len();
                non_proj_explosions_end = frame_projectile_visuals.explosions.len();
                let dmg_log_before = self.projectile_damage_log.len();
                if self.loadout.is_some()
                    || gun_uses_projectile_pipeline(&self.gun)
                    || (!self.sanctuary_range.combatants().is_empty() && self.gun.stats().is_ok())
                    || (self.early_campaign.is_some() && self.gun.stats().is_ok())
                    || (self
                        .world_encounters
                        .as_ref()
                        .is_some_and(|w| w.active_enemy_count() > 0)
                        && self.gun.stats().is_ok())
                {
                    self.step_local_gun_and_spawn_projectiles(
                        step,
                        dt,
                        effective_fire_held,
                        effective_reload,
                        &pawn_targets,
                        &mut frame_arms_action,
                        &mut frame_shot_vfx,
                        &mut frame_projectile_visuals,
                    );
                } else {
                    if effective_reload && self.gun.begin_reload() {
                        frame_arms_action = Some(ArmsAction::Reload);
                    }
                    let was_reloading = self.gun.is_reloading();
                    if let Some(shot) = self.gun.step(&self.world, effective_fire_held, self.mover.eye(), self.mover.view, dt, step) {
                        frame_arms_action = Some(ArmsAction::Fire);
                        self.record_shot(shot, None);
                    }
                    if !was_reloading && self.gun.is_reloading() {
                        frame_arms_action.get_or_insert(ArmsAction::Reload);
                    }
                    self.sync_active_slot_ammo(
                        self.gun.ammo().map(|a| a.in_clip),
                        self.gun.ammo().and_then(|a| a.total_ammo),
                    );
                }
                if self.gun.is_reloading() {
                    self.ads_held = false;
                    self.ads_state.set_aiming(false);
                }
                self.step_projectiles_and_statuses(step, dt, &pawn_targets, &mut frame_projectile_visuals);
                self.stagger_range_combatants_from_damage_log(dmg_log_before);
                if self.loadout.is_some() {
                    let rel = self.gun.reload_state().map(|r| {
                        if r.duration > 0.0 && r.elapsed.is_finite() {
                            (r.elapsed / r.duration).clamp(0.0, 1.0) as f32
                        } else {
                            0.0
                        }
                    });
                    self.weapon_feel.set_reload_progress(rel);
                    self.phaselock_play.step(DEFAULT_STEP_SECONDS);
                    if effective_phaselock_pressed
                        && self.fly.is_none()
                        && self.front_end_menu.selected_class == VaultHunterClass::Siren
                    {
                        match self.trigger_host_phaselock(step) {
                            PhaselockCastResult::LockedEnemy { .. } => {
                                frame_arms_action = Some(ArmsAction::PhaselockCast);
                                let mut stats = self.stats.borrow_mut();
                                stats.phaselock_casts = stats.phaselock_casts.saturating_add(1);
                                if self.echo {
                                    println!("phaselock: {}", self.phaselock_play.hud_label());
                                }
                            }
                            PhaselockCastResult::NoTarget => {
                                frame_arms_action = Some(ArmsAction::PhaselockMiss);
                                frame_world_audio_cues.push(WorldAudioCue::PhaselockMiss);
                                if self.echo {
                                    println!("phaselock: fizzled (no hostile target)");
                                }
                            }
                            PhaselockCastResult::Fizzling { .. }
                            | PhaselockCastResult::AlreadyActive
                            | PhaselockCastResult::OnCooldown { .. }
                            | PhaselockCastResult::InvalidInput => {}
                        }
                    }
                    self.sync_host_phaselock_lift(false);
                }
                if let Some(ui) = self.headless_ui.as_mut() {
                    let ui_snap = ui.step(DEFAULT_STEP_SECONDS, self.last_hud.as_ref());
                    self.stats.borrow_mut().ui = Some(ui_snap.clone());
                    self.last_ui = Some(ui_snap);
                }
            }
            if self.phaselock_play.is_active() != self.last_phaselock_active_for_skills {
                self.sync_active_weapon_skill_modifiers();
            }
            // Map-independent gunfire pile smashing along shot rays `[eye, end_point]` and live
            // `LightBullet` / `RocketProjectile` flight segments `[prev_pos, pos]` so shooting a
            // dynamic skeletal Bullymong pile pops it open cleanly.
            if !self.loot_containers.is_empty() {
                if frame_shot_vfx.len() > shot_vfx_before_tick {
                    let eye = self.mover.eye();
                    let eye_f = [eye[0] as f32, eye[1] as f32, eye[2] as f32];
                    for shot in &frame_shot_vfx[shot_vfx_before_tick..] {
                        if let Some(cid) = self.loot_containers.nearest_closed_smashable_on_segment(
                            eye_f,
                            shot.end_point,
                            55.0,
                        ) {
                            let _ = self.open_loot_container_by_id(cid, &mut frame_world_audio_cues);
                        }
                    }
                }
                for sample in &frame_projectile_visuals.samples {
                    let p0 = [sample.prev_pos[0] as f32, sample.prev_pos[1] as f32, sample.prev_pos[2] as f32];
                    let p1 = [sample.pos[0] as f32, sample.pos[1] as f32, sample.pos[2] as f32];
                    if let Some(cid) = self
                        .loot_containers
                        .nearest_closed_smashable_on_segment(p0, p1, 55.0)
                    {
                        let _ = self.open_loot_container_by_id(cid, &mut frame_world_audio_cues);
                    }
                }
                for &(pos, _, _) in &frame_projectile_visuals.impacts[impacts_before_tick..] {
                    if let Some(cid) = self
                        .loot_containers
                        .nearest_closed_smashable_on_segment(pos, pos, 64.0)
                    {
                        let _ = self.open_loot_container_by_id(cid, &mut frame_world_audio_cues);
                    }
                }
            }
            let has_non_proj_shots = non_proj_shot_vfx_end > shot_vfx_before_tick;
            let has_non_proj_impacts = non_proj_impacts_end > impacts_before_tick;
            let has_non_proj_explosions = non_proj_explosions_end > explosions_before_tick;
            if self.early_campaign.is_some()
                && (has_non_proj_shots || has_non_proj_impacts || has_non_proj_explosions)
            {
                let eye = self.mover.eye();
                self.apply_early_campaign_weapon_hits(
                    eye,
                    &frame_shot_vfx[shot_vfx_before_tick..non_proj_shot_vfx_end],
                    &frame_projectile_visuals.impacts[impacts_before_tick..non_proj_impacts_end],
                    &frame_projectile_visuals.explosions[explosions_before_tick..non_proj_explosions_end],
                );
            }

            // Unified 6-Vault-Hunter `skill_effects::ActionSkillRuntime` activation & ticking for ALL 6 classes
            // (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED host stand-in).
            let active_class = self.front_end_menu.selected_class;
            self.sync_skill_runtime_profile();
            let player_pos_f32 = [
                self.mover.location[0] as f32,
                self.mover.location[1] as f32,
                self.mover.location[2] as f32,
            ];
            let [fwd_d, _, _] = rotator_axes(self.mover.view);
            let player_fwd_f32 = [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32];
            let skill_enemies = self.collect_skill_runtime_enemies();
            let prev_rt_phase = self.skill_runtime.phase();
            // When Maya has an active live loadout or VM `GameplayWorld`, those systems are the
            // authoritative Phaselock owners (`self.phaselock_play` / VM `ActionSkillCooldownPool`);
            // keep `skill_runtime` out of Siren activation so Phaselock effects never double-fire
            // or clobber VM cooldown HUD state on empty-air presses.
            let siren_owned_by_phaselock_play =
                active_class == VaultHunterClass::Siren
                    && (self.loadout.is_some() || self.gameplay.is_some());
            if effective_phaselock_pressed && combat_actions_allowed && !siren_owned_by_phaselock_play {
                let use_siren_augment_runtime = active_class == VaultHunterClass::Siren
                    && self.live_skill_mods.phaselock_unlocked
                    && (self.live_skill_mods.helios_rank > 0
                        || self.live_skill_mods.ruin_rank > 0
                        || self.live_skill_mods.converge_rank > 0);
                if active_class == VaultHunterClass::Siren && !use_siren_augment_runtime {
                    let outcome = self.activate_maya_phaselock_detailed();
                    if matches!(
                        outcome,
                        crate::skill_effects::PhaselockActivationOutcome::Whiffed { .. }
                    ) {
                        frame_arms_action = Some(ArmsAction::PhaselockMiss);
                        frame_world_audio_cues.push(WorldAudioCue::PhaselockMiss);
                    } else if matches!(
                        outcome,
                        crate::skill_effects::PhaselockActivationOutcome::Lifted(_)
                            | crate::skill_effects::PhaselockActivationOutcome::BossInstantBlast(_)
                    ) {
                        frame_arms_action = Some(ArmsAction::PhaselockCast);
                    }
                    self.drain_and_apply_maya_combat_events(&skill_enemies);
                } else {
                    let act_events = self.skill_runtime.activate(
                        player_pos_f32,
                        player_fwd_f32,
                        &skill_enemies,
                        None,
                    );
                    self.process_skill_runtime_events(act_events, &mut frame_projectile_visuals);
                    self.drain_and_apply_maya_combat_events(&skill_enemies);
                    let player_yaw_rad =
                        (f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
                    let kind = vault_hunter_to_action_skill(active_class);
                    let cd_mult = (1.0 / (1.0 + self.equipped_gear_stats.cooldown_rate_bonus).max(0.25))
                        .clamp(0.25, 2.0);
                    let _ = self.action_skill.activate(
                        kind,
                        player_pos_f32,
                        player_yaw_rad,
                        cd_mult,
                        0.0,
                    );
                }
            }
            {
                if active_class == VaultHunterClass::Assassin
                    && self.skill_runtime.is_cloaked()
                    && !self.action_skill.stealth_active()
                {
                    let break_evs = self.skill_runtime.on_player_attack();
                    self.process_skill_runtime_events(break_evs, &mut frame_projectile_visuals);
                }
                let maya_mods_opt = (active_class == VaultHunterClass::Siren)
                    .then_some(&self.live_skill_mods);
                let tick_events = self.skill_runtime.tick(
                    DEFAULT_STEP_SECONDS,
                    player_pos_f32,
                    &skill_enemies,
                    maya_mods_opt,
                );
                self.process_skill_runtime_events(tick_events, &mut frame_projectile_visuals);
                self.drain_and_apply_maya_combat_events(&skill_enemies);
            }
            let _ = self.step_live_phaselock_vfx_frame_sync(DEFAULT_STEP_SECONDS);
            self.sync_wave39_sidequest_live_step(DEFAULT_STEP_SECONDS);
            if active_class != VaultHunterClass::Siren {
                // Keep legacy `action_skill` timers mirrored without double-dealing damage or double-healing.
                let mut empty_range = SanctuaryRangeCombatState::empty();
                let _ = self.action_skill.step(
                    DEFAULT_STEP_SECONDS,
                    player_pos_f32,
                    &mut empty_range,
                );
            }
            if self.skill_runtime.phase() != prev_rt_phase {
                self.sync_active_weapon_skill_modifiers();
            }
            self.sync_fleet_move_speed();

            // Step opening-campaign story state machine BEFORE generic world/range combat on each
            // fixed tick so boss-intro cinematic freeze-frames (`boss_intro_card.is_some()` or
            // `freeze_frame_alpha > 0.5`) gate ALL hostiles and incoming projectiles starting on
            // the exact trigger tick (lanes STORY-C3 / L5-G1; UNVERIFIED host stand-in).
            self.step_early_campaign_slice(
                DEFAULT_STEP_SECONDS,
                &mut ec_accum,
                &mut frame_arms_action,
                &mut starter_pistol_granted_this_step,
            );
            self.update_checkpoint_and_station_proximity(player_pos_f32);
            self.step_glacial_opening_camera_framing(DEFAULT_STEP_SECONDS);
            self.step_flynt_deck_grate_hazard(DEFAULT_STEP_SECONDS);
            self.sync_story_encounters_to_world_director();
            self.sync_early_campaign_targets_into_registry();
            self.sync_and_tick_angel_vog(ec_accum.echo_caller.as_ref(), DEFAULT_STEP_SECONDS);
            early_campaign_dirty_after_step = false;

            // Step open-world `WorldEncounterDirector` enemies & incoming melee/projectile combat
            // (lane PHASE-BC-LIVE-WIRE / L5-G1 / Phase 3 unified AI; UNVERIFIED).
            if self.world_encounters.is_some() {
                let occupied_veh_idx_before_enc = self.vehicles.active_vehicle_idx;
                if !self.is_boss_intro_freeze_active() {
                    self.step_world_encounters_and_enemy_projectiles(
                        DEFAULT_STEP_SECONDS,
                        &mut frame_projectile_visuals,
                    );
                }
                self.drain_and_apply_vehicle_damage_events(
                    occupied_veh_idx_before_enc,
                    &mut frame_projectile_visuals,
                );
                let _ = self.vehicles.reclaim_expired_wrecks();
                self.sync_world_encounters_snapshots_and_registry();
            }

            // Step hostile Sanctuary range combatants and route attacks into HostPlayDownRuntime (lane SL3 / L5-G1; UNVERIFIED).
            if !self.sanctuary_range.combatants().is_empty() && !self.is_boss_intro_freeze_active() {
                let player_alive_for_range = self.host_down.phase() == DownPhase::Alive
                    && !self.is_player_downed_by_vm()
                    && !self.is_in_respawn_cinematic()
                    && !self.is_player_cloaked()
                    && !self.is_boss_intro_freeze_active();
                let attacks = self.sanctuary_range.step(
                    DEFAULT_STEP_SECONDS,
                    self.mover.location,
                    player_alive_for_range,
                );
                let dot_kills = self.sanctuary_range.drain_kill_events();
                if !dot_kills.is_empty() {
                    let tbl = self.sanctuary_range.pawn_health_table();
                    self.target_registry.sync_range_health(&tbl);
                    {
                        let mut stats = self.stats.borrow_mut();
                        stats.combat_kills =
                            stats.combat_kills.saturating_add(dot_kills.len() as u64);
                    }
                    for kill_ev in dot_kills {
                        self.handle_range_kill_event(kill_ev);
                    }
                }
                for atk in attacks {
                    if self.is_boss_intro_freeze_active() {
                        break;
                    }
                    let prev_shield = self.host_shield;
                    let hp_before = self.host_health;
                    let attacker_pos = self
                        .sanctuary_range
                        .combatants()
                        .iter()
                        .find(|c| c.id == atk.source_id)
                        .map(|c| c.location);
                    let ev = self.host_down.apply_incoming_damage(
                        atk.damage,
                        &mut self.host_shield,
                        &mut self.host_health,
                        self.host_max_health,
                    );
                    combat::trace_incoming_combat_damage(
                        f64::from(self.sim_time_sec),
                        "sanctuary_range",
                        &atk.source_id,
                        atk.damage,
                        self.host_health,
                        self.host_max_health,
                        self.host_shield,
                        ev.entered_ffyl,
                    );
                    self.host_shield_delay_timer = self.host_shield_recharge_delay;
                    self.on_player_shield_damaged(prev_shield);
                    let _ = self.action_skill.on_player_damaged(atk.damage);
                    if let Some(pos) = attacker_pos {
                        let is_shield_hit = prev_shield > 0.0 && self.host_health >= hp_before;
                        self.push_directional_damage_arc(pos, is_shield_hit);
                    }
                    if self.host_health < hp_before {
                        self.host_down_health_override = true;
                    }
                    if let Some(hud) = self.last_hud.as_mut() {
                        hud.health = Some(self.host_health);
                        hud.max_health = Some(self.host_max_health);
                        hud.shield = Some(self.host_shield);
                        hud.max_shield = Some(self.host_max_shield);
                    }
                    if ev.entered_ffyl {
                        self.host_down_health_override = true;
                        if let Some(hud) = self.last_hud.as_mut() {
                            hud.down_phase = DownPhase::Downed;
                        }
                        self.set_status_toast("FIGHT FOR YOUR LIFE!");
                    }
                }
            }

            // Decay WD3 hitmarker, directional damage arcs, +XP popups, LEVEL UP! banner, and enemy bar linger timers.
            self.tick_target_enemy_linger(DEFAULT_STEP_SECONDS);
            if let Some((_, rem)) = self.hitmarker.as_mut() {
                *rem -= DEFAULT_STEP_SECONDS;
                if !rem.is_finite() || *rem <= 0.0 {
                    self.hitmarker = None;
                    self.clear_active_hitmarker_kind();
                }
            }
            self.directional_damage_arcs.retain_mut(|(_, rem)| {
                *rem -= DEFAULT_STEP_SECONDS;
                rem.is_finite() && *rem > 0.0
            });
            self.xp_popups.retain_mut(|p| {
                p.age_s += DEFAULT_STEP_SECONDS;
                p.age_s.is_finite() && p.age_s < p.max_age_s
            });
            if let Some((_, rem)) = self.level_up_banner.as_mut() {
                *rem -= DEFAULT_STEP_SECONDS;
                if !rem.is_finite() || *rem <= 0.0 {
                    self.level_up_banner = None;
                }
            }

            // Step standalone interactive FFYL Give Up (`[E]` hold) and FFYL / Second Wind / New-U timers.
            // While `Downed` under a non-pausing modal or fly cam, pass `holding = false` so partial
            // Give Up progress decays cleanly instead of freezing mid-bar.
            if self.host_down.phase() == DownPhase::Downed {
                let holding_give_up = self.interact_held
                    && !mission_turn_in_was_open
                    && !fast_travel_was_open
                    && !quick_change_was_open
                    && !vendor_was_open
                    && !inventory_was_open
                    && self.fly.is_none();
                let give_up_ev = self.host_down.update_give_up(holding_give_up, DEFAULT_STEP_SECONDS);
                if give_up_ev.bled_out {
                    self.status_toast = None;
                }
            } else if matches!(
                self.host_down.phase(),
                DownPhase::BleedingOut | DownPhase::Respawning
            ) {
                self.interact_held = false;
            }
            if self.host_down.respawn_stage() != RespawnStage::PostArrivalCostNotice {
                self.host_down.set_respawn_cash_before_fee(self.player_money);
            }
            let down_ev = self.host_down.step(DEFAULT_STEP_SECONDS);
            let _ = self.tick_quick_change_death_guard();
            let hp_frac = if self.host_max_health > 0.0 {
                (self.host_health / self.host_max_health).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let shield_frac = if self.host_max_shield > 0.0 {
                (self.host_shield / self.host_max_shield).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let _ = self
                .host_down
                .step_combat_feedback(DEFAULT_STEP_SECONDS, hp_frac, shield_frac);
            if self.is_in_respawn_cinematic() {
                if self.mission_turn_in.borrow().is_open() {
                    self.mission_turn_in.borrow_mut().close();
                    self.pending_mission_turn_in = None;
                }
                if self.inventory.is_open() {
                    let _ = self.inventory.close();
                }
                if self.vendors.is_open() {
                    let _ = self.vendors.close();
                }
                self.fast_travel_menu.open = false;
            }
            if down_ev.bled_out {
                self.status_toast = None;
            }
            if matches!(
                self.host_down.phase(),
                DownPhase::BleedingOut | DownPhase::Respawning
            ) || down_ev.bled_out
            {
                self.interact_held = false;
            }
            if let Some(handoff) = down_ev.respawn_handoff {
                let (station_loc, exit_loc, exit_rot) =
                    self.select_active_new_u_respawn_pose(handoff.location, handoff.rotation);
                self.teleport_to_rerez_exit(station_loc, exit_loc, exit_rot);
                {
                    let mut stats = self.stats.borrow_mut();
                    stats.respawns = stats.respawns.saturating_add(1);
                    stats.end = self.mover.location;
                }
                let (hf, sf) = down_ev.respawn_restore_fractions.unwrap_or((1.0, 1.0));
                let max_hp = self.host_max_health.max(1.0);
                let max_sh = self.host_max_shield.max(0.0);
                self.host_health = (max_hp * hf).clamp(1.0, max_hp);
                self.host_shield = (max_sh * sf).clamp(0.0, max_sh);
                self.host_shield_delay_timer = 0.0;
                self.host_down_health_override = self.host_health < max_hp;
                self.refill_respawn_ammo();
                self.fast_travel_arrival_no_fee = false;
                self.status_toast = None;
                if let Some(hud) = self.last_hud.as_mut() {
                    hud.health = Some(self.host_health);
                    hud.max_health = Some(max_hp);
                    hud.shield = Some(self.host_shield);
                    hud.max_shield = Some(max_sh);
                    hud.down_phase = DownPhase::Alive;
                    hud.bleedout_remaining = 0.0;
                }
            }
            if let Some(mut notice) = self.host_down.take_respawn_cost_notice() {
                if self.fast_travel_arrival_no_fee {
                    self.fast_travel_arrival_no_fee = false;
                } else {
                    // Floored 7% New-U cash reconstruction fee (`down::compute_new_u_fee_floored_i64`;
                    // Wave 6 live wire, **UNVERIFIED** floor variant alongside live half-up).
                    let floored_fee = crate::down::compute_new_u_fee_floored_i64(i64::from(
                        self.player_money,
                    ))
                    .clamp(0, i64::from(self.player_money)) as u32;
                    self.player_money = self.player_money.saturating_sub(floored_fee);
                    notice.fee = floored_fee;
                    notice.remaining_cash = self.player_money;
                    // Keep the left Reconstruction dialog `Fee: $X` text synchronized with the
                    // exact floored deduction shown in the right `-$X` cash popup.
                    notice.body = self.host_down.respawn_dialog_strings().format_body(floored_fee);
                    self.last_respawn_cost_notice = Some(notice.clone());
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        bridge.push_respawn_cost_notice(notice);
                    }
                }
            }
            self.sync_host_down_constraints();

            self.step_host_shield_and_skill_regen(DEFAULT_STEP_SECONDS);
            let _ = self.step_phaselock_orb_motion(DEFAULT_STEP_SECONDS);
            if self.loadout.is_some() {
                let vx = self.mover.velocity[0];
                let vy = self.mover.velocity[1];
                let speed = sqrt_f64(vx * vx + vy * vy) as f32;
                let grounded = self.mover.physics == Physics::Walking;
                self.weapon_feel.step(DEFAULT_STEP_SECONDS, speed, grounded, self.ads_held);
                self.step_live_gun_feel_and_viewmodel(DEFAULT_STEP_SECONDS);
                let (dyaw_rad, dpitch_rad) = match self.prev_sway_view {
                    Some(prev) => {
                        let ru_to_rad = std::f64::consts::TAU / 65536.0;
                        let dy = f64::from(frame::normalize_axis(
                            self.mover.view.yaw.wrapping_sub(prev.yaw),
                        )) * ru_to_rad;
                        let dp = f64::from(frame::normalize_axis(
                            self.mover.view.pitch.wrapping_sub(prev.pitch),
                        )) * ru_to_rad;
                        (dy as f32, dp as f32)
                    }
                    None => (0.0, 0.0),
                };
                self.prev_sway_view = Some(self.mover.view);
                self.viewmodel_sway.step(
                    DEFAULT_STEP_SECONDS,
                    dyaw_rad,
                    dpitch_rad,
                    self.ads_state.zoom_effect(),
                );
                self.crosshair_bloom = (self.crosshair_bloom - 2.8 * DEFAULT_STEP_SECONDS).max(0.0);
            } else {
                self.prev_sway_view = Some(self.mover.view);
            }

            // Step interactive Sanctuary loot, Marcus, vendors, and doors AFTER `GameplayWorld` with strict `E` priority:
            //   1. Vendor / Inventory modal open (handled above, never falls through)
            //   2. Live GameplayWorld pickup/NPC (`gameplay_interact_used` / `hud.target_prompt`)
            //   3. Ground loot pickup -> `[E] Pick up <Item>`
            //   4. Marcus Fire Mission giver -> `[E] Talk to Marcus` / `[E] Turn In Mission`
            //   5. Vending machine -> `[E] <Vendor Name>`
            //   6. Closed loot container -> `[E] Open <Container>`
            //   7. Sanctuary door -> `[E] Open/Close <Door>`
            if !self.vendors.is_empty() {
                self.vendors.step(DEFAULT_STEP_SECONDS);
            }

            let modal_open = fast_travel_was_open || vendor_was_open || inventory_was_open;
            let host_down_blocking_interact = self.host_down.phase() != DownPhase::Alive
                || self.down_constraints.phase != DownPhase::Alive
                || self.is_in_respawn_cinematic();
            if modal_open {
                self.reset_hold_interact();
            } else if host_down_blocking_interact || self.fly.is_some() {
                // Keep `self.interact_held` intact for FFYL Give Up while clearing loot hold state.
                self.hold_interact.tracker.reset();
                self.hold_interact.vacuum.clear();
            }
            let tick_door_cues_start = frame_door_audio_cues.len();
            let mut interact_consumed = modal_open || gameplay_interact_used || host_down_blocking_interact;
            let mut hold_interact_stepped_this_tick = false;
            if self.fly.is_none() && !modal_open && !host_down_blocking_interact {
                // Firing range trigger zone: GoToRange -> KillTargetWithFire + spawn range targets (lane SL3).
                let entered_range = self
                    .sanctuary_mission
                    .as_mut()
                    .is_some_and(|m| m.on_player_position(self.mover.location));
                if entered_range {
                    self.ensure_default_range_targets();
                    self.sync_sanctuary_range_snapshots();
                    self.push_audio_cue(PlayAudioCue::MissionObjective);
                    let range_line = "You are at the range. Take down the target to complete the drill.";
                    self.set_dialog_subtitle(
                        "Marcus",
                        range_line,
                        Self::dialog_subtitle_duration_sec(range_line, None),
                    );
                    self.set_status_toast("Firing Range Reached - Defeat Target");
                }

                let hud_has_target = self
                    .last_hud
                    .as_ref()
                    .and_then(|h| h.target_prompt.as_deref())
                    .is_some();
                let eye = self.mover.eye();
                let rot = self.mover.view;

                if !hud_has_target {
                    let loot_aim = if !self.loot.is_empty() {
                        self.loot.update_aim(&self.world, eye, rot).map(|(t, _)| t)
                    } else {
                        None
                    };
                    let mission_aim = self
                        .sanctuary_mission
                        .as_ref()
                        .and_then(|m| m.aim_prompt(eye, rot));
                    let vendor_aim = if !self.vendors.is_empty() {
                        self.vendors.update_aim(&self.world, eye, rot).map(|(idx, _)| idx)
                    } else {
                        None
                    };
                    let ft_aim = if !self.fast_travel_stations.stations().is_empty() {
                        let [fwd_d, _, _] = rotator_axes(rot);
                        self.fast_travel_stations.aimed_station(
                            [eye[0] as f32, eye[1] as f32, eye[2] as f32],
                            [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32],
                        ).is_some()
                    } else {
                        false
                    };
                    let wd2_container_aim = if !self.loot_containers.is_empty() {
                        let [fwd_d, _, _] = rotator_axes(rot);
                        self.loot_containers.nearest_closed_in_range(
                            [eye[0] as f32, eye[1] as f32, eye[2] as f32],
                            [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32],
                            LOOT_CONTAINER_INTERACT_RANGE_UU,
                        )
                    } else {
                        None
                    };

                    // Consume buffered Use (`[E]`) press from `InputBuffer` when an interactive
                    // target is ready (Wave 5 P5-04 / P5-19; interactive mode only).
                    if self.script.is_none()
                        && !interact_consumed
                        && let Some(bridge) = self.action_bridge.as_ref()
                    {
                        let use_target_ready = self.vehicles.is_driving()
                            || (self.vehicles.supports_vehicles
                                && (self
                                    .vehicles
                                    .nearest_enterable_vehicle(
                                        self.mover.location,
                                        DEFAULT_VEHICLE_ENTER_RADIUS_UU,
                                    )
                                    .is_some()
                                    || self
                                        .vehicles
                                        .nearest_station_in_range(self.mover.location)
                                        .is_some()))
                            || loot_aim.is_some()
                            || mission_aim.is_some()
                            || vendor_aim.is_some()
                            || ft_aim
                            || wd2_container_aim.is_some()
                            || ec_accum.interact_prompt.is_some()
                            || self.quick_change_station_interact_prompt().is_some()
                            || self.sanctuary_living_world_interact_prompt().is_some()
                            || self.fur_sample_interact_prompt().is_some()
                            || self.campaign_npc_interact_prompt().is_some()
                            || (!self.doors.is_empty()
                                && self.doors.update_aim(&self.world, eye, rot).is_some());
                        if actions.interact {
                            let _ = bridge.consume_buffered_use();
                        } else if use_target_ready && bridge.consume_buffered_use() {
                            actions.interact = true;
                        }
                    }

                    let is_aimed_ground_pickup = matches!(loot_aim, Some(LootAimTarget::Pickup(_)));
                    let is_cabinet_pistol_aimed = is_aimed_ground_pickup
                        && self.loot.peek_aimed_pickup().is_some_and(|p| {
                            Some(p.id) == self.cabinet_perched_pistol_id
                        });
                    let higher_priority_vehicle = self.vehicles.is_driving()
                        || (self.vehicles.supports_vehicles
                            && (self
                                .vehicles
                                .nearest_enterable_vehicle(
                                    self.mover.location,
                                    DEFAULT_VEHICLE_ENTER_RADIUS_UU,
                                )
                                .is_some()
                                || self
                                    .vehicles
                                    .nearest_station_in_range(self.mover.location)
                                    .is_some()));

                    // Live Hold-[E] Direct-Equip & Tap-[E] Pickup for aimed ground loot (Wave 8C):
                    // When the player physically holds/releases `[E]` (`interact_held` or active
                    // `HoldInteractTracker`), route aimed ground loot through `step_hold_interact_with_arms`
                    // so quick tap picks up on release, hold >= 0.28s direct-equips/vacuums, and
                    // Priority #3 never double-picks up. Pure one-shot scripted `PlayActions { interact: true }`
                    // (without `interact_held`) still uses Priority #3 directly for script compatibility.
                    if !interact_consumed
                        && !higher_priority_vehicle
                        && is_aimed_ground_pickup
                        && !is_cabinet_pistol_aimed
                        && (self.interact_held || self.hold_interact.tracker.is_down())
                    {
                        let hold_rep = self.step_hold_interact_with_arms(
                            DEFAULT_STEP_SECONDS,
                            self.interact_held,
                            &mut frame_arms_action,
                        );
                        hold_interact_stepped_this_tick = true;
                        if hold_rep.picked_up_id.is_some()
                            || hold_rep.direct_equipped_id.is_some()
                            || !hold_rep.vacuumed_ids.is_empty()
                        {
                            let mut stats = self.stats.borrow_mut();
                            stats.interact_uses = stats.interact_uses.saturating_add(1);
                        }
                        interact_consumed = true;
                    }

                    if actions.interact && !interact_consumed {
                        // Priority #2b: Catch-A-Ride vehicle collision-safe exit / enter / station deploy (lane PHASE-BC-LIVE-WIRE / P5-18 / P5-19 / #1494; UNVERIFIED).
                        if self.vehicles.is_driving() {
                            if self.exit_active_vehicle_with_collision().is_some() {
                                let mut stats = self.stats.borrow_mut();
                                stats.interact_uses = stats.interact_uses.saturating_add(1);
                                interact_consumed = true;
                            }
                        } else if self.vehicles.supports_vehicles
                            && self
                                .vehicles
                                .nearest_enterable_vehicle(
                                    self.mover.location,
                                    DEFAULT_VEHICLE_ENTER_RADIUS_UU,
                                )
                                .is_some()
                        {
                            if let Some(VehicleSeatTransition::Entered(v_idx)) =
                                self.vehicles.toggle_enter_exit_with_collision(
                                    self.mover.location,
                                    Some(&self.world),
                                )
                            {
                                if let Some(ec) = self.early_campaign.as_mut() {
                                    ec.notify_vehicle_entered();
                                }
                                if let Some(bridge) = self.action_bridge.as_ref() {
                                    bridge.clear_crouch_toggle();
                                    bridge.clear_ads_toggle();
                                }
                                let label = self
                                    .vehicles
                                    .vehicles
                                    .get(v_idx)
                                    .map_or("Vehicle", |v| v.chassis.label());
                                self.set_status_toast(format!("Driving {label}"));
                                let mut stats = self.stats.borrow_mut();
                                stats.interact_uses = stats.interact_uses.saturating_add(1);
                                interact_consumed = true;
                            }
                        } else if self.vehicles.supports_vehicles
                            && let Some(st_idx) =
                                self.vehicles.nearest_station_in_range(self.mover.location)
                        {
                            if self.vehicles.is_station_locked(st_idx) {
                                let msg = self
                                    .vehicles
                                    .station_prompt(st_idx)
                                    .unwrap_or_else(|| "[LOCKED] Power Core Required".to_string());
                                self.set_status_toast(msg);
                                frame_world_audio_cues.push(WorldAudioCue::VendorDenied);
                                interact_consumed = true;
                            } else {
                                let chassis = self.vehicles.menu.selected_chassis;
                                let turret = self.vehicles.menu.selected_turret;
                                let skin = self.vehicles.menu.selected_skin_idx;
                                let level = self.player_level.clamp(1, 80) as u8;
                                if self
                                    .vehicles
                                    .deploy_vehicle(st_idx, chassis, turret, skin, level)
                                    .is_some()
                                {
                                    self.vehicles.menu.cycle_chassis();
                                    self.set_status_toast(format!(
                                        "Catch-A-Ride: Deployed {} ({})",
                                        chassis.label(),
                                        turret.label()
                                    ));
                                    let mut stats = self.stats.borrow_mut();
                                    stats.interact_uses = stats.interact_uses.saturating_add(1);
                                    interact_consumed = true;
                                }
                            }
                        }
                        // Priority #3: live ground loot pickup (checks backpack capacity before removing item!).
                        else if matches!(loot_aim, Some(LootAimTarget::Pickup(_))) {
                            let aimed_flavor = self.loot.peek_aimed_pickup().and_then(|p| p.flavor);
                            let blocked_by_full_backpack = self.loot.peek_aimed_pickup().is_some_and(|p| match &p.kind {
                                LootPickupKind::Weapon { .. } => {
                                    self.loadout.as_ref().map_or(0, PlayLoadout::len) >= MAX_LOADOUT_SLOTS
                                        && self.inventory.is_full()
                                }
                                LootPickupKind::Gear { .. } => self.inventory.is_full(),
                                _ => false,
                            });
                            if blocked_by_full_backpack {
                                frame_world_audio_cues.push(WorldAudioCue::VendorDenied);
                                self.inventory.set_toast("BACKPACK FULL", true);
                                if self.echo {
                                    println!("loot: BACKPACK FULL (cannot pick up item)");
                                }
                                interact_consumed = true;
                            } else if self.mission_turn_in_modal_enabled
                                && !self.mission_turn_in.borrow().is_open()
                                && self.loot.peek_aimed_pickup().is_some_and(|p| {
                                    Some(p.id) == self.cabinet_perched_pistol_id
                                })
                            {
                                let half_h = self.player_capsule_half_height();
                                let player_feet = [
                                    self.mover.location[0] as f32,
                                    self.mover.location[1] as f32,
                                    (self.mover.location[2] - half_h) as f32,
                                ];
                                let [fwd_d, _, _] = rotator_axes(self.mover.view);
                                let forward = [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32];
                                let view = self.build_my_first_gun_turn_in_view();
                                self.mission_turn_in.borrow_mut().open_turn_in(view);
                                self.pending_mission_turn_in =
                                    Some(PendingMissionTurnIn::EarlyCampaignPistolCabinet {
                                        player_feet,
                                        forward,
                                    });
                                let mut stats = self.stats.borrow_mut();
                                stats.interact_uses = stats.interact_uses.saturating_add(1);
                                interact_consumed = true;
                            } else if let Some(collected) = self.loot.collect_aimed_pickup() {
                                let picked_cabinet_pistol =
                                    Some(collected.id) == self.cabinet_perched_pistol_id;
                                if picked_cabinet_pistol {
                                    self.cabinet_perched_pistol_id = None;
                                }
                                frame_world_audio_cues.push(collected.audio_cue);
                                if picked_cabinet_pistol
                                    && let Some(outcome) = self
                                        .early_campaign
                                        .as_mut()
                                        .and_then(|ec| ec.complete_pistol_cabinet_pickup(&mut self.doors))
                                {
                                    self.apply_early_campaign_interact_outcome(
                                        outcome,
                                        &mut frame_arms_action,
                                        &mut starter_pistol_granted_this_step,
                                        true,
                                    );
                                    early_campaign_dirty_after_step = true;
                                } else {
                                    let _ = aimed_flavor;
                                    self.apply_collected_pickup(collected, &mut frame_arms_action);
                                }
                                {
                                    let mut stats = self.stats.borrow_mut();
                                    stats.interact_uses = stats.interact_uses.saturating_add(1);
                                }
                                interact_consumed = true;
                            }
                        }
                        // Priority #4: Sanctuary Fire Mission giver (Marcus).
                        else if mission_aim.is_some()
                            && self.mission_turn_in_modal_enabled
                            && !self.mission_turn_in.borrow().is_open()
                            && self
                                .sanctuary_mission
                                .as_ref()
                                .is_some_and(|m| m.stage() == SanctuaryFireMissionStage::ReadyToTurnIn)
                        {
                            if let Some(m) = self.sanctuary_mission.as_ref() {
                                let view = crate::missions_movie::MissionTurnInView {
                                    title: m.mission_title().to_string(),
                                    is_story: false,
                                    level: self.player_level.max(1),
                                    difficulty: "normal".to_string(),
                                    summary: "Report back to Marcus to collect your mission reward."
                                        .to_string(),
                                    description: "Target practice complete. Confirm to receive your XP and credit payout."
                                        .to_string(),
                                    turn_in_giver: "Marcus".to_string(),
                                    xp_reward: m.reward_xp(),
                                    cash_reward: m.reward_credits(),
                                    gear_reward: None,
                                    is_accept_vs_turnin: false,
                                };
                                self.mission_turn_in.borrow_mut().open_turn_in(view);
                                self.pending_mission_turn_in =
                                    Some(PendingMissionTurnIn::SanctuaryFireMission { eye, rot });
                                {
                                    let mut stats = self.stats.borrow_mut();
                                    stats.interact_uses = stats.interact_uses.saturating_add(1);
                                }
                                interact_consumed = true;
                            }
                        }
                        else if mission_aim.is_some()
                            && let Some(interaction) = self
                                .sanctuary_mission
                                .as_mut()
                                .and_then(|m| m.try_interact(eye, rot))
                        {
                            {
                                let mut stats = self.stats.borrow_mut();
                                stats.interact_uses = stats.interact_uses.saturating_add(1);
                            }
                            if interaction.accepted {
                                self.ensure_default_range_targets();
                                self.sync_sanctuary_range_snapshots();
                                self.push_audio_cue(PlayAudioCue::MissionAccept);
                                let accept_line = "Head to the firing range and test your weapon on the target.";
                                self.set_dialog_subtitle(
                                    "Marcus",
                                    accept_line,
                                    Self::dialog_subtitle_duration_sec(accept_line, None),
                                );
                                self.set_status_toast(interaction.status_toast);
                            } else if interaction.completed {
                                self.apply_sanctuary_mission_completion(
                                    interaction.reward_xp,
                                    interaction.reward_credits,
                                    interaction.reward_drop_pos,
                                    interaction.status_toast,
                                );
                            } else {
                                self.set_status_toast(interaction.status_toast);
                            }
                            interact_consumed = true;
                        }
                        // Priority #5: vending machine.
                        else if vendor_aim.is_some()
                            && let Some(cue) = self.vendors.open_aimed()
                        {
                            self.black_market_selected_index = 0;
                            self.black_market_toast = None;
                            frame_world_audio_cues.push(cue);
                            {
                                let mut stats = self.stats.borrow_mut();
                                stats.interact_uses = stats.interact_uses.saturating_add(1);
                            }
                            interact_consumed = true;
                        }
                        // Priority #5b: Fast Travel Station (`[E] TRAVEL`).
                        else if ft_aim {
                            self.open_fast_travel_menu();
                            {
                                let mut stats = self.stats.borrow_mut();
                                stats.interact_uses = stats.interact_uses.saturating_add(1);
                            }
                            interact_consumed = true;
                        }
                        // Priority #5c: Data-driven CampaignMissionRunner NPC `!`/`?` marker accept/turn-in
                        // (lane PHASE-BC-LIVE-WIRE + W6-9; UNVERIFIED). When the unlocked Chapter 1
                        // `Ep1_WeaponLocker` is right in front of the player, let Priority #6 open its
                        // two-page turn-in screen instead of letting an adjacent NPC `!` marker shadow it.
                        else if {
                            let half_h = self.player_capsule_half_height();
                            let p_feet = [
                                self.mover.location[0] as f32,
                                self.mover.location[1] as f32,
                                (self.mover.location[2] - half_h) as f32,
                            ];
                            !self.is_near_unlocked_pistol_cabinet(p_feet)
                        } {
                            if self.mission_turn_in_modal_enabled
                                && !self.mission_turn_in.borrow().is_open()
                                && let Some(marker) = self.nearest_campaign_npc_marker_in_range()
                                && marker.kind == crate::sanctuary_slice::NpcMarkerKind::TurnInQuestion
                            {
                                let (title, is_story, level, summary, description, xp_reward, cash_reward) =
                                    if let Some(def) = self.campaign_missions.mission(&marker.mission_id) {
                                        let desc = if def.turn_in_summary.is_empty() {
                                            def.summary.clone()
                                        } else {
                                            def.turn_in_summary.clone()
                                        };
                                        (
                                            def.title.clone(),
                                            def.is_plot,
                                            def.level.max(1),
                                            def.summary.clone(),
                                            desc,
                                            def.reward_xp,
                                            def.reward_money,
                                        )
                                    } else {
                                        (
                                            marker.mission_id.clone(),
                                            false,
                                            self.player_level.max(1),
                                            format!("Turn in to {}.", marker.npc_name),
                                            format!(
                                                "Mission objectives complete. Confirm with {} to collect your reward.",
                                                marker.npc_name
                                            ),
                                            0,
                                            0,
                                        )
                                    };
                                let view = crate::missions_movie::MissionTurnInView {
                                    title,
                                    is_story,
                                    level,
                                    difficulty: "normal".to_string(),
                                    summary,
                                    description,
                                    turn_in_giver: marker.npc_name.clone(),
                                    xp_reward,
                                    cash_reward,
                                    gear_reward: None,
                                    is_accept_vs_turnin: false,
                                };
                                self.mission_turn_in.borrow_mut().open_turn_in(view);
                                self.pending_mission_turn_in =
                                    Some(PendingMissionTurnIn::CampaignNpcMarker {
                                        mission_id: marker.mission_id,
                                        npc_name: marker.npc_name,
                                        is_story,
                                    });
                                {
                                    let mut stats = self.stats.borrow_mut();
                                    stats.interact_uses = stats.interact_uses.saturating_add(1);
                                }
                                interact_consumed = true;
                            } else if self.try_interact_campaign_npc_marker() {
                                {
                                    let mut stats = self.stats.borrow_mut();
                                    stats.interact_uses = stats.interact_uses.saturating_add(1);
                                }
                                interact_consumed = true;
                            }
                        }
                    }

                    // Priority #6: Early-campaign story NPCs, pickups (gun cabinet, Claptrap's Eye),
                    // switches (power breaker), turrets, & travel portals ALWAYS take priority over
                    // adjacent doors and generic loot containers so scripted/locked doors never
                    // shadow story progression.
                    if actions.interact && !interact_consumed
                        && self.try_interact_early_campaign(
                            &mut frame_arms_action,
                            &mut starter_pistol_granted_this_step,
                        )
                    {
                        interact_consumed = true;
                        early_campaign_dirty_after_step = true;
                        self.sync_wave39_sidequest_live_step(0.0);
                    }

                    // Priority #6a: World Quick-Change Station live `[E]` activation (Wave 36; UNVERIFIED).
                    if actions.interact
                        && !interact_consumed
                        && self.try_interact_nearest_quick_change_station()
                    {
                        {
                            let mut stats = self.stats.borrow_mut();
                            stats.interact_uses = stats.interact_uses.saturating_add(1);
                        }
                        interact_consumed = true;
                    }

                    // Priority #6b: Sanctuary Living World interactive stations (Moxxi's Tip Jar,
                    // Slot Machine, Golden Chest, Michael Mamaril; Wave 14C live wire, UNVERIFIED).
                    if actions.interact
                        && !interact_consumed
                        && self.try_interact_sanctuary_living_world()
                    {
                        {
                            let mut stats = self.stats.borrow_mut();
                            stats.interact_uses = stats.interact_uses.saturating_add(1);
                        }
                        interact_consumed = true;
                    }

                    // Priority #6c: Southern Shelf Bullymong fur-sample world interactables
                    // (`fur_sample_*`; Wave 39 live wire, strictly `SouthernShelf_P`, UNVERIFIED).
                    if actions.interact
                        && !interact_consumed
                        && self.try_interact_nearest_fur_sample()
                    {
                        {
                            let mut stats = self.stats.borrow_mut();
                            stats.interact_uses = stats.interact_uses.saturating_add(1);
                        }
                        interact_consumed = true;
                        early_campaign_dirty_after_step = true;
                    }

                    // Priority #7: Interactive map doors (e.g. Sanctuary doors; checked before WD2
                    // containers, which have no world LOS trace).
                    if !self.doors.is_empty() {
                        let blocked_by_higher = matches!(loot_aim, Some(LootAimTarget::Pickup(_)))
                            || mission_aim.is_some()
                            || vendor_aim.is_some()
                            || ft_aim
                            || interact_consumed;
                        if !blocked_by_higher {
                            self.doors.update_aim(&self.world, eye, rot);
                            if actions.interact && !interact_consumed {
                                if let Some(outcome) = self.doors.try_toggle_aimed() {
                                    match outcome {
                                        crate::doors::DoorToggleOutcome::Locked => {
                                            if let Some(door) = self.doors.aimed_door() {
                                                let prompt = door.prompt_text();
                                                self.set_status_toast(prompt);
                                            }
                                            {
                                                let mut stats = self.stats.borrow_mut();
                                                stats.interact_uses =
                                                    stats.interact_uses.saturating_add(1);
                                            }
                                            interact_consumed = true;
                                        }
                                        other => {
                                            if let Some(cue) = other.audio_cue() {
                                                frame_door_audio_cues.push(cue);
                                                {
                                                    let mut stats = self.stats.borrow_mut();
                                                    stats.interact_uses =
                                                        stats.interact_uses.saturating_add(1);
                                                }
                                                if self.echo
                                                    && let Some(door) = self.doors.aimed_door()
                                                {
                                                    let verb = match cue {
                                                        DoorAudioCue::Open => "opening",
                                                        DoorAudioCue::Close => "closing",
                                                    };
                                                    println!(
                                                        "door: {verb} {} ({})",
                                                        door.display_name, door.path
                                                    );
                                                }
                                            }
                                            interact_consumed = true;
                                        }
                                    }
                                } else if let Some((locked_idx, prompt)) = self
                                    .doors
                                    .aimed_door()
                                    .filter(|d| d.is_locked())
                                    .and_then(|d| {
                                        let key = d.key;
                                        let prompt = d.prompt_text();
                                        let idx = self
                                            .doors
                                            .doors()
                                            .iter()
                                            .position(|cand| cand.key == key)?;
                                        Some((idx, prompt))
                                    })
                                {
                                    // Story-gated locked doors (`show_locked_prompt && is_locked`)
                                    // still rattle via `LockedBounce` + `VendorDenied` on `[E]` press!
                                    let _ = self.doors.trigger_locked_bounce(locked_idx);
                                    self.push_audio_cue(PlayAudioCue::VendorDenied);
                                    self.set_status_toast(prompt);
                                    {
                                        let mut stats = self.stats.borrow_mut();
                                        stats.interact_uses = stats.interact_uses.saturating_add(1);
                                    }
                                    interact_consumed = true;
                                }
                            }
                        }
                    }

                    // Priority #8a/#8b: WD2 interactive loot containers & legacy scene loot containers.
                    if actions.interact && !interact_consumed {
                        if let Some((cid, _, _)) = wd2_container_aim
                            && self.open_loot_container_by_id(cid, &mut frame_world_audio_cues)
                        {
                            interact_consumed = true;
                        } else if self.loot_containers.is_empty()
                            && matches!(loot_aim, Some(LootAimTarget::Container(_)))
                            && let Some(opened) = self.loot.open_aimed_container()
                        {
                            self.record_first_hour_challenge(
                                crate::challenges_movie::FirstHourChallengeKind::LootContainersOpened,
                                1,
                            );
                            frame_world_audio_cues.push(opened.audio_cue);
                            {
                                let mut stats = self.stats.borrow_mut();
                                stats.interact_uses = stats.interact_uses.saturating_add(1);
                            }
                            if self.echo {
                                println!(
                                    "loot: opened {} ({} drop(s) spawned)",
                                    opened.container_name,
                                    opened.spawned_pickup_ids.len()
                                );
                            }
                            interact_consumed = true;
                        }
                    }

                    // If `[E]` is held or releasing on open ground (e.g. area vacuum without aiming
                    // directly at a pickup, or releasing after aiming away), advance hold-interact
                    // once without colliding with higher-priority world targets.
                    if !hold_interact_stepped_this_tick
                        && !interact_consumed
                        && (self.interact_held || self.hold_interact.tracker.is_down())
                    {
                        let hold_rep = self.step_hold_interact_with_arms(
                            DEFAULT_STEP_SECONDS,
                            self.interact_held,
                            &mut frame_arms_action,
                        );
                        hold_interact_stepped_this_tick = true;
                        if hold_rep.picked_up_id.is_some()
                            || hold_rep.direct_equipped_id.is_some()
                            || !hold_rep.vacuumed_ids.is_empty()
                        {
                            let mut stats = self.stats.borrow_mut();
                            stats.interact_uses = stats.interact_uses.saturating_add(1);
                        }
                    }
                }
            }
            if !hold_interact_stepped_this_tick {
                self.hold_interact.denied_cooldown_sec =
                    (self.hold_interact.denied_cooldown_sec - DEFAULT_STEP_SECONDS).max(0.0);
            }

            if !self.loot.is_empty() {
                let loot_updates = self
                    .loot
                    .step_with_collision(DEFAULT_STEP_SECONDS, Some(&self.world));
                for u in loot_updates {
                    if let Some(slot) = frame_loot_updates.iter_mut().find(|prev| prev.key == u.key) {
                        *slot = u;
                    } else {
                        frame_loot_updates.push(u);
                    }
                }
                // Settled walk-over auto-pickup for Cash, Eridium, Ammo, Grenades, and Health vials
                // (never weapons or equippable gear; UNVERIFIED host radius/settle).
                let player_feet = [
                    self.mover.location[0] as f32,
                    self.mover.location[1] as f32,
                    (self.mover.location[2] - self.mover.params.shape.half_height()) as f32,
                ];
                let player_hp = self.host_health;
                let player_max_hp = self.host_max_health;
                let grenade_count = self.grenade_count;
                let grenade_max = self.grenade_max;
                let ammo_reserves = self.ammo_reserves;
                let ammo_caps = self.ammo_caps;
                let auto_collected = if self.user_options.auto_pickup_enabled {
                    self.loot.collect_auto_pickups(
                        player_feet,
                        crate::loot::AUTO_PICKUP_RADIUS_UU,
                        |pickup| match &pickup.kind {
                            LootPickupKind::Cash { .. } | LootPickupKind::Eridium { .. } => true,
                            LootPickupKind::Health { .. } => player_hp + 0.5 < player_max_hp,
                            LootPickupKind::Grenade { .. } => grenade_count < grenade_max,
                            LootPickupKind::Ammo { family, .. } => {
                                if pickup.flavor == Some(StaticPickupFlavor::GrenadePickup) {
                                    grenade_count < grenade_max
                                } else {
                                    let fi = family_index(*family);
                                    ammo_reserves[fi] < ammo_caps[fi]
                                }
                            }
                            LootPickupKind::Weapon { .. } | LootPickupKind::Gear { .. } => false,
                        },
                    )
                } else {
                    Vec::new()
                };
                for collected in auto_collected {
                    frame_world_audio_cues.push(collected.audio_cue);
                    self.apply_collected_pickup(collected, &mut frame_arms_action);
                }
            }
            if !self.doors.is_empty() {
                let step_res = self.doors.step_with_rider_carry(
                    DEFAULT_STEP_SECONDS,
                    self.mover.location,
                    &self.mover.params.shape,
                );
                if step_res.carried_door_index.is_some()
                    && step_res.rider_carry_delta.iter().all(|c| c.is_finite())
                    && step_res.rider_carry_delta.iter().any(|c| c.abs() > 1e-6)
                {
                    self.mover.location[0] += step_res.rider_carry_delta[0];
                    self.mover.location[1] += step_res.rider_carry_delta[1];
                    self.mover.location[2] += step_res.rider_carry_delta[2];
                    if step_res.rider_carry_delta[2] > 0.0 && self.mover.velocity[2] < 0.0 {
                        self.mover.velocity[2] = 0.0;
                    }
                }
                let updates = step_res.updates;
                let mut dynamic_lc_dirty = false;
                for u in updates {
                    if let Some(source) = u.collision_source {
                        self.set_collision_source_enabled(source, u.collision_enabled);
                        let cur_prog = self
                            .doors
                            .doors()
                            .iter()
                            .find(|d| d.key == u.key)
                            .map(|d| d.progress)
                            .unwrap_or(0.0);
                        if let Some((delta_src, delta_affine)) = self.doors.collision_delta_for_key(u.key)
                            && let Some(lc) = self.level_collision.as_mut()
                            && lc.set_source_transform(delta_src, delta_affine)
                        {
                            let should_rebuild = match self.last_door_bvh_state.get(&u.key).copied() {
                                None => true,
                                Some((prev_prog, prev_coll)) => {
                                    let started = (prev_prog <= 0.001 && cur_prog > 0.001)
                                        || (prev_prog >= 0.999 && cur_prog < 0.999);
                                    let finished = (cur_prog <= 0.001 || cur_prog >= 0.999)
                                        && (cur_prog - prev_prog).abs() > 1e-4;
                                    let crossed_coll = u.collision_enabled != prev_coll;
                                    let stepped_bucket = (cur_prog - prev_prog).abs() >= 0.20;
                                    started || finished || crossed_coll || stepped_bucket
                                }
                            };
                            if should_rebuild {
                                self.last_door_bvh_state
                                    .insert(u.key, (cur_prog, u.collision_enabled));
                                dynamic_lc_dirty = true;
                            }
                        }
                    }
                    if let Some(slot) = frame_door_updates.iter_mut().find(|prev| prev.key == u.key) {
                        *slot = u;
                    } else {
                        frame_door_updates.push(u);
                    }
                }
                if dynamic_lc_dirty
                    && let Some(lc) = self.level_collision.as_ref()
                {
                    self.world = lc.with_applied_source_transforms();
                }
                // Drain Wave 8A edge-triggered door / elevator / locked-rattle audio events and map
                // them into `PlayAudioCue`, suppressing duplicates already emitted by legacy
                // `frame_door_audio_cues` on this tick (Wave 8C; **UNVERIFIED**).
                let mut legacy_open_cues = frame_door_audio_cues[tick_door_cues_start..]
                    .iter()
                    .filter(|c| **c == DoorAudioCue::Open)
                    .count();
                let mut legacy_close_cues = frame_door_audio_cues[tick_door_cues_start..]
                    .iter()
                    .filter(|c| **c == DoorAudioCue::Close)
                    .count();
                for (_door_key, edge_ev) in self.doors.drain_edge_audio_events() {
                    match edge_ev {
                        crate::doors::DoorEdgeAudioEvent::DoorOpen => {
                            if legacy_open_cues > 0 {
                                legacy_open_cues -= 1;
                            } else {
                                self.push_audio_cue(PlayAudioCue::DoorOpen);
                            }
                        }
                        crate::doors::DoorEdgeAudioEvent::DoorClose => {
                            if legacy_close_cues > 0 {
                                legacy_close_cues -= 1;
                            } else {
                                self.push_audio_cue(PlayAudioCue::DoorClose);
                            }
                        }
                        crate::doors::DoorEdgeAudioEvent::LockedRattle => {
                            self.push_audio_cue(PlayAudioCue::VendorDenied);
                        }
                        crate::doors::DoorEdgeAudioEvent::ElevatorStart => {
                            if legacy_open_cues > 0 {
                                legacy_open_cues -= 1;
                            } else if legacy_close_cues > 0 {
                                legacy_close_cues -= 1;
                            } else {
                                self.push_audio_cue(PlayAudioCue::DoorOpen);
                            }
                        }
                        crate::doors::DoorEdgeAudioEvent::ElevatorArrive => {
                            self.push_audio_cue(PlayAudioCue::DoorClose);
                        }
                    }
                }
            }
            self.step_wave21_25_world_systems(DEFAULT_STEP_SECONDS);
            if let (Some(segment), Some(cursor)) = (segment, &self.script)
                && cursor.at_segment_end()
            {
                self.report_segments_before(segment.saturating_add(1));
            }
        }
        // Refresh opening-campaign story presentation on sub-tick (`taken == 0`) frames or when
        // an in-tick `[E]` interaction mutated story state after the tick's `step_early_campaign_slice`,
        // then emit the final frame's story actor poses, pistol cabinet animation, and button bulbs
        // (lanes STORY-C3 / L5-G1; UNVERIFIED host stand-in).
        let mut story_actors: Vec<StoryActorDrawInstance> = Vec::new();
        let mut story_actor_pose_overrides: Vec<(String, crate::story_actors::StoryActorPoseOverride)> =
            Vec::new();
        if !self.front_end_menu.open
            && !self.pause_menu.open
            && !is_front_end_menu_map(&self.map_label)
        {
            if !ec_accum.stepped || early_campaign_dirty_after_step {
                self.step_early_campaign_slice(
                    0.0,
                    &mut ec_accum,
                    &mut frame_arms_action,
                    &mut starter_pistol_granted_this_step,
                );
                self.sync_story_encounters_to_world_director();
                self.sync_world_encounters_snapshots_and_registry();
                self.sync_early_campaign_targets_into_registry();
                if taken == 0 {
                    self.sync_and_tick_angel_vog(ec_accum.echo_caller.as_ref(), 0.0);
                }
            }
            if self.early_campaign.is_some() {
                // Animate Chapter 1's 3D pistol cabinet doors (`MedicalCabinetDoorL_03` /
                // `MedicalCabinetDoorR_03`) smoothly open once looted and disable their closed
                // door collision brushes once swung clear.
                let raw_cab = ec_accum.pistol_cabinet_open_frac.unwrap_or(0.0);
                let cab_open = if raw_cab.is_finite() {
                    raw_cab.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                self.sync_cabinet_perched_pistol(cab_open);
                if !self.generic_button_slots.is_empty() {
                    let is_green = self
                        .early_campaign
                        .as_ref()
                        .is_some_and(|ec| {
                            ec.save_state()
                                .has_story_flag(crate::early_campaign::FLAG_GLACIAL_GATE_UNLOCKED)
                        });
                    if self.last_generic_button_green != Some(is_green) {
                        self.last_generic_button_green = Some(is_green);
                        let hidden_mat = [
                            [0.0, 0.0, 0.0, 0.0],
                            [0.0, 0.0, 0.0, 0.0],
                            [0.0, 0.0, 0.0, 0.0],
                            [0.0, 0.0, 0.0, 1.0],
                        ];
                        for slot in &self.generic_button_slots {
                            let (red_mat, green_mat) = if is_green {
                                (hidden_mat, slot.green_rest_affine.to_engine().cols)
                            } else {
                                (slot.red_rest_affine.to_engine().cols, hidden_mat)
                            };
                            for (key, world_matrix) in
                                [(slot.red_key, red_mat), (slot.green_key, green_mat)]
                            {
                                let upd = DoorTransformUpdate {
                                    key,
                                    world_matrix,
                                    collision_source: None,
                                    collision_enabled: false,
                                };
                                if let Some(prev) =
                                    frame_door_updates.iter_mut().find(|p| p.key == upd.key)
                                {
                                    *prev = upd;
                                } else {
                                    frame_door_updates.push(upd);
                                }
                            }
                        }
                    }
                }
                if !self.cabinet_door_slots.is_empty()
                    && (cab_open - self.last_cabinet_open_frac).abs() > 1e-4
                {
                    self.last_cabinet_open_frac = cab_open;
                    let eased = f64::from(smoothstep(cab_open));
                    let coll_enabled = cab_open < 0.25;
                    for idx in 0..self.cabinet_door_slots.len() {
                        let slot = self.cabinet_door_slots[idx];
                        if let Some(source) = slot.collision_source {
                            self.set_collision_source_enabled(source, coll_enabled);
                        }
                        let angle = slot.open_yaw_rad * eased;
                        let (sa, ca) = (sin_f64(angle), cos_f64(angle));
                        let local_rot = Affine {
                            rows: [[ca, sa, 0.0], [-sa, ca, 0.0], [0.0, 0.0, 1.0]],
                            translation: [0.0, 0.0, 0.0],
                        };
                        let world = local_rot.then(&slot.rest_affine);
                        if world.is_finite() {
                            let upd = DoorTransformUpdate {
                                key: slot.key,
                                world_matrix: world.to_engine().cols,
                                collision_source: slot.collision_source,
                                collision_enabled: coll_enabled,
                            };
                            if let Some(prev) =
                                frame_door_updates.iter_mut().find(|p| p.key == upd.key)
                            {
                                *prev = upd;
                            } else {
                                frame_door_updates.push(upd);
                            }
                        }
                    }
                }
                story_actors.reserve(self.last_early_campaign_actors.len());
                let claptrap_probe_up = self
                    .early_campaign
                    .as_ref()
                    .map_or(90.0, EarlyCampaignController::recommended_claptrap_floor_probe_up_uu);
                let mut grounded_sync: Vec<(usize, String, f32)> =
                    Vec::with_capacity(self.last_early_campaign_actors.len());
                for (idx, pose) in self.last_early_campaign_actors.iter().enumerate() {
                    let world_pos = if pose.matinee_driven {
                        // Authoritative UE3 Matinee world coordinates bypass ground snapping and
                        // grounded-Z feedback so roof-leap trajectories & paired actors land verbatim.
                        pose.feet_pos_uu
                    } else {
                        let snapped_z = if pose.id == "claptrap" {
                            self.probe_story_actor_floor_z(pose.feet_pos_uu, claptrap_probe_up, 140.0)
                                .or_else(|| {
                                    let probe_down_uu = 480.0;
                                    self.probe_story_actor_floor_z(
                                        pose.feet_pos_uu,
                                        claptrap_probe_up.min(40.0),
                                        probe_down_uu,
                                    )
                                })
                                .unwrap_or(pose.feet_pos_uu[2])
                        } else {
                            self.snap_story_actor_feet_z_with_recovery(pose.feet_pos_uu)
                        };
                        grounded_sync.push((idx, pose.id.clone(), snapped_z));
                        [pose.feet_pos_uu[0], pose.feet_pos_uu[1], snapped_z]
                    };
                    let mut inst = StoryActorDrawInstance::new(
                        pose.id.clone(),
                        pose.archetype,
                        world_pos,
                        pose.yaw_rad,
                    );
                    inst.anim_role = pose.anim_role;
                    inst.anim_time_sec = pose.anim_time_sec;
                    inst.visible = true;
                    inst.matinee_driven = pose.matinee_driven;
                    if self
                        .early_campaign_hit_flash_timers
                        .get(&pose.id)
                        .is_some_and(|&rem| rem > 0.0)
                    {
                        inst.emissive_tint = [1.4, 0.45, 0.15];
                    }
                    // Wire live Kismet `ShovelSwitch` + `InterpActor_30` lockstep as primary
                    // authority for Claptrap's held hand-shovel (`Bone_FingerR_A`) whenever live
                    // Kismet is active or has emitted `ShovelSwitch` (Wave A2-1; **UNVERIFIED**).
                    if pose.id == "claptrap"
                        && (self.kismet_live_authority
                            || self.live_claptrap_shovel_switch.is_some()
                            || self.live_planted_shovel_visible)
                    {
                        let authoritative_prop = match pose.anim_role {
                            ow_assets::story_cast::StoryAnimRole::IntroDig => {
                                if self.live_planted_shovel_visible
                                    || self.live_claptrap_shovel_switch == Some(0)
                                {
                                    ow_assets::story_cast::StoryHeldPropKind::None
                                } else {
                                    ow_assets::story_cast::StoryHeldPropKind::Shovel
                                }
                            }
                            // Act 2 `IntroSpeech` (`12.60..15.28 s`) ALWAYS preserves Claptrap's
                            // held `Echo_Communicator` (`pose.held_prop()`) even when
                            // `live_planted_shovel_visible == true` and
                            // `live_claptrap_shovel_switch == Some(0)` (or `Some(1)`; Wave 44;
                            // **UNVERIFIED**).
                            ow_assets::story_cast::StoryAnimRole::IntroSpeech => pose.held_prop(),
                            _ if self.live_claptrap_shovel_switch == Some(1)
                                && !self.live_planted_shovel_visible =>
                            {
                                ow_assets::story_cast::StoryHeldPropKind::Shovel
                            }
                            _ => pose.held_prop(),
                        };
                        if let Some((_, existing)) = story_actor_pose_overrides
                            .iter_mut()
                            .find(|(id, _)| id == "claptrap")
                        {
                            existing.held_prop = Some(authoritative_prop);
                        } else {
                            story_actor_pose_overrides.push((
                                "claptrap".to_string(),
                                crate::story_actors::StoryActorPoseOverride {
                                    held_prop: Some(authoritative_prop),
                                    ..crate::story_actors::StoryActorPoseOverride::default()
                                },
                            ));
                        }
                    }
                    story_actors.push(inst);
                }
                for (idx, actor_id, snapped_z) in grounded_sync {
                    if let Some(pose) = self.last_early_campaign_actors.get_mut(idx) {
                        pose.feet_pos_uu[2] = snapped_z;
                    }
                    if let Some(ec) = self.early_campaign.as_mut() {
                        ec.sync_actor_grounded_z(&actor_id, snapped_z);
                    }
                }
            }
            // Project ALL live `WorldEncounterDirector` enemies (Monglets, Bullymongs, Knuckle
            // Dragger, Bandits, Bosses, and collapsing corpses) directly into `story_actors` +
            // `story_actor_pose_overrides`!
            self.project_world_enemies_to_story_actors(
                &mut story_actors,
                &mut story_actor_pose_overrides,
            );
        } else if is_front_end_menu_map(&self.map_label) {
            self.boss_intro_freeze_active = false;
            self.last_boss_intro_card_id = None;
            self.last_boss_intro_flavortext_played = false;
            self.last_early_campaign_director_camera = None;
        }
        let world_discovery = ec_accum.world_discovery;
        if let Some(ref wd) = world_discovery
            && wd.sequence_id > 0
            && !wd.area_name.trim().is_empty()
        {
            let _ = self.push_live_hud_toast_area_discovery(wd.sequence_id, &wd.area_name);
        }
        let echo_caller = ec_accum.echo_caller;
        let echo_vog_movie = ec_accum.echo_vog_movie;
        let mission_fanfare = ec_accum.mission_fanfare;
        let hud_bootup = self
            .turn_in_hud_bootup_override
            .map(|(state, _)| state)
            .or(ec_accum.hud_bootup);
        let boss_intro_card = ec_accum.boss_intro_card;
        let story_dialog_requests = ec_accum.story_dialog_requests;
        let mut story_world_sfx_events = ec_accum.story_world_sfx_events;
        let early_campaign_mission_tracker = ec_accum.mission_tracker;
        let early_campaign_interact_prompt = ec_accum.interact_prompt;

        let finished = self.finished();
        if finished {
            // Trailing segments of no tick.
            let total = self.script.as_ref().map_or(0, |c| c.script().len());
            self.report_segments_before(total);
        }
        {
            let mut stats = self.stats.borrow_mut();
            stats.frames = stats.frames.saturating_add(1);
            stats.max_steps_in_frame = stats.max_steps_in_frame.max(taken);
            stats.finished = finished;
            if taken == MAX_STEPS_PER_FRAME && self.accumulator >= dt {
                let whole = floor_index(self.accumulator / dt, i32::MAX as usize);
                stats.dropped_steps = stats.dropped_steps.saturating_add(whole as u64);
                self.accumulator -= whole as f64 * dt;
            }
        }
        if finished {
            self.accumulator = self.accumulator.min(dt);
        }
        if let Some(fly) = self.fly.as_mut() {
            let h = self.held;
            let controls = Controls {
                forward: h.forward,
                back: h.back,
                left: h.left,
                right: h.right,
                down: h.down,
                up: h.up,
                fast: h.fast,
                look: true,
            };
            fly.advance(&controls, real_dt.as_secs_f32());
        }
        let mut view = self.view(self.accumulator / dt);
        if self.script.is_none()
            && self.fly.is_none()
            && !self.front_end_menu.open
            && !self.pause_menu.open
        {
            let trauma_sample = self.wave14_camera_trauma_sample();
            if trauma_sample.trauma > 0.0
                || trauma_sample.pitch_offset_deg.abs() > 1e-4
                || trauma_sample.yaw_offset_deg.abs() > 1e-4
                || trauma_sample.roll_offset_deg.abs() > 1e-4
            {
                view.rotation = trauma_sample.apply_to_rotator(view.rotation);
            }
        }
        let mut menu_stage_fov_deg: Option<f32> = None;
        let mut menu_podium_avatar: Option<([f32; 3], Rotator)> = None;
        if self.vehicles.is_driving()
            && self.fly.is_none()
            && !self.front_end_menu.open
            && let Some(veh) = self.vehicles.active_vehicle()
        {
            let aim_yaw_rad = f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0;
            let aim_pitch_rad = f64::from(self.mover.view.pitch) * std::f64::consts::TAU / 65536.0;
            let (cam_pos, cam_yaw, cam_pitch) =
                veh.compute_chase_camera_with_collision(aim_yaw_rad, aim_pitch_rad, Some(&self.world));
            let yaw_ru = (cam_yaw * 65536.0 / std::f64::consts::TAU).round() as i32;
            let pitch_ru = (cam_pitch * 65536.0 / std::f64::consts::TAU).round() as i32;
            view = ViewPose {
                eye: [cam_pos[0] as f32, cam_pos[1] as f32, cam_pos[2] as f32],
                rotation: Rotator::new(pitch_ru, frame::normalize_axis(yaw_ru), 0),
                fly: false,
            };
        }
        if self.front_end_menu.open
            && self.fly.is_none()
            && let Some(stage) = self.menu_stage.as_ref()
        {
            // Use `MenumapCameraRig::from_stage` (`+11.25 deg` pitch, `90.0 deg` H FOV, smooth
            // cubic-eased dolly transitions) on real multi-slot `Menumap.upk` / zero-pitch /
            // fallback stages while preserving exact `stage.camera_for_front_end` parity for
            // synthetic single-slot custom-pitch test fixtures (Wave 5 P5-02B / P5-19).
            let use_rig = stage.stand_ins.len() >= 4
                || stage.camera.rotation.pitch == 0
                || stage.camera.name.eq_ignore_ascii_case("FallbackMenuCamera");
            if use_rig && let Some(rig) = self.menumap_camera_rig.as_ref() {
                let pose = rig.pose();
                view = ViewPose {
                    eye: pose.eye,
                    rotation: pose.rotation,
                    fly: false,
                };
                if pose.fov_deg.is_finite() {
                    menu_stage_fov_deg = Some(pose.fov_deg);
                }
            } else {
                let menu_time_s = self.sim_time.as_secs_f64();
                let (cam_loc, cam_rot, cam_fov) = stage.camera_for_front_end(
                    self.front_end_menu.page,
                    &self.front_end_menu.podium_preview(),
                    menu_time_s,
                );
                view = ViewPose {
                    eye: [cam_loc[0] as f32, cam_loc[1] as f32, cam_loc[2] as f32],
                    rotation: cam_rot,
                    fly: false,
                };
                if cam_fov.is_finite() {
                    menu_stage_fov_deg = Some(cam_fov as f32);
                }
            }
            let podium = stage.primary_podium_feet_location();
            menu_podium_avatar = Some((
                [podium[0] as f32, podium[1] as f32, podium[2] as f32],
                stage.primary_stand_in.rotation,
            ));
        }
        let vendor_ui = if self.is_open_vendor_black_market() {
            let (bm_view, _) = self.black_market.build_overlay_view(
                self.player_eridium,
                self.black_market_selected_index,
                self.black_market_toast.clone(),
            );
            Some(bm_view)
        } else {
            self.vendors.overlay_view_with_inventory(
                self.player_money,
                self.player_eridium,
                self.loadout.as_ref(),
                Some(&self.inventory),
            )
        };
        let player_level = if self.campaign_start_profile.is_some() {
            self.player_level
        } else {
            self.last_hud
                .as_ref()
                .and_then(|h| h.exp_level)
                .filter(|&lvl| lvl > 0)
                .map_or(self.player_level, |lvl| (lvl as u32).max(self.player_level))
        };
        let inventory_ui = self.inventory.build_overlay_view_arc(
            self.loadout.as_ref(),
            self.player_money,
            self.player_eridium,
            player_level,
            &self.ammo_reserves,
            &self.ammo_caps,
            self.loadout_revision,
        );
        let modal_now = (self.front_end_menu.open
            || self.front_end_menu.intro_transition.is_playing()
            || self.mission_turn_in.borrow().is_open()
            || self.vendors.is_open()
            || self.inventory.is_open()
            || self.pause_menu.open
            || self.fast_travel_menu.open
            || self.is_quick_change_menu_open())
            && self.fly.is_none();
        let modal_transitioned = modal_now != self.last_modal_open;
        if modal_transitioned {
            // Mirror `InputCollector::sync_modal_transition` on the sim side across every modal
            // open/close edge so held gameplay inputs never stick after menus close (P5-04 / P5-19).
            self.held = PlayInput::default();
            self.jump = false;
            self.fire = false;
            self.fire_latched = false;
            self.turn = (0, 0);
            self.ads_held = false;
            self.interact_held = false;
            self.reset_hold_interact();
            self.grenade_throw_latched = false;
            self.melee_latched = false;
            if !self.pause_menu.open {
                self.pause_options_open = false;
                let _ = self.flush_options_best_effort();
            }
            self.last_modal_open = modal_now;
        }
        let drained_wave5_vfx = std::mem::take(&mut self.pending_wave5_vfx);
        if !drained_wave5_vfx.is_empty() {
            frame_projectile_visuals
                .shield_hits
                .extend(drained_wave5_vfx.shield_hits.iter().copied());
            frame_projectile_visuals
                .shield_breaks
                .extend(drained_wave5_vfx.shield_breaks.iter().copied());
            frame_projectile_visuals
                .crit_sparks
                .extend(drained_wave5_vfx.crit_sparks.iter().copied());
            frame_projectile_visuals
                .loot_opens
                .extend(drained_wave5_vfx.loot_opens.iter().copied());
            frame_projectile_visuals
                .phaselock_kills
                .extend(drained_wave5_vfx.phaselock_kills.iter().copied());
        }
        let wave13_bridge_frame = self.action_bridge.is_some().then(|| {
            let mut vehicle_damage_vfx = Vec::new();
            for veh in &self.vehicles.vehicles {
                if veh.destroyed || !veh.position.iter().all(|c| c.is_finite()) {
                    continue;
                }
                let telemetry = veh.damage_telemetry();
                let wants_vfx = (telemetry.smoke_intensity_01.is_finite()
                    && telemetry.smoke_intensity_01 > 0.05)
                    || (telemetry.fire_intensity_01.is_finite()
                        && telemetry.fire_intensity_01 > 0.05)
                    || telemetry.eject_warning_active;
                if !wants_vfx {
                    continue;
                }
                let proxy = veh.render_proxy();
                let cy = cos_f64(veh.yaw_rad);
                let sy = sin_f64(veh.yaw_rad);
                let hx = f64::from(proxy.half_extents[0].max(20.0));
                let hz = f64::from(proxy.half_extents[2].max(20.0));
                let hood_pos_uu = [
                    (veh.position[0] + cy * (hx * 0.55)) as f32,
                    (veh.position[1] + sy * (hx * 0.55)) as f32,
                    (veh.position[2] + hz * 1.15) as f32,
                ];
                if !hood_pos_uu.iter().all(|c| c.is_finite()) {
                    continue;
                }
                let vel_uu_s = if veh.velocity.iter().all(|c| c.is_finite()) {
                    [
                        veh.velocity[0] as f32,
                        veh.velocity[1] as f32,
                        veh.velocity[2] as f32,
                    ]
                } else {
                    [0.0, 0.0, 0.0]
                };
                vehicle_damage_vfx.push(super::world_impl_b::VehicleDamageVfxSample {
                    hood_pos_uu,
                    velocity_uu_s: vel_uu_s,
                    telemetry,
                });
                if vehicle_damage_vfx.len() >= super::world_impl_b::MAX_VEHICLE_DAMAGE_VFX_SAMPLES {
                    break;
                }
            }
            super::world_impl_b::Wave13BridgeFrame {
                vfx_events: self.drain_pending_wave13_vfx_events(),
                hitmarker_kind: self.active_hitmarker_kind(),
                reticle_feedback: Some(self.gun.reticle_feedback_with_ads(&self.ads_state)),
                new_hud_toasts: self.drain_pending_hud_toast_forwards(),
                vehicle_damage_vfx,
                active_vehicle_telemetry: self.active_vehicle_damage_telemetry(),
            }
        });
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_modal_open(modal_now);
            if modal_transitioned {
                bridge.clear_buffers();
                if modal_now {
                    bridge.clear_ads_toggle();
                }
            }
            bridge.set_fast_travel_menu(
                self.fast_travel_menu
                    .open
                    .then(|| self.fast_travel_menu.clone()),
            );
            bridge.set_rerez_visual(self.rerez_visual());
            if let Some(ref v_view) = vendor_ui {
                let (details, thumbs) = self.build_vendor_movie_details(v_view, player_level);
                bridge.set_vendor_details(Some(details));
                bridge.set_vendor_thumbs(Some(thumbs));
            } else {
                bridge.set_vendor_details(None);
                bridge.set_vendor_thumbs(None);
            }
            if !frame_projectile_visuals.is_empty()
                || !self.last_projectile_samples.is_empty()
                || self.last_thrown_rocks_non_empty
            {
                bridge.push_projectile_visuals(frame_projectile_visuals.clone());
            }
            if !drained_wave5_vfx.is_empty() {
                push_wave5_vfx_queues(bridge, drained_wave5_vfx);
            }
            if !frame_status_menu_actions.is_empty() {
                bridge.push_status_menu_actions(frame_status_menu_actions.clone());
            }
            let wave2_state = Wave2PlayBridgeState {
                cannon_shells: self.last_cannon_shell_visuals.clone(),
                grenade_warnings: self.last_grenade_warnings.clone(),
                vehicle_hud: self.active_vehicle_hud_state(),
                action_skill_cue: Some(self.active_action_skill_hud_cue()),
                mission_turn_in_banner: self.active_mission_turn_in_banner(),
                vendor_ammo_refill_cue: self.open_vendor_ammo_refill_cue(),
                unspent_points_badge: self.unspent_skill_points_badge(),
                stop_map_audio: false,
                switch_map_audio: None,
            };
            publish_wave2_bridge_state(bridge, wave2_state);
            let actor_status_visuals = self.collect_actor_status_visuals_with_shield_hits(
                &story_actors,
                &frame_projectile_visuals.shield_hits,
            );
            publish_actor_status_visuals(bridge, actor_status_visuals);
            let actor_surfaces = self.classify_story_actor_surfaces(&story_actors);
            publish_actor_footstep_surfaces(bridge, actor_surfaces);
            if let Some(w13_frame) = wave13_bridge_frame {
                super::world_impl_b::publish_wave13_bridge_frame(bridge, w13_frame);
            }
        }
        let world_mission_markers =
            self.collect_world_mission_markers(view.eye, early_campaign_mission_tracker.as_ref());
        let _boss_titlecard_snap = self.sync_and_step_boss_titlecard_timeline(
            boss_intro_card.as_ref(),
            if taken > 0 {
                DEFAULT_STEP_SECONDS * (taken as f32)
            } else {
                0.0
            },
        );
        if self.action_bridge.is_some() {
            let w14_frame = self.emit_wave14_bridge_frame(world_mission_markers);
            let w17_frame = self.emit_wave17_bridge_frame();
            if let Some(bridge) = self.action_bridge.as_ref() {
                super::world_impl_b::publish_wave14_bridge_frame(bridge, w14_frame);
                super::wave17_20_glue::publish_wave17_bridge_frame(bridge, w17_frame);
            }
        }
        if self.pause_menu.open {
            let map_name_display = Self::pause_map_display_name(&self.map_label);
            let vh_name = self.selected_vault_hunter().display_name();
            self.pause_menu.map_label = map_name_display.clone();
            let active_mission_title = self
                .sanctuary_mission
                .as_ref()
                .map(|m| m.mission_title().to_string())
                .or_else(|| {
                    early_campaign_mission_tracker
                        .as_ref()
                        .map(|t| t.mission.clone())
                })
                .or_else(|| {
                    let (t, _) = self.campaign_missions.hud_tracker_lines();
                    (!t.is_empty()).then_some(t)
                })
                .unwrap_or(map_name_display);
            self.pause_menu.active_mission = Some(active_mission_title);
            self.pause_menu.player_name = Some(vh_name.to_string());
            self.pause_menu.player_level = Some(player_level);
            self.pause_menu.party_count = 1;
            self.pause_menu.party_capacity = 4;
            self.pause_menu.is_host = true;
            self.pause_menu.fast_warp_respawn =
                self.host_down.speed_mode() == RespawnSpeedMode::FastWarp;
            self.pause_menu.player_summary = format!(
                "{vh_name}  |  Lv {player_level}  |  ${}  |  {} Eridium",
                self.player_money, self.player_eridium
            );
            // Hide `"Return to Sanctuary"` while on `Glacial_P` before fast-travel unlock.
            let allow_return = self.is_fast_travel_unlocked_for_pause();
            if !allow_return {
                self.pause_menu
                    .entries
                    .retain(|e| *e != PauseMenuEntry::ReturnToSanctuary);
                if self.pause_menu.selected >= self.pause_menu.entries.len() {
                    self.pause_menu.selected = self.pause_menu.entries.len().saturating_sub(1);
                }
            }
        }
        let pause_menu = self.pause_menu.open.then(|| self.pause_menu.clone());
        let badass_rank_view = if self.badass_rank_revision != self.badass_rank_synced_rev {
            self.badass_rank_synced_rev = self.badass_rank_revision;
            self.badass_rank_view.clone()
        } else {
            None
        };
        self.last_status_menu_actions = frame_status_menu_actions;
        self.last_projectile_samples = frame_projectile_visuals.samples;
        self.last_thrown_rocks_non_empty = !frame_projectile_visuals.thrown_rocks.is_empty();
        self.last_projectile_explosions = frame_projectile_visuals.explosions;
        self.sync_sanctuary_range_snapshots();
        if self.loadout.is_some() {
            let vm_lifted = self
                .last_hud
                .as_ref()
                .and_then(|h| h.phaselock.as_ref())
                .is_some_and(|p| p.lifted);
            self.sync_host_phaselock_lift(vm_lifted);
        }
        let can_interact_in_world = !(self.front_end_menu.open
            || self.front_end_menu.intro_transition.is_playing()
            || vendor_ui.is_some()
            || inventory_ui.is_some()
            || pause_menu.is_some()
            || self.fast_travel_menu.open
            || self.is_quick_change_menu_open()
            || self.fly.is_some()
            || self.host_down.phase() != DownPhase::Alive
            || self.down_constraints.phase != DownPhase::Alive
            || self.is_in_respawn_cinematic());
        let world_loot_aim = if can_interact_in_world && !self.loot.is_empty() {
            let eye = [f64::from(view.eye[0]), f64::from(view.eye[1]), f64::from(view.eye[2])];
            self.loot.update_aim(&self.world, eye, view.rotation)
        } else {
            None
        };
        let ground_loot_card = if can_interact_in_world && matches!(world_loot_aim, Some((LootAimTarget::Pickup(_), _))) {
            self.loot
                .peek_aimed_pickup()
                .and_then(|pickup| self.build_ground_loot_card(pickup))
        } else {
            None
        };
        let interact_prompt = if !can_interact_in_world {
            None
        } else if self.vehicles.is_driving() {
            Some("[E] EXIT VEHICLE".to_string())
        } else {
            let hud_prompt = self
                .last_hud
                .as_ref()
                .and_then(|h| h.target_prompt.clone());
            if hud_prompt.is_some() {
                hud_prompt
            } else if self.vehicles.supports_vehicles
                && let Some(v_idx) = self
                    .vehicles
                    .nearest_enterable_vehicle(self.mover.location, DEFAULT_VEHICLE_ENTER_RADIUS_UU)
            {
                let label = self
                    .vehicles
                    .vehicles
                    .get(v_idx)
                    .map_or("VEHICLE", |v| v.chassis.label());
                Some(format!("[E] ENTER {}", label.to_ascii_uppercase()))
            } else if self.vehicles.supports_vehicles
                && let Some(st_idx) = self
                    .vehicles
                    .nearest_station_in_range(self.mover.location)
            {
                if self.vehicles.is_station_locked(st_idx) {
                    self.vehicles
                        .station_prompt(st_idx)
                        .or_else(|| Some("[LOCKED] CATCH-A-RIDE — Power Core Required".to_string()))
                } else {
                    Some(format!(
                        "[E] CATCH-A-RIDE: DEPLOY {}",
                        self.vehicles.menu.selected_chassis.label().to_ascii_uppercase()
                    ))
                }
            } else {
                let eye = [f64::from(view.eye[0]), f64::from(view.eye[1]), f64::from(view.eye[2])];
                let loot_aim = world_loot_aim;
                if let Some((LootAimTarget::Pickup(_), prompt)) = &loot_aim {
                    if let Some(hold_tail) = self
                        .aimed_ground_loot_prompt_and_progress()
                        .0
                        .as_deref()
                        .and_then(|hint| hint.split_once(" | ").map(|(_, tail)| tail))
                    {
                        if !prompt.contains(hold_tail) {
                            Some(format!("{prompt} | {hold_tail}"))
                        } else {
                            Some(prompt.clone())
                        }
                    } else {
                        Some(prompt.clone())
                    }
                } else if let Some(prompt) = self
                    .sanctuary_mission
                    .as_ref()
                    .and_then(|m| m.aim_prompt(eye, view.rotation))
                {
                    Some(format!("[E] {prompt}"))
                } else if let Some(prompt) = self.campaign_npc_interact_prompt() {
                    Some(prompt)
                } else if let Some((_, prompt)) = if !self.vendors.is_empty() {
                    self.vendors.update_aim(&self.world, eye, view.rotation)
                } else {
                    None
                } {
                    Some(prompt)
                } else if let Some(station) = if !self.fast_travel_stations.stations().is_empty() {
                    let [fwd_d, _, _] = rotator_axes(view.rotation);
                    self.fast_travel_stations.aimed_station(
                        view.eye,
                        [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32],
                    )
                } else {
                    None
                } {
                    Some(station.prompt_text().to_string())
                } else if let Some(story_prompt) = early_campaign_interact_prompt {
                    Some(story_prompt)
                } else if let Some(qc_prompt) = self.quick_change_station_interact_prompt() {
                    Some(qc_prompt)
                } else if let Some(hub_prompt) = self.sanctuary_living_world_interact_prompt() {
                    Some(hub_prompt)
                } else if let Some(fur_prompt) = self.fur_sample_interact_prompt() {
                    Some(fur_prompt)
                } else if let Some(door_prompt) = if !self.doors.is_empty() {
                    self.doors.update_aim(&self.world, eye, view.rotation)
                } else {
                    None
                } {
                    Some(door_prompt)
                } else if let Some((cid, kind, _)) = if !self.loot_containers.is_empty() {
                    let [fwd_d, _, _] = rotator_axes(view.rotation);
                    self.loot_containers.nearest_closed_in_range(
                        view.eye,
                        [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32],
                        LOOT_CONTAINER_INTERACT_RANGE_UU,
                    )
                } else {
                    None
                } {
                    let is_bullymong_pile = self.loot_containers.get(cid).is_some_and(|c| {
                        c.mesh_hint == crate::interact::LootContainerMeshHint::BullymongPile
                    });
                    if is_bullymong_pile {
                        // Clean-room host prompt wording for smashable Bullymong piles (`UNVERIFIED`).
                        let verb = self
                            .text_catalog
                            .as_ref()
                            .and_then(|c| c.map_text.interaction_prompt("Icon_DefaultSmash"))
                            .unwrap_or("SMASH");
                        Some(format!("[E] {} BULLYMONG PILE", verb.to_ascii_uppercase()))
                    } else {
                        let verb = self
                            .text_catalog
                            .as_ref()
                            .and_then(|c| c.map_text.interaction_prompt("Icon_DefaultOpen"))
                            .unwrap_or("OPEN");
                        Some(format!(
                            "[E] {} {}",
                            verb.to_ascii_uppercase(),
                            kind.display_name().to_ascii_uppercase()
                        ))
                    }
                } else if self.loot_containers.is_empty()
                    && let Some((LootAimTarget::Container(_), prompt)) = loot_aim
                {
                    Some(prompt)
                } else {
                    None
                }
            }
        };
        let sanctuary_mission_active = self
            .sanctuary_mission
            .as_ref()
            .is_some_and(|m| m.stage() != crate::sanctuary_slice::SanctuaryFireMissionStage::NotStarted);
        let mission_log_view = if sanctuary_mission_active
            && let Some(mission) = self.sanctuary_mission.as_ref()
        {
            let rev = mission.revision();
            if rev != self.sanctuary_mission_synced_rev {
                self.sanctuary_mission_synced_rev = rev;
                Some(mission.to_mission_log_view())
            } else {
                None
            }
        } else if let Some(built) =
            self.build_generic_mission_log_view(early_campaign_mission_tracker.as_ref())
        {
            let opt = Some(built);
            if opt != self.last_generic_mission_log_view {
                self.last_generic_mission_log_view = opt.clone();
                opt
            } else {
                None
            }
        } else if let Some(mission) = self.sanctuary_mission.as_ref() {
            let rev = mission.revision();
            if rev != self.sanctuary_mission_synced_rev {
                self.sanctuary_mission_synced_rev = rev;
                Some(mission.to_mission_log_view())
            } else {
                None
            }
        } else {
            None
        };
        let mission_tracker = self
            .sanctuary_mission
            .as_ref()
            .and_then(SanctuaryFireMissionState::to_hud_tracker)
            .or(early_campaign_mission_tracker)
            .or_else(|| self.campaign_missions.to_hud_tracker());
        let (down_phase, ffyl_remaining_ratio) = if self.host_down.phase() != DownPhase::Alive {
            (self.host_down.phase(), self.host_down.ffyl_remaining_ratio())
        } else if let Some(hud) = self.last_hud.as_ref()
            && hud.down_phase != DownPhase::Alive
        {
            let ratio = (hud.down_phase == DownPhase::Downed && hud.bleedout_remaining.is_finite())
                .then(|| (hud.bleedout_remaining / 12.0).clamp(0.0, 1.0));
            (hud.down_phase, ratio)
        } else {
            (DownPhase::Alive, None)
        };
        let second_wind_active = self.host_down.second_wind_flash_sec() > 0.0;
        let status_toast = self.status_toast.as_ref().map(|(text, _)| text.clone());
        let give_up_progress = self.host_down.give_up_progress();
        let injured_tip = if self.host_down.phase() == DownPhase::Downed && give_up_progress > 0.0 {
            let pct = (give_up_progress * 100.0).round().clamp(0.0, 100.0) as u32;
            let filled = ((give_up_progress * 10.0).round() as usize).min(10);
            let bar: String = (0..10).map(|i| if i < filled { '#' } else { '-' }).collect();
            Some(format!("HOLD [E] TO GIVE UP [{bar}] {pct}%"))
        } else {
            None
        };
        let (down_post_process, fast_travel_warp_alpha) = if self.fast_travel_warp.is_active() {
            let speed_mode = self.host_down.speed_mode();
            let warp_alpha = self.fast_travel_warp.tunnel_alpha().clamp(0.0, 1.0);
            let arrival_flash = self.fast_travel_warp.arrival_flash_alpha().clamp(0.0, 1.0);
            (
                DownPostProcessParams {
                    new_u_tunnel_alpha: warp_alpha,
                    new_u_tunnel_time: self.sim_time_sec * speed_mode.tunnel_visual_speed_scale(),
                    rerez_flash_alpha: arrival_flash,
                    ..DownPostProcessParams::default()
                },
                warp_alpha,
            )
        } else if self.quit_requested && self.pending_map_transition.is_some() {
            let speed_mode = self.host_down.speed_mode();
            (
                DownPostProcessParams {
                    new_u_tunnel_alpha: 1.0,
                    new_u_tunnel_time: self.sim_time_sec * speed_mode.tunnel_visual_speed_scale(),
                    ..DownPostProcessParams::default()
                },
                1.0,
            )
        } else if let Some(elapsed) = self.fast_travel_tunnel_sec {
            let speed_mode = self.host_down.speed_mode();
            let ft_dur = speed_mode.travel_tunnel_duration_sec();
            let fade_in_dur = (ft_dur * 0.14).clamp(0.08, 0.25);
            let fade_out_dur = (ft_dur * 0.12).clamp(0.08, 0.22);
            let flash_dur = (ft_dur * 0.14).clamp(0.08, 0.25);
            let flash_start = (ft_dur - flash_dur).max(0.0);
            let fade_in = (elapsed / fade_in_dur).clamp(0.0, 1.0);
            let fade_out = ((ft_dur - elapsed) / fade_out_dur).clamp(0.0, 1.0);
            let flash = if elapsed > flash_start {
                ((elapsed - flash_start) / flash_dur).clamp(0.0, 1.0) * 0.65
            } else {
                0.0
            };
            let warp_alpha = (fade_in * fade_out).clamp(0.0, 1.0);
            (
                DownPostProcessParams {
                    new_u_tunnel_alpha: warp_alpha,
                    new_u_tunnel_time: elapsed * speed_mode.tunnel_visual_speed_scale(),
                    rerez_flash_alpha: flash,
                    ..DownPostProcessParams::default()
                },
                warp_alpha,
            )
        } else {
            let combat_vignette = self.host_down.combat_feedback().current_output();
            (
                self.host_down
                    .combined_post_process_params(self.sim_time_sec, &combat_vignette),
                0.0,
            )
        };
        let mut down_camera = self.host_down.camera_overlay(self.sim_time_sec);
        if self.host_down.phase() == DownPhase::Alive
            && !self.vehicles.is_driving()
            && !self.is_in_respawn_cinematic()
        {
            // TRAP #2: apply EyeHeightSpring smoothly ONCE instead of double-dropping with crouch_eye_blend.
            let move_eye_off = self.single_spring_move_eye_offset_uu();
            if move_eye_off.is_finite() && move_eye_off != 0.0 {
                down_camera.eye_height_uu = (down_camera.eye_height_uu + move_eye_off)
                    .max(MIN_COMBINED_EYE_HEIGHT_UU);
            }
        }
        let loadout_slots_sync = if self.loadout_revision != self.last_emitted_loadout_revision {
            self.last_emitted_loadout_revision = self.loadout_revision;
            self.loadout.as_ref().map(|lo| lo.slots.clone())
        } else {
            None
        };
        let mut loot_beams = if self.loot.is_empty() {
            Vec::new()
        } else {
            self.loot.loot_beams()
        };
        let mut claptrap_eye_pickup_pose = self
            .early_campaign
            .as_ref()
            .and_then(EarlyCampaignController::active_claptrap_eye_pickup_pose);
        if let Some((ref mut eye_pos, _)) = claptrap_eye_pickup_pose {
            let snapped_z = self.snap_story_actor_feet_z(*eye_pos);
            if (snapped_z - eye_pos[2]).abs() <= 140.0 && eye_pos[2] < snapped_z + 18.0 {
                eye_pos[2] = snapped_z + 12.0;
            }
            loot_beams.push(crate::loot::LootBeamVisual {
                position: *eye_pos,
                color_rgb: [0.18, 0.78, 1.0],
                height: 120.0,
                radius: 3.0,
                rarity_label: "Mission".to_string(),
            });
        }
        if let Some(ec) = self.early_campaign.as_ref() {
            for mut beacon in ec.world_objective_beacons() {
                if beacon.position.iter().all(|c| c.is_finite()) {
                    let snapped_z = self.snap_story_actor_feet_z(beacon.position);
                    // Only ground-snap when the beacon sits near terrain (preserve elevated wall switches/fuse boxes).
                    if (snapped_z - beacon.position[2]).abs() <= 140.0
                        && beacon.position[2] < snapped_z + 18.0
                    {
                        beacon.position[2] = snapped_z;
                    }
                    loot_beams.push(beacon);
                }
            }
        }
        let mut floating_damage: Vec<FloatingDamageView> = self
            .sanctuary_range
            .recent_damage_events()
            .iter()
            .map(|ev| {
                FloatingDamageView::new(
                    ev.world_pos,
                    ev.amount,
                    range_element_to_srgb(ev.element, ev.is_critical),
                    ev.is_critical,
                    ev.is_dot,
                    ev.age_sec,
                )
            })
            .collect();
        floating_damage.extend(self.early_campaign_floating_damage.iter().cloned());
        let modal_active = self.front_end_menu.open
            || self.front_end_menu.intro_transition.is_playing()
            || self.pause_menu.open
            || self.fast_travel_menu.open
            || self.inventory.is_open()
            || self.vendors.is_open()
            || self.is_in_respawn_cinematic();
        let (mut target_enemy_hud, mut boss_enemy_hud, enemy_health_bars) =
            self.select_enemy_hud_bars(view, modal_active);
        if !modal_active && self.early_campaign.is_some() {
            // Story-owned boss and targeted story enemies take precedence over generic bars so a
            // phantom generic boss bar can never mask the live story fight (lane L5-G1).
            let (ec_target, ec_boss) = self.select_early_campaign_enemy_hud_bars(view);
            if ec_target.is_some() {
                target_enemy_hud = ec_target;
            }
            if ec_boss.is_some() {
                boss_enemy_hud = ec_boss;
            }
        }
        let snapshot_hud = match self.last_hud.clone() {
            Some(mut hud) => {
                self.apply_campaign_vitals_to_hud(&mut hud);
                hud.target_enemy_hud = target_enemy_hud;
                hud.boss_enemy_hud = boss_enemy_hud;
                Some(hud)
            }
            None if self.campaign_start_profile.is_some()
                || target_enemy_hud.is_some()
                || boss_enemy_hud.is_some() =>
            {
                let mut hud = HudSnapshot {
                    target_enemy_hud,
                    boss_enemy_hud,
                    ..HudSnapshot::default()
                };
                self.apply_campaign_vitals_to_hud(&mut hud);
                Some(hud)
            }
            None => None,
        };
        let dialog_subtitle = self.dialog_subtitle.clone();
        let front_end_menu = self
            .front_end_menu
            .open
            .then(|| self.front_end_menu.clone());
        let extra_audio_cues = std::mem::take(&mut self.pending_extra_audio_cues);
        let vfx_element_hint = self.active_vfx_element();
        let elemental_bursts = std::mem::take(&mut self.pending_elemental_bursts);
        let minimap_visible = !self.front_end_menu.open
            && !self.front_end_menu.intro_transition.is_playing()
            && vendor_ui.is_none()
            && inventory_ui.is_none()
            && pause_menu.is_none()
            && !self.fast_travel_menu.open
            && self.fly.is_none()
            && !self.is_in_respawn_cinematic();
        let minimap = Some(self.build_minimap_overlay(minimap_visible));
        let hitmarker = self.hitmarker.map(|(mut hm, rem)| {
            hm.alpha = (rem / HITMARKER_DURATION_S).clamp(0.0, 1.0);
            hm
        });
        let directional_damage: Vec<DirectionalDamageArc> = self
            .directional_damage_arcs
            .iter()
            .map(|(arc, rem)| DirectionalDamageArc {
                alpha: (rem / DIRECTIONAL_DAMAGE_DURATION_S).clamp(0.0, 1.0),
                ..*arc
            })
            .collect();
        let xp_popups = self.xp_popups.clone();
        let level_up_banner = self.level_up_banner.map(|(mut b, rem)| {
            b.alpha = (rem / 0.8).clamp(0.0, 1.0);
            b
        });
        let grenade_t = if self.grenade_throw_timer_s > 0.0 {
            (1.0 - self.grenade_throw_timer_s / GRENADE_THROW_ANIM_DURATION_S).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let combat_viewmodel_pose = CombatViewmodelPose::new(
            self.ads_state.smooth_blend(),
            self.melee_state.swing_t,
            grenade_t,
        );
        let hud_skill_class = Some(self.build_hud_skill_class_overlay());
        let active_grenades = self.grenade_pool.active_render_positions();
        let active_veh_boost_fov_kick_deg = self.active_vehicle_boost_fov_kick_deg();
        let effective_fov_deg = menu_stage_fov_deg.or_else(|| {
            if self.vehicles.is_driving() {
                let base_fov = self.fov_deg as f32;
                let chase_fov = self.effective_fov_deg();
                let telemetry_fov = (base_fov + active_veh_boost_fov_kick_deg)
                    .clamp(MIN_FOV_DEG as f32, MAX_FOV_DEG as f32);
                Some(chase_fov.max(telemetry_fov))
            } else if self.ads_state.blend > 1e-4
                || self.sprint_blend > 1e-4
                || self.user_options_fov_override
            {
                Some(self.effective_fov_deg())
            } else {
                None
            }
        });
        let scope_alpha = if modal_active {
            0.0
        } else {
            self.ads_state.scope_overlay_alpha()
        };
        let scope_overlay = (scope_alpha > 0.01).then(|| {
            let active_mfr = self
                .loadout
                .as_ref()
                .and_then(PlayLoadout::active_slot)
                .map(|s| s.manufacturer.as_str())
                .unwrap_or("");
            let active_elem_rgb = vfx_element_hint.and_then(|elem| match elem {
                VfxElement::Kinetic => None,
                VfxElement::Fire => Some([1.0, 0.42, 0.12]),
                VfxElement::Shock => Some([0.24, 0.72, 1.0]),
                VfxElement::Corrosive => Some([0.44, 0.96, 0.24]),
                VfxElement::Explosive => Some([1.0, 0.78, 0.22]),
                VfxElement::Slag => Some([0.74, 0.26, 0.98]),
            });
            let active_ammo_ratio = self
                .gun
                .ammo()
                .and_then(|a| {
                    (a.clip_size > 0)
                        .then(|| (a.in_clip.max(0) as f32 / a.clip_size as f32).clamp(0.0, 1.0))
                })
                .unwrap_or(1.0);
            ScopeOverlayState {
                alpha: scope_alpha,
                zoom_magnification: self.ads_state.zoom_magnification(self.fov_deg as f32),
                style: ScopeReticleStyle::from_manufacturer(active_mfr),
                element_rgb: active_elem_rgb,
                ammo_ratio: active_ammo_ratio,
            }
        });
        let hud_booted = self
            .early_campaign
            .as_ref()
            .map_or(true, |ec| ec.is_hud_booted());
        let hide_viewmodel_for_scope = self.front_end_menu.open
            || self.front_end_menu.intro_transition.is_playing()
            || self.vehicles.is_driving()
            || boss_intro_card.is_some()
            || (!modal_active && self.ads_state.should_hide_viewmodel());
        let hide_hip_crosshair = !modal_active
            && (self.ads_state.should_hide_hip_crosshair()
                || self.sprint_active
                || self.is_unarmed()
                || boss_intro_card.is_some()
                || !hud_booted);
        let grenade_counts = Some((self.grenade_count, self.grenade_max));
        if finished {
            let _ = self.flush_options_best_effort();
        }
        if finished
            && self.entered_live_play
            && self.pending_map_transition.is_none()
            && !is_front_end_menu_map(&self.map_label)
            && let Some(bridge) = self.action_bridge.as_ref()
        {
            let save = self.export_host_save(self.save_slot_id.unwrap_or(0), &self.map_label);
            bridge.set_session_save(save);
        }
        let active_podium_class = if self.front_end_menu.open {
            if self.front_end_menu.page == FrontEndPage::SelectCharacter {
                VaultHunterClass::ALL
                    .get(self.front_end_menu.selected_index)
                    .copied()
                    .unwrap_or(self.front_end_menu.selected_class)
            } else {
                self.front_end_menu.selected_class
            }
        } else {
            self.selected_vault_hunter()
        };
        let zone_music_track = self.compute_zone_music_track();
        let loot_container_updates = if self.loot_containers.is_empty() {
            Vec::new()
        } else {
            self.loot_containers
                .collect_transform_updates(f64::from(self.sim_time_sec))
        };
        let shot_fired_this_frame =
            self.stats.borrow().shots.len() > shots_before || !frame_shot_vfx.is_empty();
        let muzzle_light_flash = shot_fired_this_frame.then(|| {
            let [fwd, right, up] = rotator_axes(view.rotation);
            let muzzle_pos = [
                view.eye[0] + (fwd[0] * 48.0 + right[0] * 11.0 - up[0] * 10.0) as f32,
                view.eye[1] + (fwd[1] * 48.0 + right[1] * 11.0 - up[1] * 10.0) as f32,
                view.eye[2] + (fwd[2] * 48.0 + right[2] * 11.0 - up[2] * 10.0) as f32,
            ];
            let linear_rgb = match vfx_element_hint.unwrap_or(VfxElement::Kinetic) {
                VfxElement::Kinetic => [1.0, 0.78, 0.45],
                VfxElement::Fire => [1.0, 0.35, 0.08],
                VfxElement::Shock => [0.25, 0.72, 1.0],
                VfxElement::Corrosive => [0.35, 1.0, 0.22],
                VfxElement::Explosive => [1.0, 0.65, 0.15],
                VfxElement::Slag => [0.75, 0.22, 1.0],
            };
            (muzzle_pos, linear_rgb)
        });
        let zone_profile = map_zone_profile_for(&self.map_label);
        let biome_atmosphere = match zone_profile.biome {
            MapBiomeKind::SanctuaryHub | MapBiomeKind::FrontEnd => None,
            _ => Some(zone_profile.atmosphere_hint()),
        };
        let clear = if let Some(atmo) = biome_atmosphere {
            [
                f64::from(atmo.fog_tint[0].clamp(0.0, 1.0)) * 0.45 + crate::sim::STUB_CLEAR[0] * 0.55,
                f64::from(atmo.fog_tint[1].clamp(0.0, 1.0)) * 0.45 + crate::sim::STUB_CLEAR[1] * 0.55,
                f64::from(atmo.fog_tint[2].clamp(0.0, 1.0)) * 0.45 + crate::sim::STUB_CLEAR[2] * 0.55,
                1.0,
            ]
        } else {
            crate::sim::STUB_CLEAR
        };
        let campaign_npc_markers = if self
            .early_campaign
            .as_ref()
            .is_some_and(EarlyCampaignController::should_suppress_world_mission_markers)
        {
            Vec::new()
        } else if self.early_campaign.is_some() {
            self.campaign_missions
                .npc_markers_for_map(&self.map_label)
                .into_iter()
                .filter(|npc| !self.should_skip_campaign_npc_marker(npc))
                .collect()
        } else {
            self.campaign_missions.npc_markers_for_map(&self.map_label)
        };
        let (camp_title, camp_lines) = self.campaign_missions.hud_tracker_lines();
        let campaign_tracker_lines = (!camp_title.is_empty()).then_some((camp_title, camp_lines));
        let deployed_actor = self
            .skill_runtime
            .deployed_actor()
            .cloned()
            .map(|actor| (self.skill_runtime.archetype(), actor));
        let vehicle_proxies = self.vehicles.render_proxies();
        let driving_vehicle_hud = self.vehicles.active_vehicle().map(|v| DrivingVehicleHudSnapshot {
            chassis_label: v.chassis.label().to_string(),
            turret_label: v.turret.label().to_string(),
            speed_uu: v.speed_uu,
            boost_fuel: v.boost_fuel,
            boost_active: v.boost_active,
            health: v.health,
            max_health: v.max_health,
        });
        if let Some(director) = self.world_encounters.as_mut() {
            story_world_sfx_events.extend(director.drain_pending_sfx_events());
        }
        if !self.pending_world_sfx_events.is_empty() {
            story_world_sfx_events.extend(self.pending_world_sfx_events.drain(..));
        }
        let loot_pickups_3d = self.loot.pickup_3d_visuals();
        if self.gameplay.is_none() && self.kismet_bridge_needs_clear {
            let keep_planted_shovel = self.live_planted_shovel_visible
                || self
                    .early_campaign
                    .as_ref()
                    .is_some_and(EarlyCampaignController::has_passed_glacial_shovel_detach);
            if let Some(bridge) = self.action_bridge.as_ref() {
                clear_kismet_presentation(bridge);
                if keep_planted_shovel {
                    publish_kismet_presentation(
                        bridge,
                        KismetPresentationBridgeUpdate {
                            visibility_overrides: vec![(
                                "TheWorld.PersistentLevel.InterpActor_30".to_string(),
                                true,
                            )],
                            ..KismetPresentationBridgeUpdate::default()
                        },
                    );
                }
            }
            self.kismet_bridge_needs_clear = false;
        }
        let opening_fade_from_white_alpha = if self.script.is_none() && self.fly.is_none() {
            if self.kismet_live_authority {
                self.live_kismet_camera_fade
                    .as_ref()
                    .map(|f| f.alpha.clamp(0.0, 1.0))
                    .unwrap_or_else(|| {
                        self.early_campaign
                            .as_ref()
                            .map_or(0.0, EarlyCampaignController::opening_white_fade_alpha_raw)
                    })
            } else {
                self.early_campaign
                    .as_ref()
                    .map_or(0.0, EarlyCampaignController::fade_from_white_alpha)
            }
        } else {
            0.0
        };
        let claptrap_blinded = self
            .early_campaign
            .as_ref()
            .is_some_and(EarlyCampaignController::is_claptrap_blinded);
        let active_weapon_manufacturer = self
            .loadout
            .as_ref()
            .and_then(PlayLoadout::active_slot)
            .map(|s| s.manufacturer.clone())
            .filter(|m| !m.trim().is_empty());
        let active_reload_duration_secs = self
            .gun
            .reload_state()
            .map(|r| r.duration as f32)
            .or_else(|| {
                let stats = self.gun.stats().as_ref().ok()?;
                let base = stats
                    .reload_time
                    .filter(|t| t.is_finite() && *t > 0.0)
                    .unwrap_or(crate::weapon::DEFAULT_RELOAD_TIME);
                let mult = f64::from(self.gun.skill_modifiers().reload_speed_mult);
                let dur = if (mult - 1.0).abs() > 1e-6 && mult > 0.0 {
                    (base / mult).max(0.05)
                } else {
                    base
                };
                Some(dur as f32)
            })
            .filter(|d| d.is_finite() && *d > 0.0);
        let active_ads_blend = self.ads_state.smooth_blend();
        let active_walk_blend = if self.mover.physics == Physics::Walking && self.fly.is_none() {
            let vx = self.mover.velocity[0];
            let vy = self.mover.velocity[1];
            let horiz_speed = sqrt_f64(vx * vx + vy * vy);
            let ref_speed = self.mover.params.ground_speed.max(1.0);
            if horiz_speed.is_finite() && ref_speed.is_finite() {
                (horiz_speed / ref_speed).clamp(0.0, 1.0) as f32
            } else {
                0.0
            }
        } else {
            0.0
        };
        let eye_rip_color_scale = ec_accum.eye_rip_color_scale.or_else(|| {
            self.early_campaign
                .as_ref()
                .and_then(EarlyCampaignController::active_eye_rip_color_scale)
        });
        let hide_rotating_fan = ec_accum.hide_rotating_fan
            || self
                .early_campaign
                .as_ref()
                .is_some_and(EarlyCampaignController::is_rotating_fan_hidden);
        let eye_sparks_active = ec_accum.eye_sparks_active
            || self
                .early_campaign
                .as_ref()
                .is_some_and(EarlyCampaignController::is_claptrap_eye_sparks_active);
        let has_cooked_eye_rip_audio_authority = self
            .cooked_eye_rip_matinee
            .as_ref()
            .is_some_and(|m| !m.bullymong.ak_events.is_empty() || !m.claptrap.ak_events.is_empty())
            || self.kismet_live_telemetry.matinee_ak_events_dispatched > 0;
        let pause_options_open = self.is_pause_options_open();
        let pause_options_menu = pause_options_open.then(|| self.pause_options_menu.clone());
        if taken == 0 {
            self.last_footstep_surface = if self.mover.ground_source().is_some() {
                self.compute_footstep_surface()
            } else {
                self.classify_surface_at(self.mover.location)
            };
        }
        Ok(Snapshot {
            step: self.stats.borrow().steps,
            sim_time: self.sim_time,
            viewport: self.viewport,
            clear,
            view: Some(view),
            finished,
            shot: self.last_shot.map(|(step, impact, damage_known)| ShotView {
                impact: impact.map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]),
                age_steps: self.stats.borrow().steps.saturating_sub(step),
                this_frame: self.stats.borrow().shots.len() > shots_before,
                damage_known,
            }),
            pawns: self.stats.borrow().world.as_ref().map(|w| w.last.pawns.clone()),
            arms_action: if self.is_unarmed()
                && matches!(frame_arms_action, Some(ArmsAction::Fire | ArmsAction::Reload))
            {
                None
            } else {
                frame_arms_action
            },
            pawn_snapshots: self.last_pawn_snapshots.clone(),
            hud: snapshot_hud,
            ui: self.last_ui.clone(),
            diagnostics: frame_diagnostics,
            active_weapon_slot: self
                .loadout
                .as_ref()
                .filter(|lo| !lo.is_empty())
                .map(PlayLoadout::active_index),
            weapon_feel_offset: if self.loadout.as_ref().is_some_and(|lo| !lo.is_empty()) {
                let (mut pos, mut rot) = self.weapon_feel.local_offset();
                let (sway_pos, sway_rot) = self.viewmodel_sway.local_offset();
                let (kick_pos, kick_rot) = self.last_muzzle_kick_offset;
                for i in 0..3 {
                    pos[i] += sway_pos[i] + kick_pos[i];
                    rot[i] += sway_rot[i] + kick_rot[i];
                }
                if self.sprint_blend > 1e-4 {
                    let sb = self.sprint_blend * (1.0 - active_ads_blend).clamp(0.0, 1.0);
                    let (sp, sr) = crate::viewmodel::native_arms_sprint_feel_delta(sb);
                    for i in 0..3 {
                        pos[i] += sp[i];
                        rot[i] += sr[i];
                    }
                }
                (pos, rot)
            } else {
                ([0.0; 3], [0.0; 3])
            },
            shot_vfx: frame_shot_vfx,
            phaselock_orb: self.current_phaselock_orb(),
            loadout_hud: self.build_loadout_hud(),
            door_updates: frame_door_updates,
            door_audio_cues: frame_door_audio_cues,
            interact_prompt,
            world_audio_cues: frame_world_audio_cues,
            loot_transform_updates: frame_loot_updates,
            loot_beams,
            vendor_ui,
            inventory_ui,
            loadout_revision: self.loadout_revision,
            loadout_slots_sync,
            mission_log_view,
            mission_tracker,
            down_phase,
            ffyl_remaining_ratio,
            second_wind_active,
            status_toast,
            injured_tip,
            down_post_process,
            down_camera,
            pause_menu,
            badass_rank_view,
            floating_damage,
            enemy_health_bars,
            dialog_subtitle,
            front_end_menu,
            extra_audio_cues,
            vfx_element_hint,
            elemental_bursts,
            minimap,
            hitmarker,
            directional_damage,
            xp_popups,
            level_up_banner,
            combat_viewmodel_pose,
            hud_skill_class,
            active_grenades,
            effective_fov_deg,
            grenade_counts,
            scope_overlay,
            hide_viewmodel_for_scope,
            hide_hip_crosshair,
            menu_podium_avatar,
            ground_loot_card,
            active_podium_class,
            zone_music_track,
            fast_travel_warp_alpha,
            loot_container_updates,
            muzzle_light_flash,
            biome_atmosphere,
            campaign_npc_markers,
            campaign_tracker_lines,
            deployed_actor,
            vehicle_proxies,
            driving_vehicle_hud,
            world_discovery,
            echo_caller,
            echo_vog_movie,
            mission_fanfare,
            hud_bootup,
            boss_intro_card,
            story_actors,
            story_dialog_requests,
            story_world_sfx_events,
            player_sprinting: self.sprint_blend > 0.25,
            hud_booted,
            maya_vfx_events: std::mem::take(&mut self.pending_maya_vfx),
            loot_pickups_3d,
            opening_fade_from_white_alpha,
            claptrap_blinded,
            active_weapon_manufacturer,
            active_reload_duration_secs,
            active_ads_blend,
            active_walk_blend,
            matinee_director_camera: self
                .live_matinee_director_camera
                .clone()
                .or_else(|| self.last_early_campaign_director_camera.clone()),
            eye_rip_color_scale,
            hide_rotating_fan,
            eye_sparks_active,
            has_cooked_eye_rip_audio_authority,
            weather_exposure: self.last_weather_exposure,
            footstep_surface: self.last_footstep_surface,
            level_up_count: self.level_up_count,
            pause_options_open,
            pause_options_menu,
            claptrap_eye_pickup_pose,
            story_actor_pose_overrides,
        })
    }
}
