use super::*;


/// Cosine of Bad Maw's frontal riot-shield deflection half-angle (~50 deg, `cos(50 deg) = 0.6428`).
/// Host stand-in (`UNVERIFIED` against running `Borderlands2.exe`).
pub const BAD_MAW_SHIELD_CONE_COS: f64 = 0.642_787_6;

/// Minimum interval (seconds) between metallic riot-shield ricochet SFX events to prevent audio spam
/// under rapid-fire weapons (`UNVERIFIED` host stand-in).
pub const BAD_MAW_SHIELD_RICOCHET_SFX_COOLDOWN_SEC: f32 = 0.14;

/// Maximum buffered [`RiotShieldBlockEvent`] records retained before draining (`UNVERIFIED`).
pub const MAX_PENDING_SHIELD_BLOCKS: usize = 32;

/// Maximum buffered 3D combat SFX events retained before draining (`UNVERIFIED`).
const MAX_PENDING_SFX_EVENTS: usize = 64;

/// Maximum tracked multi-wave encounters retained by [`WorldEncounterDirector`] (`UNVERIFIED`).
const MAX_MULTI_WAVE_ENCOUNTERS: usize = 64;

/// Decays a finite countdown timer by `dt` seconds; resets non-finite timers (`NaN`/`Inf`) to `0.0`
/// so a corrupted timer can never leave a boss or enemy permanently stuck/invincible (`UNVERIFIED`).
#[inline]
fn decay_timer(rem: f32, dt: f32) -> f32 {
    if rem.is_finite() && rem > 0.0 {
        (rem - dt).max(0.0)
    } else {
        0.0
    }
}

/// Converts a world coordinate triple from `f64` to `f32`, rejecting non-finite or overflowed values.
#[inline]
fn finite_pos_f32(loc: [f64; 3]) -> Option<[f32; 3]> {
    let p = [loc[0] as f32, loc[1] as f32, loc[2] as f32];
    p.iter().all(|c| c.is_finite()).then_some(p)
}

/// Recovers an interrupted Bandit Technical out of `VolleyTelegraph`, `VulnerableCooldown`, or an
/// empty `VolleyFiring` phase back into `OrbitStrafe` so Phaselock, stagger, or leash resets cannot
/// softlock the vehicle raider (`UNVERIFIED`).
#[inline]
fn reset_technical_phase_to_orbit(enemy: &mut WorldEnemyInstance) {
    if let Some(ref mut ts) = enemy.technical_state
        && matches!(
            ts.phase,
            TechnicalRaiderPhase::VolleyTelegraph
                | TechnicalRaiderPhase::VulnerableCooldown
                | TechnicalRaiderPhase::VolleyFiring
        )
    {
        ts.phase = TechnicalRaiderPhase::OrbitStrafe;
        ts.rockets_remaining = 0;
        ts.rocket_interval_sec = 0.0;
        ts.vulnerable_remaining_sec = 0.0;
    }
}

/// Recovers Captain Flynt cleanly out of an active or cooling Flame Cloak on leash reset so timers
/// cannot stay stuck (`UNVERIFIED`).
#[inline]
fn reset_flynt_phase_on_leash(enemy: &mut WorldEnemyInstance) {
    if let Some(ref mut fs) = enemy.flynt_state {
        if matches!(
            fs.phase,
            FlyntPhase::FlameCloakActive | FlyntPhase::FlameCloakCooldownVulnerable
        ) {
            fs.phase = FlyntPhase::NormalCombat;
        }
        fs.cloak_remaining_sec = 0.0;
        fs.cloak_cooldown_sec = 0.0;
        fs.aura_tick_accum_sec = 0.0;
        fs.charge_shockwave_cooldown_sec = 0.0;
    }
}

/// Host feedback cue tag emitted when Bad Maw's frontal riot shield deflects a direct hit (`UNVERIFIED`).
pub const BAD_MAW_SHIELD_RICOCHET_SFX: &str = "bad_maw_shield_ricochet";

/// Structured feedback for a frontal riot-shield deflection on Bad Maw (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct RiotShieldBlockEvent {
    pub entity_id: u64,
    pub hit_origin_uu: [f64; 3],
    pub facing_dot: f64,
    pub blocked_raw_damage: f32,
    pub cue_tag: &'static str,
}

/// Returns the frontal physical shield half-angle cosine for `subtype` (`UNVERIFIED` host stand-in).
pub const fn frontal_shield_cone_cos(subtype: FirstHourEnemySubtype) -> f64 {
    if matches!(subtype, FirstHourEnemySubtype::BadMaw) {
        BAD_MAW_SHIELD_CONE_COS
    } else {
        NOMAD_SHIELD_CONE_COS
    }
}

/// Evaluates whether an incoming non-splash attack from `incoming_origin_uu` is blocked by an
/// enemy's frontal riot shield (currently [`FirstHourEnemySubtype::BadMaw`] only).
///
/// Returns `Some(facing_dot)` when the shot is blocked/deflected:
/// - enemy is alive, `subtype == BadMaw`, NOT phaselocked, NOT staggered, NOT in a shield-expose window;
/// - `is_splash == false`;
/// - `incoming_origin_uu` is finite and yields a valid 2D unit direction from the enemy;
/// - `dot(facing_xy, to_attacker_xy) >= BAD_MAW_SHIELD_CONE_COS` (~50 deg half-angle, `UNVERIFIED`).
pub fn bad_maw_riot_shield_blocks_hit(
    enemy: &WorldEnemyInstance,
    incoming_origin_uu: [f64; 3],
    is_splash: bool,
) -> Option<f64> {
    if is_splash
        || !enemy.is_alive()
        || enemy.subtype != FirstHourEnemySubtype::BadMaw
        || enemy.is_shield_exposed()
        || !enemy.yaw_deg.is_finite()
        || !enemy.location.iter().all(|c| c.is_finite())
        || !incoming_origin_uu.iter().all(|c| c.is_finite())
    {
        return None;
    }
    let (to_x, to_y) = unit_dir_2d(enemy.location, incoming_origin_uu)?;
    let yaw_rad = f64::from(enemy.yaw_deg) * (std::f64::consts::PI / 180.0);
    let fwd_x = cos_f64(yaw_rad);
    let fwd_y = sin_f64(yaw_rad);
    let facing_dot = fwd_x * to_x + fwd_y * to_y;
    (facing_dot.is_finite() && facing_dot >= BAD_MAW_SHIELD_CONE_COS).then_some(facing_dot)
}

/// Evaluates whether an incoming non-splash attack from `incoming_origin_uu` targeting `hit_zone`
/// is deflected by an enemy's frontal physical shield ([`FirstHourEnemySubtype::BadMaw`] or
/// [`FirstHourEnemySubtype::NomadShieldBearer`]).
///
/// - Only [`EnemyShieldHitZone::Body`] is deflected; [`EnemyShieldHitZone::Head`], [`EnemyShieldHitZone::Feet`],
///   flanking/rear origins, explosive splash (`is_splash == true`), Phaselock, stagger, and sustained-stagger
///   expose windows (`shield_expose_remaining_sec > 0.0`) bypass cleanly (`UNVERIFIED` host stand-in).
pub fn frontal_shield_blocks_hit(
    enemy: &WorldEnemyInstance,
    incoming_origin_uu: [f64; 3],
    is_splash: bool,
    hit_zone: EnemyShieldHitZone,
) -> Option<f64> {
    if is_splash
        || hit_zone != EnemyShieldHitZone::Body
        || !enemy.is_alive()
        || !enemy.has_frontal_shield()
        || enemy.is_shield_exposed()
        || !enemy.yaw_deg.is_finite()
        || !enemy.location.iter().all(|c| c.is_finite())
        || !incoming_origin_uu.iter().all(|c| c.is_finite())
    {
        return None;
    }
    let (to_x, to_y) = unit_dir_2d(enemy.location, incoming_origin_uu)?;
    let yaw_rad = f64::from(enemy.yaw_deg) * (std::f64::consts::PI / 180.0);
    let fwd_x = cos_f64(yaw_rad);
    let fwd_y = sin_f64(yaw_rad);
    let facing_dot = fwd_x * to_x + fwd_y * to_y;
    let cone_cos = frontal_shield_cone_cos(enemy.subtype);
    (facing_dot.is_finite() && facing_dot >= cone_cos).then_some(facing_dot)
}

/// Deterministic encounter director that spawns world enemies from [`WorldEnemySpawnPoint`] dens as the player
/// approaches, steps melee/ranged combat AI, ticks elemental DoTs & Slag multipliers, recharges shields, emits
/// [`EnemyLootExplosion`] on death, and manages leash returns & timed den respawns (HOST STAND-IN, UNVERIFIED).
#[derive(Debug, Clone)]
pub struct WorldEncounterDirector {
    spawns: Vec<WorldEnemySpawnPoint>,
    den_states: DetMap<String, DenRuntimeState>,
    enemies: DetMap<u64, WorldEnemyInstance>,
    next_entity_id: u64,
    world_seed: u64,
    rng_state: u64,
    enemy_level: u32,
    activation_range_uu: f64,
    aggro_range_uu: f64,
    leash_range_uu: f64,
    close_threat_radius_uu: f64,
    total_kills: u64,
    total_xp_awarded: u64,
    pending_sfx_events: Vec<crate::early_campaign::StoryWorldSfxEvent>,
    pending_shield_blocks: Vec<RiotShieldBlockEvent>,
    dropped_shield_blocks: u64,
    shield_ricochet_cooldown_sec: f32,
    dropped_live_grenades: Vec<DroppedLiveGrenade>,
    multi_wave_encounters: Vec<MultiWaveRuntimeState>,
    bark_coordinator: CombatBarkCoordinator,
}

impl WorldEncounterDirector {
    /// Creates a deterministic encounter director from `spawns` and `world_seed`, dropping any spawn point with
    /// non-finite coordinates and clamping counts to [`MAX_WORLD_ENEMY_SPAWN_POINTS`].
    pub fn new(spawns: Vec<WorldEnemySpawnPoint>, world_seed: u64) -> Self {
        let mut clean_spawns = Vec::new();
        let mut den_states = DetMap::new();
        let mut used_ids: DetSet<String> = DetSet::new();

        for mut sp in spawns {
            if clean_spawns.len() >= MAX_WORLD_ENEMY_SPAWN_POINTS {
                break;
            }
            if !sp.location.iter().all(|c| c.is_finite()) {
                continue;
            }
            if !sp.yaw_deg.is_finite() {
                sp.yaw_deg = 0.0;
            }
            if !sp.den_radius_uu.is_finite() || sp.den_radius_uu <= 0.0 {
                sp.den_radius_uu = DEFAULT_DEN_RADIUS_UU;
            } else {
                sp.den_radius_uu = sp.den_radius_uu.clamp(32.0, 4096.0);
            }
            sp.max_active = sp.max_active.clamp(1, MAX_ACTIVE_ENEMIES_PER_DEN);
            if !sp.respawn_delay_sec.is_finite() || sp.respawn_delay_sec < 0.0 {
                sp.respawn_delay_sec = if sp.is_boss {
                    DEFAULT_BOSS_RESPAWN_DELAY_SEC
                } else {
                    DEFAULT_DEN_RESPAWN_DELAY_SEC
                };
            }
            if sp.id.is_empty() || !used_ids.insert(sp.id.clone()) {
                let base = sp.id.clone();
                let mut suffix = clean_spawns.len();
                let disambiguated = loop {
                    let cand = format!("{base}#{suffix}");
                    if used_ids.insert(cand.clone()) {
                        break cand;
                    }
                    suffix = suffix.saturating_add(1);
                };
                sp.id = disambiguated;
            }
            let inferred_boss = canonical_boss_id_for_archetype(sp.archetype).map(str::to_string);
            den_states.insert(
                sp.id.clone(),
                DenRuntimeState {
                    boss_id: inferred_boss,
                    ..DenRuntimeState::default()
                },
            );
            clean_spawns.push(sp);
        }

        let seed_init = splitmix64(world_seed ^ 0x9E37_79B9_7F4A_7C15);
        Self {
            spawns: clean_spawns,
            den_states,
            enemies: DetMap::new(),
            next_entity_id: 1,
            world_seed,
            rng_state: if seed_init == 0 { 1 } else { seed_init },
            enemy_level: 1,
            activation_range_uu: WORLD_ENCOUNTER_ACTIVATION_RANGE_UU,
            aggro_range_uu: WORLD_ENCOUNTER_AGGRO_RANGE_UU,
            leash_range_uu: WORLD_ENCOUNTER_LEASH_RANGE_UU,
            close_threat_radius_uu: AI_CLOSE_HEAR_RANGE_UU,
            total_kills: 0,
            total_xp_awarded: 0,
            pending_sfx_events: Vec::new(),
            pending_shield_blocks: Vec::new(),
            dropped_shield_blocks: 0,
            shield_ricochet_cooldown_sec: 0.0,
            dropped_live_grenades: Vec::new(),
            multi_wave_encounters: Vec::new(),
            bark_coordinator: CombatBarkCoordinator::new(),
        }
    }

    /// Inspects live grenades dropped by headshotted/killed armed Suicide Psychos (`UNVERIFIED`).
    pub fn dropped_live_grenades(&self) -> &[DroppedLiveGrenade] {
        &self.dropped_live_grenades
    }

    /// Applies a sanitized [`BadassModifier`] to an alive enemy, scaling HP/shield pools and clamping
    /// `scale_factor` strictly to `1.25..=1.40` (`UNVERIFIED` host stand-in).
    pub fn apply_badass_modifier(&mut self, entity_id: u64, modifier: BadassModifier) -> bool {
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if !enemy.is_alive() {
            return false;
        }
        let m = modifier.sanitized();
        let prev_hp_mult = enemy
            .badass_modifier
            .map(|p| p.sanitized().hp_mult)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(1.0);
        let prev_sh_mult = enemy
            .badass_modifier
            .map(|p| p.sanitized().shield_mult)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(1.0);
        let hp_frac = {
            let f = enemy.health_fraction();
            if f.is_finite() { f.clamp(0.0, 1.0) } else { 1.0 }
        };
        let sh_frac = if enemy.max_shield.is_finite() && enemy.max_shield > 0.0 {
            let f = enemy.shield_fraction();
            if f.is_finite() { f.clamp(0.0, 1.0) } else { 1.0 }
        } else {
            1.0
        };
        let cur_max_hp = if enemy.max_hp.is_finite() { enemy.max_hp.max(1.0) } else { 1.0 };
        let cur_max_sh = if enemy.max_shield.is_finite() { enemy.max_shield.max(0.0) } else { 0.0 };
        let base_hp = (cur_max_hp / prev_hp_mult).max(1.0);
        let base_sh = (cur_max_sh / prev_sh_mult).max(0.0);
        let new_max_hp = base_hp * m.hp_mult;
        let new_max_sh = base_sh * m.shield_mult;
        enemy.max_hp = if new_max_hp.is_finite() { new_max_hp.max(1.0) } else { cur_max_hp };
        enemy.hp = (enemy.max_hp * hp_frac).clamp(1.0, enemy.max_hp);
        enemy.max_shield = if new_max_sh.is_finite() { new_max_sh.max(0.0) } else { cur_max_sh };
        enemy.shield = (enemy.max_shield * sh_frac).clamp(0.0, enemy.max_shield);
        enemy.badass_modifier = Some(m);
        true
    }

    /// Inspects queued Bad Maw / Nomad frontal riot-shield deflection events not yet drained (`UNVERIFIED`).
    pub fn pending_shield_blocks(&self) -> &[RiotShieldBlockEvent] {
        &self.pending_shield_blocks
    }

    /// Number of frontal riot-shield deflection events dropped since the last drain due to
    /// [`MAX_PENDING_SHIELD_BLOCKS`] saturation (`UNVERIFIED`).
    pub fn dropped_shield_block_count(&self) -> u64 {
        self.dropped_shield_blocks
    }

    /// Drains all queued Bad Maw / Nomad frontal riot-shield deflection events (`<= MAX_PENDING_SHIELD_BLOCKS`)
    /// and resets the dropped-overflow counter (`UNVERIFIED`).
    pub fn drain_pending_shield_blocks(&mut self) -> Vec<RiotShieldBlockEvent> {
        self.dropped_shield_blocks = 0;
        std::mem::take(&mut self.pending_shield_blocks)
    }

    /// Queries whether `total_damage` with `impact` triggers a stagger/crit-flinch window on `entity_id`
    /// without mutating state (ready for `play/combat.rs`; `UNVERIFIED`).
    pub fn resolve_stagger_window(
        &self,
        entity_id: u64,
        total_damage: f32,
        impact: EnemyHitImpactKind,
    ) -> Option<f32> {
        let enemy = self.enemies.get(&entity_id)?;
        resolve_enemy_stagger_window(enemy, total_damage, impact)
    }

    /// Single-call atomic frame drain bundling throttled Wwise combat barks, bounded frontal riot-shield
    /// deflection feedback, pending 3D spatial SFX events, and overflow telemetry counters — ready for
    /// `play/combat.rs` to consume cleanly in one step (`UNVERIFIED` host stand-in).
    pub fn drain_live_combat_juice_frame(&mut self) -> LiveCombatJuiceFrame {
        let (dropped_barks_cooldown, dropped_barks_queue_cap, evicted_barks_priority) =
            self.bark_coordinator.take_telemetry();
        let barks = self
            .bark_coordinator
            .drain_pending()
            .into_iter()
            .map(|event| {
                let wwise = event.wwise_route();
                LiveCombatBarkDispatch { event, wwise }
            })
            .collect();
        let dropped_shield_blocks = self.dropped_shield_blocks;
        self.dropped_shield_blocks = 0;
        let shield_blocks = std::mem::take(&mut self.pending_shield_blocks)
            .into_iter()
            .map(|event| {
                let is_boss_shield = event.cue_tag == BAD_MAW_SHIELD_RICOCHET_SFX
                    || self
                        .enemies
                        .get(&event.entity_id)
                        .is_some_and(|e| e.is_boss || e.subtype == FirstHourEnemySubtype::BadMaw);
                let max_audible_distance_uu = if is_boss_shield { 3_400.0 } else { 2_600.0 };
                LiveShieldBlockFeedback {
                    suggested_sfx_event: event.cue_tag,
                    is_boss_shield,
                    max_audible_distance_uu,
                    event,
                }
            })
            .collect();
        let sfx_events = std::mem::take(&mut self.pending_sfx_events);
        LiveCombatJuiceFrame {
            barks,
            shield_blocks,
            sfx_events,
            dropped_shield_blocks,
            dropped_barks_cooldown,
            dropped_barks_queue_cap,
            evicted_barks_priority,
        }
    }

    /// Drains any pending 3D spatial combat SFX events emitted outside `step_with_collision`
    /// (e.g. Knuckle Dragger `< 50%` enrage roar or creature death vocal during `apply_damage`).
    pub fn drain_pending_sfx_events(&mut self) -> Vec<crate::early_campaign::StoryWorldSfxEvent> {
        std::mem::take(&mut self.pending_sfx_events)
    }

    /// Inspects queued enemy combat vocal bark intents not yet drained by `step_with_collision` or
    /// [`Self::drain_pending_combat_barks`] (strictly capped at [`MAX_PENDING_BARKS`]; `UNVERIFIED`).
    pub fn pending_combat_barks(&self) -> &[EnemyCombatBarkEvent] {
        self.bark_coordinator.pending()
    }

    /// Drains all queued enemy combat vocal bark intents (`<= MAX_PENDING_BARKS`; `UNVERIFIED`).
    pub fn drain_pending_combat_barks(&mut self) -> Vec<EnemyCombatBarkEvent> {
        self.bark_coordinator.drain_pending()
    }

    /// Read-only access to the director's squad/per-enemy [`CombatBarkCoordinator`] (`UNVERIFIED`).
    pub fn bark_coordinator(&self) -> &CombatBarkCoordinator {
        &self.bark_coordinator
    }

    /// Configures squad-wide and per-enemy combat vocal bark cooldowns in seconds (builder style;
    /// ignores NaN/Inf/negative inputs cleanly; `UNVERIFIED`).
    pub fn with_bark_cooldowns(mut self, global_sec: f32, per_enemy_sec: f32) -> Self {
        let _ = self.bark_coordinator.set_cooldowns(global_sec, per_enemy_sec);
        self
    }

    /// Updates squad-wide and per-enemy combat vocal bark cooldowns in seconds (rejects NaN/Inf/negative;
    /// `UNVERIFIED`).
    pub fn set_bark_cooldowns(&mut self, global_sec: f32, per_enemy_sec: f32) -> bool {
        self.bark_coordinator.set_cooldowns(global_sec, per_enemy_sec)
    }

    /// Attempts to emit a throttled combat vocal bark intent for `entity_id`, enforcing dead-enemy
    /// rejection, global & per-enemy cooldowns, and [`MAX_PENDING_BARKS`] (`UNVERIFIED`).
    pub fn emit_combat_bark_for_enemy(&mut self, entity_id: u64, kind: EnemyCombatBarkKind) -> bool {
        let Some(enemy) = self.enemies.get(&entity_id) else {
            return false;
        };
        self.bark_coordinator.try_emit(enemy, kind, false)
    }

    /// Sets the encounter enemy level (clamped to `>= 1`; HOST STAND-IN scaling, UNVERIFIED in game).
    pub fn with_enemy_level(mut self, level: u32) -> Self {
        self.enemy_level = level.max(1);
        self
    }

    /// Enables or disables every den matching `tag_or_id` (spawn ID, encounter tag, boss ID, or boss alias)
    /// inside this unified director so story controllers or Kismet `WillowSeqAct_Population*` gate encounters
    /// in place instead of spawning duplicate copies.
    ///
    /// When `enabled == false`, prevents matching dens from spawning and despawns any active enemies from
    /// matching dens/tags so gated encounters stay completely inactive until unlocked.
    pub fn set_encounter_enabled(&mut self, tag_or_id: &str, enabled: bool) -> usize {
        let mut matched = 0usize;
        let mut disabled_spawn_ids: DetSet<String> = DetSet::new();
        for sp in &self.spawns {
            let ds = self.den_states.get(&sp.id);
            let etag = ds.and_then(|d| d.encounter_tag.as_deref());
            let bid = ds.and_then(|d| d.boss_id.as_deref());
            if encounter_matches_tag_or_id(tag_or_id, &sp.id, sp.archetype, etag, bid, None) {
                matched += 1;
                if let Some(ds_mut) = self.den_states.get_mut(&sp.id) {
                    ds_mut.enabled = enabled;
                    if !enabled {
                        ds_mut.active_entity_ids.clear();
                        ds_mut.activated_once = false;
                        ds_mut.respawn_timer_sec = 0.0;
                    }
                }
                if !enabled {
                    disabled_spawn_ids.insert(sp.id.clone());
                }
            }
        }
        if !enabled {
            self.enemies.retain(|_, enemy| {
                let hit = disabled_spawn_ids.contains(&enemy.spawn_id)
                    || encounter_matches_tag_or_id(
                        tag_or_id,
                        &enemy.spawn_id,
                        enemy.archetype,
                        enemy.encounter_tag.as_deref(),
                        enemy.boss_id.as_deref(),
                        enemy.scripted_id.as_deref(),
                    );
                if hit {
                    matched += 1;
                    // Preserve freshly killed bosses/enemies during their death-collapse animation
                    // instead of vanishing them on the kill frame when their encounter disables.
                    !enemy.is_alive() && enemy.death_elapsed_sec <= 6.0
                } else {
                    true
                }
            });
        }
        matched
    }

    /// Spawns (or returns the existing ID of) a scripted story enemy or boss directly inside this unified
    /// [`WorldEncounterDirector`], grounded onto `collision` when supplied so scripted encounters share the
    /// exact same floor sweeping, animation clips, and 3D ballistic rock simulation as open-world dens.
    ///
    /// Bounded by [`MAX_LIVE_WORLD_ENEMIES`]: returns `None` when the director is already at capacity
    /// and no existing enemy matches `spec.scripted_id`.
    pub fn spawn_scripted_enemy(
        &mut self,
        spec: ScriptedEnemySpawn,
        collision: Option<&CollisionWorld>,
    ) -> Option<u64> {
        if let Some((&existing_id, _)) = self.enemies.iter().find(|(_, e)| {
            e.scripted_id
                .as_deref()
                .is_some_and(|sid| sid.eq_ignore_ascii_case(&spec.scripted_id))
        }) {
            return Some(existing_id);
        }
        if self.enemies.len() >= MAX_LIVE_WORLD_ENEMIES {
            return None;
        }
        let level = spec.level.max(1);
        let level_scale = 1.0 + 0.12 * ((level - 1) as f32);
        let mut blueprint = spec.blueprint;
        if let Some(dn_override) = spec.display_name_override.filter(|s| !s.trim().is_empty()) {
            let mut bp = blueprint
                .as_deref()
                .cloned()
                .unwrap_or_else(|| EnemyBlueprint {
                    balance_path: format!("scripted.{}", spec.scripted_id),
                    ai_class_path: None,
                    ai_def_path: None,
                    den_def_path: None,
                    display_name: None,
                    health_multiplier: None,
                    base_health: None,
                    shield_capacity: None,
                    non_weapon_damage_multiplier: None,
                    move_speed_uu: None,
                    collision_cylinder_uu: None,
                    aggro_radius_uu: None,
                    min_engagement_time_sec: None,
                    min_provoked_time_sec: None,
                    xp_reward: None,
                    is_champion: spec.boss_id.is_some() || spec.archetype.is_boss(),
                    behavior_hooks: EnemyBehaviorHooks::default(),
                });
            bp.display_name = Some(dn_override);
            blueprint = Some(Arc::new(bp));
        }

        let max_hp = spec
            .max_hp_override
            .filter(|v| v.is_finite() && *v > 0.0)
            .or_else(|| blueprint.as_ref().and_then(|bp| bp.compute_max_hp(level)))
            .unwrap_or_else(|| spec.archetype.base_hp() * level_scale);
        let max_shield = spec
            .max_shield_override
            .filter(|v| v.is_finite() && *v >= 0.0)
            .or_else(|| {
                blueprint
                    .as_ref()
                    .and_then(|bp| bp.shield_capacity)
                    .map(|s| s * level_scale)
                    .filter(|v| v.is_finite() && *v >= 0.0)
            })
            .unwrap_or_else(|| spec.archetype.shield_hp() * level_scale);
        let (cyl_r, cyl_hh) = blueprint
            .as_ref()
            .and_then(|bp| bp.collision_cylinder_uu)
            .unwrap_or_else(|| spec.archetype.collision_cylinder_uu());
        let shape = Shape::Cylinder {
            radius: cyl_r,
            half_height: cyl_hh,
        };
        let safe_loc = if spec.location.iter().all(|c| c.is_finite()) {
            spec.location
        } else {
            [0.0, 0.0, 0.0]
        };
        let loc = if let Some(world) = collision {
            ground_spawn_point(world, &shape, safe_loc)
        } else {
            safe_loc
        };

        let entity_id = self.next_entity_id;
        self.next_entity_id = self.next_entity_id.wrapping_add(1).max(1);
        let strafe_dir = if (self.next_u64() & 1) == 0 { 1.0 } else { -1.0 };
        let strafe_timer = 1.4 + self.next_unit_f32() * 1.1;
        let spawn_id = format!("scripted.{}", spec.scripted_id);
        let boss_id = spec
            .boss_id
            .or_else(|| canonical_boss_id_for_archetype(spec.archetype).map(str::to_string));
        let is_boss = boss_id.is_some() || spec.archetype.is_boss();

        let mut behavior_hooks = blueprint
            .as_ref()
            .map(|bp| bp.behavior_hooks.clone())
            .unwrap_or_default();
        let fired_behavior_events = behavior_hooks.fire_on_spawn();
        let dn_hint = blueprint
            .as_ref()
            .and_then(|bp| bp.display_name.as_deref())
            .unwrap_or_else(|| spec.archetype.display_name());
        let subtype = infer_first_hour_subtype(
            spec.archetype,
            Some(&spec.scripted_id),
            &spawn_id,
            dn_hint,
        );
        let is_boss = is_boss || subtype == FirstHourEnemySubtype::BadMaw;
        let boom_turret_mounted = subtype == FirstHourEnemySubtype::BoomTurret;
        let flynt_state = (subtype == FirstHourEnemySubtype::CaptainFlynt).then(FlyntBossState::default);
        let technical_state = (subtype == FirstHourEnemySubtype::BanditTechnical).then(|| BanditTechnicalState {
            orbit_dir: strafe_dir,
            ..BanditTechnicalState::default()
        });
        let eff_max_hp = if subtype == FirstHourEnemySubtype::BanditBruiser && spec.max_hp_override.is_none() {
            max_hp * 1.85
        } else if subtype == FirstHourEnemySubtype::BadMaw && spec.max_hp_override.is_none() {
            max_hp * 2.20
        } else if subtype == FirstHourEnemySubtype::BanditMidget && spec.max_hp_override.is_none() {
            max_hp * 0.75
        } else if subtype == FirstHourEnemySubtype::BanditTechnical && spec.max_hp_override.is_none() {
            max_hp * 3.0
        } else {
            max_hp
        };
        let mag_capacity = default_mag_capacity_for_enemy(spec.archetype, subtype);

        let badass_modifier = blueprint.as_ref().and_then(|bp| bp.infer_badass_modifier());
        let inst = WorldEnemyInstance {
            entity_id,
            spawn_id,
            level_name: spec.level_name,
            archetype: spec.archetype,
            is_boss,
            enemy_level: level,
            home_location: loc,
            location: loc,
            yaw_deg: if spec.yaw_deg.is_finite() { spec.yaw_deg } else { 0.0 },
            hp: eff_max_hp,
            max_hp: eff_max_hp,
            shield: max_shield,
            max_shield,
            shield_recharge_delay_sec: 0.0,
            state: WorldEnemyAiState::Idle,
            attack_cooldown_sec: 0.85,
            boulder_cooldown_sec: 0.0,
            strafe_dir,
            strafe_timer_sec: strafe_timer,
            active_dots: Vec::new(),
            loot_emitted: false,
            phaselock_remaining_sec: 0.0,
            phaselock_elapsed_sec: 0.0,
            phaselock_hover_lift_uu: 0.0,
            phaselock_base_z: loc[2],
            knockback_velocity_uu_s: [0.0; 3],
            vertical_velocity_uu_s: 0.0,
            grounded_z: loc[2],
            airborne: false,
            last_known_player_pos: None,
            has_los_to_player: collision.is_none(),
            provoked: false,
            combat_action: EnemyCombatAction::Idle,
            leap_cooldown_sec: 0.0,
            stagger_remaining_sec: 0.0,
            stagger_immunity_sec: 0.0,
            cryo_slow_remaining_sec: 0.0,
            cryo_slow_factor: 0.0,
            time_since_los_sec: 0.0,
            burst_shots_remaining: 0,
            burst_shot_timer_sec: 0.0,
            cover_peeking: true,
            cover_peek_timer_sec: BL2_BANDIT_COVER_FIRE_MIN_SEC,
            injured_crawl: false,
            enraged: false,
            anim_elapsed_sec: 0.0,
            death_elapsed_sec: 0.0,
            blueprint,
            behavior_hooks,
            fired_behavior_events,
            encounter_tag: spec.encounter_tag,
            boss_id,
            scripted_id: Some(spec.scripted_id),
            subtype,
            boom_turret_mounted,
            boom_cannon_cooldown_sec: 0.0,
            boom_dismount_reason: None,
            grenade_cooldown_sec: 0.0,
            flynt_state,
            technical_state,
            leash_range_override_uu: None,
            patrol_waypoints: Vec::new(),
            patrol_waypoint_index: 0,
            patrol_wait_sec: 0.0,
            leash_reaggro_grace_sec: 0.0,
            mag_capacity,
            mag_rounds_remaining: mag_capacity,
            reload_remaining_sec: 0.0,
            flank_switch_count: 0,
            death_bark_emitted: false,
            shield_expose_remaining_sec: 0.0,
            shield_stagger_accum_frac: 0.0,
            psycho_frenzy_active: false,
            suicide_fuse: (subtype == FirstHourEnemySubtype::SuicidePsycho)
                .then(SuicidePsychoFuseState::default),
            badass_modifier,
        };
        self.enemies.insert(entity_id, inst);
        Some(entity_id)
    }

    /// Force-activates any enabled, unactivated dens matching `tag_or_id`, spawning their grounded enemies
    /// immediately (used by story triggers when entering an arena).
    pub fn force_activate_encounter(
        &mut self,
        tag_or_id: &str,
        collision: Option<&CollisionWorld>,
    ) -> Vec<u64> {
        let mut spawned = Vec::new();
        for den_idx in 0..self.spawns.len() {
            let (sp_id, arch) = (self.spawns[den_idx].id.clone(), self.spawns[den_idx].archetype);
            let Some(ds) = self.den_states.get(&sp_id) else {
                continue;
            };
            if !ds.enabled || ds.activated_once {
                continue;
            }
            if encounter_matches_tag_or_id(
                tag_or_id,
                &sp_id,
                arch,
                ds.encounter_tag.as_deref(),
                ds.boss_id.as_deref(),
                None,
            ) {
                spawned.extend(self.spawn_from_den(den_idx, collision));
            }
        }
        spawned
    }

    /// Returns `true` when at least one enemy matching `tag_or_id` has spawned and ALL matching enemies are dead.
    pub fn is_encounter_defeated(&self, tag_or_id: &str) -> bool {
        let mut saw_any = false;
        for enemy in self.enemies.values() {
            if encounter_matches_tag_or_id(
                tag_or_id,
                &enemy.spawn_id,
                enemy.archetype,
                enemy.encounter_tag.as_deref(),
                enemy.boss_id.as_deref(),
                enemy.scripted_id.as_deref(),
            ) {
                saw_any = true;
                if enemy.is_alive() {
                    return false;
                }
            }
        }
        saw_any
    }

    /// Returns every enemy instance (alive or dead) matching `boss_id` (e.g. `"knuckle_dragger"`,
    /// `"boom_bewm"`, `"captain_flynt"`).
    ///
    /// Note: callers managing multi-actor bosses (such as `"boom_bewm"`) should match individual
    /// members via [`WorldEnemyInstance::inferred_boss_member_id`] / `scripted_id` rather than
    /// assuming the returned vector length alone identifies which brother is present.
    pub fn enemies_matching_boss_id(&self, boss_id: &str) -> Vec<&WorldEnemyInstance> {
        self.enemies
            .values()
            .filter(|enemy| {
                encounter_matches_tag_or_id(
                    boss_id,
                    &enemy.spawn_id,
                    enemy.archetype,
                    enemy.encounter_tag.as_deref(),
                    enemy.boss_id.as_deref(),
                    enemy.scripted_id.as_deref(),
                )
            })
            .collect()
    }

    /// Returns any cooked [`EnemyBlueprint`] already present on a den matching `archetype`.
    pub fn blueprint_for_archetype(&self, archetype: WorldEnemyKind) -> Option<Arc<EnemyBlueprint>> {
        self.spawns
            .iter()
            .find(|sp| sp.archetype == archetype && sp.blueprint.is_some())
            .and_then(|sp| sp.blueprint.clone())
    }

    /// Turns an alive enemy smoothly to face `target` (used when boss intro freeze starts).
    pub fn set_enemy_yaw_toward(&mut self, entity_id: u64, target: [f64; 3]) {
        if let Some(enemy) = self.enemies.get_mut(&entity_id)
            && enemy.is_alive()
            && let Some((ux, uy)) = unit_dir_2d(enemy.location, target)
        {
            enemy.yaw_deg = yaw_deg_from_xy(ux, uy);
        }
    }

    /// Applies a minimum attack/boulder windup cooldown across all alive enemies (e.g. post boss-intro).
    pub fn suppress_enemy_attacks_for(&mut self, duration_sec: f32) {
        if !duration_sec.is_finite() || duration_sec <= 0.0 {
            return;
        }
        for enemy in self.enemies.values_mut() {
            if enemy.is_alive() {
                enemy.attack_cooldown_sec = enemy.attack_cooldown_sec.max(duration_sec);
                enemy.boulder_cooldown_sec = enemy.boulder_cooldown_sec.max(duration_sec);
            }
        }
    }

    pub fn set_enemy_level(&mut self, level: u32) {
        self.enemy_level = level.max(1);
    }

    /// Overrides activation, aggro, and leash distances (uu) when finite and positive.
    pub fn with_ranges(mut self, activation_uu: f64, aggro_uu: f64, leash_uu: f64) -> Self {
        if activation_uu.is_finite() && activation_uu > 0.0 {
            self.activation_range_uu = activation_uu;
        }
        if aggro_uu.is_finite() && aggro_uu > 0.0 {
            self.aggro_range_uu = aggro_uu;
        }
        if leash_uu.is_finite() && leash_uu > 0.0 {
            self.leash_range_uu = leash_uu;
        }
        self
    }

    /// Overrides the non-LOS close-proximity notice radius (uu) when finite and non-negative.
    pub fn with_close_threat_radius(mut self, radius_uu: f64) -> Self {
        if radius_uu.is_finite() && radius_uu >= 0.0 {
            self.close_threat_radius_uu = radius_uu;
        }
        self
    }

    /// Enables live-confirmed BL2 `AICloseThreatRadius = 768.0` (`AI_AWARENESS_LIVE.md` sec 0 & 8) for
    /// proximity aggro (`dist_3d - collision_radius < 768.0`).
    pub fn with_bl2_close_threat_radius(self) -> Self {
        self.with_close_threat_radius(BL2_AI_CLOSE_THREAT_RADIUS_UU)
    }

    pub fn spawns(&self) -> &[WorldEnemySpawnPoint] {
        &self.spawns
    }

    pub fn enemies(&self) -> &DetMap<u64, WorldEnemyInstance> {
        &self.enemies
    }

    pub fn enemy(&self, entity_id: u64) -> Option<&WorldEnemyInstance> {
        self.enemies.get(&entity_id)
    }

    pub fn active_enemy_count(&self) -> usize {
        self.enemies.values().filter(|e| e.is_alive()).count()
    }

    pub fn total_kills(&self) -> u64 {
        self.total_kills
    }

    pub fn total_xp_awarded(&self) -> u64 {
        self.total_xp_awarded
    }

    fn next_u64(&mut self) -> u64 {
        self.rng_state = splitmix64(self.rng_state.wrapping_add(0x9E37_79B9_7F4A_7C15));
        self.rng_state
    }

    fn next_unit_f32(&mut self) -> f32 {
        let bits = (self.next_u64() >> 40) as u32;
        (bits as f32) / ((1u32 << 24) as f32)
    }

    fn spawn_from_den(&mut self, den_idx: usize, collision: Option<&CollisionWorld>) -> Vec<u64> {
        let sp = self.spawns[den_idx].clone();
        let count = sp.max_active.clamp(1, MAX_ACTIVE_ENEMIES_PER_DEN);
        let spread = f64::from(sp.den_radius_uu) * 0.35;
        let level = self.enemy_level.max(1);
        let level_scale = 1.0 + 0.12 * ((level - 1) as f32);
        let max_hp = sp
            .blueprint
            .as_ref()
            .and_then(|bp| bp.compute_max_hp(level))
            .unwrap_or_else(|| sp.archetype.base_hp() * level_scale);
        let max_shield = sp
            .blueprint
            .as_ref()
            .and_then(|bp| bp.shield_capacity)
            .map(|s| s * level_scale)
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or_else(|| sp.archetype.shield_hp() * level_scale);
        let (cyl_r, cyl_hh) = sp
            .blueprint
            .as_ref()
            .and_then(|bp| bp.collision_cylinder_uu)
            .unwrap_or_else(|| sp.archetype.collision_cylinder_uu());
        let shape = Shape::Cylinder {
            radius: cyl_r,
            half_height: cyl_hh,
        };
        let (den_tag, den_boss_id) = self
            .den_states
            .get(&sp.id)
            .map(|ds| (ds.encounter_tag.clone(), ds.boss_id.clone()))
            .unwrap_or((None, None));
        let boss_id = den_boss_id
            .or_else(|| canonical_boss_id_for_archetype(sp.archetype).map(str::to_string));

        // Ground den origin once when world collision is present so spread offsets sweep along the real floor.
        let den_center = if let Some(world) = collision {
            ground_spawn_point(world, &shape, sp.location)
        } else {
            sp.location
        };

        // Prune stale dead entries owned by this den before checking the global live-enemy cap.
        if let Some(ds) = self.den_states.get_mut(&sp.id) {
            ds.active_entity_ids.retain(|old_id| {
                let alive = self.enemies.get(old_id).is_some_and(WorldEnemyInstance::is_alive);
                if !alive {
                    self.enemies.remove(old_id);
                }
                alive
            });
        }
        let mut spawned = Vec::with_capacity(count);
        for slot in 0..count {
            if self.enemies.len() >= MAX_LIVE_WORLD_ENEMIES {
                break;
            }
            let entity_id = self.next_entity_id;
            self.next_entity_id = self.next_entity_id.wrapping_add(1).max(1);

            let loc = if count == 1 || sp.is_boss {
                den_center
            } else {
                let angle = (slot as f64) * (std::f64::consts::TAU / (count as f64));
                let dx = cos_f64(angle) * spread;
                let dy = sin_f64(angle) * spread;
                if let Some(world) = collision {
                    let (slid, _) = move_enemy_horizontal_with_slide(world, &shape, den_center, [dx, dy]);
                    ground_spawn_point(world, &shape, slid)
                } else {
                    [den_center[0] + dx, den_center[1] + dy, den_center[2]]
                }
            };

            let strafe_dir = if (self.next_u64() & 1) == 0 { 1.0 } else { -1.0 };
            let strafe_timer = 1.4 + self.next_unit_f32() * 1.1;
            let mut behavior_hooks = sp
                .blueprint
                .as_ref()
                .map(|bp| bp.behavior_hooks.clone())
                .unwrap_or_default();
            let fired_behavior_events = behavior_hooks.fire_on_spawn();
            let dn_hint = sp
                .blueprint
                .as_ref()
                .and_then(|bp| bp.display_name.as_deref())
                .unwrap_or_else(|| sp.archetype.display_name());
            let subtype = infer_first_hour_subtype(sp.archetype, None, &sp.id, dn_hint);
            let boom_turret_mounted = subtype == FirstHourEnemySubtype::BoomTurret;
            let flynt_state = (subtype == FirstHourEnemySubtype::CaptainFlynt).then(FlyntBossState::default);
            let technical_state = (subtype == FirstHourEnemySubtype::BanditTechnical).then(|| BanditTechnicalState {
                orbit_dir: strafe_dir,
                ..BanditTechnicalState::default()
            });
            let eff_max_hp = if subtype == FirstHourEnemySubtype::BanditBruiser {
                max_hp * 1.85
            } else if subtype == FirstHourEnemySubtype::BadMaw {
                max_hp * 2.20
            } else if subtype == FirstHourEnemySubtype::BanditMidget {
                max_hp * 0.75
            } else if subtype == FirstHourEnemySubtype::BanditTechnical {
                max_hp * 3.0
            } else {
                max_hp
            };
            let mag_capacity = default_mag_capacity_for_enemy(sp.archetype, subtype);

            let badass_modifier = sp.blueprint.as_ref().and_then(|bp| bp.infer_badass_modifier());
            let inst = WorldEnemyInstance {
                entity_id,
                spawn_id: sp.id.clone(),
                level_name: sp.level_name.clone(),
                archetype: sp.archetype,
                is_boss: sp.is_boss
                    || sp.archetype.is_boss()
                    || subtype == FirstHourEnemySubtype::BadMaw
                    || sp.blueprint.as_ref().is_some_and(|b| b.is_champion),
                enemy_level: level,
                home_location: loc,
                location: loc,
                yaw_deg: sp.yaw_deg,
                hp: eff_max_hp,
                max_hp: eff_max_hp,
                shield: max_shield,
                max_shield,
                shield_recharge_delay_sec: 0.0,
                state: WorldEnemyAiState::Idle,
                attack_cooldown_sec: 0.0,
                boulder_cooldown_sec: 0.0,
                strafe_dir,
                strafe_timer_sec: strafe_timer,
                active_dots: Vec::new(),
                loot_emitted: false,
                phaselock_remaining_sec: 0.0,
                phaselock_elapsed_sec: 0.0,
                phaselock_hover_lift_uu: 0.0,
                phaselock_base_z: loc[2],
                knockback_velocity_uu_s: [0.0; 3],
                vertical_velocity_uu_s: 0.0,
                grounded_z: loc[2],
                airborne: false,
                last_known_player_pos: None,
                has_los_to_player: collision.is_none(),
                provoked: false,
                combat_action: EnemyCombatAction::Idle,
                leap_cooldown_sec: 0.0,
                stagger_remaining_sec: 0.0,
                stagger_immunity_sec: 0.0,
                cryo_slow_remaining_sec: 0.0,
                cryo_slow_factor: 0.0,
                time_since_los_sec: 0.0,
                burst_shots_remaining: 0,
                burst_shot_timer_sec: 0.0,
                cover_peeking: true,
                cover_peek_timer_sec: BL2_BANDIT_COVER_FIRE_MIN_SEC,
                injured_crawl: false,
                enraged: false,
                anim_elapsed_sec: 0.0,
                death_elapsed_sec: 0.0,
                blueprint: sp.blueprint.clone(),
                behavior_hooks,
                fired_behavior_events,
                encounter_tag: den_tag.clone(),
                boss_id: boss_id.clone(),
                scripted_id: None,
                subtype,
                boom_turret_mounted,
                boom_cannon_cooldown_sec: 0.0,
                boom_dismount_reason: None,
                grenade_cooldown_sec: 0.0,
                flynt_state,
                technical_state,
                leash_range_override_uu: None,
                patrol_waypoints: Vec::new(),
                patrol_waypoint_index: 0,
                patrol_wait_sec: 0.0,
                leash_reaggro_grace_sec: 0.0,
                mag_capacity,
                mag_rounds_remaining: mag_capacity,
                reload_remaining_sec: 0.0,
                flank_switch_count: 0,
                death_bark_emitted: false,
                shield_expose_remaining_sec: 0.0,
                shield_stagger_accum_frac: 0.0,
                psycho_frenzy_active: false,
                suicide_fuse: (subtype == FirstHourEnemySubtype::SuicidePsycho)
                    .then(SuicidePsychoFuseState::default),
                badass_modifier,
            };
            self.enemies.insert(entity_id, inst);
            spawned.push(entity_id);
        }

        if let Some(ds) = self.den_states.get_mut(&sp.id) {
            for old_id in ds.active_entity_ids.drain(..) {
                if self.enemies.get(&old_id).is_some_and(|e| !e.is_alive()) {
                    self.enemies.remove(&old_id);
                }
            }
            ds.active_entity_ids = spawned.clone();
            ds.respawn_timer_sec = 0.0;
            ds.activated_once = true;
        }
        spawned
    }

    /// Applies an elemental DoT (or Slag debuff when `dps >= 0.0`) onto an alive enemy.
    /// Rejects non-finite values, negative DPS, non-positive durations, unknown/dead enemies, or Fire DoTs
    /// while Captain Flynt's Flame Cloak is actively granting temporary fire immunity (`UNVERIFIED`).
    pub fn apply_elemental_dot(&mut self, entity_id: u64, dot: ActiveElementalDot) -> bool {
        if !dot.dps.is_finite() || dot.dps < 0.0 || !dot.remaining_sec.is_finite() || dot.remaining_sec <= 0.0 {
            return false;
        }
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if !enemy.is_alive() {
            return false;
        }
        if dot.kind == ElementalDotKind::Fire && enemy.is_flynt_flame_cloak_active() {
            return false;
        }
        if let Some(existing) = enemy.active_dots.iter_mut().find(|d| d.kind == dot.kind) {
            existing.dps = existing.dps.max(dot.dps);
            existing.remaining_sec = existing.remaining_sec.max(dot.remaining_sec);
        } else {
            enemy.active_dots.push(dot);
        }
        true
    }

    /// Explicitly sets an enemy's [`FirstHourEnemySubtype`] (e.g. `BanditBruiser`, `BanditMidget`,
    /// `BoomTurret`, `BewmGrenadier`, `CaptainFlynt`) and updates subtype-specific turret/boss state (`UNVERIFIED`).
    pub fn set_enemy_subtype(&mut self, entity_id: u64, subtype: FirstHourEnemySubtype) -> bool {
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        enemy.subtype = subtype;
        enemy.boom_turret_mounted = subtype == FirstHourEnemySubtype::BoomTurret;
        if subtype == FirstHourEnemySubtype::BadMaw {
            enemy.is_boss = true;
        }
        if subtype == FirstHourEnemySubtype::SuicidePsycho && enemy.suicide_fuse.is_none() {
            enemy.suicide_fuse = Some(SuicidePsychoFuseState::default());
        } else if subtype != FirstHourEnemySubtype::SuicidePsycho {
            enemy.suicide_fuse = None;
        }
        enemy.mag_capacity = default_mag_capacity_for_enemy(enemy.archetype, subtype);
        enemy.mag_rounds_remaining = enemy.mag_capacity;
        enemy.reload_remaining_sec = 0.0;
        if subtype == FirstHourEnemySubtype::CaptainFlynt && enemy.flynt_state.is_none() {
            enemy.flynt_state = Some(FlyntBossState::default());
        }
        if subtype == FirstHourEnemySubtype::BanditTechnical && enemy.technical_state.is_none() {
            enemy.technical_state = Some(BanditTechnicalState {
                orbit_dir: enemy.strafe_dir,
                ..BanditTechnicalState::default()
            });
        }
        true
    }

    /// Configures idle/return patrol waypoints for one enemy (filtering non-finite coordinates; `UNVERIFIED`).
    pub fn set_enemy_patrol_waypoints(&mut self, entity_id: u64, waypoints: Vec<[f64; 3]>) -> bool {
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        enemy.patrol_waypoints = waypoints
            .into_iter()
            .filter(|wp| wp.iter().all(|c| c.is_finite()))
            .collect();
        enemy.patrol_waypoint_index = 0;
        enemy.patrol_wait_sec = 0.0;
        true
    }

    /// Sets a per-enemy aggro leash distance override in uu (`300.0..=20_000.0`; `UNVERIFIED`).
    pub fn set_enemy_leash_range(&mut self, entity_id: u64, leash_range_uu: f64) -> bool {
        if !leash_range_uu.is_finite() || leash_range_uu <= 0.0 {
            return false;
        }
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        enemy.leash_range_override_uu = Some(leash_range_uu.clamp(300.0, 20_000.0));
        true
    }

    /// Registers a multi-wave encounter (such as Liar's Berg or Flynt's Ship), spawns its `initial_wave`
    /// immediately, and tracks `reinforcement_waves` to trigger automatically as active wave count drops
    /// at or below each stage's `trigger_alive_threshold` (`UNVERIFIED`).
    pub fn register_multi_wave_encounter(
        &mut self,
        spec: MultiWaveEncounterSpec,
        collision: Option<&CollisionWorld>,
    ) -> Vec<u64> {
        let mut initial_ids = Vec::new();
        for mut spawn in spec.initial_wave {
            if spawn.encounter_tag.is_none() {
                spawn.encounter_tag = Some(spec.encounter_tag.clone());
            }
            if let Some(eid) = self.spawn_scripted_enemy(spawn, collision) {
                if let Some(leash) = spec.leash_range_uu.filter(|l| l.is_finite() && *l > 0.0)
                    && let Some(e) = self.enemies.get_mut(&eid)
                {
                    e.leash_range_override_uu = Some(leash.clamp(300.0, 20_000.0));
                }
                initial_ids.push(eid);
            }
        }
        let total_waves = 1 + spec.reinforcement_waves.len();
        if self.multi_wave_encounters.len() >= MAX_MULTI_WAVE_ENCOUNTERS {
            // Evict the oldest exhausted encounter before dropping a new registration.
            if let Some(evict_idx) = self
                .multi_wave_encounters
                .iter()
                .position(|s| s.next_stage_cursor >= s.stages.len())
            {
                self.multi_wave_encounters.remove(evict_idx);
            } else {
                return initial_ids;
            }
        }
        self.multi_wave_encounters.push(MultiWaveRuntimeState {
            encounter_tag: spec.encounter_tag,
            leash_range_uu: spec.leash_range_uu.filter(|l| l.is_finite() && *l > 0.0),
            next_stage_cursor: 0,
            total_waves,
            elapsed_since_last_wave_sec: 0.0,
            stages: spec.reinforcement_waves,
        });
        initial_ids
    }

    /// Evaluates registered multi-wave encounters, spawning the next reinforcement wave whenever active
    /// alive enemies in that encounter drop to `<= trigger_alive_threshold` after `min_delay_after_prev_sec`
    /// (`UNVERIFIED`). Also called automatically during [`Self::step_with_collision`].
    pub fn step_multi_wave_reinforcements(
        &mut self,
        dt_sec: f32,
        collision: Option<&CollisionWorld>,
    ) -> Vec<WavePacingEvent> {
        let mut events = Vec::new();
        let dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(5.0)
        } else {
            0.0
        };
        let count = self.multi_wave_encounters.len();
        for idx in 0..count {
            let (tag, leash_override, stage_to_spawn, alive_before) = {
                let Some(state) = self.multi_wave_encounters.get_mut(idx) else {
                    continue;
                };
                let base_elapsed = if state.elapsed_since_last_wave_sec.is_finite() {
                    state.elapsed_since_last_wave_sec.max(0.0)
                } else {
                    0.0
                };
                state.elapsed_since_last_wave_sec = (base_elapsed + dt).min(1.0e6);
                let Some(next_stage) = state.stages.get(state.next_stage_cursor) else {
                    continue;
                };
                let alive_count = self
                    .enemies
                    .values()
                    .filter(|e| {
                        e.is_alive()
                            && e.encounter_tag
                                .as_deref()
                                .is_some_and(|t| t.eq_ignore_ascii_case(&state.encounter_tag))
                    })
                    .count();
                let min_delay = if next_stage.min_delay_after_prev_sec.is_finite() {
                    next_stage.min_delay_after_prev_sec.max(0.0)
                } else {
                    0.0
                };
                if alive_count <= next_stage.trigger_alive_threshold
                    && state.elapsed_since_last_wave_sec >= min_delay
                {
                    let cloned_stage = next_stage.clone();
                    state.next_stage_cursor += 1;
                    state.elapsed_since_last_wave_sec = 0.0;
                    (
                        state.encounter_tag.clone(),
                        state.leash_range_uu,
                        Some(cloned_stage),
                        alive_count,
                    )
                } else {
                    continue;
                }
            };

            if let Some(stage) = stage_to_spawn {
                let mut spawned_ids = Vec::new();
                for mut spawn in stage.spawns {
                    if spawn.encounter_tag.is_none() {
                        spawn.encounter_tag = Some(tag.clone());
                    }
                    if let Some(eid) = self.spawn_scripted_enemy(spawn, collision) {
                        if let Some(leash) = leash_override
                            && let Some(e) = self.enemies.get_mut(&eid)
                        {
                            e.leash_range_override_uu = Some(leash.clamp(300.0, 20_000.0));
                        }
                        spawned_ids.push(eid);
                    }
                }
                events.push(WavePacingEvent {
                    encounter_tag: tag,
                    wave_index: stage.wave_index,
                    spawned_entity_ids: spawned_ids,
                    alive_before_spawn: alive_before,
                });
            }
        }
        events
    }

    /// Returns `(current_wave_number, total_waves, alive_count)` for a registered multi-wave encounter (`UNVERIFIED`).
    pub fn multi_wave_status(&self, encounter_tag: &str) -> Option<(usize, usize, usize)> {
        let state = self
            .multi_wave_encounters
            .iter()
            .find(|s| s.encounter_tag.eq_ignore_ascii_case(encounter_tag))?;
        let alive = self
            .enemies
            .values()
            .filter(|e| {
                e.is_alive()
                    && e.encounter_tag
                        .as_deref()
                        .is_some_and(|t| t.eq_ignore_ascii_case(encounter_tag))
            })
            .count();
        Some((1 + state.next_stage_cursor, state.total_waves, alive))
    }

    /// Forces Boom to dismount Big Bertha and fight on foot, recording `reason` (`UNVERIFIED`).
    pub fn trigger_boom_dismount(&mut self, entity_id: u64, reason: BoomDismountReason) -> bool {
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if !enemy.is_alive() || !enemy.boom_turret_mounted {
            return false;
        }
        enemy.boom_turret_mounted = false;
        enemy.subtype = FirstHourEnemySubtype::BoomOnFoot;
        enemy.boom_dismount_reason = Some(reason);
        enemy.mag_capacity = default_mag_capacity_for_enemy(enemy.archetype, enemy.subtype);
        enemy.mag_rounds_remaining = enemy.mag_capacity;
        enemy.reload_remaining_sec = 0.0;
        enemy.attack_cooldown_sec = enemy.attack_cooldown_sec.min(0.45);
        if matches!(enemy.combat_action, EnemyCombatAction::CannonTelegraph { .. }) {
            enemy.combat_action = EnemyCombatAction::Approaching;
        }
        let _ = self
            .bark_coordinator
            .try_emit(enemy, EnemyCombatBarkKind::BossPhaseShift, false);
        true
    }

    /// Explicitly activates Captain Flynt's Incendiary Flame Cloak (`FLYNT_FLAME_CLOAK_DURATION_SEC`,
    /// granting temporary 100% fire immunity + clearing active Fire DoTs; `UNVERIFIED`).
    pub fn activate_flynt_flame_cloak(&mut self, entity_id: u64) -> bool {
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if !enemy.is_alive() || enemy.archetype != WorldEnemyKind::BossCaptainFlynt {
            return false;
        }
        let state = enemy.flynt_state.get_or_insert_with(FlyntBossState::default);
        if state.phase == FlyntPhase::FlameCloakActive {
            return false;
        }
        state.phase = FlyntPhase::FlameCloakActive;
        state.cloak_remaining_sec = FLYNT_FLAME_CLOAK_DURATION_SEC;
        state.cloak_cooldown_sec = 0.0;
        state.aura_tick_accum_sec = 0.0;
        state.phase_transition_count = state.phase_transition_count.saturating_add(1);
        enemy.active_dots.retain(|d| d.kind != ElementalDotKind::Fire);
        enemy.provoked = true;
        let _ = self
            .bark_coordinator
            .try_emit(enemy, EnemyCombatBarkKind::BossPhaseShift, false);
        true
    }

    /// Applies direct or elemental damage to an alive enemy, respecting Slag `2.0x`, Shock vs shield,
    /// Fire vs flesh, Corrosive vs armor, and Captain Flynt's Flame Cloak fire immunity (HOST STAND-IN, UNVERIFIED).
    /// Emits a deterministic [`EnemyLootExplosion`] once when the hit kills the enemy.
    pub fn apply_damage(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<ElementalDotKind>,
    ) -> Option<WorldEnemyDamageOutcome> {
        self.apply_damage_with_impact(entity_id, raw_damage, element, EnemyHitImpactKind::BodyHit)
    }

    /// Applies direct or elemental damage with explicit critical-hit flag (`is_crit`).
    /// On `BanditPsycho`, critical hits trigger immediate stagger (unless stagger-immune);
    /// on Bullymongs, face crits recoil and interrupt windups;
    /// on `BanditBruiser` & bosses, high poise + stagger cooldown immunity prevent stunlock;
    /// on `BossCaptainFlynt`, active Flame Cloak grants temporary 100% Fire immunity (`UNVERIFIED`).
    pub fn apply_damage_detailed(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<ElementalDotKind>,
        is_crit: bool,
    ) -> Option<WorldEnemyDamageOutcome> {
        let impact = if is_crit {
            EnemyHitImpactKind::CriticalHit
        } else {
            EnemyHitImpactKind::BodyHit
        };
        self.apply_damage_with_impact(entity_id, raw_damage, element, impact)
    }

    /// Applies direct or elemental damage with an explicit [`EnemyHitImpactKind`] (`BodyHit`,
    /// `CriticalHit`, `ShotgunBlast`, `ExplosiveHeavy`, `MeleeImpact`), differentiating archetype
    /// hit-stagger / crit-flinch resistance, boss stagger-cooldown immunity, and combat vocal barks
    /// (`UNVERIFIED` host stand-in).
    pub fn apply_damage_with_impact(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<ElementalDotKind>,
        impact: EnemyHitImpactKind,
    ) -> Option<WorldEnemyDamageOutcome> {
        if !raw_damage.is_finite() || raw_damage <= 0.0 {
            return None;
        }
        let is_slagged = self.enemies.get(&entity_id)?.is_slagged();
        self.apply_damage_with_slag_and_impact(entity_id, raw_damage, element, is_slagged, impact)
    }

    /// Applies direct or elemental damage arriving from `incoming_origin_uu`, enforcing Bad Maw's
    /// frontal riot-shield deflection cone for non-splash attacks when alive, un-phaselocked, and
    /// un-staggered (`UNVERIFIED` host stand-in).
    ///
    /// - Frontal non-splash hits inside [`BAD_MAW_SHIELD_CONE_COS`] deal `0` damage, provoke the
    ///   boss, buffer a [`RiotShieldBlockEvent`], and emit a throttled [`BAD_MAW_SHIELD_RICOCHET_SFX`]
    ///   event on `pending_sfx_events` (cooldown: [`BAD_MAW_SHIELD_RICOCHET_SFX_COOLDOWN_SEC`]).
    /// - Flanking/rear hits, splash/explosive hits (`is_splash == true`), Phaselocked state, and
    ///   stagger windows bypass the shield cleanly for full damage.
    pub fn apply_damage_from_origin(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<ElementalDotKind>,
        impact: EnemyHitImpactKind,
        incoming_origin_uu: [f64; 3],
        is_splash: bool,
    ) -> Option<WorldEnemyDamageOutcome> {
        self.apply_damage_from_origin_with_zone(
            entity_id,
            raw_damage,
            element,
            impact,
            incoming_origin_uu,
            is_splash,
            EnemyShieldHitZone::Body,
        )
    }

    /// Zone-aware variant of [`Self::apply_damage_from_origin`]: frontal physical shields on
    /// `BadMaw` and `NomadShieldBearer` deflect non-splash [`EnemyShieldHitZone::Body`] bullets,
    /// while [`EnemyShieldHitZone::Head`], [`EnemyShieldHitZone::Feet`], flanks, explosive splash,
    /// and stagger-expose windows bypass cleanly (`UNVERIFIED` host stand-in).
    #[allow(clippy::too_many_arguments)]
    pub fn apply_damage_from_origin_with_zone(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<ElementalDotKind>,
        impact: EnemyHitImpactKind,
        incoming_origin_uu: [f64; 3],
        is_splash: bool,
        hit_zone: EnemyShieldHitZone,
    ) -> Option<WorldEnemyDamageOutcome> {
        if !raw_damage.is_finite() || raw_damage <= 0.0 {
            return None;
        }
        let (blocked_dot, cue_tag) = {
            let enemy = self.enemies.get_mut(&entity_id)?;
            if !enemy.is_alive() {
                return None;
            }
            let dot = frontal_shield_blocks_hit(enemy, incoming_origin_uu, is_splash, hit_zone);
            if dot.is_some() {
                enemy.provoked = true;
            }
            let tag = if enemy.subtype == FirstHourEnemySubtype::BadMaw {
                BAD_MAW_SHIELD_RICOCHET_SFX
            } else {
                NOMAD_SHIELD_RICOCHET_SFX
            };
            (dot, tag)
        };
        if let Some(facing_dot) = blocked_dot {
            if self.pending_shield_blocks.len() < MAX_PENDING_SHIELD_BLOCKS {
                self.pending_shield_blocks.push(RiotShieldBlockEvent {
                    entity_id,
                    hit_origin_uu: incoming_origin_uu,
                    facing_dot,
                    blocked_raw_damage: raw_damage,
                    cue_tag,
                });
            } else {
                self.dropped_shield_blocks = self.dropped_shield_blocks.saturating_add(1);
            }
            if self.shield_ricochet_cooldown_sec <= 0.0
                && self.pending_sfx_events.len() < MAX_PENDING_SFX_EVENTS
                && let Some(enemy) = self.enemies.get(&entity_id)
            {
                let pos = [
                    enemy.location[0] as f32,
                    enemy.location[1] as f32,
                    enemy.location[2] as f32,
                ];
                if pos.iter().all(|c| c.is_finite()) {
                    self.shield_ricochet_cooldown_sec = BAD_MAW_SHIELD_RICOCHET_SFX_COOLDOWN_SEC;
                    self.pending_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                        event_name: cue_tag,
                        position_uu: pos,
                        gain: 0.78,
                        max_distance_uu: 2_600.0,
                    });
                }
            }
            return Some(WorldEnemyDamageOutcome {
                shield_damage: 0.0,
                health_damage: 0.0,
                total_damage: 0.0,
                killed: false,
                loot: None,
            });
        }
        self.apply_damage_with_impact(entity_id, raw_damage, element, impact)
    }

    fn apply_damage_with_slag(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<ElementalDotKind>,
        is_slagged: bool,
    ) -> Option<WorldEnemyDamageOutcome> {
        self.apply_damage_with_slag_and_impact(
            entity_id,
            raw_damage,
            element,
            is_slagged,
            EnemyHitImpactKind::BodyHit,
        )
    }

    fn apply_damage_with_slag_and_impact(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<ElementalDotKind>,
        is_slagged: bool,
        impact: EnemyHitImpactKind,
    ) -> Option<WorldEnemyDamageOutcome> {
        if !raw_damage.is_finite() || raw_damage <= 0.0 {
            return None;
        }
        let enemy = self.enemies.get_mut(&entity_id)?;
        if !enemy.is_alive() {
            return None;
        }

        let profile = enemy.archetype.combat_profile();
        let flynt_cloaked = enemy.is_flynt_flame_cloak_active();
        let fire_resist = if element == Some(ElementalDotKind::Fire) {
            if flynt_cloaked {
                // Captain Flynt Ignited Flame Cloak grants temporary 100% Fire immunity (`UNVERIFIED`).
                0.0
            } else {
                enemy.archetype.fire_damage_multiplier()
            }
        } else if flynt_cloaked {
            // Active Flame Cloak lightly dampens non-fire damage compared to the clear cooldown window (`UNVERIFIED`).
            0.75
        } else {
            1.0
        };

        let slag_mult = if is_slagged && element != Some(ElementalDotKind::Slag) {
            SLAG_DAMAGE_MULTIPLIER
        } else {
            1.0
        };

        let tech_vuln_mult = if enemy.is_technical_vulnerable_window() {
            TECHNICAL_VULNERABLE_DAMAGE_MULT
        } else {
            1.0
        };

        enemy.provoked = true;

        let badass_resist = enemy
            .badass_modifier
            .map(|m| m.incoming_element_mult(element))
            .unwrap_or(1.0);
        let mut remaining_raw = raw_damage * fire_resist * badass_resist * tech_vuln_mult;
        if !remaining_raw.is_finite() {
            remaining_raw = f32::MAX;
        }
        if remaining_raw <= 0.0 {
            return Some(WorldEnemyDamageOutcome {
                shield_damage: 0.0,
                health_damage: 0.0,
                total_damage: 0.0,
                killed: false,
                loot: None,
            });
        }
        enemy.shield_recharge_delay_sec = ENEMY_SHIELD_RECHARGE_DELAY_SEC;
        let mut shield_damage = 0.0f32;
        if enemy.shield.is_finite() && enemy.shield > 0.0 {
            let shield_mult = element.map_or(1.0, ElementalDotKind::vs_shield_multiplier);
            let effective_mult = slag_mult * shield_mult;
            let potential_shield = remaining_raw * effective_mult;
            if potential_shield.is_finite() && potential_shield <= enemy.shield {
                shield_damage = potential_shield;
                enemy.shield = (enemy.shield - potential_shield).max(0.0);
                remaining_raw = 0.0;
            } else {
                shield_damage = enemy.shield;
                let consumed_raw = if effective_mult.is_finite() && effective_mult > 0.0 {
                    enemy.shield / effective_mult
                } else {
                    remaining_raw
                };
                enemy.shield = 0.0;
                remaining_raw = if consumed_raw.is_finite() {
                    (remaining_raw - consumed_raw).max(0.0)
                } else {
                    0.0
                };
            }
        }

        let mut health_damage = 0.0f32;
        if remaining_raw > 0.0 {
            let surface_mult = if enemy.archetype.is_armored() {
                element.map_or(1.0, ElementalDotKind::vs_armor_multiplier)
            } else {
                element.map_or(1.0, ElementalDotKind::vs_flesh_multiplier)
            };
            let potential_hp = remaining_raw * slag_mult * surface_mult;
            let safe_hp = if enemy.hp.is_finite() { enemy.hp.max(0.0) } else { 0.0 };
            let applied_hp = if potential_hp.is_finite() {
                potential_hp.min(safe_hp)
            } else {
                safe_hp
            };
            health_damage = applied_hp;
            enemy.hp = (safe_hp - applied_hp).max(0.0);
        }

        let raw_total = shield_damage + health_damage;
        let total_damage = if raw_total.is_finite() { raw_total.max(0.0) } else { 0.0 };
        let killed = enemy.hp <= 0.0;
        let hp_frac_after = enemy.health_fraction();
        let mut loot = None;
        if killed {
            let death_hooks = enemy.behavior_hooks.fire_on_death();
            if enemy.fired_behavior_events.len() < 64 {
                enemy.fired_behavior_events.extend(death_hooks);
            }
            enemy.state = WorldEnemyAiState::Dead;
            enemy.active_dots.clear();
            enemy.phaselock_remaining_sec = 0.0;
            enemy.phaselock_elapsed_sec = 0.0;
            enemy.phaselock_hover_lift_uu = 0.0;
            enemy.knockback_velocity_uu_s = [0.0; 3];
            enemy.stagger_remaining_sec = 0.0;
            enemy.cryo_slow_remaining_sec = 0.0;
            enemy.cryo_slow_factor = 0.0;
            enemy.burst_shots_remaining = 0;
            enemy.burst_shot_timer_sec = 0.0;
            enemy.reload_remaining_sec = 0.0;
            enemy.attack_cooldown_sec = 0.0;
            enemy.death_elapsed_sec = 0.0;
            // Suicide Psycho live-grenade drop counterplay: if killed/headshotted while fuse is armed,
            // drop the live grenade on the floor to keep ticking (`UNVERIFIED` host stand-in).
            if enemy.subtype == FirstHourEnemySubtype::SuicidePsycho
                && let Some(ref mut fuse) = enemy.suicide_fuse
                && fuse.armed
                && !fuse.dropped_on_kill
                && fuse.remaining_fuse_sec > 0.0
                && self.dropped_live_grenades.len() < MAX_DROPPED_LIVE_GRENADES
            {
                fuse.dropped_on_kill = true;
                self.dropped_live_grenades.push(DroppedLiveGrenade {
                    source_entity_id: entity_id,
                    origin_uu: enemy.location,
                    remaining_fuse_sec: fuse.remaining_fuse_sec.clamp(0.10, SUICIDE_PSYCHO_FUSE_SEC),
                    blast_radius_uu: fuse.blast_radius_uu,
                    damage: (enemy.attack_damage() * SUICIDE_PSYCHO_BLAST_DAMAGE_MULT).max(10.0),
                    element: enemy.effective_attack_element(),
                });
            }
            if !enemy.death_bark_emitted {
                enemy.death_bark_emitted = true;
                let _ = self
                    .bark_coordinator
                    .try_emit(enemy, EnemyCombatBarkKind::DeathCry, true);
            }
            self.bark_coordinator.clear_enemy(entity_id);
            if enemy.is_bullymong_family()
                && self.pending_sfx_events.len() < MAX_PENDING_SFX_EVENTS
                && let Some(pos) = finite_pos_f32(enemy.location)
            {
                self.pending_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                    event_name: "Ak_Play_Mon_BMong_Vox_Death",
                    position_uu: pos,
                    gain: if enemy.is_boss { 0.96 } else { 0.84 },
                    max_distance_uu: if enemy.is_boss { 4_000.0 } else { 2_400.0 },
                });
            }
            if enemy.location[2] > enemy.grounded_z + 1.0 {
                // Killed mid-air (e.g. during Phaselock or leap): drop vertically onto floor with zero horizontal slide.
                enemy.airborne = true;
                enemy.vertical_velocity_uu_s = enemy.vertical_velocity_uu_s.min(0.0);
                enemy.combat_action = EnemyCombatAction::CorpseSettling { remaining_sec: 1.5 };
            } else {
                enemy.vertical_velocity_uu_s = 0.0;
                enemy.airborne = false;
                enemy.combat_action = EnemyCombatAction::CorpseSettled;
            }
            if !enemy.loot_emitted {
                enemy.loot_emitted = true;
                let origin = [enemy.location[0] as f32, enemy.location[1] as f32, enemy.location[2] as f32];
                let enemy_level = enemy.enemy_level;
                let is_boss = enemy.is_boss;
                let kill_index = self.total_kills.wrapping_add(1);
                let seed = splitmix64(
                    self.world_seed
                        ^ entity_id.wrapping_mul(0xBF58_476D_1CE4_E5B9)
                        ^ kill_index.wrapping_mul(0x94D0_49BB_1331_11EB),
                );
                let base_xp = enemy.xp_reward();
                let xp_awarded = base_xp.saturating_add(base_xp.saturating_mul(enemy_level.saturating_sub(1)) / 5);
                let drop_count = enemy.effective_loot_drop_count();
                let cash_base = if is_boss { 250u32 } else { 25u32 };
                let cash_var = ((seed >> 16) as u32) % (if is_boss { 200 } else { 35 });
                let cash_amount = cash_base
                    .saturating_add(cash_var)
                    .saturating_mul(enemy_level.max(1));

                self.total_kills = kill_index;
                self.total_xp_awarded = self.total_xp_awarded.saturating_add(u64::from(xp_awarded));
                loot = Some(EnemyLootExplosion {
                    origin,
                    enemy_level,
                    is_boss,
                    seed,
                    drop_count,
                    cash_amount,
                    xp_awarded,
                });
            }
        } else {
            let dmg_hooks = enemy.behavior_hooks.fire_on_damaged(hp_frac_after);
            if enemy.fired_behavior_events.len() < 64 {
                enemy.fired_behavior_events.extend(dmg_hooks);
            }
            // Knuckle Dragger `< 50%` HP enrage: speed boost, faster attack/rock/leap cadence, exempt from
            // `injured_crawl`, roar SFX, and `BossPhaseShift` bark (single unified path).
            if (enemy.archetype == WorldEnemyKind::BossKnuckleDragger
                || enemy.boss_id.as_deref() == Some("knuckle_dragger"))
                && !enemy.enraged
                && hp_frac_after < 0.50
            {
                enemy.enraged = true;
                enemy.injured_crawl = false;
                enemy.boulder_cooldown_sec = enemy.boulder_cooldown_sec.min(0.60);
                enemy.leap_cooldown_sec = enemy.leap_cooldown_sec.min(1.20);
                if self.pending_sfx_events.len() < MAX_PENDING_SFX_EVENTS
                    && let Some(pos) = finite_pos_f32(enemy.location)
                {
                    self.pending_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                        event_name: "Ak_Play_Mon_BMong_Vox_Roar",
                        position_uu: pos,
                        gain: 0.96,
                        max_distance_uu: 4_200.0,
                    });
                }
                let _ = self
                    .bark_coordinator
                    .try_emit(enemy, EnemyCombatBarkKind::BossPhaseShift, false);
            }
            // Bad Maw `< 50%` HP enraged shotgun push phase (`UNVERIFIED` host boss phase).
            if enemy.subtype == FirstHourEnemySubtype::BadMaw && !enemy.enraged && hp_frac_after < 0.50 {
                enemy.enraged = true;
                let _ = self
                    .bark_coordinator
                    .try_emit(enemy, EnemyCombatBarkKind::BossPhaseShift, false);
            }
            // Psycho & Suicide Psycho frenzy rush below 40% HP (`UNVERIFIED` host stand-in).
            if matches!(
                enemy.subtype,
                FirstHourEnemySubtype::BanditPsycho | FirstHourEnemySubtype::SuicidePsycho
            ) && !enemy.psycho_frenzy_active
                && hp_frac_after < PSYCHO_FRENZY_HEALTH_FRAC
            {
                enemy.psycho_frenzy_active = true;
                let _ = self
                    .bark_coordinator
                    .try_emit(enemy, EnemyCombatBarkKind::MeleeCharge, false);
            }
            // Frontal physical shield sustained-stagger / heavy-explosive shield break (`UNVERIFIED` host stand-in).
            if enemy.has_frontal_shield()
                && enemy.max_hp.is_finite()
                && enemy.max_hp > 0.0
                && total_damage.is_finite()
            {
                let (accum_thresh, expose_sec) = if enemy.subtype == FirstHourEnemySubtype::BadMaw {
                    (
                        BAD_MAW_SHIELD_STAGGER_ACCUM_THRESHOLD_FRAC,
                        BAD_MAW_SHIELD_EXPOSE_WINDOW_SEC,
                    )
                } else {
                    (
                        NOMAD_SHIELD_STAGGER_ACCUM_THRESHOLD_FRAC,
                        NOMAD_SHIELD_EXPOSE_WINDOW_SEC,
                    )
                };
                let base_accum = if enemy.shield_stagger_accum_frac.is_finite() {
                    enemy.shield_stagger_accum_frac.max(0.0)
                } else {
                    0.0
                };
                enemy.shield_stagger_accum_frac =
                    (base_accum + total_damage / enemy.max_hp).min(2.0);
                let explosive_break = impact == EnemyHitImpactKind::ExplosiveHeavy
                    && !enemy.is_stagger_immune()
                    && total_damage >= enemy.max_hp * enemy.stagger_profile().heavy_impact_threshold_frac * 0.50;
                if explosive_break || enemy.shield_stagger_accum_frac >= accum_thresh {
                    enemy.shield_stagger_accum_frac = 0.0;
                    enemy.shield_expose_remaining_sec =
                        enemy.shield_expose_remaining_sec.max(expose_sec);
                }
            }
            // Cooked `BodyClass_PrimalBeast*.InjuredHealthPct = 0.20`: non-boss Bullymongs drop into
            // injured crawl at <= 20% HP; boss enemies (Knuckle Dragger) are strictly exempt.
            if !enemy.is_boss
                && profile.injured_health_pct > 0.0
                && enemy.health_fraction() <= profile.injured_health_pct
            {
                enemy.injured_crawl = true;
                // Cooked `AIDef_PrimalBeastAdult`: injured Bullymongs cannot initiate or continue a leap windup.
                if matches!(enemy.combat_action, EnemyCombatAction::LeapWindup { .. }) {
                    enemy.combat_action = EnemyCombatAction::Approaching;
                }
            }
            // Boom Big Bertha dismount when health drops to <= 60% (`UNVERIFIED` host boss phase).
            if enemy.boom_turret_mounted
                && enemy.subtype == FirstHourEnemySubtype::BoomTurret
                && hp_frac_after <= BOOM_DISMOUNT_HEALTH_FRAC
            {
                enemy.boom_turret_mounted = false;
                enemy.subtype = FirstHourEnemySubtype::BoomOnFoot;
                enemy.boom_dismount_reason = Some(BoomDismountReason::TurretHealthThreshold);
                enemy.mag_capacity = default_mag_capacity_for_enemy(enemy.archetype, enemy.subtype);
                enemy.mag_rounds_remaining = enemy.mag_capacity;
                enemy.reload_remaining_sec = 0.0;
                enemy.attack_cooldown_sec = enemy.attack_cooldown_sec.min(0.45);
                if matches!(enemy.combat_action, EnemyCombatAction::CannonTelegraph { .. }) {
                    enemy.combat_action = EnemyCombatAction::Approaching;
                }
                let _ = self
                    .bark_coordinator
                    .try_emit(enemy, EnemyCombatBarkKind::BossPhaseShift, false);
            }
            // Archetype-differentiated hit-stagger & crit-flinch interrupt (`UNVERIFIED` host tuning;
            // Psychos power through light body hits & flinch briefly on crits/shotguns; Bullymongs recoil
            // on face crits; Bosses enforce stagger cooldown immunity + Flame Cloak poise so players cannot
            // stunlock Knuckle Dragger or Captain Flynt).
            let stagger_prof = enemy.stagger_profile();
            if !enemy.is_phaselocked()
                && !enemy.is_stagger_immune()
                && !matches!(enemy.combat_action, EnemyCombatAction::Leaping { .. })
                && let Some(dur) = evaluate_stagger_trigger(
                    stagger_prof,
                    enemy.max_hp,
                    total_damage,
                    is_slagged,
                    impact,
                )
            {
                let _ = interrupt_enemy_for_stagger(enemy, dur, stagger_prof.immunity_cooldown_sec);
                if enemy.has_frontal_shield() {
                    let expose_sec = if enemy.subtype == FirstHourEnemySubtype::BadMaw {
                        BAD_MAW_SHIELD_EXPOSE_WINDOW_SEC
                    } else {
                        NOMAD_SHIELD_EXPOSE_WINDOW_SEC
                    };
                    enemy.shield_expose_remaining_sec =
                        enemy.shield_expose_remaining_sec.max(expose_sec);
                    enemy.shield_stagger_accum_frac = 0.0;
                }
            }
            if total_damage >= (enemy.max_hp * 0.05).max(5.0) || impact != EnemyHitImpactKind::BodyHit {
                let _ = self
                    .bark_coordinator
                    .try_emit(enemy, EnemyCombatBarkKind::TakingFire, false);
            }
        }

        Some(WorldEnemyDamageOutcome {
            shield_damage,
            health_damage,
            total_damage,
            killed,
            loot,
        })
    }

    /// Explicitly interrupts an alive, non-phaselocked enemy with a stagger / flinch window
    /// (cancelling active melee windups, leap windups, mid-air leap slams, and ranged bursts).
    /// Respects `stagger_immunity_sec` to prevent infinite stun-locking; clamps duration to
    /// `[0.1, BL2_STAGGER_REST_TIME_MAX_SEC]` (cooked `Default__StaggerDefinition.StaggeredRestTimeMax = 3.0`;
    /// host interrupt wiring UNVERIFIED).
    pub fn apply_stagger(&mut self, entity_id: u64, duration_sec: f32) -> bool {
        if !duration_sec.is_finite() || duration_sec <= 0.0 {
            return false;
        }
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if !enemy.is_alive() || enemy.is_phaselocked() || enemy.is_stagger_immune() {
            return false;
        }
        let imm = enemy.stagger_profile().immunity_cooldown_sec;
        let _ = interrupt_enemy_for_stagger(enemy, duration_sec, imm);
        if enemy.has_frontal_shield() {
            let expose_sec = if enemy.subtype == FirstHourEnemySubtype::BadMaw {
                BAD_MAW_SHIELD_EXPOSE_WINDOW_SEC
            } else {
                NOMAD_SHIELD_EXPOSE_WINDOW_SEC
            };
            enemy.shield_expose_remaining_sec =
                enemy.shield_expose_remaining_sec.max(expose_sec);
            enemy.shield_stagger_accum_frac = 0.0;
        }
        true
    }

    /// Triggers a hit-flinch stagger and optional horizontal knockback impulse on an alive enemy
    /// when struck by a crit or heavy impact (Wave G2-1; **UNVERIFIED**).
    pub fn trigger_hit_flinch(
        &mut self,
        entity_id: u64,
        impulse_dir_xy: [f64; 2],
        impulse_speed_uu_s: f64,
        flinch_sec: f32,
    ) -> bool {
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if !enemy.is_alive() || enemy.is_phaselocked() {
            return false;
        }
        let mut applied = false;
        if impulse_speed_uu_s.is_finite()
            && impulse_speed_uu_s > 0.0
            && impulse_dir_xy.iter().all(|c| c.is_finite())
        {
            let len = sqrt_f64(impulse_dir_xy[0] * impulse_dir_xy[0] + impulse_dir_xy[1] * impulse_dir_xy[1]);
            if len > 1e-4 {
                let scale = if enemy.is_boss { 0.35 } else { 1.0 };
                let spd = (impulse_speed_uu_s * scale).clamp(0.0, 520.0);
                enemy.knockback_velocity_uu_s[0] = (impulse_dir_xy[0] / len) * spd;
                enemy.knockback_velocity_uu_s[1] = (impulse_dir_xy[1] / len) * spd;
                applied = true;
            }
        }
        if flinch_sec.is_finite() && flinch_sec > 0.0 && !enemy.is_stagger_immune() {
            let imm = enemy.stagger_profile().immunity_cooldown_sec;
            let clamped = flinch_sec.clamp(0.12, BL2_STAGGER_REST_TIME_MAX_SEC);
            let dur = enemy.stagger_remaining_sec.max(clamped);
            let _ = interrupt_enemy_for_stagger(enemy, dur, imm);
            if enemy.has_frontal_shield() {
                let expose_sec = if enemy.subtype == FirstHourEnemySubtype::BadMaw {
                    BAD_MAW_SHIELD_EXPOSE_WINDOW_SEC
                } else {
                    NOMAD_SHIELD_EXPOSE_WINDOW_SEC
                };
                enemy.shield_expose_remaining_sec = enemy.shield_expose_remaining_sec.max(expose_sec);
                enemy.shield_stagger_accum_frac = 0.0;
            }
            applied = true;
        }
        applied
    }

    /// Initiates death collapse animation on a defeated enemy so its skeletal corpse plays through
    /// its `Death` clip and stays visible while collapsing rather than vanishing or freezing upright
    /// (Wave G2-1; **UNVERIFIED**).
    pub fn trigger_death_collapse(&mut self, entity_id: u64) -> bool {
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if enemy.is_alive() {
            return false;
        }
        enemy.death_elapsed_sec = 0.0;
        enemy.knockback_velocity_uu_s = [0.0; 3];
        if enemy.location[2] > enemy.grounded_z + 1.0 {
            enemy.airborne = true;
            enemy.combat_action = EnemyCombatAction::CorpseSettling { remaining_sec: 1.5 };
        } else {
            enemy.airborne = false;
            enemy.combat_action = EnemyCombatAction::CorpseSettled;
        }
        true
    }

    /// Applies a cryo / chill movement-slow debuff (`slow_fraction` clamped to `[0.0, 0.75]`) onto an alive enemy
    /// (aligned with BL2's `EStatusEffectType::Slow = 5` slot in `NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` sec 2;
    /// host slow fraction and duration tuning UNVERIFIED in game).
    pub fn apply_cryo_slow(&mut self, entity_id: u64, slow_fraction: f32, duration_sec: f32) -> bool {
        if !slow_fraction.is_finite()
            || slow_fraction <= 0.0
            || !duration_sec.is_finite()
            || duration_sec <= 0.0
        {
            return false;
        }
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if !enemy.is_alive() {
            return false;
        }
        enemy.cryo_slow_factor = enemy.cryo_slow_factor.max(slow_fraction.clamp(0.0, 0.75));
        enemy.cryo_slow_remaining_sec = enemy.cryo_slow_remaining_sec.max(duration_sec);
        enemy.provoked = true;
        true
    }

    /// Explicitly requests a ballistic gap-closing leap toward `target` for a leap-capable enemy (Bullymong,
    /// Knuckle Dragger, Captain Flynt, SkagPup), respecting cooked range bands, injured-crawl suppression,
    /// cooldowns, and Phaselock/stagger locks (`NATIVE_AI_LEAP_THROW.md` sec 2–3; UNVERIFIED live).
    pub fn trigger_leap(&mut self, entity_id: u64, target: [f64; 3]) -> bool {
        if !target.iter().all(|c| c.is_finite()) {
            return false;
        }
        let Some(enemy) = self.enemies.get_mut(&entity_id) else {
            return false;
        };
        if !enemy.is_alive()
            || enemy.is_phaselocked()
            || enemy.is_staggered()
            || enemy.is_leaping()
            || enemy.airborne
            || enemy.injured_crawl
            || enemy.leap_cooldown_sec > 0.0
        {
            return false;
        }
        let profile = enemy.archetype.combat_profile();
        if !profile.can_leap {
            return false;
        }
        let horiz = dist_2d(enemy.location, target);
        if !horiz.is_finite() || horiz < profile.leap_min_range_uu || horiz > profile.leap_max_range_uu {
            return false;
        }
        if enemy.state == WorldEnemyAiState::Idle {
            enemy.state = if enemy.archetype.is_ranged() {
                WorldEnemyAiState::StrafeCover
            } else {
                WorldEnemyAiState::RushMelee
            };
        }
        enemy.burst_shots_remaining = 0;
        enemy.burst_shot_timer_sec = 0.0;
        enemy.combat_action = EnemyCombatAction::LeapWindup {
            remaining_sec: profile.leap_launch_windup_sec,
            target,
        };
        enemy.provoked = true;
        true
    }

    /// Applies Phaselock to an alive enemy: freezes AI attacks & horizontal locomotion, smoothly lifts the enemy
    /// upward by `hover_lift_uu` (clamped to `[0.0, 512.0]`, e.g. [`DEFAULT_PHASELOCK_HOVER_LIFT_UU`] `~140 uu`)
    /// while active, and restores gravity/grounding when expired or cancelled (HOST STAND-IN, UNVERIFIED in game).
    ///
    /// Releases any other previously Phaselocked enemy so at most one target is actively lifted at a time.
    /// Rejects non-finite/non-positive durations, non-finite/negative lifts, or unknown/dead targets.
    pub fn apply_phaselock(&mut self, target_id: u64, duration_sec: f32, hover_lift_uu: f64) -> bool {
        if !duration_sec.is_finite()
            || duration_sec <= 0.0
            || !hover_lift_uu.is_finite()
            || hover_lift_uu < 0.0
        {
            return false;
        }
        if !self.enemies.get(&target_id).is_some_and(WorldEnemyInstance::is_alive) {
            return false;
        }
        let clamped_lift = hover_lift_uu.clamp(0.0, 512.0);
        // Release any other currently phaselocked enemy cleanly back to gravity.
        for (&id, other) in &mut self.enemies {
            if id != target_id && other.phaselock_remaining_sec > 0.0 {
                other.phaselock_remaining_sec = 0.0;
                other.phaselock_elapsed_sec = 0.0;
                other.phaselock_hover_lift_uu = 0.0;
                if other.phaselock_base_z.is_finite() {
                    other.grounded_z = other.phaselock_base_z;
                    if other.location[2].is_finite() && other.location[2] > other.phaselock_base_z + 1e-3 {
                        other.airborne = true;
                    }
                }
                reset_technical_phase_to_orbit(other);
                if other.is_alive() {
                    other.combat_action = EnemyCombatAction::Approaching;
                }
            }
        }
        if let Some(enemy) = self.enemies.get_mut(&target_id) {
            if (!enemy.phaselock_remaining_sec.is_finite() || enemy.phaselock_remaining_sec <= 0.0)
                && enemy.location[2].is_finite()
            {
                enemy.phaselock_base_z = enemy.location[2];
                enemy.grounded_z = enemy.location[2];
                enemy.phaselock_elapsed_sec = 0.0;
            }
            enemy.phaselock_remaining_sec = duration_sec;
            enemy.phaselock_hover_lift_uu = clamped_lift;
            enemy.knockback_velocity_uu_s = [0.0; 3];
            enemy.vertical_velocity_uu_s = 0.0;
            enemy.airborne = false;
            // Phaselock immediately interrupts melee windups, leaps, bursts, reloads, stagger, and technical phases.
            enemy.stagger_remaining_sec = 0.0;
            enemy.burst_shots_remaining = 0;
            enemy.burst_shot_timer_sec = 0.0;
            enemy.reload_remaining_sec = 0.0;
            reset_technical_phase_to_orbit(enemy);
            enemy.combat_action = EnemyCombatAction::Phaselocked;
            enemy.provoked = true;
            return true;
        }
        false
    }

    /// Cancels an active Phaselock on `target_id`, restoring gravity/grounding on subsequent ticks
    /// (HOST STAND-IN, UNVERIFIED in game). Returns `true` if `target_id` was actively Phaselocked.
    pub fn cancel_phaselock(&mut self, target_id: u64) -> bool {
        let Some(enemy) = self.enemies.get_mut(&target_id) else {
            return false;
        };
        if !enemy.is_phaselocked() {
            return false;
        }
        enemy.phaselock_remaining_sec = 0.0;
        enemy.phaselock_elapsed_sec = 0.0;
        enemy.phaselock_hover_lift_uu = 0.0;
        if enemy.phaselock_base_z.is_finite() {
            enemy.grounded_z = enemy.phaselock_base_z;
            if enemy.location[2].is_finite() && enemy.location[2] > enemy.phaselock_base_z + 1e-3 {
                enemy.airborne = true;
            }
        }
        reset_technical_phase_to_orbit(enemy);
        enemy.combat_action = EnemyCombatAction::Approaching;
        enemy.cover_peeking = true;
        enemy.cover_peek_timer_sec = BL2_BANDIT_COVER_FIRE_MIN_SEC;
        true
    }

    /// Cancels whichever enemy is currently Phaselocked, returning its entity ID if one was released
    /// (HOST STAND-IN, UNVERIFIED in game).
    pub fn clear_phaselock(&mut self) -> Option<u64> {
        let target = self.active_phaselock_target()?;
        self.cancel_phaselock(target).then_some(target)
    }

    /// Returns `true` when `target_id` is an alive enemy currently held in Phaselock (HOST STAND-IN, UNVERIFIED).
    pub fn is_phaselocked(&self, target_id: u64) -> bool {
        self.enemies
            .get(&target_id)
            .is_some_and(WorldEnemyInstance::is_phaselocked)
    }

    /// Returns the entity ID of the currently Phaselocked alive enemy, if any (HOST STAND-IN, UNVERIFIED).
    pub fn active_phaselock_target(&self) -> Option<u64> {
        self.enemies
            .iter()
            .find_map(|(&id, enemy)| enemy.is_phaselocked().then_some(id))
    }

    /// Pulls nearby alive, non-phaselocked enemies within `radius_uu` radially toward `center`, respecting
    /// `collision` wall geometry when supplied so enemies are never yanked inside solid walls
    /// (HOST STAND-IN, UNVERIFIED in game).
    ///
    /// - When `pull_strength` is in `(0.0, 1.0]`, each eligible enemy is pulled inward by that fraction of its
    ///   pullable horizontal distance `(dist_xy - CONVERGE_MIN_STANDOFF_UU)`.
    /// - When `pull_strength > 1.0`, it is treated as a maximum horizontal pull distance in uu (clamped to never
    ///   overshoot [`CONVERGE_MIN_STANDOFF_UU`]).
    /// - Returns the deterministic ascending list of entity IDs that were displaced.
    pub fn apply_converge_pull(
        &mut self,
        center: [f64; 3],
        radius_uu: f64,
        pull_strength: f64,
        collision: Option<&CollisionWorld>,
    ) -> Vec<u64> {
        if !center.iter().all(|c| c.is_finite())
            || !radius_uu.is_finite()
            || radius_uu <= 0.0
            || !pull_strength.is_finite()
            || pull_strength <= 0.0
        {
            return Vec::new();
        }
        let mut pulled = Vec::new();
        for (&entity_id, enemy) in &mut self.enemies {
            if !enemy.is_alive() || enemy.is_phaselocked() {
                continue;
            }
            if !enemy.location.iter().all(|c| c.is_finite()) {
                continue;
            }
            let dist = dist_3d(enemy.location, center);
            if !dist.is_finite() || dist > radius_uu {
                continue;
            }
            let dx = center[0] - enemy.location[0];
            let dy = center[1] - enemy.location[1];
            let dist_xy = sqrt_f64(dx * dx + dy * dy);
            if !dist_xy.is_finite() || dist_xy <= CONVERGE_MIN_STANDOFF_UU {
                continue;
            }
            let pullable = (dist_xy - CONVERGE_MIN_STANDOFF_UU).max(0.0);
            let pull_dist = if pull_strength <= 1.0 {
                pullable * pull_strength
            } else {
                pullable.min(pull_strength)
            };
            if pull_dist <= 1e-3 {
                continue;
            }
            let delta_xy = [(dx / dist_xy) * pull_dist, (dy / dist_xy) * pull_dist];
            let prev = enemy.location;
            if let Some(world) = collision {
                let shape = enemy.collision_shape();
                let start = ensure_enemy_floor_clearance(world, &shape, prev);
                let (mut moved, _) = move_enemy_horizontal_with_slide(world, &shape, start, delta_xy);
                if let Some(snapped) = snap_grounded_enemy_to_floor(world, &shape, moved) {
                    moved = snapped;
                }
                if moved.iter().all(|c| c.is_finite()) {
                    enemy.location = moved;
                    enemy.grounded_z = moved[2];
                }
            } else {
                enemy.location[0] += delta_xy[0];
                enemy.location[1] += delta_xy[1];
            }
            let moved_xy = dist_2d(prev, enemy.location);
            if moved_xy > 1e-3 {
                enemy.provoked = true;
                pulled.push(entity_id);
            }
        }
        pulled
    }

    /// Imparts a decaying horizontal/upward knockback velocity impulse `(vx, vy, vz)` (uu/s) onto an alive,
    /// non-phaselocked enemy for melee hits, shotgun blasts, or explosions (HOST STAND-IN, UNVERIFIED in game).
    /// Knockback displacement respects `CollisionWorld` wall slides and decays cleanly during [`Self::step_with_collision`].
    pub fn apply_knockback_impulse(&mut self, target_id: u64, impulse_vel_uu_s: [f64; 3]) -> bool {
        if !impulse_vel_uu_s.iter().all(|c| c.is_finite()) {
            return false;
        }
        let mag_sq = impulse_vel_uu_s[0] * impulse_vel_uu_s[0]
            + impulse_vel_uu_s[1] * impulse_vel_uu_s[1]
            + impulse_vel_uu_s[2] * impulse_vel_uu_s[2];
        if !mag_sq.is_finite() || mag_sq <= 1e-6 {
            return false;
        }
        let Some(enemy) = self.enemies.get_mut(&target_id) else {
            return false;
        };
        if !enemy.is_alive() || enemy.is_phaselocked() {
            return false;
        }
        let mut vx = enemy.knockback_velocity_uu_s[0] + impulse_vel_uu_s[0];
        let mut vy = enemy.knockback_velocity_uu_s[1] + impulse_vel_uu_s[1];
        let h_speed = sqrt_f64(vx * vx + vy * vy);
        if h_speed > MAX_KNOCKBACK_SPEED_UU_S {
            let scale = MAX_KNOCKBACK_SPEED_UU_S / h_speed;
            vx *= scale;
            vy *= scale;
        }
        enemy.knockback_velocity_uu_s[0] = vx;
        enemy.knockback_velocity_uu_s[1] = vy;
        if impulse_vel_uu_s[2] > 0.0 {
            if !enemy.airborne {
                enemy.grounded_z = enemy.location[2];
            }
            let vz = (enemy.vertical_velocity_uu_s + impulse_vel_uu_s[2]).min(MAX_KNOCKBACK_UP_SPEED_UU_S);
            enemy.vertical_velocity_uu_s = vz;
            enemy.knockback_velocity_uu_s[2] = vz;
            enemy.airborne = true;
        }
        enemy.provoked = true;
        true
    }

    /// Imparts a radial outward knockback velocity impulse with linear distance falloff to all alive,
    /// non-phaselocked enemies within `radius_uu` of `origin` (HOST STAND-IN, UNVERIFIED in game).
    /// Returns the deterministic ascending list of affected entity IDs.
    pub fn apply_radial_knockback(
        &mut self,
        origin: [f64; 3],
        radius_uu: f64,
        max_speed_uu_s: f64,
    ) -> Vec<u64> {
        if !origin.iter().all(|c| c.is_finite())
            || !radius_uu.is_finite()
            || radius_uu <= 0.0
            || !max_speed_uu_s.is_finite()
            || max_speed_uu_s <= 0.0
        {
            return Vec::new();
        }
        let targets: Vec<(u64, [f64; 3])> = self
            .enemies
            .iter()
            .filter_map(|(&id, enemy)| {
                if !enemy.is_alive() || enemy.is_phaselocked() || !enemy.location.iter().all(|c| c.is_finite()) {
                    return None;
                }
                let dist = dist_3d(enemy.location, origin);
                if !dist.is_finite() || dist >= radius_uu {
                    return None;
                }
                let falloff = (1.0 - dist / radius_uu).clamp(0.0, 1.0);
                if falloff <= 1e-4 {
                    return None;
                }
                let dx = enemy.location[0] - origin[0];
                let dy = enemy.location[1] - origin[1];
                let dxy = sqrt_f64(dx * dx + dy * dy);
                let (ux, uy) = if dxy > 1e-6 { (dx / dxy, dy / dxy) } else { (1.0, 0.0) };
                let horiz = max_speed_uu_s * falloff;
                let up = (horiz * 0.30).min(360.0);
                Some((id, [ux * horiz, uy * horiz, up]))
            })
            .collect();

        let mut affected = Vec::with_capacity(targets.len());
        for (id, impulse) in targets {
            if self.apply_knockback_impulse(id, impulse) {
                affected.push(id);
            }
        }
        affected
    }

    /// Advances den proximity activation/respawn, elemental DoT ticks, shield recharge, and enemy combat AI by
    /// `dt_sec` seconds for the player at `player_location` without world collision geometry.
    ///
    /// Forwards to [`Self::step_with_collision`] with `collision = None` so existing callers remain unchanged.
    pub fn step(&mut self, player_location: [f64; 3], dt_sec: f32) -> WorldEncounterStepReport {
        self.step_with_collision(player_location, dt_sec, None)
    }

    /// Advances den proximity activation/respawn, elemental DoT ticks, shield recharge, Phaselock lift/freeze,
    /// decaying knockback, LOS-gated combat AI, parabolic Bullymong boulders, and swept wall-sliding / floor-snapping
    /// locomotion by `dt_sec` seconds for the player at `player_location` (HOST STAND-IN, UNVERIFIED in game).
    ///
    /// Ignores non-finite coordinates or non-positive/non-finite `dt_sec` without mutating state, and clamps
    /// finite `dt_sec` to `5.0` seconds (`UNVERIFIED` host guardrail) to prevent teleportation or overflow on
    /// frame hitches.
    pub fn step_with_collision(
        &mut self,
        player_location: [f64; 3],
        dt_sec: f32,
        collision: Option<&CollisionWorld>,
    ) -> WorldEncounterStepReport {
        const MAX_ENCOUNTER_STEP_DT_SEC: f32 = 5.0;
        let mut report = WorldEncounterStepReport::default();
        if !dt_sec.is_finite() || dt_sec <= 0.0 || !player_location.iter().all(|c| c.is_finite()) {
            return report;
        }
        let dt_sec = dt_sec.min(MAX_ENCOUNTER_STEP_DT_SEC);
        self.bark_coordinator.tick(dt_sec);
        self.shield_ricochet_cooldown_sec = decay_timer(self.shield_ricochet_cooldown_sec, dt_sec);
        // Tick dropped live grenades from killed/headshotted armed Suicide Psychos (`UNVERIFIED`).
        let mut remaining_dropped = Vec::with_capacity(self.dropped_live_grenades.len());
        for mut gren in self.dropped_live_grenades.drain(..) {
            gren.remaining_fuse_sec = if gren.remaining_fuse_sec.is_finite() {
                gren.remaining_fuse_sec - dt_sec
            } else {
                0.0
            };
            if gren.remaining_fuse_sec <= 0.0 {
                let blast_r = if gren.blast_radius_uu.is_finite() && gren.blast_radius_uu > 0.0 {
                    gren.blast_radius_uu
                } else {
                    0.0
                };
                let dmg = if gren.damage.is_finite() && gren.damage > 0.0 {
                    gren.damage
                } else {
                    0.0
                };
                let d_player = if gren.origin_uu.iter().all(|c| c.is_finite()) {
                    dist_3d(gren.origin_uu, player_location)
                } else {
                    f64::INFINITY
                };
                let player_hit = d_player.is_finite() && d_player <= f64::from(blast_r);
                if player_hit {
                    report.player_melee_damage += dmg;
                }
                if let Some(origin_uu) = finite_pos_f32(gren.origin_uu) {
                    report.suicide_detonations.push(SuicideDetonationEvent {
                        source_entity_id: gren.source_entity_id,
                        origin_uu,
                        blast_radius_uu: blast_r,
                        damage: dmg,
                        player_hit,
                        from_dropped_grenade: true,
                        element: gren.element,
                    });
                }
            } else {
                remaining_dropped.push(gren);
            }
        }
        self.dropped_live_grenades = remaining_dropped;
        if !self.pending_sfx_events.is_empty() {
            report.world_sfx_events.extend(self.pending_sfx_events.drain(..));
        }

        // Advance death-collapse animation clock on all defeated corpses so `Death` clips animate
        // smoothly instead of freezing at `0.0` (Wave G2-1; **UNVERIFIED**).
        for enemy in self.enemies.values_mut() {
            if !enemy.is_alive() {
                let base_d = if enemy.death_elapsed_sec.is_finite() {
                    enemy.death_elapsed_sec.max(0.0)
                } else {
                    0.0
                };
                enemy.death_elapsed_sec = (base_d + dt_sec).min(30.0);
            }
        }

        // 1. Proximity activation & timed den respawn.
        for den_idx in 0..self.spawns.len() {
            let (spawn_id, den_loc, respawn_delay) = {
                let sp = &self.spawns[den_idx];
                (sp.id.clone(), sp.location, sp.respawn_delay_sec)
            };
            let dist_to_den = dist_3d(player_location, den_loc);
            let alive_in_den = self
                .den_states
                .get(&spawn_id)
                .map(|ds| {
                    ds.active_entity_ids
                        .iter()
                        .filter(|id| self.enemies.get(id).is_some_and(WorldEnemyInstance::is_alive))
                        .count()
                })
                .unwrap_or(0);

            if alive_in_den > 0 {
                if let Some(ds) = self.den_states.get_mut(&spawn_id) {
                    ds.respawn_timer_sec = 0.0;
                }
                continue;
            }

            let (enabled, activated_once, ready_to_respawn) = {
                let Some(ds) = self.den_states.get_mut(&spawn_id) else {
                    continue;
                };
                if !ds.enabled {
                    (false, ds.activated_once, false)
                } else if !ds.activated_once {
                    (true, false, false)
                } else if respawn_delay > 0.0 {
                    ds.respawn_timer_sec += dt_sec;
                    (true, true, ds.respawn_timer_sec >= respawn_delay)
                } else {
                    (true, true, false)
                }
            };

            let should_spawn =
                enabled && dist_to_den <= self.activation_range_uu && (!activated_once || ready_to_respawn);
            if should_spawn {
                let spawned = self.spawn_from_den(den_idx, collision);
                report.spawned_ids.extend(spawned);
            }
        }

        // 1b. Dead corpse vertical settling: dead enemies never slide horizontally, turn yaw, or attack.
        let settling_dead_ids: Vec<u64> = self
            .enemies
            .iter()
            .filter_map(|(&id, e)| {
                (!e.is_alive() && matches!(e.combat_action, EnemyCombatAction::CorpseSettling { .. })).then_some(id)
            })
            .collect();
        let dt_f64 = f64::from(dt_sec);
        for id in settling_dead_ids {
            let Some(mut dead) = self.enemies.get(&id).cloned() else {
                continue;
            };
            let shape = dead.collision_shape();
            dead.knockback_velocity_uu_s = [0.0; 3];
            dead.burst_shots_remaining = 0;
            dead.burst_shot_timer_sec = 0.0;
            dead.stagger_remaining_sec = 0.0;
            let rem_settle = match dead.combat_action {
                EnemyCombatAction::CorpseSettling { remaining_sec } => decay_timer(remaining_sec, dt_sec),
                _ => 0.0,
            };
            let mut vz = dead.vertical_velocity_uu_s.min(0.0);
            let mut landed = false;
            let mut rem = dt_f64;
            while rem > 1e-9 {
                let sub = rem.min(0.05);
                rem -= sub;
                vz = (vz - AI_GRAVITY_UU_S2 * sub).max(-AI_TERMINAL_FALL_SPEED_UU_S);
                let dz = vz * sub;
                if let Some(world) = collision {
                    let target = [dead.location[0], dead.location[1], dead.location[2] + dz];
                    let hit = world.trace(&shape, dead.location, target);
                    if !hit.start_solid && hit.blocked() {
                        dead.location = hit.end;
                        if hit.normal[2] >= AI_WALKABLE_FLOOR_Z {
                            vz = 0.0;
                            dead.grounded_z = dead.location[2];
                            landed = true;
                            break;
                        }
                    } else if !hit.start_solid {
                        dead.location = hit.end;
                        if dead.location[2] <= dead.grounded_z
                            && probe_walkable_floor_z(
                                world,
                                dead.location,
                                shape.half_height(),
                                16.0,
                                AI_GROUND_RECOVERY_DOWN_UU,
                            )
                            .is_none()
                        {
                            dead.location[2] = dead.grounded_z;
                            vz = 0.0;
                            landed = true;
                            break;
                        }
                    } else {
                        vz = 0.0;
                        landed = true;
                        break;
                    }
                } else {
                    dead.location[2] += dz;
                    if dead.location[2] <= dead.grounded_z {
                        dead.location[2] = dead.grounded_z;
                        vz = 0.0;
                        landed = true;
                        break;
                    }
                }
            }
            if landed || rem_settle <= 0.0 {
                if !landed && dead.location[2] > dead.grounded_z {
                    dead.location[2] = dead.grounded_z;
                }
                dead.vertical_velocity_uu_s = 0.0;
                dead.airborne = false;
                dead.combat_action = EnemyCombatAction::CorpseSettled;
            } else {
                dead.vertical_velocity_uu_s = vz;
                dead.airborne = true;
                dead.combat_action = EnemyCombatAction::CorpseSettling { remaining_sec: rem_settle };
            }
            if dead.location.iter().all(|c| c.is_finite()) {
                self.enemies.insert(id, dead);
            }
        }

        // Collect alive entity IDs in deterministic BTree order before ticking.
        let ids: Vec<u64> = self
            .enemies
            .iter()
            .filter_map(|(&id, e)| e.is_alive().then_some(id))
            .collect();

        // 2. Elemental DoT ticking & shield recharge.
        for &id in &ids {
            let (was_slagged, dot_ticks) = {
                let Some(enemy) = self.enemies.get(&id) else {
                    continue;
                };
                if !enemy.is_alive() {
                    continue;
                }
                let slagged = enemy.is_slagged();
                let ticks: Vec<(ElementalDotKind, f32)> = enemy
                    .active_dots
                    .iter()
                    .filter(|d| d.remaining_sec.is_finite() && d.remaining_sec > 0.0 && d.dps.is_finite() && d.dps > 0.0)
                    .map(|d| (d.kind, d.dps * dt_sec.min(d.remaining_sec)))
                    .collect();
                (slagged, ticks)
            };

            let mut took_dot_damage = false;
            for (kind, raw_tick) in dot_ticks {
                if raw_tick.is_finite()
                    && raw_tick > 0.0
                    && let Some(outcome) = self.apply_damage_with_slag(id, raw_tick, Some(kind), was_slagged)
                {
                    took_dot_damage = true;
                    if outcome.total_damage.is_finite() {
                        report.dot_damage_dealt += outcome.total_damage;
                    }
                    if outcome.total_damage.is_finite()
                        && outcome.total_damage > 0.0
                        && let Some(e) = self.enemies.get(&id)
                        && let Some(pos) = finite_pos_f32([e.location[0], e.location[1], e.location[2] + 44.0])
                    {
                        report.dot_ticks.push((
                            id,
                            pos,
                            kind,
                            outcome.total_damage,
                        ));
                    }
                    if let Some(loot) = outcome.loot.clone() {
                        report.xp_awarded = report.xp_awarded.saturating_add(loot.xp_awarded);
                        report.loot_explosions.push(loot);
                    }
                    if outcome.killed {
                        if let Some(dead_enemy) = self.enemies.get(&id) {
                            report.dot_killed.push((
                                id,
                                dead_enemy.archetype,
                                dead_enemy.location,
                                outcome.loot,
                            ));
                        }
                        break;
                    }
                }
            }
            if !self.pending_sfx_events.is_empty() {
                report.world_sfx_events.extend(self.pending_sfx_events.drain(..));
            }

            if let Some(enemy) = self.enemies.get_mut(&id)
                && enemy.is_alive()
            {
                for dot in &mut enemy.active_dots {
                    dot.remaining_sec = decay_timer(dot.remaining_sec, dt_sec);
                }
                enemy.active_dots.retain(|d| d.remaining_sec.is_finite() && d.remaining_sec > 0.0);

                if !took_dot_damage
                    && enemy.max_shield.is_finite()
                    && enemy.max_shield > 0.0
                    && enemy.shield.is_finite()
                    && enemy.shield < enemy.max_shield
                {
                    let prev_delay = if enemy.shield_recharge_delay_sec.is_finite() {
                        enemy.shield_recharge_delay_sec.max(0.0)
                    } else {
                        0.0
                    };
                    if prev_delay > 0.0 {
                        enemy.shield_recharge_delay_sec = (prev_delay - dt_sec).max(0.0);
                    }
                    let recharge_dt = (dt_sec - prev_delay).max(0.0);
                    if recharge_dt > 0.0 {
                        let gain = enemy.max_shield * ENEMY_SHIELD_RECHARGE_RATE_FRAC * recharge_dt;
                        if gain.is_finite() && gain > 0.0 {
                            enemy.shield = (enemy.shield.max(0.0) + gain).min(enemy.max_shield);
                        }
                    }
                }
            }
        }

        // 3. Phaselock freeze/lift, knockback integration, LOS-gated AI state machine, locomotion & grounding.
        // Precompute which encounter tags have a defeated Bewm so Boom only dismounts for his own encounter
        // (never prematurely dismounting from an unrelated encounter elsewhere in the world).
        let defeated_bewm_tags: DetSet<Option<String>> = self
            .enemies
            .values()
            .filter(|e| {
                !e.is_alive()
                    && (e.subtype == FirstHourEnemySubtype::BewmGrenadier
                        || e.inferred_boss_member_id() == Some("bewm"))
            })
            .map(|e| e.encounter_tag.as_deref().map(str::to_ascii_lowercase))
            .collect();
        // Precompute Bullymong pack positions & adult leap/boulder telegraph flags for pack flanking (`UNVERIFIED`),
        // plus the full melee-rusher squad snapshot and deterministic angular surround slots around the player
        // so Psychos, Midgets, Bullymongs, and Skags fan out cleanly instead of stacking on identical coordinates (`UNVERIFIED`).
        let bullymong_pack_snapshot: Vec<(u64, WorldEnemyKind, [f64; 3], bool)> = self
            .enemies
            .values()
            .filter(|e| e.is_alive() && e.is_bullymong_family())
            .map(|e| {
                let adult_telegraphing = matches!(
                    e.archetype,
                    WorldEnemyKind::BullymongAdult | WorldEnemyKind::BossKnuckleDragger
                ) && matches!(
                    e.combat_action,
                    EnemyCombatAction::LeapWindup { .. }
                        | EnemyCombatAction::Leaping { .. }
                        | EnemyCombatAction::ThrowRock { .. }
                );
                (e.entity_id, e.archetype, e.location, adult_telegraphing)
            })
            .collect();
        let melee_squad_snapshot: Vec<(u64, [f64; 3])> = self
            .enemies
            .values()
            .filter(|e| {
                e.is_alive()
                    && ((!e.archetype.is_ranged() && !e.is_bandit_technical())
                        || e.subtype == FirstHourEnemySubtype::BoomOnFoot)
            })
            .map(|e| (e.entity_id, e.location))
            .collect();
        let active_melee_rushers: Vec<(u64, [f64; 3])> = self
            .enemies
            .values()
            .filter(|e| {
                e.is_alive()
                    && e.state == WorldEnemyAiState::RushMelee
                    && ((!e.archetype.is_ranged() && !e.is_bandit_technical())
                        || e.subtype == FirstHourEnemySubtype::BoomOnFoot)
                    && dist_2d(e.location, player_location) <= MELEE_ANGULAR_SLOT_ENGAGE_RADIUS_UU
            })
            .map(|e| (e.entity_id, e.location))
            .collect();
        let melee_rush_count = active_melee_rushers.len();
        let melee_rush_centroid = if melee_rush_count > 0 {
            let inv = 1.0 / (melee_rush_count as f64);
            let mut sx = 0.0_f64;
            let mut sy = 0.0_f64;
            let mut sz = 0.0_f64;
            for &(_, loc) in &active_melee_rushers {
                sx += loc[0];
                sy += loc[1];
                sz += loc[2];
            }
            let centroid = [sx * inv, sy * inv, sz * inv];
            if centroid.iter().all(|c| c.is_finite()) {
                centroid
            } else {
                player_location
            }
        } else {
            player_location
        };
        let mut melee_slot_index_by_id: DetMap<u64, usize> = DetMap::new();
        for (slot_idx, &(eid, _)) in active_melee_rushers.iter().enumerate() {
            melee_slot_index_by_id.insert(eid, slot_idx);
        }
        let player_eye = [
            player_location[0],
            player_location[1],
            player_location[2] + DEFAULT_EYE_HEIGHT,
        ];
        for &id in &ids {
            let Some(snapshot) = self.enemies.get(&id).cloned() else {
                continue;
            };
            if !snapshot.is_alive() {
                continue;
            }

            let shape = snapshot.collision_shape();
            let profile = snapshot.archetype.combat_profile();
            let mut next = snapshot.clone();
            if !next.location.iter().all(|c| c.is_finite()) {
                continue;
            }
            if !next.yaw_deg.is_finite() {
                next.yaw_deg = 0.0;
            }
            if !next.grounded_z.is_finite() {
                next.grounded_z = next.location[2];
            }
            if !next.phaselock_base_z.is_finite() {
                next.phaselock_base_z = next.grounded_z;
            }
            if !next.phaselock_hover_lift_uu.is_finite() || next.phaselock_hover_lift_uu < 0.0 {
                next.phaselock_hover_lift_uu = 0.0;
            }
            for c in &mut next.knockback_velocity_uu_s {
                if !c.is_finite() {
                    *c = 0.0;
                }
            }
            if !next.vertical_velocity_uu_s.is_finite() {
                next.vertical_velocity_uu_s = 0.0;
            }
            if !next.shield_stagger_accum_frac.is_finite() || next.shield_stagger_accum_frac < 0.0 {
                next.shield_stagger_accum_frac = 0.0;
            }
            next.behavior_hooks.tick_cooldowns(dt_sec);
            next.anim_elapsed_sec = if next.anim_elapsed_sec.is_finite() {
                (next.anim_elapsed_sec.max(0.0) + dt_sec) % 3600.0
            } else {
                0.0
            };
            let mut cd_rate = if next.enraged { 1.33 } else { 1.0 };
            if next.is_cryo_slowed() {
                let slow_raw = if next.cryo_slow_factor.is_finite() {
                    next.cryo_slow_factor
                } else {
                    0.0
                };
                let slow = slow_raw.clamp(0.0, 0.75);
                cd_rate *= 1.0 - slow;
            }
            next.attack_cooldown_sec = decay_timer(next.attack_cooldown_sec, dt_sec * cd_rate);
            next.boulder_cooldown_sec = decay_timer(next.boulder_cooldown_sec, dt_sec * cd_rate);
            next.leap_cooldown_sec = decay_timer(next.leap_cooldown_sec, dt_sec * cd_rate);
            next.boom_cannon_cooldown_sec = decay_timer(next.boom_cannon_cooldown_sec, dt_sec * cd_rate);
            next.grenade_cooldown_sec = decay_timer(next.grenade_cooldown_sec, dt_sec * cd_rate);
            next.stagger_immunity_sec = decay_timer(next.stagger_immunity_sec, dt_sec);
            next.shield_expose_remaining_sec = decay_timer(next.shield_expose_remaining_sec, dt_sec);
            next.leash_reaggro_grace_sec = decay_timer(next.leash_reaggro_grace_sec, dt_sec);
            // Suicide Psycho live-grenade proximity fuse arming & detonation (`UNVERIFIED` host stand-in).
            if next.subtype == FirstHourEnemySubtype::SuicidePsycho && !next.is_phaselocked() {
                let d_player = dist_3d(next.location, player_location);
                let mut just_armed = false;
                let mut detonate_now: Option<(f32, f32, Option<ElementalDotKind>)> = None;
                {
                    let fuse = next.suicide_fuse.get_or_insert_with(SuicidePsychoFuseState::default);
                    if !fuse.armed && d_player.is_finite() && d_player <= SUICIDE_PSYCHO_ARM_RANGE_UU {
                        fuse.armed = true;
                        fuse.remaining_fuse_sec = SUICIDE_PSYCHO_FUSE_SEC;
                        just_armed = true;
                    }
                    if fuse.armed && !fuse.dropped_on_kill {
                        fuse.remaining_fuse_sec = if fuse.remaining_fuse_sec.is_finite() {
                            fuse.remaining_fuse_sec - dt_sec
                        } else {
                            0.0
                        };
                        if fuse.remaining_fuse_sec <= 0.0 {
                            let safe_r = if fuse.blast_radius_uu.is_finite() && fuse.blast_radius_uu > 0.0 {
                                fuse.blast_radius_uu
                            } else {
                                SUICIDE_PSYCHO_BLAST_RADIUS_UU
                            };
                            let base_dmg = next.attack_damage();
                            let safe_dmg = if base_dmg.is_finite() {
                                (base_dmg * SUICIDE_PSYCHO_BLAST_DAMAGE_MULT).max(10.0)
                            } else {
                                10.0
                            };
                            detonate_now = Some((safe_r, safe_dmg, next.effective_attack_element()));
                        }
                    }
                }
                if just_armed {
                    let _ = self
                        .bark_coordinator
                        .try_emit(&next, EnemyCombatBarkKind::ThrowingGrenade, false);
                }
                if let Some((blast_r, blast_dmg, blast_elem)) = detonate_now {
                    let player_hit = d_player.is_finite() && d_player <= f64::from(blast_r);
                    if player_hit {
                        report.player_melee_damage += blast_dmg;
                    }
                    report.suicide_detonations.push(SuicideDetonationEvent {
                        source_entity_id: next.entity_id,
                        origin_uu: [
                            next.location[0] as f32,
                            next.location[1] as f32,
                            next.location[2] as f32,
                        ],
                        blast_radius_uu: blast_r,
                        damage: blast_dmg,
                        player_hit,
                        from_dropped_grenade: false,
                        element: blast_elem,
                    });
                    next.hp = 0.0;
                    next.state = WorldEnemyAiState::Dead;
                    next.active_dots.clear();
                    next.combat_action = EnemyCombatAction::CorpseSettled;
                    next.death_elapsed_sec = 0.0;
                    next.loot_emitted = true;
                    self.bark_coordinator.clear_enemy(id);
                    self.enemies.insert(id, next);
                    continue;
                }
            }
            if let Some(ref mut ts) = next.technical_state {
                ts.mg_burst_cooldown_sec = decay_timer(ts.mg_burst_cooldown_sec, dt_sec * cd_rate);
                ts.volley_cooldown_sec = decay_timer(ts.volley_cooldown_sec, dt_sec * cd_rate);
                if !ts.orbit_switch_timer_sec.is_finite() {
                    ts.orbit_switch_timer_sec = 0.0;
                }
                if !ts.rocket_interval_sec.is_finite() {
                    ts.rocket_interval_sec = 0.0;
                }
                if !ts.vulnerable_remaining_sec.is_finite() {
                    ts.vulnerable_remaining_sec = 0.0;
                }
            }
            // Boom Big Bertha dismount triggers: same-encounter Bewm defeated OR close turret pressure while damaged (`UNVERIFIED`).
            if next.boom_turret_mounted && next.subtype == FirstHourEnemySubtype::BoomTurret {
                let d_player = dist_3d(next.location, player_location);
                let encounter_key = next.encounter_tag.as_deref().map(str::to_ascii_lowercase);
                let bewm_defeated_in_encounter = defeated_bewm_tags.contains(&encounter_key);
                if bewm_defeated_in_encounter {
                    next.boom_turret_mounted = false;
                    next.subtype = FirstHourEnemySubtype::BoomOnFoot;
                    next.boom_dismount_reason = Some(BoomDismountReason::BewmDefeated);
                    next.mag_capacity = default_mag_capacity_for_enemy(next.archetype, next.subtype);
                    next.mag_rounds_remaining = next.mag_capacity;
                    next.reload_remaining_sec = 0.0;
                    next.attack_cooldown_sec = next.attack_cooldown_sec.min(0.45);
                    if matches!(next.combat_action, EnemyCombatAction::CannonTelegraph { .. }) {
                        next.combat_action = EnemyCombatAction::Approaching;
                    }
                    let _ = self
                        .bark_coordinator
                        .try_emit(&next, EnemyCombatBarkKind::BossPhaseShift, false);
                } else if d_player <= 260.0 && next.health_fraction() < 0.85 {
                    next.boom_turret_mounted = false;
                    next.subtype = FirstHourEnemySubtype::BoomOnFoot;
                    next.boom_dismount_reason = Some(BoomDismountReason::CloseRangePressure);
                    next.mag_capacity = default_mag_capacity_for_enemy(next.archetype, next.subtype);
                    next.mag_rounds_remaining = next.mag_capacity;
                    next.reload_remaining_sec = 0.0;
                    next.attack_cooldown_sec = next.attack_cooldown_sec.min(0.45);
                    if matches!(next.combat_action, EnemyCombatAction::CannonTelegraph { .. }) {
                        next.combat_action = EnemyCombatAction::Approaching;
                    }
                    let _ = self
                        .bark_coordinator
                        .try_emit(&next, EnemyCombatBarkKind::BossPhaseShift, false);
                }
            }
            // Captain Flynt Flame Cloak phase & cooldown vulnerability timer progression (`UNVERIFIED`).
            let flynt_base_attack_dmg = next.attack_damage();
            let mut flynt_entered_cooldown = false;
            if let Some(ref mut fs) = next.flynt_state {
                fs.charge_shockwave_cooldown_sec = decay_timer(fs.charge_shockwave_cooldown_sec, dt_sec);
                if !fs.aura_tick_accum_sec.is_finite() || fs.aura_tick_accum_sec < 0.0 {
                    fs.aura_tick_accum_sec = 0.0;
                }
                if next.state != WorldEnemyAiState::Idle && next.state != WorldEnemyAiState::LeashReturn {
                    fs.engaged_sec = if fs.engaged_sec.is_finite() {
                        (fs.engaged_sec.max(0.0) + dt_sec).min(1.0e6)
                    } else {
                        dt_sec
                    };
                }
                match fs.phase {
                    FlyntPhase::FlameCloakActive => {
                        fs.cloak_remaining_sec = decay_timer(fs.cloak_remaining_sec, dt_sec);
                        // Active incendiary DoT aura hurts players standing too close (`<= 260 uu`; `UNVERIFIED`).
                        let aura_dist = dist_3d(next.location, player_location);
                        if aura_dist <= FLYNT_FLAME_AURA_RADIUS_UU {
                            fs.aura_tick_accum_sec = (fs.aura_tick_accum_sec + dt_sec).min(FLYNT_FLAME_AURA_TICK_SEC * 2.0);
                            if fs.aura_tick_accum_sec >= FLYNT_FLAME_AURA_TICK_SEC {
                                fs.aura_tick_accum_sec -= FLYNT_FLAME_AURA_TICK_SEC;
                                let aura_dmg = if flynt_base_attack_dmg.is_finite() {
                                    (flynt_base_attack_dmg * 0.30).max(6.0)
                                } else {
                                    6.0
                                };
                                report.player_melee_damage += aura_dmg;
                                if let Some(origin) = finite_pos_f32(next.location) {
                                    report.melee_hits.push(EnemyMeleeHit {
                                        attacker_id: next.entity_id,
                                        archetype: next.archetype,
                                        origin,
                                        damage: aura_dmg,
                                        element: Some(ElementalDotKind::Fire),
                                    });
                                }
                            }
                        } else {
                            fs.aura_tick_accum_sec = 0.0;
                        }
                        if fs.cloak_remaining_sec <= 0.0 {
                            fs.phase = FlyntPhase::FlameCloakCooldownVulnerable;
                            fs.cloak_cooldown_sec = FLYNT_FLAME_CLOAK_COOLDOWN_SEC;
                            fs.aura_tick_accum_sec = 0.0;
                            fs.phase_transition_count = fs.phase_transition_count.saturating_add(1);
                            flynt_entered_cooldown = true;
                            if matches!(next.combat_action, EnemyCombatAction::FlameCloakCharge { .. }) {
                                next.combat_action = EnemyCombatAction::Approaching;
                            }
                        }
                    }
                    FlyntPhase::FlameCloakCooldownVulnerable => {
                        fs.cloak_cooldown_sec = decay_timer(fs.cloak_cooldown_sec, dt_sec);
                        if fs.cloak_cooldown_sec <= 0.0 {
                            fs.phase = FlyntPhase::NormalCombat;
                        }
                    }
                    FlyntPhase::PerchIntro | FlyntPhase::NormalCombat => {}
                }
            }
            if flynt_entered_cooldown {
                report.boss_telegraphs.push(BossTelegraphEvent {
                    attacker_id: next.entity_id,
                    kind: BossTelegraphKind::FlyntCloakCooldown,
                    origin: [
                        next.location[0] as f32,
                        next.location[1] as f32,
                        next.location[2] as f32,
                    ],
                    target: [
                        player_location[0] as f32,
                        player_location[1] as f32,
                        player_location[2] as f32,
                    ],
                    radius_uu: FLYNT_FLAME_AURA_RADIUS_UU as f32,
                    windup_sec: FLYNT_FLAME_CLOAK_COOLDOWN_SEC,
                });
                let _ = self
                    .bark_coordinator
                    .try_emit(&next, EnemyCombatBarkKind::BossPhaseShift, false);
            }
            if !next.cryo_slow_remaining_sec.is_finite() || next.cryo_slow_remaining_sec <= 0.0 {
                next.cryo_slow_remaining_sec = 0.0;
                next.cryo_slow_factor = 0.0;
            } else {
                next.cryo_slow_remaining_sec = decay_timer(next.cryo_slow_remaining_sec, dt_sec);
                if next.cryo_slow_remaining_sec <= 0.0 {
                    next.cryo_slow_factor = 0.0;
                }
            }
            if !next.is_boss
                && profile.injured_health_pct > 0.0
                && next.health_fraction() <= profile.injured_health_pct
            {
                next.injured_crawl = true;
            }

            // 3a. Active Phaselock: freeze attacks & horizontal locomotion, smoothly lift enemy, skip floor snap.
            if next.phaselock_remaining_sec.is_finite() && next.phaselock_remaining_sec > 0.0 {
                next.phaselock_remaining_sec = decay_timer(next.phaselock_remaining_sec, dt_sec);
                next.phaselock_elapsed_sec = if next.phaselock_elapsed_sec.is_finite() {
                    (next.phaselock_elapsed_sec.max(0.0) + dt_sec).min(3_600.0)
                } else {
                    dt_sec
                };
                if next.phaselock_remaining_sec > 0.0 {
                    let u = (f64::from(next.phaselock_elapsed_sec) / f64::from(PHASELOCK_LIFT_RISE_DURATION_SEC))
                        .clamp(0.0, 1.0);
                    let ease = 1.0 - (1.0 - u) * (1.0 - u);
                    let desired_z = next.phaselock_base_z + next.phaselock_hover_lift_uu * ease;
                    if let Some(world) = collision {
                        let start = ensure_enemy_floor_clearance(world, &shape, next.location);
                        let lift_target = [start[0], start[1], desired_z];
                        let up_hit = world.trace(&shape, start, lift_target);
                        if !up_hit.start_solid && up_hit.end[2].is_finite() {
                            next.location = up_hit.end;
                        }
                    } else if desired_z.is_finite() {
                        next.location[2] = desired_z;
                    }
                    next.knockback_velocity_uu_s = [0.0; 3];
                    next.vertical_velocity_uu_s = 0.0;
                    next.airborne = false;
                    next.stagger_remaining_sec = 0.0;
                    next.burst_shots_remaining = 0;
                    next.burst_shot_timer_sec = 0.0;
                    next.combat_action = EnemyCombatAction::Phaselocked;
                    if next.location.iter().all(|c| c.is_finite()) && next.yaw_deg.is_finite() {
                        self.enemies.insert(id, next);
                    }
                    continue;
                }
                // Phaselock expired on this tick: release to gravity & floor grounding.
                next.phaselock_remaining_sec = 0.0;
                next.phaselock_elapsed_sec = 0.0;
                next.phaselock_hover_lift_uu = 0.0;
                next.grounded_z = next.phaselock_base_z;
                if next.location[2] > next.phaselock_base_z + 1e-3 {
                    next.airborne = true;
                }
                reset_technical_phase_to_orbit(&mut next);
                next.combat_action = EnemyCombatAction::Approaching;
                next.cover_peeking = true;
                next.cover_peek_timer_sec = BL2_BANDIT_COVER_FIRE_MIN_SEC;
            } else if !next.phaselock_remaining_sec.is_finite() {
                next.phaselock_remaining_sec = 0.0;
                next.phaselock_elapsed_sec = 0.0;
                next.phaselock_hover_lift_uu = 0.0;
                reset_technical_phase_to_orbit(&mut next);
                if matches!(next.combat_action, EnemyCombatAction::Phaselocked) {
                    next.combat_action = EnemyCombatAction::Approaching;
                }
            }

            // Ensure non-embedded start on floor brushes before horizontal traces when collision is supplied.
            if let Some(world) = collision
                && !next.airborne
            {
                next.location = ensure_enemy_floor_clearance(world, &shape, next.location);
            }

            // 3b. Decaying horizontal knockback integration (respects wall collision).
            let kb_horiz_speed = sqrt_f64(
                next.knockback_velocity_uu_s[0] * next.knockback_velocity_uu_s[0]
                    + next.knockback_velocity_uu_s[1] * next.knockback_velocity_uu_s[1],
            );
            let knockback_staggered = kb_horiz_speed > 60.0;
            if kb_horiz_speed > 1e-6 {
                let mut kb_vx = next.knockback_velocity_uu_s[0];
                let mut kb_vy = next.knockback_velocity_uu_s[1];
                let mut rem = dt_f64;
                let mut disp = [0.0f64; 2];
                while rem > 1e-9 {
                    let sub = rem.min(0.05);
                    rem -= sub;
                    disp[0] += kb_vx * sub;
                    disp[1] += kb_vy * sub;
                    let damp = (1.0 - KNOCKBACK_HORIZONTAL_DECAY_RATE * sub).max(0.0);
                    kb_vx *= damp;
                    kb_vy *= damp;
                }
                let post_speed = sqrt_f64(kb_vx * kb_vx + kb_vy * kb_vy);
                if post_speed < KNOCKBACK_STOP_SPEED_UU_S {
                    kb_vx = 0.0;
                    kb_vy = 0.0;
                }
                if let Some(world) = collision {
                    let (moved, hit_wall) = move_enemy_horizontal_with_slide(world, &shape, next.location, disp);
                    next.location = moved;
                    if hit_wall {
                        kb_vx *= 0.25;
                        kb_vy *= 0.25;
                    }
                } else {
                    next.location[0] += disp[0];
                    next.location[1] += disp[1];
                }
                next.knockback_velocity_uu_s[0] = kb_vx;
                next.knockback_velocity_uu_s[1] = kb_vy;
            }

            // 3c. Evaluate eye-to-eye LOS against CollisionWorld (when provided) and den forget timer.
            let has_los = match collision {
                Some(world) => has_line_of_sight_world(world, next.eye_location(), player_eye),
                None => true,
            };
            next.has_los_to_player = has_los;
            if has_los {
                next.last_known_player_pos = Some(player_location);
                next.time_since_los_sec = 0.0;
            } else if !matches!(next.state, WorldEnemyAiState::Idle | WorldEnemyAiState::LeashReturn) {
                next.time_since_los_sec += dt_sec;
            }

            let dist_player = dist_3d(next.location, player_location);
            let dist_home = dist_3d(next.location, next.home_location);
            let (eng_forget, prov_forget) = next.den_forget_times_sec();
            let forget_limit = if next.provoked { prov_forget } else { eng_forget };
            let los_forgotten = !matches!(next.state, WorldEnemyAiState::Idle | WorldEnemyAiState::LeashReturn)
                && !has_los
                && next.time_since_los_sec >= forget_limit
                && !matches!(next.combat_action, EnemyCombatAction::Leaping { .. });

            let effective_leash_uu = next
                .leash_range_override_uu
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(self.leash_range_uu)
                .clamp(300.0, 20_000.0);
            if dist_home > effective_leash_uu
                || (next.state != WorldEnemyAiState::Idle && dist_player > effective_leash_uu)
                || los_forgotten
            {
                next.state = WorldEnemyAiState::LeashReturn;
                next.combat_action = EnemyCombatAction::Leashing;
                next.burst_shots_remaining = 0;
                next.burst_shot_timer_sec = 0.0;
            }

            // 3d. AI state transitions, stagger/leap/windup/burst combat actions & swept locomotion.
            let mut skip_default_gravity = false;
            if !knockback_staggered {
                if next.state == WorldEnemyAiState::LeashReturn {
                    let speed = next.effective_move_speed_uu() * 1.15;
                    let horiz_home = dist_2d(next.location, next.home_location);
                    let reached = if collision.is_some() {
                        horiz_home <= 48.0 && (next.location[2] - next.home_location[2]).abs() <= 180.0
                    } else {
                        let step_dist = (speed * dt_f64).min(dist_home);
                        dist_home <= 48.0 || step_dist >= dist_home - 1e-3
                    };
                    if reached {
                        next.location = next.home_location;
                        next.state = WorldEnemyAiState::Idle;
                        next.combat_action = EnemyCombatAction::Idle;
                        next.hp = next.max_hp;
                        next.shield = next.max_shield;
                        next.shield_recharge_delay_sec = 0.0;
                        next.active_dots.clear();
                        next.provoked = false;
                        next.last_known_player_pos = None;
                        next.time_since_los_sec = 0.0;
                        next.injured_crawl = false;
                        next.burst_shots_remaining = 0;
                        next.burst_shot_timer_sec = 0.0;
                        next.stagger_remaining_sec = 0.0;
                        next.cryo_slow_remaining_sec = 0.0;
                        next.cryo_slow_factor = 0.0;
                        next.cover_peeking = true;
                        next.cover_peek_timer_sec = BL2_BANDIT_COVER_FIRE_MIN_SEC;
                        next.leash_reaggro_grace_sec = LEASH_REAGGRO_GRACE_SEC;
                        next.patrol_wait_sec = 0.0;
                        next.reload_remaining_sec = 0.0;
                        next.mag_rounds_remaining = next.mag_capacity;
                        reset_technical_phase_to_orbit(&mut next);
                        reset_flynt_phase_on_leash(&mut next);
                    } else if let Some(world) = collision {
                        let step_dist = (speed * dt_f64).min(horiz_home);
                        if let Some((ux, uy)) = unit_dir_2d(next.location, next.home_location) {
                            let (moved, _) = move_enemy_horizontal_with_slide(
                                world,
                                &shape,
                                next.location,
                                [ux * step_dist, uy * step_dist],
                            );
                            next.location = moved;
                            next.yaw_deg = yaw_deg_from_xy(ux, uy);
                        }
                        next.combat_action = EnemyCombatAction::Leashing;
                    } else if let Some((ux, uy)) = unit_dir_2d(next.location, next.home_location) {
                        let step_dist = (speed * dt_f64).min(horiz_home);
                        next.location = [
                            next.location[0] + ux * step_dist,
                            next.location[1] + uy * step_dist,
                            next.grounded_z,
                        ];
                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                        next.combat_action = EnemyCombatAction::Leashing;
                    }
                } else if !next.stagger_remaining_sec.is_finite() {
                    next.stagger_remaining_sec = 0.0;
                    reset_technical_phase_to_orbit(&mut next);
                    next.combat_action = EnemyCombatAction::Approaching;
                } else if next.stagger_remaining_sec > 0.0 {
                    // Active stagger / flinch interrupt: hold voluntary movement & attacks until recovery ends.
                    next.stagger_remaining_sec = decay_timer(next.stagger_remaining_sec, dt_sec);
                    if next.stagger_remaining_sec > 0.0 {
                        next.combat_action = EnemyCombatAction::Staggered {
                            remaining_sec: next.stagger_remaining_sec,
                        };
                    } else {
                        reset_technical_phase_to_orbit(&mut next);
                        next.combat_action = EnemyCombatAction::Approaching;
                        next.cover_peeking = true;
                        next.cover_peek_timer_sec = BL2_BANDIT_COVER_FIRE_MIN_SEC;
                    }
                } else if let EnemyCombatAction::LeapWindup {
                    mut remaining_sec,
                    target,
                } = next.combat_action
                {
                    if next.injured_crawl {
                        next.combat_action = EnemyCombatAction::Approaching;
                    } else {
                        if let Some((ux, uy)) = unit_dir_2d(next.location, target) {
                            next.yaw_deg = yaw_deg_from_xy(ux, uy);
                        }
                        remaining_sec = decay_timer(remaining_sec, dt_sec);
                        if remaining_sec > 0.0 {
                            next.combat_action = EnemyCombatAction::LeapWindup { remaining_sec, target };
                        } else if let Some(raw_arc) = solve_bl2_fixed_speed_arc(
                            next.location,
                            target,
                            profile.leap_speed_uu_s,
                            profile.leap_angle_pct,
                        ) {
                            let (bounded_vel, bounded_g, bounded_t) =
                                clamp_leap_arc_to_physical_bounds(next.location, target, raw_arc);
                            let start_z = next.location[2];
                            next.grounded_z = start_z;
                            next.airborne = true;
                            next.vertical_velocity_uu_s = bounded_vel[2];
                            next.combat_action = EnemyCombatAction::Leaping {
                                remaining_flight_sec: bounded_t,
                                velocity_uu_s: bounded_vel,
                                gravity_uu_s2: bounded_g,
                                start_z,
                                elapsed_flight_sec: 0.0,
                            };
                            skip_default_gravity = true;
                        } else {
                            next.combat_action = EnemyCombatAction::Approaching;
                            next.leap_cooldown_sec = profile.leap_cooldown_sec;
                        }
                    }
                } else if let EnemyCombatAction::Leaping {
                    mut remaining_flight_sec,
                    mut velocity_uu_s,
                    gravity_uu_s2,
                    start_z,
                    mut elapsed_flight_sec,
                } = next.combat_action
                {
                    skip_default_gravity = true;
                    let eff_g = gravity_uu_s2.max(AI_GRAVITY_UU_S2);
                    let max_leap_z = start_z + MAX_BULLYMONG_LEAP_APEX_UU;
                    let mut landed = false;
                    let mut timed_out = false;
                    let mut rem = dt_f64;
                    while rem > 1e-9 {
                        let sub = rem.min(0.05);
                        rem -= sub;
                        remaining_flight_sec -= sub as f32;
                        elapsed_flight_sec += sub as f32;
                        let dx = velocity_uu_s[0] * sub;
                        let dy = velocity_uu_s[1] * sub;
                        if let Some(world) = collision {
                            // Pure horizontal airborne sweep (no stair step-up or ramp-boost lifting Z
                            // past the leap's physical apex cap!).
                            let h_target = [next.location[0] + dx, next.location[1] + dy, next.location[2]];
                            let h_hit = world.trace(&shape, next.location, h_target);
                            if !h_hit.start_solid {
                                next.location = h_hit.end;
                                if h_hit.blocked() {
                                    if h_hit.normal[2] >= AI_WALKABLE_FLOOR_Z && velocity_uu_s[2] <= 0.0 {
                                        landed = true;
                                        break;
                                    }
                                    velocity_uu_s[0] *= 0.25;
                                    velocity_uu_s[1] *= 0.25;
                                }
                            } else {
                                velocity_uu_s[0] *= 0.25;
                                velocity_uu_s[1] *= 0.25;
                            }
                        } else {
                            next.location[0] += dx;
                            next.location[1] += dy;
                        }
                        let mut dz = velocity_uu_s[2] * sub - 0.5 * eff_g * sub * sub;
                        velocity_uu_s[2] =
                            (velocity_uu_s[2] - eff_g * sub).max(-AI_TERMINAL_FALL_SPEED_UU_S);
                        // Strict physical apex cap (`<= MAX_BULLYMONG_LEAP_APEX_UU` above launch floor).
                        if next.location[2] + dz > max_leap_z {
                            dz = (max_leap_z - next.location[2]).max(0.0);
                            velocity_uu_s[2] = velocity_uu_s[2].min(0.0);
                        }
                        if let Some(world) = collision {
                            let z_target = [next.location[0], next.location[1], next.location[2] + dz];
                            let hit = world.trace(&shape, next.location, z_target);
                            if !hit.start_solid && hit.blocked() {
                                next.location = hit.end;
                                if dz <= 0.0 && hit.normal[2] >= AI_WALKABLE_FLOOR_Z {
                                    landed = true;
                                    break;
                                } else if dz > 0.0 {
                                    // Swept ceiling hit: kill upward velocity so gravity pulls pawn straight down.
                                    velocity_uu_s[2] = 0.0;
                                }
                            } else if !hit.start_solid {
                                next.location = hit.end;
                                if velocity_uu_s[2] <= 0.0
                                    && next.location[2] <= next.grounded_z
                                    && probe_walkable_floor_z(
                                        world,
                                        next.location,
                                        shape.half_height(),
                                        16.0,
                                        AI_GROUND_RECOVERY_DOWN_UU,
                                    )
                                    .is_none()
                                {
                                    next.location[2] = next.grounded_z;
                                    landed = true;
                                    break;
                                }
                            }
                        } else {
                            next.location[2] += dz;
                            if velocity_uu_s[2] <= 0.0 && next.location[2] <= next.grounded_z {
                                next.location[2] = next.grounded_z;
                                landed = true;
                                break;
                            }
                        }
                        if elapsed_flight_sec >= MAX_BULLYMONG_LEAP_AIRBORNE_SEC || remaining_flight_sec <= -0.35 {
                            timed_out = true;
                            landed = true;
                            break;
                        }
                    }

                    if landed {
                        // NEVER freeze in mid-air on wall-hit or timeout: sweep cleanly onto the walkable floor!
                        if let Some(world) = collision {
                            if let Some(snapped) = snap_grounded_enemy_to_floor(world, &shape, next.location) {
                                next.location = snapped;
                            } else if timed_out {
                                next.location =
                                    ground_after_leap_timeout(world, &shape, next.location, next.grounded_z);
                            } else {
                                next.location = ground_spawn_point(world, &shape, next.location);
                            }
                        } else {
                            next.location[2] = next.grounded_z;
                        }
                        next.airborne = false;
                        next.vertical_velocity_uu_s = 0.0;
                        next.grounded_z = next.location[2];
                        next.leap_cooldown_sec = profile.leap_cooldown_sec;
                        next.attack_cooldown_sec = next.attack_cooldown_sec.max(profile.melee_recovery_sec);
                        next.combat_action = EnemyCombatAction::MeleeRecovery {
                            remaining_sec: BL2_BULLYMONG_LEAP_LAND_RECOVERY_SEC,
                        };
                        if next.is_bullymong_family() {
                            report.world_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                                event_name: "Ak_Play_Mon_BMong_Double_Pound_01",
                                position_uu: [
                                    next.location[0] as f32,
                                    next.location[1] as f32,
                                    next.location[2] as f32,
                                ],
                                gain: if next.is_boss { 0.94 } else { 0.82 },
                                max_distance_uu: 2_800.0,
                            });
                        }
                        let post_los = match collision {
                            Some(world) => has_line_of_sight_world(world, next.eye_location(), player_eye),
                            None => true,
                        };
                        next.has_los_to_player = post_los;
                        // Cooked `MeleeDef_PrimalBeast_RadiusLeap`: 320 uu radius centered 200 uu ahead, height 192 uu.
                        let yaw_rad = f64::from(next.yaw_deg) * (std::f64::consts::PI / 180.0);
                        let slam_center = [
                            next.location[0] + cos_f64(yaw_rad) * 200.0,
                            next.location[1] + sin_f64(yaw_rad) * 200.0,
                            next.location[2],
                        ];
                        let in_slam_xy = dist_2d(slam_center, player_location)
                            <= BL2_BULLYMONG_LEAP_LANDING_RADIUS_UU
                            || dist_2d(next.location, player_location) <= BL2_BULLYMONG_LEAP_LANDING_RADIUS_UU;
                        let in_slam_z = (player_location[2] - next.location[2]).abs() <= 192.0;
                        if post_los && in_slam_xy && in_slam_z {
                            let dmg = next.attack_damage();
                            let elem = next.archetype.attack_element();
                            report.player_melee_damage += dmg;
                            report.melee_hits.push(EnemyMeleeHit {
                                attacker_id: next.entity_id,
                                archetype: next.archetype,
                                origin: [next.location[0] as f32, next.location[1] as f32, next.location[2] as f32],
                                damage: dmg,
                                element: elem,
                            });
                        }
                    } else {
                        next.vertical_velocity_uu_s = velocity_uu_s[2];
                        next.combat_action = EnemyCombatAction::Leaping {
                            remaining_flight_sec,
                            velocity_uu_s,
                            gravity_uu_s2: eff_g,
                            start_z,
                            elapsed_flight_sec,
                        };
                    }
                } else if let EnemyCombatAction::ThrowRock {
                    mut elapsed_sec,
                    release_sec,
                    total_sec,
                    mut released,
                    mut target,
                } = next.combat_action
                {
                    // Animation-driven rock throw: play wind-up (`0..release_sec`), release boulder at the exact
                    // release frame from the raised hand/forearm world position, and finish follow-through.
                    if !released {
                        target = player_location;
                        if let Some((ux, uy)) = unit_dir_2d(next.location, target) {
                            next.yaw_deg = yaw_deg_from_xy(ux, uy);
                        }
                    }
                    elapsed_sec += dt_sec;
                    if !released && elapsed_sec + 1e-4 >= release_sec {
                        released = true;
                        let eye = next.eye_location();
                        let raw_hand = next.hand_throw_origin();
                        let hand_origin = if let Some(world) = collision {
                            let hand_hit = world.trace(&AI_LOS_PROBE_SHAPE, eye, raw_hand);
                            if hand_hit.start_solid || hand_hit.blocked() {
                                hand_hit.end
                            } else {
                                raw_hand
                            }
                        } else {
                            raw_hand
                        };
                        let release_los = match collision {
                            Some(world) => {
                                has_line_of_sight_world(world, eye, player_eye)
                                    || has_line_of_sight_world(world, hand_origin, player_eye)
                            }
                            None => true,
                        };
                        next.has_los_to_player = release_los;
                        if release_los {
                            let aim_target = [target[0], target[1], target[2] + 48.0];
                            if let Some((vel, flight_t)) = solve_ballistic_velocity(
                                hand_origin,
                                aim_target,
                                f64::from(BOULDER_NOMINAL_SPEED_UU_S),
                                f64::from(BOULDER_GRAVITY_UU_S2),
                            ) {
                                let launch_speed =
                                    sqrt_f64(vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]);
                                if launch_speed.is_finite() && launch_speed > 1e-3 {
                                    report.projectiles.push(EnemyProjectileShot {
                                        attacker_id: next.entity_id,
                                        origin: [
                                            hand_origin[0] as f32,
                                            hand_origin[1] as f32,
                                            hand_origin[2] as f32,
                                        ],
                                        direction: [
                                            (vel[0] / launch_speed) as f32,
                                            (vel[1] / launch_speed) as f32,
                                            (vel[2] / launch_speed) as f32,
                                        ],
                                        speed_uu: launch_speed as f32,
                                        initial_velocity: [vel[0] as f32, vel[1] as f32, vel[2] as f32],
                                        gravity_uu_s2: BOULDER_GRAVITY_UU_S2,
                                        flight_time_sec: flight_t as f32,
                                        is_ballistic: true,
                                        damage: (next.attack_damage() * 0.85).max(4.0),
                                        element: next.effective_attack_element(),
                                        projectile_kind: EnemyProjectileKind::ThrownBoulder,
                                        blast_radius_uu: 110.0,
                                        knockback_speed_uu_s: 260.0,
                                        fuse_time_sec: 0.0,
                                        mirv_child_count: 0,
                                    });
                                }
                            }
                        }
                        next.boulder_cooldown_sec = if next.enraged {
                            (next.archetype.boulder_cooldown_sec() * 0.75).max(2.0)
                        } else {
                            next.archetype.boulder_cooldown_sec()
                        };
                    }
                    if elapsed_sec + 1e-4 >= total_sec {
                        next.combat_action = EnemyCombatAction::Approaching;
                    } else {
                        next.combat_action = EnemyCombatAction::ThrowRock {
                            elapsed_sec,
                            release_sec,
                            total_sec,
                            released,
                            target,
                        };
                    }
                } else if let EnemyCombatAction::CannonTelegraph {
                    mut remaining_sec,
                    total_sec,
                    target,
                    blast_radius_uu,
                } = next.combat_action
                {
                    // Boom Big Bertha artillery telegraph windup -> fires arcing explosive shell (`UNVERIFIED`).
                    if let Some((ux, uy)) = unit_dir_2d(next.location, target) {
                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                    }
                    remaining_sec = decay_timer(remaining_sec, dt_sec);
                    if remaining_sec > 0.0 {
                        next.combat_action = EnemyCombatAction::CannonTelegraph {
                            remaining_sec,
                            total_sec,
                            target,
                            blast_radius_uu,
                        };
                    } else {
                        let muzzle = [next.location[0], next.location[1], next.location[2] + 92.0];
                        let aim_target = [target[0], target[1], target[2] + 24.0];
                        if let Some((vel, flight_t)) = solve_ballistic_velocity(
                            muzzle,
                            aim_target,
                            f64::from(BOOM_CANNON_SPEED_UU_S),
                            f64::from(BOOM_CANNON_GRAVITY_UU_S2),
                        ) {
                            let launch_speed =
                                sqrt_f64(vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]);
                            if launch_speed.is_finite() && launch_speed > 1e-3 {
                                report.projectiles.push(EnemyProjectileShot {
                                    attacker_id: next.entity_id,
                                    origin: [muzzle[0] as f32, muzzle[1] as f32, muzzle[2] as f32],
                                    direction: [
                                        (vel[0] / launch_speed) as f32,
                                        (vel[1] / launch_speed) as f32,
                                        (vel[2] / launch_speed) as f32,
                                    ],
                                    speed_uu: launch_speed as f32,
                                    initial_velocity: [vel[0] as f32, vel[1] as f32, vel[2] as f32],
                                    gravity_uu_s2: BOOM_CANNON_GRAVITY_UU_S2,
                                    flight_time_sec: flight_t as f32,
                                    is_ballistic: true,
                                    damage: (next.attack_damage() * 1.45).max(18.0),
                                    element: None,
                                    projectile_kind: EnemyProjectileKind::BigBerthaCannonShell,
                                    blast_radius_uu,
                                    knockback_speed_uu_s: BOOM_CANNON_KNOCKBACK_SPEED_UU_S,
                                    fuse_time_sec: 0.0,
                                    mirv_child_count: 0,
                                });
                            }
                        }
                        next.boom_cannon_cooldown_sec = BOOM_CANNON_COOLDOWN_SEC;
                        next.attack_cooldown_sec = BOOM_CANNON_COOLDOWN_SEC * 0.5;
                        next.combat_action = EnemyCombatAction::MeleeRecovery {
                            remaining_sec: BOOM_CANNON_RECOIL_RECOVERY_SEC,
                        };
                    }
                } else if let EnemyCombatAction::GrenadeWindup {
                    mut remaining_sec,
                    total_sec,
                    target,
                    fuse_time_sec,
                    blast_radius_uu,
                } = next.combat_action
                {
                    // Bewm Bonus Package MIRV grenade throw telegraph -> lobs bouncing timed MIRV grenade (`UNVERIFIED`).
                    if let Some((ux, uy)) = unit_dir_2d(next.location, target) {
                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                    }
                    remaining_sec = decay_timer(remaining_sec, dt_sec);
                    if remaining_sec > 0.0 {
                        next.combat_action = EnemyCombatAction::GrenadeWindup {
                            remaining_sec,
                            total_sec,
                            target,
                            fuse_time_sec,
                            blast_radius_uu,
                        };
                    } else {
                        let throw_origin = next.hand_throw_origin();
                        let aim_target = [target[0], target[1], target[2] + 32.0];
                        if let Some((vel, flight_t)) = solve_ballistic_velocity(
                            throw_origin,
                            aim_target,
                            1_350.0,
                            800.0,
                        ) {
                            let launch_speed =
                                sqrt_f64(vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]);
                            if launch_speed.is_finite() && launch_speed > 1e-3 {
                                report.projectiles.push(EnemyProjectileShot {
                                    attacker_id: next.entity_id,
                                    origin: [
                                        throw_origin[0] as f32,
                                        throw_origin[1] as f32,
                                        throw_origin[2] as f32,
                                    ],
                                    direction: [
                                        (vel[0] / launch_speed) as f32,
                                        (vel[1] / launch_speed) as f32,
                                        (vel[2] / launch_speed) as f32,
                                    ],
                                    speed_uu: launch_speed as f32,
                                    initial_velocity: [vel[0] as f32, vel[1] as f32, vel[2] as f32],
                                    gravity_uu_s2: 800.0,
                                    flight_time_sec: flight_t as f32,
                                    is_ballistic: true,
                                    damage: (next.attack_damage() * 1.25).max(16.0),
                                    element: None,
                                    projectile_kind: EnemyProjectileKind::BonusPackageGrenade,
                                    blast_radius_uu,
                                    knockback_speed_uu_s: 360.0,
                                    fuse_time_sec,
                                    mirv_child_count: BEWM_GRENADE_MIRV_CHILDREN,
                                });
                            }
                        }
                        next.grenade_cooldown_sec = BEWM_GRENADE_COOLDOWN_SEC;
                        next.combat_action = EnemyCombatAction::Approaching;
                    }
                } else if let EnemyCombatAction::FlameCloakCharge {
                    mut remaining_sec,
                    target: _,
                } = next.combat_action
                {
                    // Captain Flynt blazing Flame Cloak charge: sprints at player and unleashes fire melee shockwave (`UNVERIFIED`).
                    let charge_speed = next.effective_move_speed_uu();
                    if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                        let horiz = dist_2d(next.location, player_location);
                        let stop_gap = 120.0;
                        if horiz > stop_gap {
                            let step_dist = (charge_speed * dt_f64).min(horiz - stop_gap);
                            if let Some(world) = collision {
                                let (moved, _) = move_enemy_horizontal_with_slide(
                                    world,
                                    &shape,
                                    next.location,
                                    [ux * step_dist, uy * step_dist],
                                );
                                next.location = moved;
                            } else {
                                next.location[0] += ux * step_dist;
                                next.location[1] += uy * step_dist;
                            }
                        }
                    }
                    let post_dist = dist_3d(next.location, player_location);
                    remaining_sec = decay_timer(remaining_sec, dt_sec);
                    let shock_ready = next
                        .flynt_state
                        .is_some_and(|fs| fs.charge_shockwave_cooldown_sec <= 0.0);
                    if post_dist <= FLYNT_SHOCKWAVE_RADIUS_UU && shock_ready {
                        let dmg = (next.attack_damage() * 1.35).max(20.0);
                        report.player_melee_damage += dmg;
                        report.melee_hits.push(EnemyMeleeHit {
                            attacker_id: next.entity_id,
                            archetype: next.archetype,
                            origin: [
                                next.location[0] as f32,
                                next.location[1] as f32,
                                next.location[2] as f32,
                            ],
                            damage: dmg,
                            element: Some(ElementalDotKind::Fire),
                        });
                        if let Some(ref mut fs) = next.flynt_state {
                            fs.charge_shockwave_cooldown_sec = 2.0;
                        }
                        next.combat_action = EnemyCombatAction::MeleeRecovery { remaining_sec: 0.40 };
                    } else if remaining_sec <= 0.0 || !next.is_flynt_flame_cloak_active() {
                        next.combat_action = EnemyCombatAction::Approaching;
                    } else {
                        next.combat_action = EnemyCombatAction::FlameCloakCharge {
                            remaining_sec,
                            target: player_location,
                        };
                    }
                } else if let EnemyCombatAction::TechnicalVolleyTelegraph {
                    mut remaining_sec,
                    total_sec,
                    target,
                    blast_radius_uu,
                } = next.combat_action
                {
                    // Three Horns Divide (`Ice_P`) Bandit Technical rocket volley telegraph -> transitions to VolleyFiring (`UNVERIFIED`).
                    if let Some((ux, uy)) = unit_dir_2d(next.location, target) {
                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                    }
                    remaining_sec = decay_timer(remaining_sec, dt_sec);
                    if remaining_sec > 0.0 {
                        next.combat_action = EnemyCombatAction::TechnicalVolleyTelegraph {
                            remaining_sec,
                            total_sec,
                            target,
                            blast_radius_uu,
                        };
                    } else {
                        if let Some(ref mut ts) = next.technical_state {
                            ts.phase = TechnicalRaiderPhase::VolleyFiring;
                            ts.rockets_remaining = TECHNICAL_ROCKET_VOLLEY_COUNT;
                            ts.rocket_interval_sec = 0.0;
                        }
                        next.combat_action = EnemyCombatAction::Approaching;
                    }
                } else if let EnemyCombatAction::TechnicalVulnerable { mut remaining_sec } = next.combat_action {
                    // Bandit Technical post-volley vulnerable overheat/reload window (`UNVERIFIED`).
                    remaining_sec = decay_timer(remaining_sec, dt_sec);
                    if let Some(ref mut ts) = next.technical_state {
                        ts.vulnerable_remaining_sec = remaining_sec.max(0.0);
                    }
                    if remaining_sec > 0.0 {
                        next.combat_action = EnemyCombatAction::TechnicalVulnerable { remaining_sec };
                    } else {
                        if let Some(ref mut ts) = next.technical_state {
                            ts.phase = TechnicalRaiderPhase::OrbitStrafe;
                            ts.vulnerable_remaining_sec = 0.0;
                        }
                        next.combat_action = EnemyCombatAction::Approaching;
                    }
                } else if let EnemyCombatAction::ReloadingInCover {
                    mut remaining_sec,
                    total_sec,
                } = next.combat_action
                {
                    // Ranged enemy ducked into cover to reload an empty magazine before peeking from a new flank (`UNVERIFIED`).
                    next.cover_peeking = false;
                    if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                        let drift_speed = next.effective_move_speed_uu() * 0.20;
                        let step_dist = drift_speed * dt_f64 * f64::from(next.strafe_dir);
                        let delta_xy = [-uy * step_dist, ux * step_dist];
                        if let Some(world) = collision {
                            let (moved, hit_wall) =
                                move_enemy_horizontal_with_slide(world, &shape, next.location, delta_xy);
                            next.location = moved;
                            if hit_wall {
                                next.strafe_dir = -next.strafe_dir;
                                next.flank_switch_count = next.flank_switch_count.saturating_add(1);
                            }
                        } else {
                            next.location[0] += delta_xy[0];
                            next.location[1] += delta_xy[1];
                        }
                    }
                    remaining_sec = decay_timer(remaining_sec, dt_sec);
                    next.reload_remaining_sec = remaining_sec.max(0.0);
                    if remaining_sec > 0.0 {
                        next.combat_action = EnemyCombatAction::ReloadingInCover {
                            remaining_sec,
                            total_sec,
                        };
                    } else {
                        next.reload_remaining_sec = 0.0;
                        next.mag_rounds_remaining = next.mag_capacity;
                        next.strafe_dir = -next.strafe_dir;
                        next.flank_switch_count = next.flank_switch_count.saturating_add(1);
                        next.cover_peeking = true;
                        next.cover_peek_timer_sec = BL2_BANDIT_COVER_FIRE_MIN_SEC;
                        next.attack_cooldown_sec = next.attack_cooldown_sec.min(0.25);
                        next.combat_action = EnemyCombatAction::CoverPeek {
                            peeking: true,
                            timer_sec: next.cover_peek_timer_sec,
                        };
                    }
                } else if let EnemyCombatAction::MeleeRecovery { mut remaining_sec } = next.combat_action {
                    if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                    }
                    remaining_sec = decay_timer(remaining_sec, dt_sec);
                    if remaining_sec > 0.0 {
                        next.combat_action = EnemyCombatAction::MeleeRecovery { remaining_sec };
                    } else {
                        next.combat_action = EnemyCombatAction::Approaching;
                    }
                } else {
                    match next.state {
                        WorldEnemyAiState::Dead | WorldEnemyAiState::LeashReturn => {}
                        WorldEnemyAiState::Idle => {
                            let edge_dist = (dist_player - shape.extent()[0]).max(0.0);
                            let eff_aggro = next.aggro_radius_uu(self.aggro_range_uu);
                            let grace_blocks_auto_aggro = next.leash_reaggro_grace_sec > 0.0 && !next.provoked;
                            let can_acquire = !grace_blocks_auto_aggro
                                && dist_player <= eff_aggro
                                && (has_los || next.provoked || edge_dist < self.close_threat_radius_uu);
                            if can_acquire {
                                next.state = if next.archetype.is_ranged() || next.is_bandit_technical() {
                                    WorldEnemyAiState::StrafeCover
                                } else {
                                    WorldEnemyAiState::RushMelee
                                };
                                next.combat_action = EnemyCombatAction::Approaching;
                                next.time_since_los_sec = 0.0;
                                let _ = self
                                    .bark_coordinator
                                    .try_emit(&next, EnemyCombatBarkKind::AggroSpotted, false);
                                if next.is_bullymong_family() {
                                    report.world_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                                        event_name: "Ak_Play_Mon_BMong_Vox_Roar",
                                        position_uu: [
                                            next.location[0] as f32,
                                            next.location[1] as f32,
                                            next.location[2] as f32,
                                        ],
                                        gain: if next.is_boss { 0.94 } else { 0.80 },
                                        max_distance_uu: if next.is_boss { 4_000.0 } else { 2_600.0 },
                                    });
                                }
                            } else if !next.patrol_waypoints.is_empty() {
                                // Smooth idle/post-leash patrol along configured waypoints (`UNVERIFIED`).
                                if next.patrol_wait_sec > 0.0 {
                                    next.patrol_wait_sec = (next.patrol_wait_sec - dt_sec).max(0.0);
                                } else {
                                    let wp_idx = next.patrol_waypoint_index % next.patrol_waypoints.len();
                                    let wp = next.patrol_waypoints[wp_idx];
                                    let horiz_wp = dist_2d(next.location, wp);
                                    if horiz_wp <= 36.0 {
                                        next.patrol_waypoint_index = (wp_idx + 1) % next.patrol_waypoints.len();
                                        next.patrol_wait_sec = 0.8;
                                    } else if let Some((ux, uy)) = unit_dir_2d(next.location, wp) {
                                        let patrol_speed = next.effective_move_speed_uu() * 0.42;
                                        let step_dist = (patrol_speed * dt_f64).min(horiz_wp);
                                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                                        if let Some(world) = collision {
                                            let (moved, _) = move_enemy_horizontal_with_slide(
                                                world,
                                                &shape,
                                                next.location,
                                                [ux * step_dist, uy * step_dist],
                                            );
                                            next.location = moved;
                                        } else {
                                            next.location[0] += ux * step_dist;
                                            next.location[1] += uy * step_dist;
                                        }
                                    }
                                }
                            }
                        }
                        WorldEnemyAiState::RushMelee => {
                            let attack_range = f64::from(next.archetype.attack_range_uu());
                            let eff_speed = next.effective_move_speed_uu();

                            if let EnemyCombatAction::MeleeWindup {
                                mut remaining_sec,
                                total_sec,
                            } = next.combat_action
                            {
                                // Telegraphed melee windup + forward lunge before impact (live-confirmed Bullymong 0.41 s).
                                let lunge_speed = eff_speed * f64::from(profile.melee_lunge_speed_mult) * 0.55;
                                let min_lunge_gap = attack_range * 0.45;
                                if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                                    next.yaw_deg = yaw_deg_from_xy(ux, uy);
                                    let horiz_gap = dist_2d(next.location, player_location);
                                    if horiz_gap > min_lunge_gap {
                                        let step_dist = (lunge_speed * dt_f64).min(horiz_gap - min_lunge_gap);
                                        if let Some(world) = collision {
                                            let (moved, _) = move_enemy_horizontal_with_slide(
                                                world,
                                                &shape,
                                                next.location,
                                                [ux * step_dist, uy * step_dist],
                                            );
                                            next.location = moved;
                                        } else {
                                            next.location[0] += ux * step_dist;
                                            next.location[1] += uy * step_dist;
                                        }
                                    }
                                }
                                let post_los = match collision {
                                    Some(world) => has_line_of_sight_world(world, next.eye_location(), player_eye),
                                    None => true,
                                };
                                next.has_los_to_player = post_los;
                                if post_los {
                                    next.last_known_player_pos = Some(player_location);
                                }
                                let cur_dist = dist_3d(next.location, player_location);
                                remaining_sec = decay_timer(remaining_sec, dt_sec);
                                if remaining_sec <= 0.0 {
                                    if post_los && cur_dist <= attack_range * 1.15 {
                                        let dmg = next.attack_damage();
                                        let elem = next.effective_attack_element();
                                        report.player_melee_damage += dmg;
                                        report.melee_hits.push(EnemyMeleeHit {
                                            attacker_id: next.entity_id,
                                            archetype: next.archetype,
                                            origin: [
                                                next.location[0] as f32,
                                                next.location[1] as f32,
                                                next.location[2] as f32,
                                            ],
                                            damage: dmg,
                                            element: elem,
                                        });
                                        if next.is_bullymong_family() {
                                            report.world_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                                                event_name: "Ak_Play_Mon_BMong_Double_Pound_01",
                                                position_uu: [
                                                    next.location[0] as f32,
                                                    next.location[1] as f32,
                                                    next.location[2] as f32,
                                                ],
                                                gain: if next.is_boss { 0.92 } else { 0.80 },
                                                max_distance_uu: 2_400.0,
                                            });
                                        }
                                        let base_cd = next.archetype.attack_cooldown_sec();
                                        next.attack_cooldown_sec = if next.psycho_frenzy_active {
                                            (base_cd * PSYCHO_FRENZY_COOLDOWN_MULT).max(0.25)
                                        } else {
                                            base_cd
                                        };
                                        next.combat_action = EnemyCombatAction::MeleeRecovery {
                                            remaining_sec: (profile.melee_recovery_sec - total_sec).max(0.25),
                                        };
                                    } else {
                                        // Target dodged outside lunge reach or broke LOS during windup.
                                        next.attack_cooldown_sec = (profile.melee_recovery_sec * 0.5).max(0.3);
                                        next.combat_action = EnemyCombatAction::Approaching;
                                    }
                                } else {
                                    next.combat_action = EnemyCombatAction::MeleeWindup {
                                        remaining_sec,
                                        total_sec,
                                    };
                                }
                            } else {
                                let slot_target = if has_los && melee_rush_count >= 2 {
                                    melee_slot_index_by_id
                                        .get(&next.entity_id)
                                        .and_then(|&slot_idx| {
                                            let slot_radius = (attack_range * 0.80).clamp(72.0, 140.0);
                                            compute_melee_angular_slot(
                                                player_location,
                                                melee_rush_centroid,
                                                slot_idx,
                                                melee_rush_count,
                                                slot_radius,
                                            )
                                        })
                                } else {
                                    None
                                };
                                let pursue_target = if let Some(slot_pos) = slot_target {
                                    slot_pos
                                } else if has_los {
                                    player_location
                                } else {
                                    next.last_known_player_pos.unwrap_or(player_location)
                                };
                                // Bullymong pack coordination: when a nearby adult Bullymong/Brute telegraphs
                                // a leap or boulder throw, Monglets blend a lateral flanking vector instead of
                                // running straight down the adult's center-line (`UNVERIFIED`).
                                let monglet_flank_sign = if next.archetype == WorldEnemyKind::BullymongMonglet
                                    && has_los
                                    && bullymong_pack_snapshot.iter().any(|&(other_id, _, other_loc, adult_tel)| {
                                        other_id != next.entity_id
                                            && adult_tel
                                            && dist_2d(next.location, other_loc) <= 1_800.0
                                    }) {
                                    let parity = if next.entity_id % 2 == 0 { 1.0 } else { -1.0 };
                                    Some(parity * f64::from(next.strafe_dir.signum()))
                                } else {
                                    None
                                };
                                let mut cur_dist = dist_player;
                                if let Some(world) = collision {
                                    let horiz_target = dist_2d(next.location, pursue_target);
                                    if let Some((ux, uy)) = unit_dir_2d(next.location, pursue_target) {
                                        let (move_ux, move_uy) = if let Some(flank_sign) = monglet_flank_sign {
                                            let bx = ux * 0.60 - uy * 0.80 * flank_sign;
                                            let by = uy * 0.60 + ux * 0.80 * flank_sign;
                                            let blen = sqrt_f64(bx * bx + by * by).max(1e-6);
                                            (bx / blen, by / blen)
                                        } else {
                                            (ux, uy)
                                        };
                                        next.yaw_deg = yaw_deg_from_xy(move_ux, move_uy);
                                        let desired_gap = if slot_target.is_some() {
                                            16.0
                                        } else if has_los {
                                            attack_range * 0.85
                                        } else {
                                            24.0
                                        };
                                        if horiz_target > desired_gap {
                                            let speed_mult = if next.archetype.can_throw_boulder()
                                                && !next.injured_crawl
                                                && has_los
                                                && cur_dist <= attack_range * 2.5
                                            {
                                                1.25
                                            } else if next.subtype == FirstHourEnemySubtype::BanditPsycho
                                                && has_los
                                                && cur_dist <= 800.0
                                            {
                                                // Bandit Psycho sprint-rush surge (`UNVERIFIED`).
                                                let _ = self
                                                    .bark_coordinator
                                                    .try_emit(&next, EnemyCombatBarkKind::MeleeCharge, false);
                                                1.18
                                            } else {
                                                1.0
                                            };
                                            let max_move = (horiz_target - desired_gap).max(0.0);
                                            let step_dist = (eff_speed * speed_mult * dt_f64).min(max_move);
                                            let pre_move_loc = next.location;
                                            let (moved, hit_wall) = move_enemy_horizontal_with_slide(
                                                world,
                                                &shape,
                                                next.location,
                                                [move_ux * step_dist, move_uy * step_dist],
                                            );
                                            next.location = moved;
                                            // When occluded and blocked head-on by a wall, attempt a lateral flank around it.
                                            if !has_los && hit_wall && dist_2d(pre_move_loc, moved) < step_dist * 0.25 {
                                                let flank_step = eff_speed * 0.75 * dt_f64 * f64::from(next.strafe_dir);
                                                let (flanked, flank_wall) = move_enemy_horizontal_with_slide(
                                                    world,
                                                    &shape,
                                                    next.location,
                                                    [-uy * flank_step, ux * flank_step],
                                                );
                                                next.location = flanked;
                                                if flank_wall {
                                                    next.strafe_dir = -next.strafe_dir;
                                                }
                                            }
                                            cur_dist = dist_3d(next.location, player_location);
                                        }
                                    }
                                } else if let Some((ux, uy)) = unit_dir_2d(next.location, pursue_target) {
                                    let (move_ux, move_uy) = if let Some(flank_sign) = monglet_flank_sign {
                                        let bx = ux * 0.60 - uy * 0.80 * flank_sign;
                                        let by = uy * 0.60 + ux * 0.80 * flank_sign;
                                        let blen = sqrt_f64(bx * bx + by * by).max(1e-6);
                                        (bx / blen, by / blen)
                                    } else {
                                        (ux, uy)
                                    };
                                    next.yaw_deg = yaw_deg_from_xy(move_ux, move_uy);
                                    let horiz_dist = dist_2d(next.location, pursue_target);
                                    let stop_threshold = if slot_target.is_some() { 16.0 } else { attack_range };
                                    if horiz_dist > stop_threshold {
                                        let speed_mult = if next.archetype.can_throw_boulder()
                                            && !next.injured_crawl
                                            && cur_dist <= attack_range * 2.5
                                        {
                                            1.25
                                        } else if next.subtype == FirstHourEnemySubtype::BanditPsycho
                                            && cur_dist <= 800.0
                                        {
                                            // Bandit Psycho sprint-rush surge (`UNVERIFIED`).
                                            let _ = self
                                                .bark_coordinator
                                                .try_emit(&next, EnemyCombatBarkKind::MeleeCharge, false);
                                            1.18
                                        } else {
                                            1.0
                                        };
                                        let desired_gap = if slot_target.is_some() {
                                            16.0
                                        } else {
                                            attack_range * 0.85
                                        };
                                        let max_move = (horiz_dist - desired_gap).max(0.0);
                                        let step_dist = (eff_speed * speed_mult * dt_f64).min(max_move);
                                        next.location = [
                                            next.location[0] + move_ux * step_dist,
                                            next.location[1] + move_uy * step_dist,
                                            next.grounded_z,
                                        ];
                                        cur_dist = dist_3d(next.location, player_location);
                                    }
                                }

                                // Re-check LOS from post-move eye position before melee windup, leap, or boulder throw.
                                let post_los = match collision {
                                    Some(world) => has_line_of_sight_world(world, next.eye_location(), player_eye),
                                    None => true,
                                };
                                next.has_los_to_player = post_los;
                                if post_los {
                                    next.last_known_player_pos = Some(player_location);
                                }

                                if post_los && cur_dist <= attack_range && next.attack_cooldown_sec <= 0.0 {
                                    if cur_dist < 1.0 {
                                        // Point-blank exact overlap executes an immediate close-quarters strike.
                                        let dmg = next.attack_damage();
                                        let elem = next.effective_attack_element();
                                        report.player_melee_damage += dmg;
                                        report.melee_hits.push(EnemyMeleeHit {
                                            attacker_id: next.entity_id,
                                            archetype: next.archetype,
                                            origin: [
                                                next.location[0] as f32,
                                                next.location[1] as f32,
                                                next.location[2] as f32,
                                            ],
                                            damage: dmg,
                                            element: elem,
                                        });
                                        if next.is_bullymong_family() {
                                            report.world_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                                                event_name: "Ak_Play_Mon_BMong_Double_Pound_01",
                                                position_uu: [
                                                    next.location[0] as f32,
                                                    next.location[1] as f32,
                                                    next.location[2] as f32,
                                                ],
                                                gain: if next.is_boss { 0.92 } else { 0.80 },
                                                max_distance_uu: 2_400.0,
                                            });
                                        }
                                        let base_cd = next.archetype.attack_cooldown_sec();
                                        next.attack_cooldown_sec = if next.psycho_frenzy_active {
                                            (base_cd * PSYCHO_FRENZY_COOLDOWN_MULT).max(0.25)
                                        } else {
                                            base_cd
                                        };
                                        next.combat_action = EnemyCombatAction::MeleeRecovery {
                                            remaining_sec: (profile.melee_recovery_sec - profile.melee_windup_sec)
                                                .max(0.25),
                                        };
                                    } else {
                                        // Normal combat range opens a telegraphed, dodgeable & interruptible windup.
                                        next.combat_action = EnemyCombatAction::MeleeWindup {
                                            remaining_sec: profile.melee_windup_sec,
                                            total_sec: profile.melee_windup_sec,
                                        };
                                        let _ = self
                                            .bark_coordinator
                                            .try_emit(&next, EnemyCombatBarkKind::MeleeCharge, false);
                                    }
                                } else if post_los
                                    && profile.can_leap
                                    && !next.injured_crawl
                                    && !next.airborne
                                    && next.leap_cooldown_sec <= 0.0
                                    && cur_dist >= profile.leap_min_range_uu
                                    && cur_dist <= profile.leap_max_range_uu
                                {
                                    // Cooked Bullymong / Knuckle Dragger gap-closing leap windup (`Attack_Leap_Start = 0.833 s`).
                                    next.combat_action = EnemyCombatAction::LeapWindup {
                                        remaining_sec: profile.leap_launch_windup_sec,
                                        target: player_location,
                                    };
                                    let _ = self
                                        .bark_coordinator
                                        .try_emit(&next, EnemyCombatBarkKind::MeleeCharge, false);
                                    report.boss_telegraphs.push(BossTelegraphEvent {
                                        attacker_id: next.entity_id,
                                        kind: BossTelegraphKind::BullymongLeap,
                                        origin: [
                                            next.location[0] as f32,
                                            next.location[1] as f32,
                                            next.location[2] as f32,
                                        ],
                                        target: [
                                            player_location[0] as f32,
                                            player_location[1] as f32,
                                            player_location[2] as f32,
                                        ],
                                        radius_uu: BL2_BULLYMONG_LEAP_LANDING_RADIUS_UU as f32,
                                        windup_sec: profile.leap_launch_windup_sec,
                                    });
                                } else if post_los
                                    && next.archetype.can_throw_boulder()
                                    && !next.airborne
                                    && cur_dist
                                        >= if next.archetype == WorldEnemyKind::BullymongMonglet {
                                            // Cooked `AIDef_PrimalBeastBaby`: close grab inside 480 uu, backup throw >= 512 uu.
                                            512.0
                                        } else {
                                            BOULDER_MIN_RANGE_UU
                                        }
                                    && cur_dist <= BOULDER_MAX_RANGE_UU
                                    && next.boulder_cooldown_sec <= 0.0
                                {
                                    // Enter animation-driven rock throw wind-up (`0..release_sec`), releasing
                                    // the boulder strictly at the release frame rather than out of Idle/Approaching.
                                    let total_sec = BULLYMONG_THROW_DURATION_SEC;
                                    let release_sec = total_sec * BULLYMONG_THROW_RELEASE_FRAC;
                                    next.combat_action = EnemyCombatAction::ThrowRock {
                                        elapsed_sec: 0.0,
                                        release_sec,
                                        total_sec,
                                        released: false,
                                        target: player_location,
                                    };
                                    report.boss_telegraphs.push(BossTelegraphEvent {
                                        attacker_id: next.entity_id,
                                        kind: BossTelegraphKind::BullymongBoulder,
                                        origin: [
                                            next.location[0] as f32,
                                            next.location[1] as f32,
                                            next.location[2] as f32,
                                        ],
                                        target: [
                                            player_location[0] as f32,
                                            player_location[1] as f32,
                                            player_location[2] as f32,
                                        ],
                                        radius_uu: 110.0,
                                        windup_sec: release_sec,
                                    });
                                    if next.is_bullymong_family() {
                                        report.world_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                                            event_name: "Ak_Play_Mon_BMong_Rock_Grab",
                                            position_uu: [
                                                next.location[0] as f32,
                                                next.location[1] as f32,
                                                next.location[2] as f32,
                                            ],
                                            gain: 0.84,
                                            max_distance_uu: 2_600.0,
                                        });
                                    }
                                } else {
                                    next.combat_action = EnemyCombatAction::Approaching;
                                }
                            }
                        }
                        WorldEnemyAiState::StrafeCover => {
                            // Boom mounted on Big Bertha turret: stays anchored on turret and telegraphs arcing
                            // explosive cannon shells until dismounted (`UNVERIFIED` host boss phase).
                            if next.is_boom_mounted() {
                                if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                                    next.yaw_deg = yaw_deg_from_xy(ux, uy);
                                }
                                let post_los = match collision {
                                    Some(world) => has_line_of_sight_world(world, next.eye_location(), player_eye),
                                    None => true,
                                };
                                next.has_los_to_player = post_los;
                                let post_dist = dist_3d(next.location, player_location);
                                if post_los
                                    && post_dist <= f64::from(next.archetype.attack_range_uu()) * 1.15
                                    && next.boom_cannon_cooldown_sec <= 0.0
                                {
                                    next.combat_action = EnemyCombatAction::CannonTelegraph {
                                        remaining_sec: BOOM_CANNON_TELEGRAPH_SEC,
                                        total_sec: BOOM_CANNON_TELEGRAPH_SEC,
                                        target: player_location,
                                        blast_radius_uu: BOOM_CANNON_BLAST_RADIUS_UU,
                                    };
                                    report.boss_telegraphs.push(BossTelegraphEvent {
                                        attacker_id: next.entity_id,
                                        kind: BossTelegraphKind::BigBerthaCannon,
                                        origin: [
                                            next.location[0] as f32,
                                            next.location[1] as f32,
                                            (next.location[2] + 92.0) as f32,
                                        ],
                                        target: [
                                            player_location[0] as f32,
                                            player_location[1] as f32,
                                            player_location[2] as f32,
                                        ],
                                        radius_uu: BOOM_CANNON_BLAST_RADIUS_UU,
                                        windup_sec: BOOM_CANNON_TELEGRAPH_SEC,
                                    });
                                } else {
                                    next.combat_action = EnemyCombatAction::Idle;
                                }
                            } else if next.archetype == WorldEnemyKind::BossCaptainFlynt
                                && next.flynt_state.is_some_and(|fs| {
                                    !fs.has_jumped_from_perch && (next.location[2] - player_location[2]) > 160.0
                                })
                                && has_los
                                && !next.airborne
                            {
                                // Captain Flynt jumps down from his ship perch into the arena (`UNVERIFIED`).
                                if let Some(ref mut fs) = next.flynt_state {
                                    fs.has_jumped_from_perch = true;
                                    fs.phase = FlyntPhase::NormalCombat;
                                    fs.phase_transition_count = fs.phase_transition_count.saturating_add(1);
                                }
                                next.combat_action = EnemyCombatAction::LeapWindup {
                                    remaining_sec: 0.45,
                                    target: player_location,
                                };
                                let _ = self
                                    .bark_coordinator
                                    .try_emit(&next, EnemyCombatBarkKind::BossPhaseShift, false);
                                report.boss_telegraphs.push(BossTelegraphEvent {
                                    attacker_id: next.entity_id,
                                    kind: BossTelegraphKind::FlyntPerchJump,
                                    origin: [
                                        next.location[0] as f32,
                                        next.location[1] as f32,
                                        next.location[2] as f32,
                                    ],
                                    target: [
                                        player_location[0] as f32,
                                        player_location[1] as f32,
                                        player_location[2] as f32,
                                    ],
                                    radius_uu: FLYNT_SHOCKWAVE_RADIUS_UU as f32,
                                    windup_sec: 0.45,
                                });
                            } else if next.archetype == WorldEnemyKind::BossCaptainFlynt
                                && next.flynt_state.is_some_and(|fs| {
                                    fs.phase == FlyntPhase::NormalCombat
                                        && fs.cloak_cooldown_sec <= 0.0
                                        && (next.health_fraction() <= 0.85 || fs.engaged_sec >= 4.0)
                                })
                                && has_los
                            {
                                // Captain Flynt ignites his Incendiary Flame Cloak + begins blazing charge (`UNVERIFIED`).
                                if let Some(ref mut fs) = next.flynt_state {
                                    fs.phase = FlyntPhase::FlameCloakActive;
                                    fs.cloak_remaining_sec = FLYNT_FLAME_CLOAK_DURATION_SEC;
                                    fs.cloak_cooldown_sec = 0.0;
                                    fs.aura_tick_accum_sec = 0.0;
                                    fs.phase_transition_count = fs.phase_transition_count.saturating_add(1);
                                }
                                next.active_dots.retain(|d| d.kind != ElementalDotKind::Fire);
                                next.combat_action = EnemyCombatAction::FlameCloakCharge {
                                    remaining_sec: 2.2,
                                    target: player_location,
                                };
                                let _ = self
                                    .bark_coordinator
                                    .try_emit(&next, EnemyCombatBarkKind::BossPhaseShift, false);
                                report.boss_telegraphs.push(BossTelegraphEvent {
                                    attacker_id: next.entity_id,
                                    kind: BossTelegraphKind::FlyntFlameCloak,
                                    origin: [
                                        next.location[0] as f32,
                                        next.location[1] as f32,
                                        next.location[2] as f32,
                                    ],
                                    target: [
                                        player_location[0] as f32,
                                        player_location[1] as f32,
                                        player_location[2] as f32,
                                    ],
                                    radius_uu: FLYNT_SHOCKWAVE_RADIUS_UU as f32,
                                    windup_sec: FLYNT_FLAME_CLOAK_DURATION_SEC,
                                });
                            } else if next.is_flynt_flame_cloak_active() && has_los {
                                next.combat_action = EnemyCombatAction::FlameCloakCharge {
                                    remaining_sec: 1.5,
                                    target: player_location,
                                };
                                let _ = self
                                    .bark_coordinator
                                    .try_emit(&next, EnemyCombatBarkKind::MeleeCharge, false);
                            } else if next.is_bandit_technical() {
                                // Three Horns Divide (`Ice_P`) Bandit Technical vehicle-raider (`PopPoint_130` style):
                                // orbits/strafes around player firing MG bursts, telegraphs a 3-rocket volley, then
                                // enters a clear vulnerable overheat/reload cooldown window (`UNVERIFIED`).
                                let ts = next.technical_state.get_or_insert_with(|| BanditTechnicalState {
                                    orbit_dir: next.strafe_dir,
                                    ..BanditTechnicalState::default()
                                });
                                ts.orbit_switch_timer_sec -= dt_sec;
                                if ts.orbit_switch_timer_sec <= 0.0 {
                                    ts.orbit_dir = -ts.orbit_dir;
                                    ts.orbit_switch_timer_sec = 4.0 + self.next_unit_f32() * 2.0;
                                }
                                let orbit_dir = ts.orbit_dir;
                                let tech_phase = ts.phase;
                                let speed = next.effective_move_speed_uu();
                                if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                                    next.yaw_deg = yaw_deg_from_xy(ux, uy);
                                    let radial_factor = if dist_player > TECHNICAL_ORBIT_MAX_RANGE_UU {
                                        0.70
                                    } else if dist_player < TECHNICAL_ORBIT_MIN_RANGE_UU {
                                        -0.55
                                    } else {
                                        0.0
                                    };
                                    let tangent_factor = 0.85 * f64::from(orbit_dir);
                                    let raw_dx = ux * radial_factor - uy * tangent_factor;
                                    let raw_dy = uy * radial_factor + ux * tangent_factor;
                                    let dlen = sqrt_f64(raw_dx * raw_dx + raw_dy * raw_dy).max(1e-6);
                                    let step_dist = speed * dt_f64;
                                    let delta_xy = [(raw_dx / dlen) * step_dist, (raw_dy / dlen) * step_dist];
                                    if let Some(world) = collision {
                                        let (moved, hit_wall) = move_enemy_horizontal_with_slide(
                                            world,
                                            &shape,
                                            next.location,
                                            delta_xy,
                                        );
                                        next.location = moved;
                                        if hit_wall && let Some(ref mut ts_mut) = next.technical_state {
                                            ts_mut.orbit_dir = -ts_mut.orbit_dir;
                                        }
                                    } else {
                                        next.location[0] += delta_xy[0];
                                        next.location[1] += delta_xy[1];
                                    }
                                }
                                let post_los = match collision {
                                    Some(world) => has_line_of_sight_world(world, next.eye_location(), player_eye),
                                    None => true,
                                };
                                next.has_los_to_player = post_los;
                                let post_dist = dist_3d(next.location, player_location);
                                let muzzle = [next.location[0], next.location[1], next.location[2] + 84.0];
                                let aim_target = [player_location[0], player_location[1], player_location[2] + 40.0];
                                let tech_attack_dmg = next.attack_damage();

                                match tech_phase {
                                    TechnicalRaiderPhase::VolleyFiring => {
                                        if let Some(ref mut ts_mut) = next.technical_state {
                                            ts_mut.rocket_interval_sec = decay_timer(ts_mut.rocket_interval_sec, dt_sec);
                                            if ts_mut.rockets_remaining == 0 {
                                                // Defensive anti-softlock recovery if VolleyFiring ever reaches 0 rockets.
                                                ts_mut.phase = TechnicalRaiderPhase::VulnerableCooldown;
                                                ts_mut.vulnerable_remaining_sec = TECHNICAL_VULNERABLE_WINDOW_SEC;
                                                ts_mut.volley_cooldown_sec = TECHNICAL_VOLLEY_COOLDOWN_SEC;
                                                next.combat_action = EnemyCombatAction::TechnicalVulnerable {
                                                    remaining_sec: TECHNICAL_VULNERABLE_WINDOW_SEC,
                                                };
                                            } else if ts_mut.rocket_interval_sec <= 0.0 {
                                                let idx = TECHNICAL_ROCKET_VOLLEY_COUNT
                                                    .saturating_sub(ts_mut.rockets_remaining);
                                                let spread_yaw = (f64::from(idx) - 1.0) * 0.06;
                                                if let Some(shot_dir) = unit_dir_3d(muzzle, aim_target) {
                                                    let (sy, cy) = (sin_f64(spread_yaw), cos_f64(spread_yaw));
                                                    let r_dir = [
                                                        shot_dir[0] * cy - shot_dir[1] * sy,
                                                        shot_dir[0] * sy + shot_dir[1] * cy,
                                                        shot_dir[2],
                                                    ];
                                                    let r_speed = TECHNICAL_ROCKET_SPEED_UU_S;
                                                    let flight_t = (dist_3d(muzzle, aim_target) / f64::from(r_speed)) as f32;
                                                    if flight_t.is_finite()
                                                        && r_dir.iter().all(|c| c.is_finite())
                                                        && let Some(origin) = finite_pos_f32(muzzle)
                                                    {
                                                        report.projectiles.push(EnemyProjectileShot {
                                                            attacker_id: next.entity_id,
                                                            origin,
                                                            direction: [r_dir[0] as f32, r_dir[1] as f32, r_dir[2] as f32],
                                                            speed_uu: r_speed,
                                                            initial_velocity: [
                                                                (r_dir[0] * f64::from(r_speed)) as f32,
                                                                (r_dir[1] * f64::from(r_speed)) as f32,
                                                                (r_dir[2] * f64::from(r_speed)) as f32,
                                                            ],
                                                            gravity_uu_s2: 0.0,
                                                            flight_time_sec: flight_t,
                                                            is_ballistic: false,
                                                            damage: if tech_attack_dmg.is_finite() {
                                                                (tech_attack_dmg * 1.35).max(16.0)
                                                            } else {
                                                                16.0
                                                            },
                                                            element: None,
                                                            projectile_kind: EnemyProjectileKind::TechnicalRocket,
                                                            blast_radius_uu: TECHNICAL_ROCKET_BLAST_RADIUS_UU,
                                                            knockback_speed_uu_s: 380.0,
                                                            fuse_time_sec: 0.0,
                                                            mirv_child_count: 0,
                                                        });
                                                    }
                                                }
                                                ts_mut.rockets_remaining = ts_mut.rockets_remaining.saturating_sub(1);
                                                ts_mut.rocket_interval_sec = 0.22;
                                                if ts_mut.rockets_remaining == 0 {
                                                    ts_mut.phase = TechnicalRaiderPhase::VulnerableCooldown;
                                                    ts_mut.vulnerable_remaining_sec = TECHNICAL_VULNERABLE_WINDOW_SEC;
                                                    ts_mut.volley_cooldown_sec = TECHNICAL_VOLLEY_COOLDOWN_SEC;
                                                    next.combat_action = EnemyCombatAction::TechnicalVulnerable {
                                                        remaining_sec: TECHNICAL_VULNERABLE_WINDOW_SEC,
                                                    };
                                                }
                                            }
                                        }
                                        if next.is_technical_vulnerable_window() {
                                            let _ = self
                                                .bark_coordinator
                                                .try_emit(&next, EnemyCombatBarkKind::BossPhaseShift, false);
                                        }
                                    }
                                    TechnicalRaiderPhase::OrbitStrafe => {
                                        let volley_ready = next
                                            .technical_state
                                            .is_some_and(|t| t.volley_cooldown_sec <= 0.0);
                                        let mg_ready = next
                                            .technical_state
                                            .is_some_and(|t| t.mg_burst_cooldown_sec <= 0.0);
                                        if post_los && post_dist <= 1_900.0 && volley_ready {
                                            if let Some(ref mut ts_mut) = next.technical_state {
                                                ts_mut.phase = TechnicalRaiderPhase::VolleyTelegraph;
                                            }
                                            next.combat_action = EnemyCombatAction::TechnicalVolleyTelegraph {
                                                remaining_sec: TECHNICAL_VOLLEY_TELEGRAPH_SEC,
                                                total_sec: TECHNICAL_VOLLEY_TELEGRAPH_SEC,
                                                target: player_location,
                                                blast_radius_uu: TECHNICAL_ROCKET_BLAST_RADIUS_UU,
                                            };
                                            let _ = self
                                                .bark_coordinator
                                                .try_emit(&next, EnemyCombatBarkKind::BossPhaseShift, false);
                                            report.boss_telegraphs.push(BossTelegraphEvent {
                                                attacker_id: next.entity_id,
                                                kind: BossTelegraphKind::TechnicalRocketVolley,
                                                origin: [muzzle[0] as f32, muzzle[1] as f32, muzzle[2] as f32],
                                                target: [
                                                    player_location[0] as f32,
                                                    player_location[1] as f32,
                                                    player_location[2] as f32,
                                                ],
                                                radius_uu: TECHNICAL_ROCKET_BLAST_RADIUS_UU,
                                                windup_sec: TECHNICAL_VOLLEY_TELEGRAPH_SEC,
                                            });
                                        } else if post_los && post_dist <= 1_800.0 && mg_ready {
                                            if let Some(shot_dir) = unit_dir_3d(muzzle, aim_target) {
                                                let mg_speed = TECHNICAL_MG_BURST_SPEED_UU_S;
                                                let flight_t = (dist_3d(muzzle, aim_target) / f64::from(mg_speed)) as f32;
                                                for &yaw_off in &[-0.025_f64, 0.025_f64] {
                                                    let (sy, cy) = (sin_f64(yaw_off), cos_f64(yaw_off));
                                                    let b_dir = [
                                                        shot_dir[0] * cy - shot_dir[1] * sy,
                                                        shot_dir[0] * sy + shot_dir[1] * cy,
                                                        shot_dir[2],
                                                    ];
                                                    report.projectiles.push(EnemyProjectileShot {
                                                        attacker_id: next.entity_id,
                                                        origin: [muzzle[0] as f32, muzzle[1] as f32, muzzle[2] as f32],
                                                        direction: [b_dir[0] as f32, b_dir[1] as f32, b_dir[2] as f32],
                                                        speed_uu: mg_speed,
                                                        initial_velocity: [
                                                            (b_dir[0] * f64::from(mg_speed)) as f32,
                                                            (b_dir[1] * f64::from(mg_speed)) as f32,
                                                            (b_dir[2] * f64::from(mg_speed)) as f32,
                                                        ],
                                                        gravity_uu_s2: 0.0,
                                                        flight_time_sec: flight_t,
                                                        is_ballistic: false,
                                                        damage: (next.attack_damage() * 0.55).max(5.0),
                                                        element: None,
                                                        projectile_kind: EnemyProjectileKind::TechnicalMgBurst,
                                                        blast_radius_uu: 0.0,
                                                        knockback_speed_uu_s: 0.0,
                                                        fuse_time_sec: 0.0,
                                                        mirv_child_count: 0,
                                                    });
                                                }
                                            }
                                            if let Some(ref mut ts_mut) = next.technical_state {
                                                ts_mut.mg_burst_cooldown_sec = 0.55;
                                            }
                                            next.combat_action = EnemyCombatAction::RangedBurst {
                                                shots_remaining: 2,
                                                shot_timer_sec: 0.12,
                                            };
                                        }
                                    }
                                    TechnicalRaiderPhase::VolleyTelegraph
                                    | TechnicalRaiderPhase::VulnerableCooldown => {
                                        // Anti-softlock recovery: reaching `StrafeCover` while `combat_action` is no
                                        // longer `TechnicalVolleyTelegraph`/`TechnicalVulnerable` means the phase was
                                        // orphaned by an interrupt (Phaselock, stagger, or external reset).
                                        reset_technical_phase_to_orbit(&mut next);
                                        next.combat_action = EnemyCombatAction::Approaching;
                                    }
                                }
                            } else {
                            next.strafe_timer_sec -= dt_sec;
                            if next.strafe_timer_sec <= 0.0 {
                                next.strafe_dir = -next.strafe_dir;
                                next.flank_switch_count = next.flank_switch_count.saturating_add(1);
                                next.strafe_timer_sec = 1.4 + self.next_unit_f32() * 1.1;
                            }
                            if has_los {
                                next.cover_peek_timer_sec -= dt_sec;
                                if next.cover_peek_timer_sec <= 0.0 {
                                    next.cover_peeking = !next.cover_peeking;
                                    if next.cover_peeking {
                                        next.cover_peek_timer_sec = BL2_BANDIT_COVER_FIRE_MIN_SEC;
                                        // Peek out on the opposite flank after dipping behind cover (`UNVERIFIED`).
                                        next.strafe_dir = -next.strafe_dir;
                                        next.flank_switch_count = next.flank_switch_count.saturating_add(1);
                                    } else {
                                        // Brief open-field cover-reposition pause (UNVERIFIED; cooked cover-slot idle is 6..12 s).
                                        next.cover_peek_timer_sec = 1.2;
                                        next.burst_shots_remaining = 0;
                                        next.burst_shot_timer_sec = 0.0;
                                    }
                                }
                            } else {
                                next.burst_shots_remaining = 0;
                                next.burst_shot_timer_sec = 0.0;
                            }

                            let is_shotgun_heavy = matches!(
                                next.subtype,
                                FirstHourEnemySubtype::BanditBruiser | FirstHourEnemySubtype::BadMaw
                            );
                            let attack_range = if is_shotgun_heavy {
                                750.0
                            } else {
                                f64::from(next.archetype.attack_range_uu())
                            };
                            let speed = next.effective_move_speed_uu();
                            let (min_pref, max_pref) = if is_shotgun_heavy {
                                // Bandit Bruiser / Bad Maw advances steadily into close-mid shotgun push range (`UNVERIFIED`).
                                (160.0, 420.0)
                            } else {
                                (
                                    attack_range * profile.preferred_range_min_frac.clamp(0.15, 0.55),
                                    attack_range * profile.preferred_range_max_frac.clamp(0.60, 0.95),
                                )
                            };

                            if let Some(world) = collision {
                                if !has_los {
                                    // Occluded by world geometry: suppress ranged fire and advance/flank toward last known player position.
                                    let goal = next.last_known_player_pos.unwrap_or(player_location);
                                    let horiz_goal = dist_2d(next.location, goal);
                                    if let Some((ux, uy)) = unit_dir_2d(next.location, goal) {
                                        next.yaw_deg = yaw_deg_from_xy(ux, uy);
                                        let step_dist = (speed * 0.65 * dt_f64).min(horiz_goal);
                                        if horiz_goal > 64.0 {
                                            let (moved, hit_wall) = move_enemy_horizontal_with_slide(
                                                world,
                                                &shape,
                                                next.location,
                                                [ux * step_dist, uy * step_dist],
                                            );
                                            next.location = moved;
                                            if hit_wall {
                                                let flank_dist = speed * 0.55 * dt_f64 * f64::from(next.strafe_dir);
                                                let (flanked, flank_wall) = move_enemy_horizontal_with_slide(
                                                    world,
                                                    &shape,
                                                    next.location,
                                                    [-uy * flank_dist, ux * flank_dist],
                                                );
                                                next.location = flanked;
                                                if flank_wall {
                                                    next.strafe_dir = -next.strafe_dir;
                                                    next.flank_switch_count = next.flank_switch_count.saturating_add(1);
                                                }
                                            }
                                        } else {
                                            let flank_dist = speed * 0.55 * dt_f64 * f64::from(next.strafe_dir);
                                            let (flanked, flank_wall) = move_enemy_horizontal_with_slide(
                                                world,
                                                &shape,
                                                next.location,
                                                [-uy * flank_dist, ux * flank_dist],
                                            );
                                            next.location = flanked;
                                            if flank_wall {
                                                next.strafe_dir = -next.strafe_dir;
                                                next.flank_switch_count = next.flank_switch_count.saturating_add(1);
                                            }
                                        }
                                    }
                                } else if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                                    next.yaw_deg = yaw_deg_from_xy(ux, uy);
                                    let delta_xy = if dist_player > max_pref {
                                        let step_dist = (speed * dt_f64).min(dist_player - max_pref);
                                        [ux * step_dist, uy * step_dist]
                                    } else if dist_player < min_pref {
                                        let step_dist = (speed * 0.65 * dt_f64).min(min_pref - dist_player);
                                        [-ux * step_dist, -uy * step_dist]
                                    } else {
                                        // Combat strafe pace (~45% of full GroundSpeed run rate).
                                        let step_dist = speed * 0.45 * dt_f64 * f64::from(next.strafe_dir);
                                        [-uy * step_dist, ux * step_dist]
                                    };
                                    let (moved, hit_wall) =
                                        move_enemy_horizontal_with_slide(world, &shape, next.location, delta_xy);
                                    next.location = moved;
                                    if hit_wall && dist_player >= min_pref && dist_player <= max_pref {
                                        next.strafe_dir = -next.strafe_dir;
                                        next.flank_switch_count = next.flank_switch_count.saturating_add(1);
                                    }
                                }
                            } else if let Some((ux, uy)) = unit_dir_2d(next.location, player_location) {
                                next.yaw_deg = yaw_deg_from_xy(ux, uy);
                                let horiz_dist = dist_2d(next.location, player_location);
                                if horiz_dist > max_pref {
                                    let step_dist = (speed * dt_f64).min(horiz_dist - max_pref);
                                    next.location = [
                                        next.location[0] + ux * step_dist,
                                        next.location[1] + uy * step_dist,
                                        next.grounded_z,
                                    ];
                                } else if horiz_dist < min_pref {
                                    let step_dist = (speed * 0.65 * dt_f64).min(min_pref - horiz_dist);
                                    next.location = [
                                        next.location[0] - ux * step_dist,
                                        next.location[1] - uy * step_dist,
                                        next.grounded_z,
                                    ];
                                } else {
                                    // Lateral strafe perpendicular to player horizontal vector.
                                    let step_dist = speed * 0.45 * dt_f64 * f64::from(next.strafe_dir);
                                    next.location = [
                                        next.location[0] - uy * step_dist,
                                        next.location[1] + ux * step_dist,
                                        next.grounded_z,
                                    ];
                                }
                            }

                            // Re-check LOS from post-move eye position before emitting ranged burst shot.
                            let post_los = match collision {
                                Some(world) => has_line_of_sight_world(world, next.eye_location(), player_eye),
                                None => true,
                            };
                            next.has_los_to_player = post_los;
                            if post_los {
                                next.last_known_player_pos = Some(player_location);
                            }

                            let post_dist = dist_3d(next.location, player_location);
                            if !post_los {
                                next.burst_shots_remaining = 0;
                                next.burst_shot_timer_sec = 0.0;
                                next.combat_action = EnemyCombatAction::Approaching;
                            } else if next.subtype == FirstHourEnemySubtype::BewmGrenadier
                                && post_dist >= 220.0
                                && post_dist <= 1_500.0
                                && next.grenade_cooldown_sec <= 0.0
                                && next.burst_shots_remaining == 0
                            {
                                // Bewm flanks and telegraphs a bouncing/timed Bonus Package MIRV grenade (`UNVERIFIED`).
                                next.combat_action = EnemyCombatAction::GrenadeWindup {
                                    remaining_sec: BEWM_GRENADE_WINDUP_SEC,
                                    total_sec: BEWM_GRENADE_WINDUP_SEC,
                                    target: player_location,
                                    fuse_time_sec: BEWM_GRENADE_FUSE_SEC,
                                    blast_radius_uu: BEWM_GRENADE_BLAST_RADIUS_UU,
                                };
                                let _ = self
                                    .bark_coordinator
                                    .try_emit(&next, EnemyCombatBarkKind::ThrowingGrenade, false);
                                report.boss_telegraphs.push(BossTelegraphEvent {
                                    attacker_id: next.entity_id,
                                    kind: BossTelegraphKind::BewmGrenade,
                                    origin: [
                                        next.location[0] as f32,
                                        next.location[1] as f32,
                                        (next.location[2] + 64.0) as f32,
                                    ],
                                    target: [
                                        player_location[0] as f32,
                                        player_location[1] as f32,
                                        player_location[2] as f32,
                                    ],
                                    radius_uu: BEWM_GRENADE_BLAST_RADIUS_UU,
                                    windup_sec: BEWM_GRENADE_WINDUP_SEC,
                                });
                            } else if next.archetype == WorldEnemyKind::BossCaptainFlynt
                                && post_dist <= 280.0
                                && next.attack_cooldown_sec <= 0.0
                                && next.burst_shots_remaining == 0
                            {
                                // Captain Flynt close-quarters fire melee/nova strike (cooked `MeleeDef_Flynt_FireNova`).
                                let dmg = next.archetype.damage();
                                report.player_melee_damage += dmg;
                                report.melee_hits.push(EnemyMeleeHit {
                                    attacker_id: next.entity_id,
                                    archetype: next.archetype,
                                    origin: [
                                        next.location[0] as f32,
                                        next.location[1] as f32,
                                        next.location[2] as f32,
                                    ],
                                    damage: dmg,
                                    element: next.archetype.attack_element(),
                                });
                                next.attack_cooldown_sec = next.archetype.attack_cooldown_sec();
                                next.combat_action = EnemyCombatAction::MeleeRecovery { remaining_sec: 0.45 };
                            } else if next.mag_capacity > 0 && next.mag_rounds_remaining == 0 {
                                // Empty magazine after an interrupted reload (e.g. stagger/Phaselock): cleanly
                                // re-enter cover-reload instead of firing a phantom round on zero ammo (`UNVERIFIED`).
                                let reload_sec = default_reload_duration_sec(next.archetype, next.subtype);
                                next.burst_shots_remaining = 0;
                                next.burst_shot_timer_sec = 0.0;
                                next.reload_remaining_sec = reload_sec;
                                next.cover_peeking = false;
                                next.cover_peek_timer_sec = reload_sec;
                                next.combat_action = EnemyCombatAction::ReloadingInCover {
                                    remaining_sec: reload_sec,
                                    total_sec: reload_sec,
                                };
                                let _ = self
                                    .bark_coordinator
                                    .try_emit(&next, EnemyCombatBarkKind::Reloading, false);
                            } else if post_dist <= attack_range && (next.cover_peeking || is_shotgun_heavy) {
                                let mut fire_now = false;
                                if next.burst_shots_remaining > 0 {
                                    next.burst_shot_timer_sec -= dt_sec;
                                    if next.burst_shot_timer_sec <= 0.0 {
                                        fire_now = true;
                                        next.burst_shots_remaining -= 1;
                                        if next.burst_shots_remaining > 0 {
                                            next.burst_shot_timer_sec =
                                                profile.ranged_burst_shot_interval_sec.max(0.05);
                                        } else {
                                            next.attack_cooldown_sec = profile.ranged_burst_pause_sec.max(0.1);
                                        }
                                    }
                                } else if next.attack_cooldown_sec <= 0.0 {
                                    // Bruiser / Bad Maw fires single heavy multi-pellet shotgun blasts; Marauder fires 3..5 round bursts.
                                    let burst_total = if is_shotgun_heavy {
                                        1
                                    } else if next.archetype == WorldEnemyKind::MarauderRanged {
                                        let span = BL2_BANDIT_BURST_COUNT_MAX - BL2_BANDIT_BURST_COUNT_MIN + 1;
                                        BL2_BANDIT_BURST_COUNT_MIN + ((self.next_u64() as u32) % span)
                                    } else {
                                        profile.ranged_burst_shots.max(1)
                                    };
                                    fire_now = true;
                                    next.burst_shots_remaining = burst_total.saturating_sub(1);
                                    if next.burst_shots_remaining > 0 {
                                        next.burst_shot_timer_sec =
                                            profile.ranged_burst_shot_interval_sec.max(0.05);
                                    } else if is_shotgun_heavy {
                                        next.attack_cooldown_sec = 1.35;
                                    } else {
                                        next.attack_cooldown_sec = profile.ranged_burst_pause_sec.max(0.1);
                                    }
                                }

                                let mut started_cover_reload = false;
                                if fire_now {
                                    let muzzle = [next.location[0], next.location[1], next.location[2] + 64.0];
                                    let aim_target =
                                        [player_location[0], player_location[1], player_location[2] + 48.0];
                                    if let Some(shot_dir) = unit_dir_3d(muzzle, aim_target) {
                                        let proj_speed = next.archetype.projectile_speed_uu();
                                        let flight_t = if proj_speed > 0.0 {
                                            (dist_3d(muzzle, aim_target) / f64::from(proj_speed)) as f32
                                        } else {
                                            0.0
                                        };
                                        let elem = next.archetype.attack_element();
                                        let proj_kind = if elem == Some(ElementalDotKind::Fire) {
                                            EnemyProjectileKind::IncendiaryShot
                                        } else {
                                            EnemyProjectileKind::StandardBullet
                                        };
                                        let pellet_spreads: &[f64] = if is_shotgun_heavy {
                                            &[-0.10, -0.05, 0.0, 0.05, 0.10]
                                        } else {
                                            &[0.0]
                                        };
                                        let base_dmg = next.attack_damage();
                                        let per_pellet_dmg = if pellet_spreads.len() > 1 {
                                            (base_dmg * 0.45).max(4.0)
                                        } else {
                                            base_dmg
                                        };
                                        for &yaw_off in pellet_spreads {
                                            let (sy, cy) = (sin_f64(yaw_off), cos_f64(yaw_off));
                                            let p_dir = [
                                                shot_dir[0] * cy - shot_dir[1] * sy,
                                                shot_dir[0] * sy + shot_dir[1] * cy,
                                                shot_dir[2],
                                            ];
                                            let init_vel = [
                                                (p_dir[0] * f64::from(proj_speed)) as f32,
                                                (p_dir[1] * f64::from(proj_speed)) as f32,
                                                (p_dir[2] * f64::from(proj_speed)) as f32,
                                            ];
                                            report.projectiles.push(EnemyProjectileShot {
                                                attacker_id: next.entity_id,
                                                origin: [muzzle[0] as f32, muzzle[1] as f32, muzzle[2] as f32],
                                                direction: [p_dir[0] as f32, p_dir[1] as f32, p_dir[2] as f32],
                                                speed_uu: proj_speed,
                                                initial_velocity: init_vel,
                                                gravity_uu_s2: 0.0,
                                                flight_time_sec: flight_t,
                                                is_ballistic: false,
                                                damage: per_pellet_dmg,
                                                element: elem,
                                                projectile_kind: proj_kind,
                                                blast_radius_uu: 0.0,
                                                knockback_speed_uu_s: 0.0,
                                                fuse_time_sec: 0.0,
                                                mirv_child_count: 0,
                                            });
                                        }
                                    }
                                    if next.mag_capacity > 0 {
                                        next.mag_rounds_remaining = next.mag_rounds_remaining.saturating_sub(1);
                                        if next.mag_rounds_remaining == 0 {
                                            let reload_sec =
                                                default_reload_duration_sec(next.archetype, next.subtype);
                                            next.burst_shots_remaining = 0;
                                            next.burst_shot_timer_sec = 0.0;
                                            next.reload_remaining_sec = reload_sec;
                                            next.cover_peeking = false;
                                            next.cover_peek_timer_sec = reload_sec;
                                            next.combat_action = EnemyCombatAction::ReloadingInCover {
                                                remaining_sec: reload_sec,
                                                total_sec: reload_sec,
                                            };
                                            let _ = self
                                                .bark_coordinator
                                                .try_emit(&next, EnemyCombatBarkKind::Reloading, false);
                                            started_cover_reload = true;
                                        }
                                    }
                                }

                                if started_cover_reload {
                                    // Keep `EnemyCombatAction::ReloadingInCover` active.
                                } else if next.burst_shots_remaining > 0 {
                                    next.combat_action = EnemyCombatAction::RangedBurst {
                                        shots_remaining: next.burst_shots_remaining,
                                        shot_timer_sec: next.burst_shot_timer_sec,
                                    };
                                } else {
                                    next.combat_action = EnemyCombatAction::CoverPeek {
                                        peeking: next.cover_peeking,
                                        timer_sec: next.cover_peek_timer_sec,
                                    };
                                }
                            } else {
                                next.combat_action = EnemyCombatAction::CoverPeek {
                                    peeking: next.cover_peeking,
                                    timer_sec: next.cover_peek_timer_sec,
                                };
                            }
                            }
                        }
                    }
                }
            }

            // 3d-bis. Melee squad horizontal separation (Psychos, Midgets, Bullymongs, Skags, Boom-on-foot)
            // so rushing melee squads never stack onto the exact same pixel (`UNVERIFIED`).
            let is_melee_squad_member = (!next.archetype.is_ranged() && !next.is_bandit_technical())
                || next.subtype == FirstHourEnemySubtype::BoomOnFoot;
            if is_melee_squad_member
                && !next.is_phaselocked()
                && !matches!(
                    next.combat_action,
                    EnemyCombatAction::Leaping { .. }
                        | EnemyCombatAction::CorpseSettling { .. }
                        | EnemyCombatAction::CorpseSettled
                )
            {
                let mut sep_x = 0.0_f64;
                let mut sep_y = 0.0_f64;
                for &(other_id, other_loc) in &melee_squad_snapshot {
                    if other_id == next.entity_id {
                        continue;
                    }
                    let dx = next.location[0] - other_loc[0];
                    let dy = next.location[1] - other_loc[1];
                    let d2 = dx * dx + dy * dy;
                    if d2 < MELEE_SQUAD_MIN_SEPARATION_UU * MELEE_SQUAD_MIN_SEPARATION_UU {
                        let d = sqrt_f64(d2);
                        let (nx, ny) = if d > 1e-3 {
                            (dx / d, dy / d)
                        } else {
                            // Deterministic golden-angle tie-breaker when spawned on identical XY coordinates.
                            let angle = (next.entity_id as f64) * 2.399_963_229_728_653;
                            (cos_f64(angle), sin_f64(angle))
                        };
                        let strength = (MELEE_SQUAD_MIN_SEPARATION_UU - d) / MELEE_SQUAD_MIN_SEPARATION_UU;
                        sep_x += nx * strength;
                        sep_y += ny * strength;
                    }
                }
                let sep_len = sqrt_f64(sep_x * sep_x + sep_y * sep_y);
                if sep_len > 1e-4 {
                    let push = (MELEE_SQUAD_SEPARATION_SPEED_UU_S * dt_f64)
                        .min(MELEE_SQUAD_MIN_SEPARATION_UU * 0.5);
                    let delta = [(sep_x / sep_len) * push, (sep_y / sep_len) * push];
                    if let Some(world) = collision {
                        let (moved, _) =
                            move_enemy_horizontal_with_slide(world, &shape, next.location, delta);
                        next.location = moved;
                    } else {
                        next.location[0] += delta[0];
                        next.location[1] += delta[1];
                    }
                }
            }

            // 3e. Every-tick strict collision-swept grounding & real-gravity vertical integration.
            //     Grounded non-Phaselocked enemies snap onto walkable floors (`normal.z >= 0.50`) every tick;
            //     stepping over a drop transitions to gravity fall immediately on the same tick;
            //     without `CollisionWorld`, grounded enemies stay clamped to `grounded_z` and never drift upward.
            if !skip_default_gravity && !next.airborne && next.vertical_velocity_uu_s.abs() <= 1e-6 {
                if let Some(world) = collision {
                    if let Some(snapped) = snap_grounded_enemy_to_floor(world, &shape, next.location) {
                        next.location = snapped;
                        next.grounded_z = snapped[2];
                    } else if let Some((floor_z, _)) = probe_walkable_floor_z(
                        world,
                        next.location,
                        shape.half_height(),
                        AI_MAX_STEP_HEIGHT_UU,
                        AI_GROUND_RECOVERY_DOWN_UU,
                    ) {
                        let expected_center_z = floor_z + shape.half_height() + SKIN;
                        if (next.location[2] - expected_center_z).abs() <= AI_FLOOR_SNAP_DOWN_UU {
                            if let Some(grounded) =
                                resting_center_on_floor(world, &shape, next.location[0], next.location[1], floor_z)
                            {
                                next.location = grounded;
                                next.grounded_z = grounded[2];
                            }
                        } else if next.location[2] > expected_center_z {
                            // Stepped off a drop onto a lower walkable surface: fall under gravity immediately.
                            next.airborne = true;
                        } else if let Some(grounded) =
                            resting_center_on_floor(world, &shape, next.location[0], next.location[1], floor_z)
                        {
                            // Recovered from slight slope dip below walkable surface.
                            next.location = grounded;
                            next.grounded_z = grounded[2];
                        }
                    }
                } else {
                    // Floorless unit-test mode: ground enemies never drift upward off `grounded_z`.
                    next.location[2] = next.grounded_z;
                }
            }

            if !skip_default_gravity && (next.airborne || next.vertical_velocity_uu_s.abs() > 1e-6) {
                let mut vz = next.vertical_velocity_uu_s;
                let mut rem = dt_f64;
                while rem > 1e-9 {
                    let sub = rem.min(0.05);
                    rem -= sub;
                    vz = (vz - AI_GRAVITY_UU_S2 * sub).max(-AI_TERMINAL_FALL_SPEED_UU_S);
                    let dz = vz * sub;
                    if let Some(world) = collision {
                        let target = [next.location[0], next.location[1], next.location[2] + dz];
                        let hit = world.trace(&shape, next.location, target);
                        if !hit.start_solid && hit.blocked() {
                            next.location = hit.end;
                            if dz < 0.0 && hit.normal[2] >= AI_WALKABLE_FLOOR_Z {
                                vz = 0.0;
                                next.airborne = false;
                                next.grounded_z = next.location[2];
                                break;
                            } else if dz > 0.0 {
                                vz = 0.0;
                            }
                        } else if !hit.start_solid {
                            next.location = hit.end;
                            // In a floorless synthetic world (no walkable brush below), settle cleanly at grounded_z.
                            if vz <= 0.0
                                && next.location[2] <= next.grounded_z
                                && probe_walkable_floor_z(
                                    world,
                                    next.location,
                                    shape.half_height(),
                                    16.0,
                                    AI_GROUND_RECOVERY_DOWN_UU,
                                )
                                .is_none()
                            {
                                next.location[2] = next.grounded_z;
                                vz = 0.0;
                                next.airborne = false;
                                break;
                            }
                        }
                    } else {
                        next.location[2] += dz;
                        if vz <= 0.0 && next.location[2] <= next.grounded_z {
                            next.location[2] = next.grounded_z;
                            vz = 0.0;
                            next.airborne = false;
                            break;
                        }
                    }
                }
                next.vertical_velocity_uu_s = vz;
                next.knockback_velocity_uu_s[2] = vz;
            }

            if !next.location.iter().all(|c| c.is_finite()) {
                next.location = snapshot.location;
                next.knockback_velocity_uu_s = [0.0; 3];
                next.vertical_velocity_uu_s = 0.0;
                next.airborne = false;
            }
            if !next.yaw_deg.is_finite() {
                next.yaw_deg = 0.0;
            }
            self.enemies.insert(id, next);
        }

        // 4. Den-shared awareness propagation (live-confirmed `AI_AWARENESS_LIVE.md` sec 2 `WillowAIDenComponent`):
        //    when one den member acquires the player, idle members of the same den alert together.
        let alerted_dens: DetSet<String> = self
            .enemies
            .values()
            .filter(|e| {
                e.is_alive() && matches!(e.state, WorldEnemyAiState::RushMelee | WorldEnemyAiState::StrafeCover)
            })
            .map(|e| e.spawn_id.clone())
            .collect();
        if !alerted_dens.is_empty() {
            for enemy in self.enemies.values_mut() {
                if enemy.is_alive()
                    && enemy.state == WorldEnemyAiState::Idle
                    && alerted_dens.contains(&enemy.spawn_id)
                    && dist_3d(enemy.location, player_location) <= self.leash_range_uu
                {
                    enemy.state = if enemy.archetype.is_ranged() || enemy.is_bandit_technical() {
                        WorldEnemyAiState::StrafeCover
                    } else {
                        WorldEnemyAiState::RushMelee
                    };
                    enemy.combat_action = EnemyCombatAction::Approaching;
                    enemy.last_known_player_pos = Some(player_location);
                    enemy.time_since_los_sec = 0.0;
                    let _ = self
                        .bark_coordinator
                        .try_emit(enemy, EnemyCombatBarkKind::AggroSpotted, false);
                }
            }
        }

        // 5. Evaluate registered multi-wave encounter reinforcements (Liar's Berg, Flynt's Ship, etc.; `UNVERIFIED`).
        let wave_events = self.step_multi_wave_reinforcements(dt_sec, collision);
        for ev in &wave_events {
            report.spawned_ids.extend_from_slice(&ev.spawned_entity_ids);
        }
        report.wave_pacing_events = wave_events;

        // 6. Drain throttled, bounded combat vocal bark intents emitted during damage and step (`<= MAX_PENDING_BARKS`).
        report.combat_barks = self.bark_coordinator.drain_pending();

        report
    }
}
