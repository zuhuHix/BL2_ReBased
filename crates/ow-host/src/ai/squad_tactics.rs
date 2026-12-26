//! Wave 21B #2: Clean-room first-hour squad tactics, Bullymong boulder mid-air shoot-down counterplay,
//! Skag pack leap-pounce coordination & den emergence, and Southern Shelf vertical cover / peek-fire
//! flank planning.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! **Host stand-in scope (UNVERIFIED in game).** Every radius, HP threshold, bonus XP value, pack slot
//! cap, leap stagger window, mouth-open critical multiplier, den-hole emergence timer, cover scoring
//! weight, flank cap, and peek-fire duration below is a clean-room host tuning (`UNVERIFIED` against
//! running `Borderlands2.exe`).

use ow_core::num::{cos_f64, sin_f64, sqrt_f64};

use super::encounter_types::EnemyProjectileShot;

// ---------------------------------------------------------------------------------------------------------------
// Shared Finite-Math Guards (clean-room, panic-free)
// ---------------------------------------------------------------------------------------------------------------

#[inline]
fn is_finite_v3(p: [f64; 3]) -> bool {
    p[0].is_finite() && p[1].is_finite() && p[2].is_finite()
}

#[inline]
fn sanitize_dt(dt_sec: f64, max_dt: f64) -> f64 {
    if !dt_sec.is_finite() || dt_sec <= 0.0 {
        return 0.0;
    }
    dt_sec.min(max_dt)
}

#[inline]
fn sanitize_non_neg(v: f64, fallback: f64, cap: f64) -> f64 {
    if !v.is_finite() || v < 0.0 {
        fallback
    } else {
        v.min(cap)
    }
}

#[inline]
fn sanitize_pos(v: f64, fallback: f64, cap: f64) -> f64 {
    if !v.is_finite() || v <= 0.0 {
        fallback
    } else {
        v.min(cap)
    }
}

#[inline]
fn dist_3d_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    dx * dx + dy * dy + dz * dz
}

#[inline]
fn dist_xy_f64(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let d2 = dx * dx + dy * dy;
    if d2.is_finite() && d2 > 0.0 {
        sqrt_f64(d2)
    } else {
        0.0
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 1. Bullymong Boulder-Throw Ballistic Arc & Mid-Air Shoot-Down Counterplay (UNVERIFIED host stand-in)
// ---------------------------------------------------------------------------------------------------------------

/// Hard cap on simultaneously tracked in-flight Bullymong boulders (`UNVERIFIED` host safety bound).
pub const MAX_ACTIVE_BOULDERS: usize = 16;

/// Default collision/shoot-down sphere radius (uu) for a thrown boulder (`UNVERIFIED` host stand-in).
pub const DEFAULT_BOULDER_HITBOX_RADIUS_UU: f64 = 42.0;

/// Default mid-air boulder HP threshold (`1.0` so a single hit shatters it; `UNVERIFIED` host stand-in).
pub const DEFAULT_BOULDER_HP: f32 = 1.0;

/// Default impact damage dealt by a boulder that is not shot down (`UNVERIFIED` host stand-in).
pub const DEFAULT_BOULDER_IMPACT_DAMAGE: f32 = 28.0;

/// Default splash radius (uu) of a boulder impact (`UNVERIFIED` host stand-in).
pub const DEFAULT_BOULDER_BLAST_RADIUS_UU: f64 = 120.0;

/// Default target hit cylinder approximation radius (uu) for boulder collision checks (`UNVERIFIED`).
pub const DEFAULT_BOULDER_TARGET_HIT_RADIUS_UU: f64 = 52.0;

/// Default counterplay XP bonus awarded when a player shatters a boulder mid-air (`UNVERIFIED`).
pub const DEFAULT_BOULDER_SHOOTDOWN_BONUS_XP: u32 = 25;

/// Absolute safety flight timeout (seconds) for any boulder regardless of launch spec (`UNVERIFIED`).
pub const DEFAULT_BOULDER_MAX_FLIGHT_SEC: f64 = 6.0;

/// Per-step dt clamp (seconds) for boulder arc stepping (`UNVERIFIED` host safety bound).
pub const MAX_BOULDER_DT_SEC: f64 = 0.25;

/// Symbolic tag emitted on mid-air boulder shatter events (`UNVERIFIED` clean-room identifier).
pub const BOULDER_MIDAIR_SHATTER_TAG: &str = "boulder_midair_shatter";

/// Surface composition of a thrown Bullymong projectile (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BoulderMaterial {
    Ice,
    Rubble,
}

/// Lifecycle state of a tracked thrown boulder (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BoulderFlightState {
    InFlight,
    ShatteredMidAir,
    Impacted,
    Expired,
}

/// Launch parameters for a tracked parabolic Bullymong boulder (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoulderSpawnSpec {
    pub attacker_id: u64,
    pub material: BoulderMaterial,
    pub start_pos: [f64; 3],
    pub initial_velocity: [f64; 3],
    pub gravity_uu_s2: f64,
    pub flight_time_sec: f64,
    pub hitbox_radius_uu: f64,
    pub hp: f32,
    pub impact_damage: f32,
    pub blast_radius_uu: f64,
}

impl BoulderSpawnSpec {
    /// Builds a spawn spec from an existing [`EnemyProjectileShot`] when `shot.is_ballistic` is true.
    /// Returns `None` for non-ballistic shots or non-finite inputs (`UNVERIFIED` host stand-in).
    pub fn from_projectile_shot(shot: &EnemyProjectileShot, material: BoulderMaterial) -> Option<Self> {
        if !shot.is_ballistic {
            return None;
        }
        let start_pos = [
            f64::from(shot.origin[0]),
            f64::from(shot.origin[1]),
            f64::from(shot.origin[2]),
        ];
        let initial_velocity = [
            f64::from(shot.initial_velocity[0]),
            f64::from(shot.initial_velocity[1]),
            f64::from(shot.initial_velocity[2]),
        ];
        let gravity_uu_s2 = f64::from(shot.gravity_uu_s2);
        let flight_time_sec = f64::from(shot.flight_time_sec);
        let blast_radius_uu = if shot.blast_radius_uu > 0.0 && shot.blast_radius_uu.is_finite() {
            f64::from(shot.blast_radius_uu)
        } else {
            DEFAULT_BOULDER_BLAST_RADIUS_UU
        };
        if !is_finite_v3(start_pos)
            || !is_finite_v3(initial_velocity)
            || !gravity_uu_s2.is_finite()
            || gravity_uu_s2 < 0.0
            || !flight_time_sec.is_finite()
            || flight_time_sec <= 0.0
            || !shot.damage.is_finite()
            || shot.damage < 0.0
        {
            return None;
        }
        Some(Self {
            attacker_id: shot.attacker_id,
            material,
            start_pos,
            initial_velocity,
            gravity_uu_s2,
            flight_time_sec,
            hitbox_radius_uu: DEFAULT_BOULDER_HITBOX_RADIUS_UU,
            hp: DEFAULT_BOULDER_HP,
            impact_damage: shot.damage,
            blast_radius_uu,
        })
    }
}

/// Active parabolic boulder state tracked by [`BullymongProjectileCounterplay`] (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct BullymongBoulder {
    pub id: u64,
    pub attacker_id: u64,
    pub material: BoulderMaterial,
    pub start_pos: [f64; 3],
    pub position: [f64; 3],
    pub initial_velocity: [f64; 3],
    pub velocity: [f64; 3],
    pub gravity_uu_s2: f64,
    pub elapsed_sec: f64,
    pub flight_time_sec: f64,
    pub hitbox_radius_uu: f64,
    pub hp: f32,
    pub max_hp: f32,
    pub impact_damage: f32,
    pub blast_radius_uu: f64,
    pub state: BoulderFlightState,
}

impl BullymongBoulder {
    pub fn is_active(&self) -> bool {
        self.state == BoulderFlightState::InFlight
    }
}

/// Counterplay bonus event emitted when a boulder is shattered mid-air (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct BoulderShatterEvent {
    pub boulder_id: u64,
    pub attacker_id: u64,
    pub material: BoulderMaterial,
    pub shatter_pos: [f64; 3],
    pub damage_cancelled: f32,
    pub bonus_xp: u32,
    pub counterplay_tag: &'static str,
}

/// Impact event emitted when an un-shattered boulder strikes the target or ground (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct BoulderImpactEvent {
    pub boulder_id: u64,
    pub attacker_id: u64,
    pub material: BoulderMaterial,
    pub impact_pos: [f64; 3],
    pub damage: f32,
    pub blast_radius_uu: f64,
    pub direct_target_hit: bool,
}

/// Per-tick output of [`BullymongProjectileCounterplay::step`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BoulderStepReport {
    pub impacts: Vec<BoulderImpactEvent>,
    pub expired_ids: Vec<u64>,
}

/// Tracks thrown Bullymong ice/rubble boulders along their ballistic arcs and resolves mid-air
/// shoot-down counterplay that cancels impact damage (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone)]
pub struct BullymongProjectileCounterplay {
    boulders: Vec<BullymongBoulder>,
    next_id: u64,
    max_active: usize,
    target_hit_radius_uu: f64,
    shootdown_bonus_xp: u32,
    total_shattered: u64,
    total_impacted: u64,
    total_rejected_cap: u64,
}

impl Default for BullymongProjectileCounterplay {
    fn default() -> Self {
        Self::new()
    }
}

impl BullymongProjectileCounterplay {
    pub fn new() -> Self {
        Self {
            boulders: Vec::new(),
            next_id: 1,
            max_active: MAX_ACTIVE_BOULDERS,
            target_hit_radius_uu: DEFAULT_BOULDER_TARGET_HIT_RADIUS_UU,
            shootdown_bonus_xp: DEFAULT_BOULDER_SHOOTDOWN_BONUS_XP,
            total_shattered: 0,
            total_impacted: 0,
            total_rejected_cap: 0,
        }
    }

    pub fn with_max_active(mut self, max_active: usize) -> Self {
        self.max_active = max_active.clamp(1, MAX_ACTIVE_BOULDERS);
        self
    }

    pub fn with_target_hit_radius_uu(mut self, radius_uu: f64) -> Self {
        self.target_hit_radius_uu = sanitize_pos(radius_uu, DEFAULT_BOULDER_TARGET_HIT_RADIUS_UU, 512.0);
        self
    }

    pub fn with_shootdown_bonus_xp(mut self, bonus_xp: u32) -> Self {
        self.shootdown_bonus_xp = bonus_xp;
        self
    }

    pub fn active_count(&self) -> usize {
        self.boulders.len()
    }

    pub fn active_boulders(&self) -> &[BullymongBoulder] {
        &self.boulders
    }

    pub fn get(&self, boulder_id: u64) -> Option<&BullymongBoulder> {
        self.boulders.iter().find(|b| b.id == boulder_id)
    }

    pub fn total_shattered(&self) -> u64 {
        self.total_shattered
    }

    pub fn total_impacted(&self) -> u64 {
        self.total_impacted
    }

    pub fn total_rejected_cap(&self) -> u64 {
        self.total_rejected_cap
    }

    pub fn clear(&mut self) {
        self.boulders.clear();
    }

    /// Registers a new ballistic boulder if `spec` is finite/valid and under [`Self::max_active`].
    pub fn spawn_boulder(&mut self, spec: BoulderSpawnSpec) -> Option<u64> {
        if self.boulders.len() >= self.max_active {
            self.total_rejected_cap = self.total_rejected_cap.saturating_add(1);
            return None;
        }
        if !is_finite_v3(spec.start_pos)
            || !is_finite_v3(spec.initial_velocity)
            || !spec.gravity_uu_s2.is_finite()
            || spec.gravity_uu_s2 < 0.0
            || !spec.flight_time_sec.is_finite()
            || spec.flight_time_sec <= 0.0
            || !spec.hitbox_radius_uu.is_finite()
            || spec.hitbox_radius_uu <= 0.0
            || !spec.hp.is_finite()
            || spec.hp <= 0.0
            || !spec.impact_damage.is_finite()
            || spec.impact_damage < 0.0
            || !spec.blast_radius_uu.is_finite()
            || spec.blast_radius_uu < 0.0
        {
            return None;
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let boulder = BullymongBoulder {
            id,
            attacker_id: spec.attacker_id,
            material: spec.material,
            start_pos: spec.start_pos,
            position: spec.start_pos,
            initial_velocity: spec.initial_velocity,
            velocity: spec.initial_velocity,
            gravity_uu_s2: spec.gravity_uu_s2,
            elapsed_sec: 0.0,
            flight_time_sec: spec.flight_time_sec.min(DEFAULT_BOULDER_MAX_FLIGHT_SEC),
            hitbox_radius_uu: spec.hitbox_radius_uu.min(256.0),
            hp: spec.hp,
            max_hp: spec.hp,
            impact_damage: spec.impact_damage,
            blast_radius_uu: spec.blast_radius_uu.min(1024.0),
            state: BoulderFlightState::InFlight,
        };
        self.boulders.push(boulder);
        Some(id)
    }

    /// Convenience wrapper over [`BoulderSpawnSpec::from_projectile_shot`] + [`Self::spawn_boulder`].
    pub fn spawn_from_projectile_shot(
        &mut self,
        shot: &EnemyProjectileShot,
        material: BoulderMaterial,
    ) -> Option<u64> {
        let spec = BoulderSpawnSpec::from_projectile_shot(shot, material)?;
        self.spawn_boulder(spec)
    }

    /// Applies direct weapon damage to an active boulder by ID. When HP reaches zero, removes the
    /// boulder immediately (cancelling future impact damage) and returns a [`BoulderShatterEvent`].
    pub fn damage_boulder(&mut self, boulder_id: u64, damage: f32) -> Option<BoulderShatterEvent> {
        if !damage.is_finite() || damage <= 0.0 {
            return None;
        }
        let idx = self
            .boulders
            .iter()
            .position(|b| b.id == boulder_id && b.is_active())?;
        let new_hp = self.boulders[idx].hp - damage;
        if new_hp.is_finite() && new_hp > 0.0 {
            self.boulders[idx].hp = new_hp;
            return None;
        }
        let mut shattered = self.boulders.swap_remove(idx);
        let damage_cancelled = shattered.impact_damage;
        shattered.hp = 0.0;
        shattered.impact_damage = 0.0;
        shattered.state = BoulderFlightState::ShatteredMidAir;
        self.total_shattered = self.total_shattered.saturating_add(1);
        Some(BoulderShatterEvent {
            boulder_id: shattered.id,
            attacker_id: shattered.attacker_id,
            material: shattered.material,
            shatter_pos: shattered.position,
            damage_cancelled,
            bonus_xp: self.shootdown_bonus_xp,
            counterplay_tag: BOULDER_MIDAIR_SHATTER_TAG,
        })
    }

    /// Ray-sphere shoot-down test against all active boulders within `[0.0, max_range_uu]`.
    /// Damages the closest intersected boulder and returns a [`BoulderShatterEvent`] if shattered.
    pub fn try_shoot_boulder(
        &mut self,
        ray_origin: [f64; 3],
        ray_dir: [f64; 3],
        max_range_uu: f64,
        damage: f32,
    ) -> Option<BoulderShatterEvent> {
        if !is_finite_v3(ray_origin)
            || !is_finite_v3(ray_dir)
            || !max_range_uu.is_finite()
            || max_range_uu <= 0.0
            || !damage.is_finite()
            || damage <= 0.0
        {
            return None;
        }
        let dir_sq = ray_dir[0] * ray_dir[0] + ray_dir[1] * ray_dir[1] + ray_dir[2] * ray_dir[2];
        if !dir_sq.is_finite() || dir_sq <= 1e-12 {
            return None;
        }
        let inv_len = 1.0 / sqrt_f64(dir_sq);
        let dir = [ray_dir[0] * inv_len, ray_dir[1] * inv_len, ray_dir[2] * inv_len];

        let mut closest: Option<(f64, u64)> = None;
        for b in &self.boulders {
            if !b.is_active() {
                continue;
            }
            if let Some(t) = ray_sphere_hit_t(ray_origin, dir, b.position, b.hitbox_radius_uu, max_range_uu)
                && closest.is_none_or(|(best_t, _)| t < best_t)
            {
                closest = Some((t, b.id));
            }
        }
        let (_, hit_id) = closest?;
        self.damage_boulder(hit_id, damage)
    }

    /// Advances all active boulders analytically along their parabolic arcs by sanitized `dt_sec`.
    /// Shattered boulders have already been removed and never emit impact damage.
    pub fn step(
        &mut self,
        dt_sec: f64,
        target_pos: Option<[f64; 3]>,
        ground_z: Option<f64>,
    ) -> BoulderStepReport {
        let mut report = BoulderStepReport::default();
        let dt = sanitize_dt(dt_sec, MAX_BOULDER_DT_SEC);
        if dt <= 0.0 {
            return report;
        }
        let target = target_pos.filter(|p| is_finite_v3(*p));
        let floor_z = ground_z.filter(|z| z.is_finite());

        let mut surviving = Vec::with_capacity(self.boulders.len());
        for mut b in self.boulders.drain(..) {
            if !b.is_active() {
                continue;
            }
            let t = (b.elapsed_sec + dt).min(DEFAULT_BOULDER_MAX_FLIGHT_SEC);
            let px = b.start_pos[0] + b.initial_velocity[0] * t;
            let py = b.start_pos[1] + b.initial_velocity[1] * t;
            let pz = b.start_pos[2] + b.initial_velocity[2] * t - 0.5 * b.gravity_uu_s2 * t * t;
            let vz = b.initial_velocity[2] - b.gravity_uu_s2 * t;
            if !is_finite_v3([px, py, pz]) || !vz.is_finite() {
                report.expired_ids.push(b.id);
                continue;
            }
            b.elapsed_sec = t;
            b.position = [px, py, pz];
            b.velocity = [b.initial_velocity[0], b.initial_velocity[1], vz];

            let mut direct_hit = false;
            if let Some(tp) = target {
                let hit_r = b.hitbox_radius_uu + self.target_hit_radius_uu;
                let d2 = dist_3d_sq(b.position, tp);
                if d2.is_finite() && d2 <= hit_r * hit_r {
                    direct_hit = true;
                }
            }
            let hit_ground = floor_z.is_some_and(|fz| b.position[2] - b.hitbox_radius_uu <= fz);

            if direct_hit || hit_ground {
                let splash_hit = direct_hit
                    || target.is_some_and(|tp| {
                        let d2 = dist_3d_sq(b.position, tp);
                        d2.is_finite() && d2 <= b.blast_radius_uu * b.blast_radius_uu
                    });
                let emitted_damage = if splash_hit { b.impact_damage } else { 0.0 };
                let impact_pos = if let Some(fz) = floor_z
                    && !direct_hit
                    && b.position[2] - b.hitbox_radius_uu < fz
                {
                    [b.position[0], b.position[1], fz + b.hitbox_radius_uu]
                } else {
                    b.position
                };
                b.state = BoulderFlightState::Impacted;
                self.total_impacted = self.total_impacted.saturating_add(1);
                report.impacts.push(BoulderImpactEvent {
                    boulder_id: b.id,
                    attacker_id: b.attacker_id,
                    material: b.material,
                    impact_pos,
                    damage: emitted_damage,
                    blast_radius_uu: b.blast_radius_uu,
                    direct_target_hit: direct_hit,
                });
                continue;
            }

            if b.elapsed_sec >= b.flight_time_sec || b.elapsed_sec >= DEFAULT_BOULDER_MAX_FLIGHT_SEC {
                b.state = BoulderFlightState::Expired;
                report.expired_ids.push(b.id);
                continue;
            }

            surviving.push(b);
        }
        self.boulders = surviving;
        report
    }
}

/// Returns closest non-negative ray hit distance `t` in `[0.0, max_t]` against sphere `(center, radius)`.
fn ray_sphere_hit_t(
    origin: [f64; 3],
    unit_dir: [f64; 3],
    center: [f64; 3],
    radius: f64,
    max_t: f64,
) -> Option<f64> {
    let oc_x = origin[0] - center[0];
    let oc_y = origin[1] - center[1];
    let oc_z = origin[2] - center[2];
    let b = oc_x * unit_dir[0] + oc_y * unit_dir[1] + oc_z * unit_dir[2];
    let c = oc_x * oc_x + oc_y * oc_y + oc_z * oc_z - radius * radius;
    if !b.is_finite() || !c.is_finite() {
        return None;
    }
    if c <= 0.0 {
        return Some(0.0);
    }
    let disc = b * b - c;
    if !disc.is_finite() || disc < 0.0 {
        return None;
    }
    let sqrt_disc = sqrt_f64(disc);
    let t0 = -b - sqrt_disc;
    if t0.is_finite() && t0 >= 0.0 && t0 <= max_t {
        return Some(t0);
    }
    let t1 = -b + sqrt_disc;
    if t1.is_finite() && t1 >= 0.0 && t1 <= max_t {
        return Some(t1);
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------
// 2. Skag Pack Leap-Pounce Coordination & Den Emergence (UNVERIFIED host stand-in)
// ---------------------------------------------------------------------------------------------------------------

/// Maximum simultaneous Skag pack slots tracked around one target (`UNVERIFIED` host stand-in).
pub const MAX_SKAG_PACK_SLOTS: usize = 6;

/// Maximum Skags allowed to be mid-lunge simultaneously (`UNVERIFIED` host stand-in).
pub const MAX_SIMULTANEOUS_SKAG_LEAPS: usize = 2;

/// Minimum stagger gap (seconds) between successive Skag lunge launches (`UNVERIFIED` host stand-in).
pub const DEFAULT_SKAG_GLOBAL_LUNGE_STAGGER_SEC: f64 = 0.85;

/// Per-Skag cooldown (seconds) after completing a lunge-bite (`UNVERIFIED` host stand-in).
pub const DEFAULT_SKAG_LUNGE_COOLDOWN_SEC: f64 = 2.60;

/// Active leap-pounce duration (seconds) (`UNVERIFIED` host stand-in).
pub const DEFAULT_SKAG_LUNGE_DURATION_SEC: f64 = 0.65;

/// Mouth-opening telegraph duration (seconds) before wide-open crit window (`UNVERIFIED`).
pub const DEFAULT_SKAG_ROAR_OPEN_SEC: f64 = 0.25;

/// Wide-open mouth critical-spot exposure duration (seconds) (`UNVERIFIED` host stand-in).
pub const DEFAULT_SKAG_MOUTH_WIDE_OPEN_SEC: f64 = 0.70;

/// Mouth-closing recovery duration (seconds) after wide-open window (`UNVERIFIED` host stand-in).
pub const DEFAULT_SKAG_MOUTH_CLOSE_SEC: f64 = 0.20;

/// Critical damage multiplier when striking an open Skag mouth (`UNVERIFIED` host stand-in).
pub const DEFAULT_SKAG_MOUTH_CRIT_MULT: f32 = 2.5;

/// Partial critical multiplier during mouth opening/closing transition (`UNVERIFIED` host stand-in).
pub const DEFAULT_SKAG_MOUTH_TRANSITION_CRIT_MULT: f32 = 1.35;

/// Default radial standoff (uu) for fanned-out Skag pack slots around a target (`UNVERIFIED`).
pub const DEFAULT_SKAG_SLOT_RADIUS_UU: f64 = 185.0;

/// Default den-hole emergence invulnerability / ramp-in duration (seconds; `UNVERIFIED`).
pub const DEFAULT_SKAG_DEN_EMERGE_SEC: f64 = 1.10;

/// Per-step dt clamp (seconds) for Skag pack ticks (`UNVERIFIED` host safety bound).
pub const MAX_SKAG_DT_SEC: f64 = 0.25;

/// Size/rank classification for Ice_P / first-hour Skag pack members (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SkagTier {
    Pup,
    Adult,
    Alpha,
}

/// Mouth-open weak-spot window state during a Skag roar or lunge telegraph (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SkagMouthCritWindow {
    Closed,
    OpeningRoar,
    WideOpen,
    Closing,
}

impl SkagMouthCritWindow {
    /// True strictly when the mouth weak-spot is fully exposed for maximum crit damage (`UNVERIFIED`).
    pub const fn is_mouth_crit_open(self) -> bool {
        matches!(self, SkagMouthCritWindow::WideOpen)
    }

    /// Host stand-in crit multiplier associated with the mouth phase (`UNVERIFIED`).
    pub fn crit_multiplier(self, wide_open_mult: f32) -> f32 {
        let wide = if wide_open_mult.is_finite() && wide_open_mult >= 1.0 {
            wide_open_mult
        } else {
            DEFAULT_SKAG_MOUTH_CRIT_MULT
        };
        match self {
            SkagMouthCritWindow::Closed => 1.0,
            SkagMouthCritWindow::OpeningRoar | SkagMouthCritWindow::Closing => {
                DEFAULT_SKAG_MOUTH_TRANSITION_CRIT_MULT.min(wide)
            }
            SkagMouthCritWindow::WideOpen => wide,
        }
    }
}

/// Den-hole emergence lifecycle state for newly spawned Skag pups/adults (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SkagDenState {
    Emerging { remaining_sec: f64, total_sec: f64 },
    Active,
}

impl SkagDenState {
    /// True while the Skag is emerging from its den hole and shielded from damage (`UNVERIFIED`).
    pub const fn is_invulnerable(self) -> bool {
        matches!(self, SkagDenState::Emerging { .. })
    }

    /// Normalized emergence ramp-in progress in `0.0..=1.0` (`1.0` once fully active; `UNVERIFIED`).
    pub fn emergence_progress(self) -> f64 {
        match self {
            SkagDenState::Active => 1.0,
            SkagDenState::Emerging {
                remaining_sec,
                total_sec,
            } => {
                if !total_sec.is_finite() || total_sec <= 0.0 || !remaining_sec.is_finite() {
                    return 1.0;
                }
                (1.0 - (remaining_sec / total_sec)).clamp(0.0, 1.0)
            }
        }
    }
}

/// Per-Skag coordination state inside [`SkagPackCoordinator`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct SkagPackMember {
    pub id: u64,
    pub tier: SkagTier,
    pub slot_index: usize,
    pub slot_angle_rad: f64,
    pub den_state: SkagDenState,
    pub mouth_window: SkagMouthCritWindow,
    pub mouth_phase_timer_sec: f64,
    pub lunge_active: bool,
    pub lunge_remaining_sec: f64,
    pub lunge_cooldown_sec: f64,
}

impl SkagPackMember {
    pub const fn is_invulnerable(&self) -> bool {
        self.den_state.is_invulnerable()
    }

    pub fn emergence_progress(&self) -> f64 {
        self.den_state.emergence_progress()
    }

    pub const fn is_mouth_crit_open(&self) -> bool {
        self.mouth_window.is_mouth_crit_open()
    }
}

/// Token emitted when a Skag is granted a staggered leap-pounce slot (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct SkagLungeGrant {
    pub skag_id: u64,
    pub slot_index: usize,
    pub slot_angle_rad: f64,
    pub lunge_duration_sec: f64,
    pub mouth_window: SkagMouthCritWindow,
}

/// Bounded coordinator that fans Skag pack members into distinct surround slots, staggers
/// lunge-bites, exposes mouth-open crit windows, and gates den-hole emergence (`UNVERIFIED`).
#[derive(Debug, Clone)]
pub struct SkagPackCoordinator {
    members: Vec<SkagPackMember>,
    max_slots: usize,
    max_simultaneous_leaps: usize,
    global_lunge_stagger_sec: f64,
    global_lunge_cooldown_remaining_sec: f64,
    lunge_cooldown_sec: f64,
    lunge_duration_sec: f64,
    roar_open_sec: f64,
    mouth_wide_open_sec: f64,
    mouth_close_sec: f64,
    mouth_crit_mult: f32,
    slot_radius_uu: f64,
}

impl Default for SkagPackCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl SkagPackCoordinator {
    pub fn new() -> Self {
        Self {
            members: Vec::new(),
            max_slots: MAX_SKAG_PACK_SLOTS,
            max_simultaneous_leaps: MAX_SIMULTANEOUS_SKAG_LEAPS,
            global_lunge_stagger_sec: DEFAULT_SKAG_GLOBAL_LUNGE_STAGGER_SEC,
            global_lunge_cooldown_remaining_sec: 0.0,
            lunge_cooldown_sec: DEFAULT_SKAG_LUNGE_COOLDOWN_SEC,
            lunge_duration_sec: DEFAULT_SKAG_LUNGE_DURATION_SEC,
            roar_open_sec: DEFAULT_SKAG_ROAR_OPEN_SEC,
            mouth_wide_open_sec: DEFAULT_SKAG_MOUTH_WIDE_OPEN_SEC,
            mouth_close_sec: DEFAULT_SKAG_MOUTH_CLOSE_SEC,
            mouth_crit_mult: DEFAULT_SKAG_MOUTH_CRIT_MULT,
            slot_radius_uu: DEFAULT_SKAG_SLOT_RADIUS_UU,
        }
    }

    pub fn with_max_slots(mut self, max_slots: usize) -> Self {
        self.max_slots = max_slots.clamp(1, MAX_SKAG_PACK_SLOTS);
        self
    }

    pub fn with_max_simultaneous_leaps(mut self, max_leaps: usize) -> Self {
        self.max_simultaneous_leaps = max_leaps.clamp(1, self.max_slots);
        self
    }

    pub fn with_global_lunge_stagger_sec(mut self, stagger_sec: f64) -> Self {
        self.global_lunge_stagger_sec =
            sanitize_non_neg(stagger_sec, DEFAULT_SKAG_GLOBAL_LUNGE_STAGGER_SEC, 15.0);
        self
    }

    pub fn with_lunge_cooldown_sec(mut self, cooldown_sec: f64) -> Self {
        self.lunge_cooldown_sec = sanitize_pos(cooldown_sec, DEFAULT_SKAG_LUNGE_COOLDOWN_SEC, 30.0);
        self
    }

    pub fn with_lunge_duration_sec(mut self, duration_sec: f64) -> Self {
        self.lunge_duration_sec = sanitize_pos(duration_sec, DEFAULT_SKAG_LUNGE_DURATION_SEC, 5.0);
        self
    }

    pub fn with_slot_radius_uu(mut self, radius_uu: f64) -> Self {
        self.slot_radius_uu = sanitize_pos(radius_uu, DEFAULT_SKAG_SLOT_RADIUS_UU, 1200.0);
        self
    }

    pub fn with_mouth_crit_mult(mut self, mult: f32) -> Self {
        self.mouth_crit_mult = if mult.is_finite() && mult >= 1.0 {
            mult.min(10.0)
        } else {
            DEFAULT_SKAG_MOUTH_CRIT_MULT
        };
        self
    }

    pub fn members(&self) -> &[SkagPackMember] {
        &self.members
    }

    pub fn member(&self, id: u64) -> Option<&SkagPackMember> {
        self.members.iter().find(|m| m.id == id)
    }

    pub fn active_lunge_count(&self) -> usize {
        self.members.iter().filter(|m| m.lunge_active).count()
    }

    pub fn global_lunge_cooldown_remaining_sec(&self) -> f64 {
        self.global_lunge_cooldown_remaining_sec
    }

    /// Registers a Skag into the lowest unoccupied pack slot (`0..max_slots`).
    /// Pass `emerge_duration_sec > 0.0` for den-hole spawn invulnerability + ramp-in.
    pub fn register_skag(&mut self, id: u64, tier: SkagTier, emerge_duration_sec: f64) -> Option<usize> {
        if let Some(existing) = self.members.iter().find(|m| m.id == id) {
            return Some(existing.slot_index);
        }
        if self.members.len() >= self.max_slots {
            return None;
        }
        let slot_index = (0..self.max_slots)
            .find(|slot| self.members.iter().all(|m| m.slot_index != *slot))?;
        let slot_angle_rad = (slot_index as f64) * (std::f64::consts::TAU / (self.max_slots as f64));
        let den_state = if emerge_duration_sec.is_finite() && emerge_duration_sec > 0.0 {
            let clamped = emerge_duration_sec.min(10.0);
            SkagDenState::Emerging {
                remaining_sec: clamped,
                total_sec: clamped,
            }
        } else {
            SkagDenState::Active
        };
        self.members.push(SkagPackMember {
            id,
            tier,
            slot_index,
            slot_angle_rad,
            den_state,
            mouth_window: SkagMouthCritWindow::Closed,
            mouth_phase_timer_sec: 0.0,
            lunge_active: false,
            lunge_remaining_sec: 0.0,
            lunge_cooldown_sec: 0.0,
        });
        Some(slot_index)
    }

    pub fn unregister_skag(&mut self, id: u64) -> bool {
        if let Some(idx) = self.members.iter().position(|m| m.id == id) {
            self.members.swap_remove(idx);
            true
        } else {
            false
        }
    }

    /// Computes the fanned-out surround slot world position around `target_pos` (`UNVERIFIED`).
    pub fn slot_world_position(
        &self,
        id: u64,
        target_pos: [f64; 3],
        base_yaw_rad: f64,
    ) -> Option<[f64; 3]> {
        if !is_finite_v3(target_pos) || !base_yaw_rad.is_finite() {
            return None;
        }
        let member = self.member(id)?;
        let ang = base_yaw_rad + member.slot_angle_rad;
        let x = target_pos[0] + cos_f64(ang) * self.slot_radius_uu;
        let y = target_pos[1] + sin_f64(ang) * self.slot_radius_uu;
        let pos = [x, y, target_pos[2]];
        is_finite_v3(pos).then_some(pos)
    }

    pub fn can_lunge(&self, id: u64) -> bool {
        if self.global_lunge_cooldown_remaining_sec > 0.0
            || self.active_lunge_count() >= self.max_simultaneous_leaps
        {
            return false;
        }
        self.member(id).is_some_and(|m| {
            matches!(m.den_state, SkagDenState::Active)
                && !m.lunge_active
                && m.lunge_cooldown_sec <= 0.0
        })
    }

    /// Requests a staggered leap-pounce token for `id`, opening its mouth crit telegraph window.
    pub fn request_lunge(&mut self, id: u64) -> Option<SkagLungeGrant> {
        if !self.can_lunge(id) {
            return None;
        }
        let idx = self.members.iter().position(|m| m.id == id)?;
        let lunge_dur = self.lunge_duration_sec;
        let stagger = self.global_lunge_stagger_sec;
        let open_sec = self.roar_open_sec;
        let member = &mut self.members[idx];
        member.lunge_active = true;
        member.lunge_remaining_sec = lunge_dur;
        member.mouth_window = SkagMouthCritWindow::OpeningRoar;
        member.mouth_phase_timer_sec = open_sec;
        self.global_lunge_cooldown_remaining_sec = stagger;
        Some(SkagLungeGrant {
            skag_id: member.id,
            slot_index: member.slot_index,
            slot_angle_rad: member.slot_angle_rad,
            lunge_duration_sec: lunge_dur,
            mouth_window: member.mouth_window,
        })
    }

    /// Starts a charge/roar mouth-open critical-spot window if the Skag is active and closed.
    pub fn trigger_roar(&mut self, id: u64) -> bool {
        let open_sec = self.roar_open_sec;
        let Some(member) = self.members.iter_mut().find(|m| m.id == id) else {
            return false;
        };
        if !matches!(member.den_state, SkagDenState::Active)
            || member.mouth_window != SkagMouthCritWindow::Closed
        {
            return false;
        }
        member.mouth_window = SkagMouthCritWindow::OpeningRoar;
        member.mouth_phase_timer_sec = open_sec;
        true
    }

    pub fn is_invulnerable(&self, id: u64) -> bool {
        self.member(id).is_some_and(SkagPackMember::is_invulnerable)
    }

    pub fn mouth_crit_multiplier(&self, id: u64) -> f32 {
        self.member(id).map_or(1.0, |m| m.mouth_window.crit_multiplier(self.mouth_crit_mult))
    }

    /// Advances pack cooldowns, den-hole emergence timers, lunges, and mouth crit windows.
    pub fn step(&mut self, dt_sec: f64) {
        let dt = sanitize_dt(dt_sec, MAX_SKAG_DT_SEC);
        if dt <= 0.0 {
            return;
        }
        self.global_lunge_cooldown_remaining_sec =
            (self.global_lunge_cooldown_remaining_sec - dt).max(0.0);

        let lunge_cd = self.lunge_cooldown_sec;
        let wide_sec = self.mouth_wide_open_sec;
        let close_sec = self.mouth_close_sec;

        for m in &mut self.members {
            if let SkagDenState::Emerging {
                remaining_sec,
                total_sec,
            } = m.den_state
            {
                let next = remaining_sec - dt;
                if !next.is_finite() || next <= 0.0 {
                    m.den_state = SkagDenState::Active;
                } else {
                    m.den_state = SkagDenState::Emerging {
                        remaining_sec: next,
                        total_sec,
                    };
                }
            }

            if m.lunge_cooldown_sec > 0.0 {
                m.lunge_cooldown_sec = (m.lunge_cooldown_sec - dt).max(0.0);
            }

            if m.lunge_active {
                m.lunge_remaining_sec -= dt;
                if !m.lunge_remaining_sec.is_finite() || m.lunge_remaining_sec <= 0.0 {
                    m.lunge_active = false;
                    m.lunge_remaining_sec = 0.0;
                    m.lunge_cooldown_sec = lunge_cd;
                }
            }

            if m.mouth_window != SkagMouthCritWindow::Closed {
                m.mouth_phase_timer_sec -= dt;
                if !m.mouth_phase_timer_sec.is_finite() || m.mouth_phase_timer_sec <= 0.0 {
                    match m.mouth_window {
                        SkagMouthCritWindow::OpeningRoar => {
                            m.mouth_window = SkagMouthCritWindow::WideOpen;
                            m.mouth_phase_timer_sec = wide_sec;
                        }
                        SkagMouthCritWindow::WideOpen => {
                            m.mouth_window = SkagMouthCritWindow::Closing;
                            m.mouth_phase_timer_sec = close_sec;
                        }
                        SkagMouthCritWindow::Closing => {
                            m.mouth_window = SkagMouthCritWindow::Closed;
                            m.mouth_phase_timer_sec = 0.0;
                        }
                        SkagMouthCritWindow::Closed => {}
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 3. Southern Shelf Vertical Cover / Peek-Fire & Flank Selector (UNVERIFIED host stand-in)
// ---------------------------------------------------------------------------------------------------------------

/// Maximum cover candidate points held by one [`SquadCoverFlankPlanner`] (`UNVERIFIED`).
pub const MAX_COVER_CANDIDATES: usize = 32;

/// Default total bounded flank slots (`Left`, `Right`, `Rear`) per squad (`UNVERIFIED`).
pub const MAX_FLANK_SLOTS_TOTAL: usize = 4;

/// Default cap on flank slots assigned to the same side (`Left`/`Right`/`Rear`; `UNVERIFIED`).
pub const MAX_FLANK_SLOTS_PER_SIDE: usize = 2;

/// Default peek-fire cadence durations in seconds (`UNVERIFIED` host stand-in).
pub const DEFAULT_PEEK_HIDDEN_SEC: f64 = 1.60;
pub const DEFAULT_PEEK_RISE_SEC: f64 = 0.35;
pub const DEFAULT_PEEK_FIRE_SEC: f64 = 1.40;
pub const DEFAULT_PEEK_DUCK_SEC: f64 = 0.30;

/// Elevation advantage cap (uu) scored positively for roofs/stairs/catwalks (`UNVERIFIED`).
pub const DEFAULT_COVER_ELEVATION_BONUS_CAP_UU: f64 = 320.0;

/// Maximum vertical delta (uu) from an agent's current position considered reachable (`UNVERIFIED`).
pub const DEFAULT_COVER_MAX_VERTICAL_REACH_UU: f64 = 480.0;

/// Per-step dt clamp (seconds) for peek-fire timers (`UNVERIFIED` host safety bound).
pub const MAX_PEEK_DT_SEC: f64 = 0.25;

/// Tactical role governing preferred engagement distance, elevation, and cover protection (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SquadRole {
    MarauderRanged,
    PsychoFlanker,
    CatwalkSniper,
}

/// Geometry category for Southern Shelf cover points (Liar's Berg / Flynt's ship; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CoverSurfaceKind {
    LowCrate,
    StairsLanding,
    RoofLedge,
    ShipCatwalk,
}

/// Relative quadrant around the target used to distribute squads instead of conga-lining (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FlankSide {
    Center,
    Left,
    Right,
    Rear,
}

impl FlankSide {
    pub const fn is_flank(self) -> bool {
        !matches!(self, FlankSide::Center)
    }
}

/// Deterministic peek-fire cadence state (`Hidden -> Peeking -> Firing -> Ducking -> Hidden`; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PeekFirePhase {
    Hidden,
    Peeking,
    Firing,
    Ducking,
}

impl PeekFirePhase {
    pub const fn is_exposed(self) -> bool {
        matches!(self, PeekFirePhase::Peeking | PeekFirePhase::Firing)
    }

    pub const fn can_fire(self) -> bool {
        matches!(self, PeekFirePhase::Firing)
    }
}

/// Configurable durations for [`PeekFireController`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PeekFireConfig {
    pub hidden_sec: f64,
    pub peeking_sec: f64,
    pub firing_sec: f64,
    pub ducking_sec: f64,
}

impl Default for PeekFireConfig {
    fn default() -> Self {
        Self {
            hidden_sec: DEFAULT_PEEK_HIDDEN_SEC,
            peeking_sec: DEFAULT_PEEK_RISE_SEC,
            firing_sec: DEFAULT_PEEK_FIRE_SEC,
            ducking_sec: DEFAULT_PEEK_DUCK_SEC,
        }
    }
}

impl PeekFireConfig {
    pub fn sanitized(self) -> Self {
        Self {
            hidden_sec: sanitize_pos(self.hidden_sec, DEFAULT_PEEK_HIDDEN_SEC, 30.0),
            peeking_sec: sanitize_pos(self.peeking_sec, DEFAULT_PEEK_RISE_SEC, 10.0),
            firing_sec: sanitize_pos(self.firing_sec, DEFAULT_PEEK_FIRE_SEC, 20.0),
            ducking_sec: sanitize_pos(self.ducking_sec, DEFAULT_PEEK_DUCK_SEC, 10.0),
        }
    }

    fn duration_of(self, phase: PeekFirePhase) -> f64 {
        let s = self.sanitized();
        match phase {
            PeekFirePhase::Hidden => s.hidden_sec,
            PeekFirePhase::Peeking => s.peeking_sec,
            PeekFirePhase::Firing => s.firing_sec,
            PeekFirePhase::Ducking => s.ducking_sec,
        }
    }
}

/// Stateful peek-fire rhythm controller for ranged Marauders / catwalk shooters (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PeekFireController {
    phase: PeekFirePhase,
    phase_remaining_sec: f64,
    config: PeekFireConfig,
    cycles_completed: u32,
}

impl Default for PeekFireController {
    fn default() -> Self {
        Self::new(PeekFireConfig::default())
    }
}

impl PeekFireController {
    pub fn new(config: PeekFireConfig) -> Self {
        Self::with_phase(PeekFirePhase::Hidden, config)
    }

    pub fn with_phase(phase: PeekFirePhase, config: PeekFireConfig) -> Self {
        let cfg = config.sanitized();
        Self {
            phase,
            phase_remaining_sec: cfg.duration_of(phase),
            config: cfg,
            cycles_completed: 0,
        }
    }

    pub const fn phase(&self) -> PeekFirePhase {
        self.phase
    }

    pub const fn is_exposed(&self) -> bool {
        self.phase.is_exposed()
    }

    pub const fn can_fire(&self) -> bool {
        self.phase.can_fire()
    }

    pub const fn cycles_completed(&self) -> u32 {
        self.cycles_completed
    }

    /// Forces immediate ducking back into cover (e.g. heavy suppression or magazine empty).
    pub fn force_duck(&mut self) {
        if self.phase != PeekFirePhase::Hidden {
            self.phase = PeekFirePhase::Ducking;
            self.phase_remaining_sec = self.config.duration_of(PeekFirePhase::Ducking);
        }
    }

    /// Advances the peek-fire state machine by sanitized `dt_sec`.
    pub fn step(&mut self, dt_sec: f64) -> PeekFirePhase {
        let dt = sanitize_dt(dt_sec, MAX_PEEK_DT_SEC);
        if dt <= 0.0 {
            return self.phase;
        }
        self.phase_remaining_sec -= dt;
        if !self.phase_remaining_sec.is_finite() || self.phase_remaining_sec <= 0.0 {
            let next = match self.phase {
                PeekFirePhase::Hidden => PeekFirePhase::Peeking,
                PeekFirePhase::Peeking => PeekFirePhase::Firing,
                PeekFirePhase::Firing => PeekFirePhase::Ducking,
                PeekFirePhase::Ducking => {
                    self.cycles_completed = self.cycles_completed.saturating_add(1);
                    PeekFirePhase::Hidden
                }
            };
            self.phase = next;
            self.phase_remaining_sec = self.config.duration_of(next);
        }
        self.phase
    }
}

/// One vertical-aware cover candidate point (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverPoint {
    pub id: u32,
    pub position: [f64; 3],
    pub surface: CoverSurfaceKind,
    pub blocks_target_los: bool,
    pub cover_height_uu: f64,
}

/// Score components explaining why a cover point was chosen (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverScoreBreakdown {
    pub cover_id: u32,
    pub flank_side: FlankSide,
    pub elevation_score: f64,
    pub distance_score: f64,
    pub protection_score: f64,
    pub flank_bonus: f64,
    pub crowding_penalty: f64,
    pub total_score: f64,
}

/// Active cover / flank slot assigned to one squad member (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlankAssignment {
    pub agent_id: u64,
    pub cover_id: u32,
    pub position: [f64; 3],
    pub flank_side: FlankSide,
    pub score: CoverScoreBreakdown,
}

/// Elevation-aware cover & bounded flank-slot planner for Southern Shelf squads (`UNVERIFIED`).
#[derive(Debug, Clone)]
pub struct SquadCoverFlankPlanner {
    candidates: Vec<CoverPoint>,
    assignments: Vec<FlankAssignment>,
    max_flank_slots: usize,
    max_per_side: usize,
    max_vertical_reach_uu: f64,
}

impl Default for SquadCoverFlankPlanner {
    fn default() -> Self {
        Self::new()
    }
}

impl SquadCoverFlankPlanner {
    pub fn new() -> Self {
        Self {
            candidates: Vec::new(),
            assignments: Vec::new(),
            max_flank_slots: MAX_FLANK_SLOTS_TOTAL,
            max_per_side: MAX_FLANK_SLOTS_PER_SIDE,
            max_vertical_reach_uu: DEFAULT_COVER_MAX_VERTICAL_REACH_UU,
        }
    }

    pub fn with_max_flank_slots(mut self, max_slots: usize) -> Self {
        self.max_flank_slots = max_slots.clamp(1, 16);
        self
    }

    pub fn with_max_per_side(mut self, max_per_side: usize) -> Self {
        self.max_per_side = max_per_side.clamp(1, 8);
        self
    }

    pub fn with_max_vertical_reach_uu(mut self, reach_uu: f64) -> Self {
        self.max_vertical_reach_uu =
            sanitize_pos(reach_uu, DEFAULT_COVER_MAX_VERTICAL_REACH_UU, 2400.0);
        self
    }

    pub fn add_cover_point(&mut self, point: CoverPoint) -> bool {
        if !is_finite_v3(point.position)
            || !point.cover_height_uu.is_finite()
            || point.cover_height_uu < 0.0
        {
            return false;
        }
        if let Some(existing) = self.candidates.iter_mut().find(|c| c.id == point.id) {
            *existing = point;
            return true;
        }
        if self.candidates.len() >= MAX_COVER_CANDIDATES {
            return false;
        }
        self.candidates.push(point);
        true
    }

    pub fn cover_points(&self) -> &[CoverPoint] {
        &self.candidates
    }

    pub fn assignments(&self) -> &[FlankAssignment] {
        &self.assignments
    }

    pub fn assignment_of(&self, agent_id: u64) -> Option<&FlankAssignment> {
        self.assignments.iter().find(|a| a.agent_id == agent_id)
    }

    pub fn release_agent(&mut self, agent_id: u64) -> bool {
        if let Some(idx) = self.assignments.iter().position(|a| a.agent_id == agent_id) {
            self.assignments.swap_remove(idx);
            true
        } else {
            false
        }
    }

    pub fn clear_assignments(&mut self) {
        self.assignments.clear();
    }

    pub fn active_flank_count(&self) -> usize {
        self.assignments.iter().filter(|a| a.flank_side.is_flank()).count()
    }

    pub fn count_on_side(&self, side: FlankSide) -> usize {
        self.assignments.iter().filter(|a| a.flank_side == side).count()
    }

    /// Classifies `cover_pos` relative to `target_pos` and target forward vector `(fx, fy)`.
    pub fn classify_flank_side(
        cover_pos: [f64; 3],
        target_pos: [f64; 3],
        target_forward_xy: [f64; 2],
    ) -> FlankSide {
        let vx = cover_pos[0] - target_pos[0];
        let vy = cover_pos[1] - target_pos[1];
        let v_sq = vx * vx + vy * vy;
        let f_sq = target_forward_xy[0] * target_forward_xy[0]
            + target_forward_xy[1] * target_forward_xy[1];
        if !v_sq.is_finite() || v_sq <= 1e-9 || !f_sq.is_finite() || f_sq <= 1e-9 {
            return FlankSide::Center;
        }
        let inv_v = 1.0 / sqrt_f64(v_sq);
        let inv_f = 1.0 / sqrt_f64(f_sq);
        let ux = vx * inv_v;
        let uy = vy * inv_v;
        let fx = target_forward_xy[0] * inv_f;
        let fy = target_forward_xy[1] * inv_f;

        let dot = ux * fx + uy * fy;
        let cross_z = fx * uy - fy * ux; // >0 is left of forward in Z-up RH coordinates
        if dot >= 0.5 {
            FlankSide::Center
        } else if dot <= -0.5 {
            FlankSide::Rear
        } else if cross_z >= 0.0 {
            FlankSide::Left
        } else {
            FlankSide::Right
        }
    }

    /// Scores one candidate cover point for `agent_pos` engaging `target_pos`.
    /// Returns `None` on non-finite inputs or unreachable vertical deltas (`UNVERIFIED`).
    pub fn score_cover_point(
        &self,
        point: &CoverPoint,
        agent_pos: [f64; 3],
        target_pos: [f64; 3],
        target_forward_xy: [f64; 2],
        role: SquadRole,
    ) -> Option<CoverScoreBreakdown> {
        if !is_finite_v3(point.position)
            || !is_finite_v3(agent_pos)
            || !is_finite_v3(target_pos)
            || !target_forward_xy[0].is_finite()
            || !target_forward_xy[1].is_finite()
        {
            return None;
        }
        let agent_dz = (point.position[2] - agent_pos[2]).abs();
        if !agent_dz.is_finite() || agent_dz > self.max_vertical_reach_uu {
            return None;
        }

        let flank_side = Self::classify_flank_side(point.position, target_pos, target_forward_xy);

        // Elevation advantage score (stairs landings, roofs, Flynt's ship catwalks).
        let raw_elev = (point.position[2] - target_pos[2])
            .clamp(-DEFAULT_COVER_ELEVATION_BONUS_CAP_UU, DEFAULT_COVER_ELEVATION_BONUS_CAP_UU);
        let elev_norm = raw_elev / DEFAULT_COVER_ELEVATION_BONUS_CAP_UU;
        let surface_bonus = match (role, point.surface) {
            (SquadRole::CatwalkSniper, CoverSurfaceKind::ShipCatwalk | CoverSurfaceKind::RoofLedge) => 12.0,
            (SquadRole::MarauderRanged, CoverSurfaceKind::StairsLanding | CoverSurfaceKind::RoofLedge | CoverSurfaceKind::ShipCatwalk) => 8.0,
            (SquadRole::PsychoFlanker, CoverSurfaceKind::LowCrate | CoverSurfaceKind::StairsLanding) => 3.0,
            _ => 0.0,
        };
        let elevation_score = match role {
            SquadRole::CatwalkSniper => elev_norm * 40.0 + surface_bonus,
            SquadRole::MarauderRanged => elev_norm * 28.0 + surface_bonus,
            SquadRole::PsychoFlanker => elev_norm * 8.0 + surface_bonus,
        };

        // Preferred engagement distance band score.
        let dist_to_target = dist_xy_f64(point.position, target_pos);
        let (ideal_dist, spread) = match role {
            SquadRole::MarauderRanged => (650.0, 450.0),
            SquadRole::PsychoFlanker => (260.0, 320.0),
            SquadRole::CatwalkSniper => (1050.0, 600.0),
        };
        let dist_err = ((dist_to_target - ideal_dist).abs() / spread).clamp(0.0, 2.0);
        let distance_score = (1.0 - dist_err) * 30.0;

        // Cover LOS protection bonus.
        let protection_score = if point.blocks_target_los {
            match role {
                SquadRole::MarauderRanged => 25.0,
                SquadRole::CatwalkSniper => 20.0,
                SquadRole::PsychoFlanker => 6.0,
            }
        } else {
            0.0
        };

        // Flank distribution bonus (discourages conga-lining down one lane).
        let side_count = self.count_on_side(flank_side);
        let flank_bonus = if flank_side.is_flank() {
            if side_count < self.max_per_side {
                match role {
                    SquadRole::PsychoFlanker => 26.0 - (side_count as f64) * 8.0,
                    SquadRole::MarauderRanged | SquadRole::CatwalkSniper => {
                        18.0 - (side_count as f64) * 6.0
                    }
                }
            } else {
                -25.0
            }
        } else {
            4.0 - (side_count as f64) * 4.0
        };

        let occupied = self.assignments.iter().any(|a| a.cover_id == point.id);
        let crowding_penalty = if occupied { 100.0 } else { 0.0 };

        let total_score =
            elevation_score + distance_score + protection_score + flank_bonus - crowding_penalty;
        if !total_score.is_finite() {
            return None;
        }
        Some(CoverScoreBreakdown {
            cover_id: point.id,
            flank_side,
            elevation_score,
            distance_score,
            protection_score,
            flank_bonus,
            crowding_penalty,
            total_score,
        })
    }

    /// Assigns the best unoccupied cover point to `agent_id`, enforcing the bounded flank-slot
    /// cap and per-side cap so squads surround cleanly instead of conga-lining (`UNVERIFIED`).
    pub fn assign_best_cover(
        &mut self,
        agent_id: u64,
        agent_pos: [f64; 3],
        target_pos: [f64; 3],
        target_forward_xy: [f64; 2],
        role: SquadRole,
    ) -> Option<FlankAssignment> {
        self.release_agent(agent_id);
        let flank_slots_full = self.active_flank_count() >= self.max_flank_slots;

        let mut best: Option<(CoverPoint, CoverScoreBreakdown)> = None;
        for &pt in &self.candidates {
            if self.assignments.iter().any(|a| a.cover_id == pt.id) {
                continue;
            }
            let Some(score) =
                self.score_cover_point(&pt, agent_pos, target_pos, target_forward_xy, role)
            else {
                continue;
            };
            if score.flank_side.is_flank()
                && (flank_slots_full || self.count_on_side(score.flank_side) >= self.max_per_side)
            {
                continue;
            }
            let better = best.is_none_or(|(_, prev)| {
                if (score.total_score - prev.total_score).abs() > 1e-9 {
                    score.total_score > prev.total_score
                } else {
                    score.cover_id < prev.cover_id
                }
            });
            if better {
                best = Some((pt, score));
            }
        }
        let (pt, score) = best?;
        let assignment = FlankAssignment {
            agent_id,
            cover_id: pt.id,
            position: pt.position,
            flank_side: score.flank_side,
            score,
        };
        self.assignments.push(assignment);
        Some(assignment)
    }
}
