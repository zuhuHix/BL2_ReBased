//! Shared portals, archetype mapping, combat headshot/boss phase & pure math helpers.
//! Split from `early_campaign.rs` (AI-assisted (Antigravity / Gemini Helium)).

use super::*;
pub(super) fn build_spawn_anchored_portals(
    mode: MapMode,
    origin: [f32; 3],
    spawn_yaw_rad: f32,
) -> LevelTravelPortalSet {
    let portals = match mode {
        MapMode::Chapter1Glacial => vec![
            LevelTravelPortal::new(
                "GlacialToWaterfront",
                "Travel to Southern Shelf",
                "Glacial_P",
                "SouthernShelf_P",
                "SouthernShelfFromGlacial",
                anchor_yaw(origin, spawn_yaw_rad, [2200.0, 0.0, 40.0]),
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                Some(FLAG_GLACIAL_EXIT_UNLOCKED.to_string()),
            )
            .with_locked_hint("Wait for Claptrap to open the barge gate"),
        ],
        MapMode::Chapter2SouthernShelf => vec![
            LevelTravelPortal::new(
                "SouthernShelfShipToIce",
                "Board Ship",
                "SouthernShelf_P",
                "Ice_P",
                "IceFromSouthernShelf",
                anchor_yaw(origin, spawn_yaw_rad, [3400.0, 120.0, 40.0]),
                SHIP_PORTAL_TRIGGER_RADIUS_UU,
                true,
                Some(FLAG_CAPTAIN_FLYNT_DEFEATED.to_string()),
            )
            .with_locked_hint("Defeat Captain Flynt"),
        ],
        MapMode::Chapter3ThreeHornsDivide => vec![
            LevelTravelPortal::new(
                "IceToSanctuary",
                "Travel to Sanctuary",
                "Ice_P",
                "Sanctuary_P",
                "SanctuaryFromIce",
                anchor_yaw(origin, spawn_yaw_rad, [2600.0, 0.0, 40.0]),
                SANCTUARY_PORTAL_TRIGGER_RADIUS_UU,
                true,
                Some(FLAG_SANCTUARY_POWER_CORE_INSTALLED.to_string()),
            )
            .with_locked_hint("Install Sanctuary Power Core"),
        ],
        MapMode::SanctuaryHub => vec![LevelTravelPortal::new(
            "SanctuaryToIce",
            "Travel to Three Horns Divide",
            "Sanctuary_P",
            "Ice_P",
            "IceFromSanctuary",
            anchor_yaw(origin, spawn_yaw_rad, [0.0, -900.0, 40.0]),
            DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
            true,
            None,
        )],
        MapMode::Unknown => Vec::new(),
    };
    LevelTravelPortalSet::new(portals)
}

pub(super) fn story_archetype_to_world_enemy_kind(
    archetype: StoryActorArchetype,
) -> Option<crate::ai::WorldEnemyKind> {
    use crate::ai::WorldEnemyKind;
    match archetype {
        StoryActorArchetype::BullymongMonglet => Some(WorldEnemyKind::BullymongMonglet),
        StoryActorArchetype::BullymongAdult => Some(WorldEnemyKind::BullymongAdult),
        StoryActorArchetype::BossKnuckleDragger => Some(WorldEnemyKind::BossKnuckleDragger),
        StoryActorArchetype::BanditPsycho => Some(WorldEnemyKind::PsychoMelee),
        StoryActorArchetype::BanditMarauder => Some(WorldEnemyKind::MarauderRanged),
        StoryActorArchetype::BossBoom | StoryActorArchetype::BossBewm => {
            Some(WorldEnemyKind::BossBoomBewm)
        }
        StoryActorArchetype::BossCaptainFlynt => Some(WorldEnemyKind::BossCaptainFlynt),
        StoryActorArchetype::SkagPup => Some(WorldEnemyKind::SkagPup),
        _ => None,
    }
}

/// Returns `true` when a weapon impact at `hit_pos_uu` (with hit radius `radius_uu`) lands inside
/// the critical hit region of a hostile `archetype` standing at `feet_pos_uu` facing `yaw_rad`.
///
/// For quadruped `PrimalBeast` archetypes (`BullymongMonglet`, `BullymongAdult`,
/// `BossKnuckleDragger`), tests BOTH:
/// 1. The upper head slice (upright / roaring stance); and
/// 2. The forward-offset hunched `Phat_PrimalBeast` `Head` (`R = 22.95 * scale`) and `Neck`
///    (`R = 30.73 * scale`) crit spheres along the actor's facing vector (`yaw_rad`), with static
///    world-space pose offsets marked **UNVERIFIED** host approximations until live bone evaluation.
pub fn is_headshot_hit(
    archetype: StoryActorArchetype,
    feet_pos_uu: [f32; 3],
    yaw_rad: f32,
    hit_pos_uu: [f32; 3],
    radius_uu: f32,
) -> bool {
    if archetype.is_friendly_npc()
        || !is_finite_vec3(feet_pos_uu)
        || !is_finite_vec3(hit_pos_uu)
        || !radius_uu.is_finite()
        || radius_uu < 0.0
    {
        return false;
    }
    let h = archetype.capsule_height_uu();
    let yaw = if yaw_rad.is_finite() { f64::from(yaw_rad) } else { 0.0 };
    let cos_yaw = cos_f64(yaw);
    let sin_yaw = sin_f64(yaw);
    // Cap radius contribution so wide AoE ground splashes never falsely register precision crits.
    let capped_r = f64::from(radius_uu.min(28.0));

    let (z_frac, fwd_frac, r_frac, min_r, min_hit_z_frac) = match archetype {
        StoryActorArchetype::BossKnuckleDragger
        | StoryActorArchetype::BullymongAdult
        | StoryActorArchetype::BullymongMonglet => (0.82f32, 0.18f32, 0.24f32, 22.0f32, 0.65f32),
        StoryActorArchetype::SkagPup => (0.65, 0.25, 0.22, 18.0, 0.45),
        _ => (0.86, 0.0, 0.18, 18.0, 0.68),
    };

    if hit_pos_uu[2] >= feet_pos_uu[2] + min_hit_z_frac * h {
        let fwd = f64::from(fwd_frac * h);
        let head_center = [
            (f64::from(feet_pos_uu[0]) + cos_yaw * fwd) as f32,
            (f64::from(feet_pos_uu[1]) + sin_yaw * fwd) as f32,
            feet_pos_uu[2] + z_frac * h,
        ];
        let head_r = (r_frac * h).max(min_r);
        let eff_r = f64::from(head_r) + capped_r;
        if dist_sq_f64(hit_pos_uu, head_center).is_some_and(|d2| d2 <= eff_r * eff_r) {
            return true;
        }
    }

    // Quadruped `Phat_PrimalBeast` forward-offset hunched `Head` (`22.95 * scale`) and `Neck`
    // (`30.73 * scale`) spheres along `yaw_rad`. Static forward/height pose offsets are UNVERIFIED
    // host approximations; radii are cooked from `Phat_PrimalBeast`.
    if matches!(
        archetype,
        StoryActorArchetype::BossKnuckleDragger
            | StoryActorArchetype::BullymongAdult
            | StoryActorArchetype::BullymongMonglet
    ) && hit_pos_uu[2] >= feet_pos_uu[2] + 0.35 * h
    {
        let scale = f64::from(archetype.default_scale());
        let hunched_spheres = [
            (0.50_f32, 0.58_f32, f64::from(PRIMAL_BEAST_HEAD_CRIT_RADIUS_UU) * scale),
            (0.36_f32, 0.62_f32, f64::from(PRIMAL_BEAST_NECK_CRIT_RADIUS_UU) * scale),
        ];
        for (sphere_fwd_frac, sphere_z_frac, sphere_r) in hunched_spheres {
            let fwd = f64::from(sphere_fwd_frac * h);
            let center = [
                (f64::from(feet_pos_uu[0]) + cos_yaw * fwd) as f32,
                (f64::from(feet_pos_uu[1]) + sin_yaw * fwd) as f32,
                feet_pos_uu[2] + sphere_z_frac * h,
            ];
            let eff_r = sphere_r + capped_r;
            if dist_sq_f64(hit_pos_uu, center).is_some_and(|d2| d2 <= eff_r * eff_r) {
                return true;
            }
        }
    }

    false
}

// Hostile separation and locomotion live exclusively in `WorldEncounterDirector` (`crates/ow-host/src/ai.rs`).

// ------------------------------------------------------------------------------------------------
// Deterministic Pure Math Helpers (using ow_core::num only)
// ------------------------------------------------------------------------------------------------

/// Evaluates HP-gated story boss signature phase transitions for a live boss actor
/// (Knuckle Dragger `<50%` enraged frenzy, Boom `<60%` Big Bertha dismount, Captain Flynt `<60%`
/// deck-valve telegraph / flame-cloak cycle). Shared between direct weapon damage and unified
/// `WorldEncounterDirector` HP sync (`sync_external_boss_health`); returns `true` when Captain
/// Flynt newly entered his flame phase so callers queue his flame taunt VO (`UNVERIFIED`).
pub(super) fn apply_boss_hp_threshold_transitions(
    actor: &mut ManagedStoryActor,
    target_uu: [f32; 3],
    combat_sfx: &mut Vec<StoryWorldSfxEvent>,
    boss_cues: &mut Vec<BossSignatureCue>,
) -> bool {
    let hp_frac = if actor.max_health > 0.0 {
        actor.health / actor.max_health
    } else {
        1.0
    };
    if actor.archetype == StoryActorArchetype::BossKnuckleDragger
        && !actor.boss_enraged
        && hp_frac < KNUCKLE_DRAGGER_ENRAGE_HP_FRAC
    {
        actor.boss_enraged = true;
        if actor.boss_signature_phase == BossSignaturePhase::Standard {
            actor.boss_signature_phase = BossSignaturePhase::KnuckleDraggerEnragedFrenzy;
        }
        combat_sfx.push(StoryWorldSfxEvent {
            event_name: BULLYMONG_VOX_ROAR_SFX,
            position_uu: actor.feet_pos_uu,
            gain: 0.90,
            max_distance_uu: 3_600.0,
        });
        boss_cues.push(BossSignatureCue {
            actor_id: actor.id.clone(),
            phase: BossSignaturePhase::KnuckleDraggerEnragedFrenzy,
            cue_tag: "kd_enraged_frenzy",
            origin_uu: actor.feet_pos_uu,
            target_uu,
        });
    } else if actor.archetype == StoryActorArchetype::BossBoom
        && actor.boss_signature_phase == BossSignaturePhase::BoomCannonMounted
        && hp_frac < BOOM_DISMOUNT_HP_FRAC
    {
        actor.boss_signature_phase = BossSignaturePhase::BoomDismounted;
        boss_cues.push(BossSignatureCue {
            actor_id: actor.id.clone(),
            phase: BossSignaturePhase::BoomDismounted,
            cue_tag: "boom_cannon_dismount",
            origin_uu: actor.feet_pos_uu,
            target_uu,
        });
    } else if actor.archetype == StoryActorArchetype::BossCaptainFlynt
        && actor.boss_signature_phase == BossSignaturePhase::FlyntDeckSkirmish
        && hp_frac < FLYNT_FLAME_PHASE_HP_FRAC
    {
        actor.boss_enraged = true;
        actor.boss_signature_phase = BossSignaturePhase::FlyntDeckBurstTelegraph;
        actor.boss_phase_timer_sec = FLYNT_DECK_TELEGRAPH_SEC;
        combat_sfx.push(StoryWorldSfxEvent {
            event_name: WWISE_SEQ_EP02_FIRE_DECK_ON,
            position_uu: actor.feet_pos_uu,
            gain: 0.90,
            max_distance_uu: 6_000.0,
        });
        boss_cues.push(BossSignatureCue {
            actor_id: actor.id.clone(),
            phase: BossSignaturePhase::FlyntDeckBurstTelegraph,
            cue_tag: "flynt_deck_valve_telegraph",
            origin_uu: actor.feet_pos_uu,
            target_uu,
        });
        return true;
    }
    false
}

pub(super) fn is_finite_vec3(v: [f32; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

pub(super) fn sanitize_pos(v: [f32; 3]) -> [f32; 3] {
    if is_finite_vec3(v) { v } else { [0.0, 0.0, 0.0] }
}

pub(super) fn sanitize_dt(dt_sec: f32) -> f32 {
    if dt_sec.is_finite() && dt_sec > 0.0 { dt_sec.min(MAX_STEP_DT_SEC) } else { 0.0 }
}

pub(super) fn sanitize_map_label(map_name: &str) -> String {
    let trimmed = map_name.trim();
    let leaf = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let stem = leaf
        .strip_suffix(".upk")
        .or_else(|| leaf.strip_suffix(".UPK"))
        .unwrap_or(leaf);
    stem.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

/// Places an offset `[forward, right, up]` relative to `origin` rotated by `spawn_yaw_rad` around
/// `+Z` in UE3's left-handed Z-up frame (matching [`crate::frame::rotator_axes`]: forward =
/// `(cos(yaw), sin(yaw), 0)`, right = `(-sin(yaw), cos(yaw), 0)`).
///
/// When `spawn_yaw_rad == 0.0`, produces `[origin[0] + fwd, origin[1] + right, origin[2] + dz]`.
pub(super) fn anchor_yaw(origin: [f32; 3], spawn_yaw_rad: f32, offset: [f32; 3]) -> [f32; 3] {
    let yaw = if spawn_yaw_rad.is_finite() {
        f64::from(spawn_yaw_rad)
    } else {
        0.0
    };
    let (sy, cy) = (sin_f64(yaw), cos_f64(yaw));
    let fwd = f64::from(offset[0]);
    let right = f64::from(offset[1]);
    let dz = f64::from(offset[2]);
    [
        (f64::from(origin[0]) + fwd * cy - right * sy) as f32,
        (f64::from(origin[1]) + fwd * sy + right * cy) as f32,
        (f64::from(origin[2]) + dz) as f32,
    ]
}

pub(super) fn dist_sq_f64(a: [f32; 3], b: [f32; 3]) -> Option<f64> {
    if !is_finite_vec3(a) || !is_finite_vec3(b) {
        return None;
    }
    let dx = f64::from(a[0]) - f64::from(b[0]);
    let dy = f64::from(a[1]) - f64::from(b[1]);
    let dz = f64::from(a[2]) - f64::from(b[2]);
    let d2 = dx * dx + dy * dy + dz * dz;
    d2.is_finite().then_some(d2)
}

pub(super) fn xy_dist_sq(a: [f32; 3], b: [f32; 3]) -> Option<f64> {
    if !is_finite_vec3(a) || !is_finite_vec3(b) {
        return None;
    }
    let dx = f64::from(a[0]) - f64::from(b[0]);
    let dy = f64::from(a[1]) - f64::from(b[1]);
    let d2 = dx * dx + dy * dy;
    d2.is_finite().then_some(d2)
}

pub(super) fn normalize_vec3(v: [f32; 3]) -> Option<[f64; 3]> {
    if !is_finite_vec3(v) {
        return None;
    }
    let x = f64::from(v[0]);
    let y = f64::from(v[1]);
    let z = f64::from(v[2]);
    let len_sq = x * x + y * y + z * z;
    if !len_sq.is_finite() || len_sq <= 1e-9 {
        return None;
    }
    let inv = 1.0 / sqrt_f64(len_sq);
    Some([x * inv, y * inv, z * inv])
}

pub(super) fn yaw_to_forward_vec3(yaw_rad: f32) -> [f32; 3] {
    let r = f64::from(yaw_rad);
    [cos_f64(r) as f32, sin_f64(r) as f32, 0.0]
}

/// Shortest signed angular delta (`-PI..=PI` radians) from `from_rad` to `to_rad`.
pub fn shortest_yaw_delta_rad(from_rad: f32, to_rad: f32) -> f32 {
    if !from_rad.is_finite() || !to_rad.is_finite() {
        return 0.0;
    }
    let mut d = f64::from(to_rad) - f64::from(from_rad);
    let tau = std::f64::consts::TAU;
    d = (d + std::f64::consts::PI).rem_euclid(tau) - std::f64::consts::PI;
    d as f32
}

/// Smoothly slews `current_yaw` toward `target_yaw` along the shortest arc using exponential
/// decay (`tau = 0.23 s`, confirmed live in `ORACLE-LIVE-2` `claptrap_props_and_path.json` for
/// Claptrap's `RotationRate.Yaw = 40000 ru/s = 219.73 deg/s = 3.835 rad/s`) bounded by
/// `|delta| <= max_rate_rad_per_sec * dt`, eliminating instant 1-frame 90/180-degree snaps.
pub fn slew_yaw_rad(
    current_yaw: f32,
    target_yaw: f32,
    max_rate_rad_per_sec: f32,
    dt: f32,
) -> f32 {
    if !target_yaw.is_finite() {
        return if current_yaw.is_finite() {
            current_yaw
        } else {
            0.0
        };
    }
    if !current_yaw.is_finite() {
        return target_yaw;
    }
    if !dt.is_finite() || dt <= 0.0 || !max_rate_rad_per_sec.is_finite() || max_rate_rad_per_sec <= 0.0
    {
        return current_yaw;
    }
    let diff = shortest_yaw_delta_rad(current_yaw, target_yaw);
    let max_step = (f64::from(max_rate_rad_per_sec) * f64::from(dt)).min(std::f64::consts::PI);
    // Frame-rate-invariant exponential ease (`1 - exp(-dt / CLAPTRAP_YAW_SMOOTH_TAU_SEC)`),
    // capped by `max_rate_rad_per_sec * dt` (`UNVERIFIED` host damping curve).
    let alpha =
        (1.0 - ow_core::num::exp_f64(-f64::from(dt) / CLAPTRAP_YAW_SMOOTH_TAU_SEC)).clamp(0.0, 1.0);
    let damped = f64::from(diff) * alpha;
    let step = damped.clamp(-max_step, max_step);
    let mut next = f64::from(current_yaw) + step;
    next = (next + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    next as f32
}

pub(super) fn yaw_toward_f32(from: [f32; 3], to: [f32; 3], fallback: f32) -> f32 {
    let dx = f64::from(to[0]) - f64::from(from[0]);
    let dy = f64::from(to[1]) - f64::from(from[1]);
    if dx * dx + dy * dy <= 1e-6 {
        return fallback;
    }
    let yaw = atan2_f64(dy, dx) as f32;
    if yaw.is_finite() { yaw } else { fallback }
}

pub(super) fn wrap_anim_time(t: f32) -> f32 {
    if !t.is_finite() || t < 0.0 { return 0.0; }
    if t >= 3_600.0 { t - 3_600.0 } else { t }
}

/// Scores a candidate interact target (lower is better), returning `None` when out of range or
/// outside the player's forward cone beyond close proximity.
pub(super) fn score_interact_target(
    player_pos_uu: [f32; 3],
    fwd_unit: Option<[f64; 3]>,
    target_pos_uu: [f32; 3],
    max_r_sq: f64,
    close_r_sq: f64,
) -> Option<f64> {
    let d2 = dist_sq_f64(player_pos_uu, target_pos_uu)?;
    if d2 > max_r_sq {
        return None;
    }
    let dist = sqrt_f64(d2);
    let Some(fwd) = fwd_unit else {
        return Some(dist);
    };
    if dist <= 1e-4 {
        return Some(0.0);
    }
    let dx = (f64::from(target_pos_uu[0]) - f64::from(player_pos_uu[0])) / dist;
    let dy = (f64::from(target_pos_uu[1]) - f64::from(player_pos_uu[1])) / dist;
    let dz = (f64::from(target_pos_uu[2]) - f64::from(player_pos_uu[2])) / dist;
    let dot = dx * fwd[0] + dy * fwd[1] + dz * fwd[2];
    if d2 > close_r_sq && dot < INTERACT_AIM_DOT_MIN {
        return None;
    }
    // Strongly prefer targets closer to the crosshair ray while still breaking ties by distance.
    Some(dist * (1.5 - 0.5 * dot.clamp(-1.0, 1.0)))
}

/// Returns `true` when `player_pos_uu` lies inside an axis-aligned burning deck-grate floor volume
/// centered at `grate_center_uu` with half-extents `half_extents_xy_uu` and relative vertical floor
/// band `floor_band_z_uu = [min_dz, max_dz]` (`UNVERIFIED` host bounds; rejects non-finite inputs).
pub(super) fn is_point_inside_deck_grate_bounds(
    player_pos_uu: [f32; 3],
    grate_center_uu: [f32; 3],
    half_extents_xy_uu: [f32; 2],
    floor_band_z_uu: [f32; 2],
) -> bool {
    if !is_finite_vec3(player_pos_uu)
        || !is_finite_vec3(grate_center_uu)
        || !half_extents_xy_uu[0].is_finite()
        || !half_extents_xy_uu[1].is_finite()
        || half_extents_xy_uu[0] <= 0.0
        || half_extents_xy_uu[1] <= 0.0
        || !floor_band_z_uu[0].is_finite()
        || !floor_band_z_uu[1].is_finite()
        || floor_band_z_uu[0] > floor_band_z_uu[1]
    {
        return false;
    }
    let dx = (player_pos_uu[0] - grate_center_uu[0]).abs();
    let dy = (player_pos_uu[1] - grate_center_uu[1]).abs();
    let dz = player_pos_uu[2] - grate_center_uu[2];
    dx <= half_extents_xy_uu[0]
        && dy <= half_extents_xy_uu[1]
        && dz >= floor_band_z_uu[0]
        && dz <= floor_band_z_uu[1]
}

/// Maps Captain Flynt's live [`BossSignaturePhase`] and liveness flag to whether the deck-grate
/// floor hazard is in telegraph windup, active burning, or inactive/cooldown (`UNVERIFIED`).
pub(super) const fn classify_flynt_deck_grate_phase(
    boss_phase: BossSignaturePhase,
    boss_alive: bool,
) -> (bool, bool, bool) {
    if !boss_alive {
        return (false, false, false);
    }
    match boss_phase {
        BossSignaturePhase::FlyntDeckBurstTelegraph => (true, false, false),
        BossSignaturePhase::FlyntFlameCloakEnraged => (false, true, false),
        BossSignaturePhase::FlyntFlameCloakCooldown => (false, false, true),
        _ => (false, false, false),
    }
}

