//! Projectile, direct/splash/status hit, and combat target helpers for [`PlayWorld`].
//! Extracted from `play.rs` without behaviour change (AI-assisted (Antigravity / Gemini 4 Neon)).

use super::*;

/// Maximum safe upward hop velocity (uu/s) applied by radial knockback impulses (**UNVERIFIED**).
const MAX_RADIAL_KNOCKBACK_UP_UU_S: f64 = 360.0;

impl PlayWorld {
    /// Applies a bounded, finite-guarded radial knockback impulse to the player mover velocity
    /// away from `origin` (**UNVERIFIED** host feel; AI-assisted (Antigravity / Gemini Helium)).
    ///
    /// Suppressed cleanly (returns `false` without mutating velocity) when:
    /// - driving a vehicle,
    /// - dead / downed / respawning (`host_down.phase() != DownPhase::Alive`),
    /// - any interactive menu modal is open, or
    /// - any coordinate, velocity, or impulse parameter is non-finite / out of range.
    pub fn apply_radial_player_knockback(
        &mut self,
        origin: [f64; 3],
        horizontal_push_uu_s: f64,
        upward_hop_uu_s: f64,
        max_xy_speed_uu_s: f64,
    ) -> bool {
        if self.vehicles.is_driving()
            || self.host_down.phase() != DownPhase::Alive
            || self.pause_menu.open
            || self.front_end_menu.open
            || self.vendors.is_open()
            || self.inventory.is_open()
            || self.fast_travel_menu.open
        {
            return false;
        }
        if !origin.iter().all(|c| c.is_finite())
            || !self.mover.location.iter().all(|c| c.is_finite())
            || !self.mover.velocity.iter().all(|c| c.is_finite())
            || !horizontal_push_uu_s.is_finite()
            || horizontal_push_uu_s <= 0.0
            || !upward_hop_uu_s.is_finite()
            || upward_hop_uu_s < 0.0
            || !max_xy_speed_uu_s.is_finite()
            || max_xy_speed_uu_s <= 0.0
        {
            return false;
        }
        let dx = self.mover.location[0] - origin[0];
        let dy = self.mover.location[1] - origin[1];
        let len = ow_core::num::sqrt_f64(dx * dx + dy * dy);
        if !len.is_finite() {
            return false;
        }
        let bound_xy = max_xy_speed_uu_s.min(1600.0);
        if len > 1e-3 {
            let next_vx = self.mover.velocity[0] + (dx / len) * horizontal_push_uu_s;
            let next_vy = self.mover.velocity[1] + (dy / len) * horizontal_push_uu_s;
            if next_vx.is_finite() && next_vy.is_finite() {
                self.mover.velocity[0] = next_vx.clamp(-bound_xy, bound_xy);
                self.mover.velocity[1] = next_vy.clamp(-bound_xy, bound_xy);
            }
        }
        if upward_hop_uu_s > 0.0 {
            let hop = upward_hop_uu_s.min(MAX_RADIAL_KNOCKBACK_UP_UU_S);
            self.mover.velocity[2] = self.mover.velocity[2].max(hop);
        }
        true
    }
}

/// Per-frame live projectile & explosion visual samples published from [`PlayWorld`] to [`PlayDrawer`] over
/// [`ActionBridge`] (zero overhead when no projectiles or explosions are active; lane W2B, **UNVERIFIED**).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectileVisualFrame {
    pub samples: Vec<ProjectileRenderSample>,
    pub explosions: Vec<ExplosionVfxEvent>,
    pub impacts: Vec<([f32; 3], [f32; 3], DamageElement)>,
    pub elemental_tracers: Vec<([f32; 3], [f32; 3], DamageElement)>,
    /// Shield-hit ripple bursts `(world_pos, surface_normal, element)` (Wave 5B P5-14/P5-19; **UNVERIFIED**).
    pub shield_hits: Vec<([f32; 3], [f32; 3], DamageElement)>,
    /// Shield-break shatter bursts `(center_world, radius_uu, optional_nova_element)` (Wave 5B; **UNVERIFIED**).
    pub shield_breaks: Vec<([f32; 3], f32, Option<DamageElement>)>,
    /// Critical-hit starburst sparks `(world_pos, surface_normal, element)` (Wave 5B; **UNVERIFIED**).
    pub crit_sparks: Vec<([f32; 3], [f32; 3], DamageElement)>,
    /// Container-open dust & rarity shimmer `(world_pos, rarity_rgb)` (Wave 5B; **UNVERIFIED**).
    pub loot_opens: Vec<([f32; 3], [f32; 3])>,
    /// Early Phaselock target-kill timeline interrupts (`Option<next_sub_sequence_target_world>`; **UNVERIFIED**).
    pub phaselock_kills: Vec<Option<[f32; 3]>>,
    /// Live tumbling enemy-thrown boulder samples from [`ProjectileWorld::active_thrown_rock_visuals`]
    /// (**UNVERIFIED** host visual stand-in).
    pub thrown_rocks: Vec<crate::projectiles::ThrownRockVisualSample>,
}

impl ProjectileVisualFrame {
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
            && self.explosions.is_empty()
            && self.impacts.is_empty()
            && self.elemental_tracers.is_empty()
            && self.shield_hits.is_empty()
            && self.shield_breaks.is_empty()
            && self.crit_sparks.is_empty()
            && self.loot_opens.is_empty()
            && self.phaselock_kills.is_empty()
            && self.thrown_rocks.is_empty()
    }
}

/// Maps a weapon [`DamageElement`] onto [`VfxElement`] for elemental impact, shield ripple, and
/// critical spark emitters (**UNVERIFIED** host mapping).
pub(super) const fn damage_element_to_vfx(element: DamageElement) -> VfxElement {
    match element {
        DamageElement::Normal => VfxElement::Kinetic,
        DamageElement::Fire => VfxElement::Fire,
        DamageElement::Shock => VfxElement::Shock,
        DamageElement::Corrosive => VfxElement::Corrosive,
        DamageElement::Explosive => VfxElement::Explosive,
        DamageElement::Slag => VfxElement::Slag,
    }
}

/// Per-frame Wave 5B combat & world VFX events collected by [`PlayWorld`] and delivered to
/// [`PlayDrawer`] alongside `ProjectileVisualFrame` (zero heap allocation when empty; **UNVERIFIED**).
#[derive(Debug, Clone, Default)]
pub(super) struct Wave5VfxQueues {
    pub(super) shield_hits: Vec<([f32; 3], [f32; 3], DamageElement)>,
    pub(super) shield_breaks: Vec<([f32; 3], f32, Option<DamageElement>)>,
    pub(super) crit_sparks: Vec<([f32; 3], [f32; 3], DamageElement)>,
    pub(super) loot_opens: Vec<([f32; 3], [f32; 3])>,
    pub(super) phaselock_kills: Vec<Option<[f32; 3]>>,
}

impl Wave5VfxQueues {
    pub(super) fn is_empty(&self) -> bool {
        self.shield_hits.is_empty()
            && self.shield_breaks.is_empty()
            && self.crit_sparks.is_empty()
            && self.loot_opens.is_empty()
            && self.phaselock_kills.is_empty()
    }

    pub(super) fn extend_from(&mut self, mut other: Self) {
        fn push_capped<T>(dst: &mut Vec<T>, mut src: Vec<T>, cap: usize) {
            if src.is_empty() {
                return;
            }
            dst.append(&mut src);
            if dst.len() > cap {
                let drop = dst.len() - cap;
                dst.drain(0..drop);
            }
        }
        push_capped(&mut self.shield_hits, std::mem::take(&mut other.shield_hits), 64);
        push_capped(&mut self.shield_breaks, std::mem::take(&mut other.shield_breaks), 32);
        push_capped(&mut self.crit_sparks, std::mem::take(&mut other.crit_sparks), 64);
        push_capped(&mut self.loot_opens, std::mem::take(&mut other.loot_opens), 32);
        push_capped(&mut self.phaselock_kills, std::mem::take(&mut other.phaselock_kills), 16);
    }
}

/// Computes effective shot spread in degrees during hip-fire or ADS:
/// - `base_spread_deg`: base weapon spread (after Hyperion reverse-recoil narrowing), scaled in ADS by
///   `(1.0 + ads_base_spread_modifier * zoom_effect).clamp(0.25, 1.0)` (preserving multi-pellet shotgun cones
///   instead of collapsing them to `0.0°` when `zoom_effect == 1.0`, e.g., `0.75x` for `-0.25` shotgun sight /
///   Jakobs shotgun and `0.50x` for `-0.5` AR);
/// - `accuracy_pool_bloom_deg`: dynamic accuracy-pool bloom above the resting minimum, collapsed by
///   `1.0 - zoom_effect` (`AdsState::accuracy_pool_scale()`; `NATIVE_WEAPON_FIRING.md` section 1.2, **UNVERIFIED**
///   exact combination with base spread in-game).
pub fn compute_ads_shot_spread_degrees(
    base_spread_deg: f64,
    accuracy_pool_bloom_deg: f64,
    zoom_effect: f32,
    ads_base_spread_modifier: f32,
) -> f64 {
    let z = if zoom_effect.is_finite() {
        f64::from(zoom_effect.clamp(0.0, 1.0))
    } else {
        0.0
    };
    let base = if base_spread_deg.is_finite() && base_spread_deg > 0.0 {
        base_spread_deg
    } else {
        return 0.0;
    };
    let mod_f = if ads_base_spread_modifier.is_finite() {
        f64::from(ads_base_spread_modifier.clamp(-0.75, 0.0))
    } else {
        0.0
    };
    let base_scale = (1.0 + mod_f * z).clamp(0.25, 1.0);
    let bloom = if accuracy_pool_bloom_deg.is_finite() && accuracy_pool_bloom_deg > 0.0 {
        accuracy_pool_bloom_deg
    } else {
        0.0
    };
    let pool_scale = (1.0 - z).clamp(0.0, 1.0);
    base * base_scale + bloom * pool_scale
}

/// Source channel of a host-side projectile or elemental status damage event (lane W2B; **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectileDamageKind {
    Direct,
    Splash,
    StatusDot,
}

/// One live damage event applied to a host target by [`ProjectileWorld`] or [`TargetStatusTracker`].
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectileDamageEvent {
    pub step: u64,
    pub target: ObjRef,
    pub target_name: String,
    pub kind: ProjectileDamageKind,
    pub element: DamageElement,
    pub damage: f64,
    pub is_crit: bool,
    pub killed: bool,
}

/// Hard cap on retained [`ProjectileDamageEvent`] log entries in [`PlayWorld`] so long runs stay bounded.
pub(super) const MAX_PROJECTILE_DAMAGE_LOG: usize = 512;

/// Crosshair half-angle cone (degrees) for aiming onto an enemy to reveal native `p1.ring` (**UNVERIFIED**).
pub(super) const TARGET_ENEMY_AIM_MAX_ANGLE_DEG: f64 = 6.0;
/// Maximum crosshair aim distance (uu) for revealing native `p1.ring` (**UNVERIFIED**).
pub(super) const TARGET_ENEMY_AIM_MAX_DIST_UU: f64 = 3200.0;
/// Post-hit linger duration (seconds) keeping a recently damaged enemy visible on `p1.ring` (**UNVERIFIED**).
pub(super) const TARGET_ENEMY_DAMAGE_LINGER_SEC: f32 = 3.0;
/// Maximum distance (uu) at which a recently damaged enemy lingers on `p1.ring` (**UNVERIFIED**).
pub(super) const TARGET_ENEMY_LINGER_MAX_DIST_UU: f64 = 4000.0;
/// Maximum engagement distance (uu) for revealing native `p1.bossModule` (**UNVERIFIED**).
pub(super) const BOSS_ENEMY_MAX_DIST_UU: f64 = 2800.0;
/// Post-hit engagement duration (seconds) keeping a damaged boss visible on `p1.bossModule` (**UNVERIFIED**).
pub(super) const BOSS_ENEMY_DAMAGE_LINGER_SEC: f32 = 6.0;

/// Target-name prefix identifying live [`crate::ai::WorldEncounterDirector`] enemies inside [`HostTargetRegistry`]
/// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
pub(super) const WORLD_ENEMY_TARGET_PREFIX: &str = "world_enemy:";
/// Target-name prefix identifying live [`crate::early_campaign::EarlyCampaignController`] hostile story actors
/// inside [`HostTargetRegistry`] (lane W6-4, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
pub(super) const EARLY_CAMPAIGN_ACTOR_TARGET_PREFIX: &str = "early_campaign_actor:";
/// Target-name prefix identifying intact destructible [`crate::early_campaign::EarlyCampaignController`] story
/// interactables (e.g. `MO_Ep2_FuseBox`, cannon turrets) inside [`HostTargetRegistry`] (lane W6-4; **UNVERIFIED**).
pub(super) const EARLY_CAMPAIGN_PROP_TARGET_PREFIX: &str = "early_campaign_prop:";

/// Maximum simultaneous in-flight enemy projectiles simulated by `PlayWorld` (`UNVERIFIED` guardrail).
const MAX_ACTIVE_ENEMY_PROJECTILES: usize = 64;
/// Player collision hit radius (uu) for incoming world enemy projectiles (`UNVERIFIED` host stand-in).
const PLAYER_ENEMY_PROJ_HIT_RADIUS_UU: f64 = 56.0;
/// Maximum lifetime (seconds) for an enemy ranged projectile before despawning (`UNVERIFIED`).
const ENEMY_PROJ_MAX_LIFETIME_SEC: f32 = 4.0;

/// One live in-flight projectile fired by a [`crate::ai::WorldEncounterDirector`] ranged enemy
/// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ActiveEnemyProjectile {
    pub(super) origin: [f32; 3],
    pub(super) position: [f64; 3],
    pub(super) velocity: [f64; 3],
    pub(super) damage: f32,
    pub(super) element: Option<crate::ai::ElementalDotKind>,
    pub(super) remaining_sec: f32,
}

/// Parses a `world_enemy:<entity_id>` target key back into its [`crate::ai::WorldEncounterDirector`] entity ID.
pub(super) fn parse_world_enemy_target_id(name: &str) -> Option<u64> {
    name.strip_prefix(WORLD_ENEMY_TARGET_PREFIX)?.parse::<u64>().ok()
}

/// Formats a [`crate::ai::WorldEncounterDirector`] entity ID into its deterministic `HostTargetRegistry` name.
pub(super) fn world_enemy_target_name(entity_id: u64) -> String {
    format!("{WORLD_ENEMY_TARGET_PREFIX}{entity_id}")
}

/// Formats an [`crate::early_campaign::EarlyCampaignController`] hostile actor ID into its `HostTargetRegistry` name.
pub(super) fn early_campaign_actor_target_name(actor_id: &str) -> String {
    format!("{EARLY_CAMPAIGN_ACTOR_TARGET_PREFIX}{actor_id}")
}

/// Parses an `early_campaign_actor:<id>` target key back into its story actor ID.
pub(super) fn parse_early_campaign_actor_target_id(name: &str) -> Option<&str> {
    name.strip_prefix(EARLY_CAMPAIGN_ACTOR_TARGET_PREFIX)
}

/// Formats a destructible [`crate::early_campaign::EarlyCampaignController`] prop ID into its `HostTargetRegistry` name.
pub(super) fn early_campaign_prop_target_name(prop_id: &str) -> String {
    format!("{EARLY_CAMPAIGN_PROP_TARGET_PREFIX}{prop_id}")
}

/// Parses an `early_campaign_prop:<id>` target key back into its story interactable ID.
pub(super) fn parse_early_campaign_prop_target_id(name: &str) -> Option<&str> {
    name.strip_prefix(EARLY_CAMPAIGN_PROP_TARGET_PREFIX)
}

/// Bit flag separating non-world `HostTargetRegistry` `ObjRef` keys from `WorldEncounterDirector`
/// entity IDs inside [`crate::skill_effects::ElementalDotFxThrottler`] (`UNVERIFIED`).
const DOT_FX_NON_WORLD_TARGET_BIT: u64 = 1u64 << 63;

/// Hard cap on per-frame queued elemental bursts (`UNVERIFIED` host guardrail).
pub(super) const MAX_PENDING_ELEMENTAL_BURSTS: usize = 32;

/// Hard cap on per-frame queued spatial world SFX events (`UNVERIFIED` host guardrail).
const MAX_PENDING_WORLD_SFX_EVENTS: usize = 64;

fn dot_fx_obj_target_key(obj: ObjRef) -> u64 {
    DOT_FX_NON_WORLD_TARGET_BIT
        | (u64::from(obj.generation() & 0x7FFF_FFFF) << 32)
        | u64::from(obj.index())
}

const fn damage_element_to_hud_number(
    element: DamageElement,
) -> crate::hud_movie::DamageNumberElement {
    match element {
        DamageElement::Fire => crate::hud_movie::DamageNumberElement::Incendiary,
        DamageElement::Shock => crate::hud_movie::DamageNumberElement::Shock,
        DamageElement::Corrosive => crate::hud_movie::DamageNumberElement::Corrosive,
        DamageElement::Slag => crate::hud_movie::DamageNumberElement::Slag,
        DamageElement::Explosive => crate::hud_movie::DamageNumberElement::Explosive,
        DamageElement::Normal => crate::hud_movie::DamageNumberElement::Normal,
    }
}

const fn damage_element_to_floating_rgba(element: DamageElement) -> [u8; 4] {
    match element {
        DamageElement::Fire => [255, 118, 38, 255],
        DamageElement::Shock => [72, 198, 255, 255],
        DamageElement::Corrosive => [118, 245, 68, 255],
        DamageElement::Slag => [198, 76, 255, 255],
        DamageElement::Explosive => [255, 206, 68, 255],
        DamageElement::Normal => [255, 245, 224, 255],
    }
}

const fn world_dot_to_damage_element(dot: crate::ai::ElementalDotKind) -> DamageElement {
    match dot {
        crate::ai::ElementalDotKind::Fire => DamageElement::Fire,
        crate::ai::ElementalDotKind::Shock => DamageElement::Shock,
        crate::ai::ElementalDotKind::Corrosive => DamageElement::Corrosive,
        crate::ai::ElementalDotKind::Slag => DamageElement::Slag,
    }
}

fn world_enemy_active_surface(enemy: &crate::ai::WorldEnemyInstance) -> TargetSurface {
    if enemy.shield.is_finite() && enemy.shield > 0.0 {
        TargetSurface::Shield
    } else if enemy.archetype.is_armored() {
        TargetSurface::Armor
    } else {
        TargetSurface::Flesh
    }
}

/// Maps a weapon [`DamageElement`] into [`crate::ai::ElementalDotKind`] (`None` for Kinetic/Explosive).
pub(super) const fn weapon_element_to_world_dot(
    element: DamageElement,
) -> Option<crate::ai::ElementalDotKind> {
    match element {
        DamageElement::Fire => Some(crate::ai::ElementalDotKind::Fire),
        DamageElement::Shock => Some(crate::ai::ElementalDotKind::Shock),
        DamageElement::Corrosive => Some(crate::ai::ElementalDotKind::Corrosive),
        DamageElement::Slag => Some(crate::ai::ElementalDotKind::Slag),
        DamageElement::Normal | DamageElement::Explosive => None,
    }
}

/// Maps a [`crate::ai::WorldEnemyKind`] into its campaign objective kill tag for [`CampaignMissionRunner::record_kill`]
/// (`UNVERIFIED` host stand-in mapping).
pub(super) const fn world_enemy_kind_campaign_tag(kind: crate::ai::WorldEnemyKind) -> &'static str {
    use crate::ai::WorldEnemyKind;
    match kind {
        WorldEnemyKind::BullymongMonglet | WorldEnemyKind::BullymongAdult => "bullymong",
        WorldEnemyKind::BossKnuckleDragger => "knuckledragger",
        WorldEnemyKind::PsychoMelee | WorldEnemyKind::MarauderRanged => "bandit",
        WorldEnemyKind::BossBoomBewm => "boom_bewm",
        WorldEnemyKind::BossCaptainFlynt => "captain_flynt",
        WorldEnemyKind::SkagPup => "skag",
        WorldEnemyKind::LoaderBot => "loader",
    }
}

/// Bit flag separating `sanctuary_range` target IDs (`>= 0x8000_0000`) from `WorldEncounterDirector`
/// entity IDs (`1..=0x7FFF_FFFF`) inside `skill_effects::ActionSkillRuntime` enemy lists (`UNVERIFIED`).
pub(super) const SKILL_RANGE_TARGET_ID_BIT: u32 = 0x8000_0000;

fn debug_combat_trace_enabled() -> bool {
    std::env::var_os("OW_DEBUG_COMBAT_LOG").is_some_and(|v| v == "1")
}

/// Emits an optional single-line combat damage trace when `OW_DEBUG_COMBAT_LOG=1` is set
/// (lane L5-G1; uses `ow_core::fmt::fmt_f` for N6 compliance).
pub(super) fn trace_incoming_combat_damage(
    sim_time_sec: f64,
    subsystem: &str,
    attacker_id: &str,
    damage: f32,
    remaining_hp: f32,
    max_hp: f32,
    remaining_shield: f32,
    entered_ffyl: bool,
) {
    if !debug_combat_trace_enabled() {
        return;
    }
    eprintln!(
        "[combat-trace] t={}s subsystem={subsystem} attacker={attacker_id} dmg={} hp={}/{} shield={} ffyl={entered_ffyl}",
        ow_core::fmt::fmt_f(sim_time_sec, 3),
        ow_core::fmt::fmt_f(f64::from(damage), 2),
        ow_core::fmt::fmt_f(f64::from(remaining_hp), 2),
        ow_core::fmt::fmt_f(f64::from(max_hp), 2),
        ow_core::fmt::fmt_f(f64::from(remaining_shield), 2),
    );
}

/// Host-side combat target registry mapping live enemy snapshots and synthetic test targets to deterministic
/// [`ObjRef`] handles for [`ProjectileWorld`] and [`TargetStatusTracker`] (host stand-in, **UNVERIFIED**).
pub(super) struct HostCombatTarget {
    pub(super) obj: ObjRef,
    pub(super) name: String,
    pub(super) location: V3,
    pub(super) shape: Shape,
    pub(super) hp: f64,
    pub(super) max_hp: f64,
    pub(super) surface: TargetSurface,
    pub(super) alive: bool,
    pub(super) present: bool,
    pub(super) from_snapshot: bool,
}

pub(super) struct HostTargetRegistry {
    pub(super) space: ObjectSpace,
    pub(super) dummy_cls: ClassId,
    pub(super) player_obj: ObjRef,
    pub(super) targets: Vec<HostCombatTarget>,
    /// Live Wave 26 `Blight Phoenix` dual Fire + Corrosive kill-skill aura state (`0..=11`
    /// Class Mod rank-safe; **UNVERIFIED** host live-glue).
    pub(super) blight_phoenix_aura: crate::skill_effects::BlightPhoenixAuraState,
}

impl HostTargetRegistry {
    pub(super) fn new() -> Self {
        let mut space = ObjectSpace::new();
        let dummy_cls = space
            .classes
            .define("OpenWillow.HostCombatTarget", None, Vec::new())
            .expect("synthetic HostCombatTarget class");
        let player_obj = space
            .alloc(dummy_cls, "HostPlayerTarget", None, Origin::Runtime)
            .expect("allocate HostPlayerTarget");
        Self {
            space,
            dummy_cls,
            player_obj,
            targets: Vec::new(),
            blight_phoenix_aura: crate::skill_effects::BlightPhoenixAuraState::default(),
        }
    }

    pub(super) fn register(
        &mut self,
        name: impl Into<String>,
        location: V3,
        shape: Shape,
        max_hp: f64,
        surface: TargetSurface,
        from_snapshot: bool,
    ) -> ObjRef {
        let name = name.into();
        let hp = if max_hp.is_finite() && max_hp > 0.0 { max_hp } else { 100.0 };
        let idx = self.targets.len();
        let obj = self
            .space
            .alloc(self.dummy_cls, &format!("Target_{idx}"), None, Origin::Runtime)
            .expect("allocate HostCombatTarget");
        self.targets.push(HostCombatTarget {
            obj,
            name,
            location,
            shape,
            hp,
            max_hp: hp,
            surface,
            alive: true,
            present: true,
            from_snapshot,
        });
        obj
    }

    /// Synchronizes snapshot-backed targets from `snaps`, pruning any despawned/hidden snapshot enemies so they never
    /// leave ghost hitboxes and re-applying locally killed dead pose state back onto `snaps` so killed enemies do not
    /// snap back to `Alive` on the next `GameplayWorld` tick (host stand-in, **UNVERIFIED**).
    pub(super) fn sync_from_pawn_snapshots(&mut self, snaps: &mut [WorldPawnSnapshot]) {
        for target in &mut self.targets {
            if target.from_snapshot {
                target.present = false;
            }
        }
        for snap in snaps.iter_mut() {
            if snap.role != PawnRole::Enemy
                || !snap.visible.unwrap_or(true)
                || world_sync::is_friendly_npc_hint(&snap.actor.path, snap.actor.archetype.as_deref())
            {
                continue;
            }
            let loc_f = snap.actor.location;
            if !loc_f.iter().all(|c| c.is_finite()) {
                continue;
            }
            let loc = [f64::from(loc_f[0]), f64::from(loc_f[1]), f64::from(loc_f[2])];
            if let Some(existing) = self.targets.iter_mut().find(|t| t.from_snapshot && t.name == snap.actor.path) {
                existing.location = loc;
                existing.present = true;
                if snap.pose_state.is_dead() {
                    existing.alive = false;
                } else if !existing.alive {
                    // Preserve local projectile/splash/DOT kill across GameplayWorld snapshot refreshes.
                    snap.pose_state = PawnPoseState::Dead;
                }
            } else if !snap.pose_state.is_dead() && !matches!(snap.pose_state, PawnPoseState::Downed) {
                self.register(
                    snap.actor.path.clone(),
                    loc,
                    crate::play::world_sync::FALLBACK_ENEMY_SHAPE,
                    100.0,
                    TargetSurface::Flesh,
                    true,
                );
            }
        }
    }

    /// Synchronizes snapshot-backed targets from authoritative `GameplayWorld` snapshots + live VM health pools
    /// (lane A1/A3; **UNVERIFIED**). Dead or despawned VM enemies are marked `!alive` and cleared from
    /// `status_tracker`, while live VM enemies mirror their real VM `HealthPool` instead of a fixed 100-HP stand-in.
    pub(super) fn sync_from_vm_snapshots(
        &mut self,
        snaps: &[WorldPawnSnapshot],
        pawn_health: &[(String, f32, f32)],
        status_tracker: &mut TargetStatusTracker,
    ) {
        for target in &mut self.targets {
            if target.from_snapshot {
                target.present = false;
            }
        }
        for snap in snaps {
            if snap.role != PawnRole::Enemy
                || !snap.visible.unwrap_or(true)
                || world_sync::is_friendly_npc_hint(&snap.actor.path, snap.actor.archetype.as_deref())
            {
                continue;
            }
            let loc_f = snap.actor.location;
            if !loc_f.iter().all(|c| c.is_finite()) {
                continue;
            }
            let loc = [f64::from(loc_f[0]), f64::from(loc_f[1]), f64::from(loc_f[2])];
            let vm_hp = pawn_health
                .iter()
                .find(|(path, _, _)| path == &snap.actor.path)
                .map(|(_, cur, max)| (f64::from(*cur).max(0.0), f64::from(*max).max(0.0)));
            let vm_alive = !snap.pose_state.is_dead();
            if let Some(existing) = self.targets.iter_mut().find(|t| t.from_snapshot && t.name == snap.actor.path) {
                existing.location = loc;
                existing.present = true;
                if let Some((cur, max)) = vm_hp {
                    existing.hp = cur;
                    if max > 0.0 {
                        existing.max_hp = max;
                    }
                }
                if !vm_alive {
                    existing.alive = false;
                    existing.hp = 0.0;
                    status_tracker.clear_target(existing.obj);
                } else {
                    existing.alive = true;
                }
            } else if vm_alive && !matches!(snap.pose_state, PawnPoseState::Downed) {
                let max_hp = vm_hp.map(|(_, m)| m).filter(|&m| m > 0.0).unwrap_or(100.0);
                let obj = self.register(
                    snap.actor.path.clone(),
                    loc,
                    crate::play::world_sync::FALLBACK_ENEMY_SHAPE,
                    max_hp,
                    TargetSurface::Flesh,
                    true,
                );
                if let Some((cur, _)) = vm_hp
                    && let Some(added) = self.targets.iter_mut().find(|t| t.obj == obj)
                {
                    added.hp = cur;
                }
            }
        }
        for target in &mut self.targets {
            if target.from_snapshot && !target.present {
                target.alive = false;
                status_tracker.clear_target(target.obj);
            }
        }
    }

    pub(super) fn is_from_snapshot(&self, target: ObjRef) -> bool {
        self.targets
            .iter()
            .find(|t| t.obj == target)
            .is_some_and(|t| t.from_snapshot)
    }

    pub(super) fn alive_target_info(&self, target: ObjRef) -> Option<(String, f64, f64)> {
        let entry = self.targets.iter().find(|t| t.obj == target && t.alive)?;
        Some((entry.name.clone(), entry.hp, entry.max_hp))
    }

    pub(super) fn collect_pawn_targets(&self) -> Vec<PawnTarget> {
        self.targets
            .iter()
            .filter(|t| t.alive && t.present)
            .map(|t| match t.shape {
                Shape::Capsule { radius, half_height } => PawnTarget::capsule(t.obj, t.location, radius, half_height),
                Shape::Cylinder { radius, half_height } => PawnTarget::cylinder(t.obj, t.location, radius, half_height),
                _ => PawnTarget::cylinder(t.obj, t.location, 42.0, 82.0),
            })
            .collect()
    }

    pub(super) fn target_surface(&self, target: ObjRef) -> TargetSurface {
        self.targets
            .iter()
            .find(|t| t.obj == target)
            .map_or(TargetSurface::Flesh, |t| t.surface)
    }

    pub(super) fn target_health(&self, target: ObjRef) -> Option<f64> {
        self.targets.iter().find(|t| t.obj == target).map(|t| t.hp)
    }

    pub(super) fn find_by_name(&self, name: &str) -> Option<ObjRef> {
        self.targets
            .iter()
            .find(|t| t.alive && t.name == name)
            .map(|t| t.obj)
    }

    pub(super) fn apply_damage(&mut self, target: ObjRef, damage: f64) -> Option<(String, f64, f64, bool)> {
        if !(damage.is_finite() && damage >= 0.0) {
            return None;
        }
        let entry = self.targets.iter_mut().find(|t| t.obj == target && t.alive)?;
        let before = entry.hp;
        entry.hp = (entry.hp - damage).max(0.0);
        let killed = before > 0.0 && entry.hp <= 0.0;
        if killed {
            entry.alive = false;
        }
        Some((entry.name.clone(), entry.hp, entry.max_hp, killed))
    }

    /// Mirrors exact HP/max-HP/alive state from `SanctuaryRangeCombatState::pawn_health_table` into
    /// snapshot-backed entries so range targets match their configured HP even without a VM (lane SL3; UNVERIFIED).
    pub(super) fn sync_range_health(&mut self, health_table: &[(String, f32, f32)]) {
        for (path, hp, max_hp) in health_table {
            if let Some(entry) = self.targets.iter_mut().find(|t| t.from_snapshot && t.name == *path) {
                let next_max = if max_hp.is_finite() && *max_hp > 0.0 {
                    f64::from(*max_hp)
                } else {
                    entry.max_hp
                };
                let next_hp = if hp.is_finite() {
                    f64::from(*hp).clamp(0.0, next_max)
                } else {
                    0.0
                };
                entry.max_hp = next_max;
                entry.hp = next_hp;
                entry.alive = next_hp > 0.0;
            }
        }
    }
}

/// Evaluates the level-difference combat damage multiplier against an explicit runtime-extracted
/// [`crate::loadout::CookedGlobalsData`] table, clamped safely to `0.01..=10.0` (returns `1.0` if the table is empty
/// or yields a non-finite scale; Lane PERF-2, **UNVERIFIED**).
pub fn level_difference_damage_multiplier_with(
    globals: &crate::loadout::CookedGlobalsData,
    attacker_level: u32,
    target_level: u32,
    attacker_is_player: bool,
) -> f32 {
    crate::loadout::level_difference_damage_multiplier_with(
        globals,
        attacker_level,
        target_level,
        attacker_is_player,
    )
}

/// Evaluates the level-difference combat damage multiplier using the runtime-installed
/// [`crate::loadout::CookedGlobalsData`] (`PlayerDamageScaleByLevelDifference` / `AIDamageScaleByLevelDifference`),
/// returning `1.0` when cooked globals are not installed so synthetic combat tests and `--slice-gate` stay identical
/// (Lane PERF-2, **UNVERIFIED**).
pub fn level_difference_damage_multiplier(
    attacker_level: u32,
    target_level: u32,
    attacker_is_player: bool,
) -> f32 {
    let Some(globals) = crate::loadout::installed_cooked_globals() else {
        return 1.0;
    };
    level_difference_damage_multiplier_with(&globals, attacker_level, target_level, attacker_is_player)
}

/// Linear HDR RGB glow color for each Borderlands 2 damage element (clean-room host approximation, **UNVERIFIED**).
pub const fn element_vfx_color(element: DamageElement) -> [f32; 3] {
    match element {
        DamageElement::Normal => [2.4, 1.75, 0.65],
        DamageElement::Fire => [3.4, 1.05, 0.20],
        DamageElement::Shock => [0.45, 1.95, 3.80],
        DamageElement::Corrosive => [0.85, 3.30, 0.30],
        DamageElement::Slag => [2.45, 0.45, 3.60],
        DamageElement::Explosive => [3.60, 1.85, 0.32],
    }
}

/// True when `gun` carries any Wave-1 part-driven firing profile feature (in-flight bullets/rockets, splash, status,
/// pattern lines, wide trace extent, bounces/splits, spin-up, or Dahl/Hyperion/Jakobs/Tediore manufacturer quirks).
pub(super) fn gun_uses_projectile_pipeline(gun: &Gun) -> bool {
    let Ok(ws) = gun.stats() else {
        return false;
    };
    let p = &ws.firing_profile;
    p.fire_kind != WeaponFireKind::InstantHit
        || p.impact_splash.is_some()
        || p.status.is_some()
        || p.quirks.tediore_reload_throw.enabled
        || p.quirks.dahl_ads_burst_count > 0
        || p.quirks.hyperion_reverse_recoil
        || p.quirks.jakobs_semi_auto
        || p.spin_up.spins_up_to_full_rate
        || !p.pattern.lines.is_empty()
        || p.trace_extent_uu > 0.0
        || p.max_bounces > 0
        || p.split_after_s.is_some()
        || p.element != DamageElement::Normal
}


impl PlayWorld {
    pub(super) fn record_shot(&mut self, shot: Shot, label_override: Option<String>) {
        self.muzzle_kick_spring.on_shot(self.ads_state.smooth_blend());
        let label = match label_override {
            Some(l) => l,
            None => shot.hit.map_or_else(String::new, |h| {
                if h.brush == PAWN_HIT_BRUSH_SENTINEL {
                    "pawn".to_string()
                } else {
                    self.label(h.brush)
                }
            }),
        };
        let mut stats = self.stats.borrow_mut();
        let end = shot
            .hit
            .map_or_else(|| add_v(shot.origin, shot.direction, shot.range), |h| h.point);
        stats.shot_digest.push(end);
        stats.shot_digest.push([shot.step as f64, *shot.damage.as_ref().unwrap_or(&-1.0), shot.range]);
        self.last_shot = Some((shot.step, shot.hit.map(|h| h.point), shot.damage.is_ok()));
        if self.echo {
            println!("{}", shot_text(stats.shots.len(), &shot, &label));
        }
        stats.shots.push((shot, label));
    }

    pub(super) fn active_weapon_source_id(&self) -> Option<u32> {
        self.loadout
            .as_ref()
            .map(|l| u32::try_from(l.active_index() + 1).unwrap_or(1))
    }

    pub(super) fn push_damage_event(&mut self, evt: ProjectileDamageEvent) {
        if self.projectile_damage_log.len() >= MAX_PROJECTILE_DAMAGE_LOG {
            self.projectile_damage_log.remove(0);
        }
        self.projectile_damage_log.push(evt);
    }

    pub(super) fn mark_snapshot_dead_if_needed(&mut self, target_name: &str) {
        if let Some(snaps) = self.last_pawn_snapshots.as_mut() {
            for snap in snaps.iter_mut() {
                if snap.actor.path == target_name {
                    snap.pose_state = PawnPoseState::Dead;
                }
            }
        }
    }

    /// Selects a map-informed surface bullet impact Wwise cue for world geometry hits when no
    /// explicit UE3 `PhysicalMaterial` name is attached (**UNVERIFIED** host biome heuristic).
    pub(super) fn map_world_bullet_impact_cue(&self, normal: [f64; 3]) -> PlayAudioCue {
        let map_lc = self.map_label.to_ascii_lowercase();
        let is_arctic = map_lc.contains("glacial")
            || map_lc.contains("southernshelf")
            || map_lc.contains("ice");
        if is_arctic {
            if normal[2].is_finite() && normal[2].abs() < 0.45 {
                PlayAudioCue::BulletImpactIce
            } else {
                PlayAudioCue::BulletImpactSnow
            }
        } else {
            PlayAudioCue::BulletImpactMetal
        }
    }

    /// Selects a target-surface bullet impact Wwise cue (`Flesh` / `Armor` -> `Metal` / `Shield` ->
    /// `ShieldHit`; **UNVERIFIED** host mapping).
    pub(super) const fn target_surface_impact_cue(surface: TargetSurface) -> PlayAudioCue {
        match surface {
            TargetSurface::Flesh => PlayAudioCue::BulletImpactFlesh,
            TargetSurface::Armor => PlayAudioCue::BulletImpactMetal,
            TargetSurface::Shield => PlayAudioCue::ShieldHit,
        }
    }

    /// Finds the nearest alive enemy world position excluding `exclude_name`, used for Maya's
    /// Sub-Sequence seeking orb on early Phaselock target kill (**UNVERIFIED** host approximation).
    pub(super) fn find_next_phaselock_sub_sequence_target(
        &self,
        exclude_name: &str,
    ) -> Option<[f32; 3]> {
        let origin = self.phaselock_play.orb_position.unwrap_or([
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            self.mover.location[2] as f32,
        ]);
        let mut best: Option<(f64, [f32; 3])> = None;
        for t in &self.target_registry.targets {
            if !t.alive || !t.present || t.name == exclude_name {
                continue;
            }
            if !t.location.iter().all(|c| c.is_finite()) {
                continue;
            }
            let dx = t.location[0] - f64::from(origin[0]);
            let dy = t.location[1] - f64::from(origin[1]);
            let dz = t.location[2] - f64::from(origin[2]);
            let d2 = dx * dx + dy * dy + dz * dz;
            if d2.is_finite() && best.is_none_or(|(bd, _)| d2 < bd) {
                best = Some((
                    d2,
                    [t.location[0] as f32, t.location[1] as f32, t.location[2] as f32],
                ));
            }
        }
        best.map(|(_, pos)| pos)
    }

    /// Queues an early Phaselock VFX timeline kill interrupt when `killed_target_name` is Maya's
    /// currently locked Phaselock target (**UNVERIFIED** host wiring).
    pub(super) fn notify_phaselock_target_killed(&mut self, killed_target_name: &str) {
        if self.is_locked_phaselock_target(killed_target_name) {
            let next_target = self.find_next_phaselock_sub_sequence_target(killed_target_name);
            self.pending_wave5_vfx.phaselock_kills.push(next_target);
        }
    }

    pub(super) fn apply_direct_hit(
        &mut self,
        step: u64,
        hit: &DirectHitEvent,
        source_weapon_id: Option<u32>,
        frame_impacts: &mut Vec<([f32; 3], [f32; 3], DamageElement)>,
    ) {
        let hit_pt_f32 = [hit.point[0] as f32, hit.point[1] as f32, hit.point[2] as f32];
        let hit_norm_f32 = [hit.normal[0] as f32, hit.normal[1] as f32, hit.normal[2] as f32];
        frame_impacts.push((hit_pt_f32, hit_norm_f32, hit.element));
        let Some(target) = hit.target else {
            let surf_cue = self.map_world_bullet_impact_cue(hit.normal);
            self.push_audio_cue(surf_cue);
            return;
        };
        let surface = self.target_registry.target_surface(target);
        let target_info = self.target_registry.alive_target_info(target);
        let is_world_enemy_target = target_info.as_ref().is_some_and(|(name, _, _)| {
            parse_world_enemy_target_id(name).is_some() && self.world_encounters.is_some()
        });
        if !is_world_enemy_target {
            self.push_audio_cue(Self::target_surface_impact_cue(surface));
            if surface == TargetSurface::Shield {
                self.pending_wave5_vfx
                    .shield_hits
                    .push((hit_pt_f32, hit_norm_f32, hit.element));
            }
            if hit.is_crit {
                self.pending_wave5_vfx
                    .crit_sparks
                    .push((hit_pt_f32, hit_norm_f32, hit.element));
            }
        }
        let slag_mult = self.status_tracker.slag_damage_multiplier(target, hit.element);
        let surf_mult = element_surface_multiplier(hit.element, surface);
        let crit_skill_mult = f64::from(self.gun.skill_modifiers().crit_damage_mult);
        let crit_mult = if hit.is_crit {
            self.gun.effective_crit_multiplier(2.0)
        } else {
            1.0
        }; // host stand-in crit multiplier incl. Wave 19B Jakobs innate bonus (UNVERIFIED)
        let maliwan_splash_bonus = if self.gun.manufacturer_elemental_splash_bonus_scale() > 1.0 {
            self.gun.effective_maliwan_splash_damage(hit.damage)
        } else {
            0.0
        };
        let final_dmg = (hit.damage + maliwan_splash_bonus) * slag_mult * surf_mult * crit_mult;
        let elem_chance_mult = f64::from(self.gun.skill_modifiers().elemental_chance_mult);
        let scaled_status = hit.status.map(|mut spec| {
            if (elem_chance_mult - 1.0).abs() > 1e-6 {
                spec.base_chance = (spec.base_chance * elem_chance_mult).clamp(0.0, 1.0);
            }
            spec
        });
        // Cataclysm `Reaper` (Wave 26 `ReaperDamageBonus`, 0..=11 Class Mod safe): +8%/rank gun
        // damage strictly against targets above 50% health (`UNVERIFIED` host live-glue).
        let reaper_bonus = if self.front_end_menu.selected_class == VaultHunterClass::Siren {
            let hp_ratio = target_info.as_ref().map_or(0.0_f32, |(name, cur_hp, max_hp)| {
                if let Some(eid) = parse_world_enemy_target_id(name)
                    && let Some(e) = self.world_encounters.as_ref().and_then(|d| d.enemy(eid))
                    && e.max_hp.is_finite()
                    && e.max_hp > 0.0
                    && e.hp.is_finite()
                {
                    e.hp / e.max_hp
                } else if max_hp.is_finite() && *max_hp > 0.0 && cur_hp.is_finite() {
                    (*cur_hp / *max_hp) as f32
                } else {
                    0.0
                }
            });
            crate::skill_effects::ReaperDamageBonus::from_modifiers(&self.live_skill_mods, hp_ratio)
        } else {
            crate::skill_effects::ReaperDamageBonus::evaluate(0, 0.0)
        };
        let final_dmg = reaper_bonus.apply_to_damage(final_dmg);
        if let Some((name, _, _)) = target_info.as_ref()
            && let Some(entity_id) = parse_world_enemy_target_id(name)
            && self.world_encounters.is_some()
        {
            let name = name.clone();
            let world_elem = weapon_element_to_world_dot(hit.element);
            let (status_dps, status_dur) = scaled_status.map_or((0.0, 0.0), |spec| {
                let dur = if spec.duration_s.is_finite() && spec.duration_s > 0.0 {
                    spec.duration_s as f32
                } else {
                    default_status_duration_s(hit.element) as f32
                };
                (spec.dps as f32, dur)
            });
            let raw_scaled = reaper_bonus.apply_to_damage(hit.damage * crit_mult) as f32;
            let shooter_origin = self.mover.eye();
            if let Some(outcome) = self.damage_world_enemy_from_origin(
                entity_id,
                raw_scaled,
                world_elem,
                hit.is_crit,
                status_dps,
                status_dur,
                Some(hit.point),
                shooter_origin,
                false,
            ) {
                if outcome.total_damage > 0.0 {
                    self.push_audio_cue(Self::target_surface_impact_cue(surface));
                    if surface == TargetSurface::Shield {
                        self.pending_wave5_vfx
                            .shield_hits
                            .push((hit_pt_f32, hit_norm_f32, hit.element));
                    }
                    if hit.is_crit {
                        self.pending_wave5_vfx
                            .crit_sparks
                            .push((hit_pt_f32, hit_norm_f32, hit.element));
                    }
                }
                if outcome.killed {
                    self.status_tracker.clear_target(target);
                }
                self.push_damage_event(ProjectileDamageEvent {
                    step,
                    target,
                    target_name: name.clone(),
                    kind: ProjectileDamageKind::Direct,
                    element: hit.element,
                    damage: f64::from(outcome.total_damage),
                    is_crit: hit.is_crit,
                    killed: outcome.killed,
                });
                if outcome.total_damage > 0.0 {
                    // Cataclysm `Immolate`: bonus Fire damage on shots fired while Maya is in FFYL (`UNVERIFIED`).
                    if !outcome.killed {
                        self.maybe_apply_maya_immolate_world_enemy(
                            step,
                            entity_id,
                            target,
                            &name,
                            raw_scaled,
                            hit.point,
                        );
                    }
                    // Cataclysm `Chain Reaction`: Wave 26 single-hop ricochet while Phaselock is active (`UNVERIFIED`).
                    self.maybe_trigger_maya_chain_reaction(
                        step,
                        entity_id,
                        target,
                        hit.point,
                        raw_scaled,
                        hit.element,
                        0,
                        frame_impacts,
                    );
                }
            }
            return;
        }
        if let Some((name, _, _)) = target_info.as_ref()
            && self.early_campaign.is_some()
            && (parse_early_campaign_actor_target_id(name).is_some()
                || parse_early_campaign_prop_target_id(name).is_some())
        {
            let name = name.clone();
            let pre_reaper_dmg = hit.damage
                * slag_mult
                * surf_mult
                * if hit.is_crit && crit_skill_mult.is_finite() && crit_skill_mult > 0.0 {
                    crit_skill_mult
                } else {
                    1.0
                };
            let base_dmg = reaper_bonus.apply_to_damage(pre_reaper_dmg);
            self.damage_early_campaign_target(
                step,
                target,
                &name,
                ProjectileDamageKind::Direct,
                hit.element,
                base_dmg,
                Some(hit.point),
                scaled_status,
                1.0,
                source_weapon_id,
            );
            return;
        }
        let is_range_target = target_info
            .as_ref()
            .is_some_and(|(name, _, _)| self.is_sanctuary_range_target(name));
        if is_range_target
            && let Some((name, _, _)) = self.target_registry.alive_target_info(target)
        {
            let (card_elem, card_dps, card_chance) = self.active_card_element_and_status();
            let range_elem = if hit.element != DamageElement::Normal {
                weapon_element_to_range(hit.element)
            } else {
                card_elem
            };
            let headshot = self
                .sanctuary_range
                .combatants()
                .iter()
                .find(|c| c.id == name)
                .is_some_and(|c| is_headshot_hit(c, hit.point));
            let is_crit = hit.is_crit || headshot;
            let (status_dps, status_chance) = if let Some(spec) = scaled_status {
                (spec.dps, normalize_card_status_chance(spec.base_chance as f32))
            } else {
                let scaled_card_chance =
                    (card_chance * (elem_chance_mult as f32)).clamp(0.0, 1.0);
                (card_dps, scaled_card_chance)
            };
            // Scale critical bonus by Maya's live skill crit multiplier (`apply_elemental_damage` applies base 2.0x).
            let raw_scaled = reaper_bonus.apply_to_damage(
                if is_crit && crit_skill_mult.is_finite() && crit_skill_mult > 0.0 {
                    hit.damage * crit_skill_mult
                } else {
                    hit.damage
                },
            );
            if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                &name,
                raw_scaled,
                range_elem,
                is_crit,
                status_dps,
                status_chance,
                Some(hit.point),
            ) {
                self.record_damaged_range_enemy(&name, dmg_ev.killed);
                let _ = self.apply_maya_life_tap_heal(dmg_ev.amount);
                let hud_elem = match range_elem {
                    RangeDamageElement::Fire => crate::hud_movie::DamageNumberElement::Incendiary,
                    RangeDamageElement::Shock => crate::hud_movie::DamageNumberElement::Shock,
                    RangeDamageElement::Corrosive => crate::hud_movie::DamageNumberElement::Corrosive,
                    RangeDamageElement::Slag => crate::hud_movie::DamageNumberElement::Slag,
                    RangeDamageElement::Explosive => crate::hud_movie::DamageNumberElement::Explosive,
                    RangeDamageElement::Kinetic => crate::hud_movie::DamageNumberElement::Normal,
                };
                self.push_hud_floating_damage(hit.point, dmg_ev.amount, dmg_ev.is_critical, hud_elem);
                if dmg_ev.is_critical {
                    self.record_first_hour_challenge(
                        crate::challenges_movie::FirstHourChallengeKind::CriticalHits,
                        1,
                    );
                }
                let amt_u32 = dmg_ev.amount.round().clamp(1.0, u32::MAX as f32) as u32;
                if range_elem == RangeDamageElement::Fire {
                    self.record_first_hour_challenge(
                        crate::challenges_movie::FirstHourChallengeKind::IncendiaryDamage,
                        amt_u32,
                    );
                } else if range_elem == RangeDamageElement::Explosive {
                    self.record_first_hour_challenge(
                        crate::challenges_movie::FirstHourChallengeKind::ExplosiveDamage,
                        amt_u32,
                    );
                }
                self.maybe_trigger_maya_cloud_kill(hit.point);
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                {
                    let mut stats = self.stats.borrow_mut();
                    stats.combat_hits = stats.combat_hits.saturating_add(1);
                    if dmg_ev.killed {
                        stats.combat_kills = stats.combat_kills.saturating_add(1);
                    }
                }
                if dmg_ev.is_critical {
                    if !hit.is_crit {
                        self.pending_wave5_vfx
                            .crit_sparks
                            .push((hit_pt_f32, hit_norm_f32, hit.element));
                    }
                    self.push_audio_cue(PlayAudioCue::CritHit);
                } else {
                    self.push_audio_cue(PlayAudioCue::EnemyHit);
                }
                let elem_rgb = (range_elem != RangeDamageElement::Kinetic)
                    .then(|| range_elem.color_rgb());
                let hm_kind = if dmg_ev.is_critical {
                    crate::overlay::HitmarkerKind::Crit
                } else if surface == TargetSurface::Shield {
                    crate::overlay::HitmarkerKind::Shield
                } else {
                    crate::overlay::HitmarkerKind::Normal
                };
                self.trigger_hitmarker_with_kind(hm_kind, dmg_ev.killed, elem_rgb);
                if dmg_ev.killed {
                    self.notify_phaselock_target_killed(&name);
                }
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
                if dmg_ev.killed {
                    self.status_tracker.clear_target(target);
                }
                self.push_damage_event(ProjectileDamageEvent {
                    step,
                    target,
                    target_name: name,
                    kind: ProjectileDamageKind::Direct,
                    element: hit.element,
                    damage: f64::from(dmg_ev.amount),
                    is_crit: dmg_ev.is_critical,
                    killed: dmg_ev.killed,
                });
            }
            return;
        }
        let vm_backed = self.gameplay.is_some() && self.target_registry.is_from_snapshot(target);
        if vm_backed {
            if !(final_dmg.is_finite() && final_dmg > 0.0) {
                return;
            }
            if let Some((name, hp_before, max_hp)) = self.target_registry.alive_target_info(target) {
                self.pending_vm_projectile_hits.push(HostProjectileDamage {
                    target_path: name.clone(),
                    damage: final_dmg,
                    is_crit: hit.is_crit,
                    element: hit.element,
                });
                let hp_after = (hp_before - final_dmg).max(0.0);
                let predicted_killed = hp_before > 0.0 && hp_after <= 0.0;
                if hit.is_crit {
                    self.push_audio_cue(PlayAudioCue::CritHit);
                } else {
                    self.push_audio_cue(PlayAudioCue::EnemyHit);
                }
                let hm_kind = if hit.is_crit {
                    crate::overlay::HitmarkerKind::Crit
                } else if surface == TargetSurface::Shield {
                    crate::overlay::HitmarkerKind::Shield
                } else {
                    crate::overlay::HitmarkerKind::Normal
                };
                self.trigger_hitmarker_with_kind(hm_kind, predicted_killed, None);
                if predicted_killed {
                    self.push_audio_cue(PlayAudioCue::EnemyDeath);
                    self.notify_phaselock_target_killed(&name);
                    self.maybe_trigger_sweet_release_heal(&name);
                }
                if let Some(spec) = scaled_status {
                    self.status_tracker
                        .roll_and_apply(target, spec, 1.0, 1.0, source_weapon_id, &mut self.loadout_rng);
                }
                if self.echo {
                    let crit_tag = if hit.is_crit { " CRIT" } else { "" };
                    let kill_tag = if predicted_killed { " [KILLED]" } else { "" };
                    println!(
                        "hit [{}]{crit_tag} {} dmg on {name} (HP {}/{}){kill_tag}",
                        hit.element.label(),
                        ow_core::fmt::fmt_f(final_dmg, 1),
                        ow_core::fmt::fmt_f(hp_after, 1),
                        ow_core::fmt::fmt_f(max_hp, 1),
                    );
                }
                self.push_damage_event(ProjectileDamageEvent {
                    step,
                    target,
                    target_name: name,
                    kind: ProjectileDamageKind::Direct,
                    element: hit.element,
                    damage: final_dmg,
                    is_crit: hit.is_crit,
                    killed: predicted_killed,
                });
            }
            return;
        }
        if let Some((name, hp_after, max_hp, killed)) = self.target_registry.apply_damage(target, final_dmg) {
            {
                let mut stats = self.stats.borrow_mut();
                stats.combat_hits = stats.combat_hits.saturating_add(1);
                if killed {
                    stats.combat_kills = stats.combat_kills.saturating_add(1);
                }
            }
            if hit.is_crit {
                self.push_audio_cue(PlayAudioCue::CritHit);
            } else {
                self.push_audio_cue(PlayAudioCue::EnemyHit);
            }
            let hm_kind = if hit.is_crit {
                crate::overlay::HitmarkerKind::Crit
            } else if surface == TargetSurface::Shield {
                crate::overlay::HitmarkerKind::Shield
            } else {
                crate::overlay::HitmarkerKind::Normal
            };
            self.trigger_hitmarker_with_kind(hm_kind, killed, None);
            if killed {
                self.push_audio_cue(PlayAudioCue::EnemyDeath);
                self.award_player_xp(75u32.saturating_add(self.player_level.saturating_mul(15)));
                self.status_tracker.clear_target(target);
                self.mark_snapshot_dead_if_needed(&name);
                self.notify_phaselock_target_killed(&name);
                self.maybe_trigger_sweet_release_heal(&name);
                self.maybe_trigger_host_second_wind();
            } else if let Some(spec) = scaled_status {
                self.status_tracker
                    .roll_and_apply(target, spec, 1.0, 1.0, source_weapon_id, &mut self.loadout_rng);
            }
            if self.echo {
                let crit_tag = if hit.is_crit { " CRIT" } else { "" };
                let kill_tag = if killed { " [KILLED]" } else { "" };
                println!(
                    "hit [{}]{crit_tag} {} dmg on {name} (HP {}/{}){kill_tag}",
                    hit.element.label(),
                    ow_core::fmt::fmt_f(final_dmg, 1),
                    ow_core::fmt::fmt_f(hp_after, 1),
                    ow_core::fmt::fmt_f(max_hp, 1),
                );
            }
            self.push_damage_event(ProjectileDamageEvent {
                step,
                target,
                target_name: name,
                kind: ProjectileDamageKind::Direct,
                element: hit.element,
                damage: final_dmg,
                is_crit: hit.is_crit,
                killed,
            });
        }
    }

    pub(super) fn apply_splash_hit(&mut self, step: u64, hit: &SplashHitEvent, source_weapon_id: Option<u32>) {
        let surface = self.target_registry.target_surface(hit.target);
        let slag_mult = self.status_tracker.slag_damage_multiplier(hit.target, hit.element);
        let surf_mult = element_surface_multiplier(hit.element, surface);
        let final_dmg = hit.damage * slag_mult * surf_mult;
        let elem_chance_mult = f64::from(self.gun.skill_modifiers().elemental_chance_mult);
        let scaled_status = hit.status.map(|mut spec| {
            if (elem_chance_mult - 1.0).abs() > 1e-6 {
                spec.base_chance = (spec.base_chance * elem_chance_mult).clamp(0.0, 1.0);
            }
            spec
        });
        let splash_target_info = self.target_registry.alive_target_info(hit.target);
        if let Some((name, _, _)) = splash_target_info.as_ref()
            && let Some(entity_id) = parse_world_enemy_target_id(name)
            && self.world_encounters.is_some()
        {
            let name = name.clone();
            let world_elem = weapon_element_to_world_dot(hit.element);
            let (status_dps, status_dur) = scaled_status.map_or((0.0, 0.0), |spec| {
                let dur = if spec.duration_s.is_finite() && spec.duration_s > 0.0 {
                    spec.duration_s as f32
                } else {
                    default_status_duration_s(hit.element) as f32
                };
                (spec.dps as f32, dur)
            });
            let shooter_origin = self.mover.eye();
            if let Some(outcome) = self.damage_world_enemy_from_origin(
                entity_id,
                hit.damage as f32,
                world_elem,
                false,
                status_dps,
                status_dur,
                None,
                shooter_origin,
                true,
            ) {
                if outcome.killed {
                    self.status_tracker.clear_target(hit.target);
                }
                self.push_damage_event(ProjectileDamageEvent {
                    step,
                    target: hit.target,
                    target_name: name,
                    kind: ProjectileDamageKind::Splash,
                    element: hit.element,
                    damage: f64::from(outcome.total_damage),
                    is_crit: false,
                    killed: outcome.killed,
                });
            }
            return;
        }
        if let Some((name, _, _)) = splash_target_info.as_ref()
            && self.early_campaign.is_some()
            && (parse_early_campaign_actor_target_id(name).is_some()
                || parse_early_campaign_prop_target_id(name).is_some())
        {
            let name = name.clone();
            self.damage_early_campaign_target(
                step,
                hit.target,
                &name,
                ProjectileDamageKind::Splash,
                hit.element,
                final_dmg,
                None,
                scaled_status,
                hit.status_radius_scale,
                source_weapon_id,
            );
            return;
        }
        let is_range_target = splash_target_info
            .as_ref()
            .is_some_and(|(name, _, _)| self.is_sanctuary_range_target(name));
        if is_range_target
            && let Some((name, _, _)) = self.target_registry.alive_target_info(hit.target)
        {
            let range_elem = weapon_element_to_range(hit.element);
            let (status_dps, status_chance) = if let Some(spec) = scaled_status {
                (spec.dps, normalize_card_status_chance(spec.base_chance as f32))
            } else {
                (0.0, 0.0)
            };
            if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                &name,
                hit.damage,
                range_elem,
                false,
                status_dps,
                status_chance,
                None,
            ) {
                self.record_damaged_range_enemy(&name, dmg_ev.killed);
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                {
                    let mut stats = self.stats.borrow_mut();
                    stats.combat_hits = stats.combat_hits.saturating_add(1);
                    if dmg_ev.killed {
                        stats.combat_kills = stats.combat_kills.saturating_add(1);
                    }
                }
                self.push_audio_cue(PlayAudioCue::EnemyHit);
                let elem_rgb = (range_elem != RangeDamageElement::Kinetic)
                    .then(|| range_elem.color_rgb());
                let hm_kind = if surface == TargetSurface::Shield {
                    crate::overlay::HitmarkerKind::Shield
                } else {
                    crate::overlay::HitmarkerKind::Normal
                };
                self.trigger_hitmarker_with_kind(hm_kind, dmg_ev.killed, elem_rgb);
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
                if dmg_ev.killed {
                    self.status_tracker.clear_target(hit.target);
                }
                self.push_damage_event(ProjectileDamageEvent {
                    step,
                    target: hit.target,
                    target_name: name,
                    kind: ProjectileDamageKind::Splash,
                    element: hit.element,
                    damage: f64::from(dmg_ev.amount),
                    is_crit: false,
                    killed: dmg_ev.killed,
                });
            }
            return;
        }
        let vm_backed = self.gameplay.is_some() && self.target_registry.is_from_snapshot(hit.target);
        if vm_backed {
            if !(final_dmg.is_finite() && final_dmg > 0.0) {
                return;
            }
            if let Some((name, hp_before, max_hp)) = self.target_registry.alive_target_info(hit.target) {
                self.pending_vm_projectile_hits.push(HostProjectileDamage {
                    target_path: name.clone(),
                    damage: final_dmg,
                    is_crit: false,
                    element: hit.element,
                });
                let hp_after = (hp_before - final_dmg).max(0.0);
                let predicted_killed = hp_before > 0.0 && hp_after <= 0.0;
                if predicted_killed {
                    self.maybe_trigger_sweet_release_heal(&name);
                }
                if let Some(spec) = scaled_status {
                    self.status_tracker.roll_and_apply(
                        hit.target,
                        spec,
                        1.0,
                        hit.status_radius_scale,
                        source_weapon_id,
                        &mut self.loadout_rng,
                    );
                }
                if self.echo {
                    let kill_tag = if predicted_killed { " [KILLED]" } else { "" };
                    println!(
                        "splash [{}] {} dmg on {name} (HP {}/{}){kill_tag}",
                        hit.element.label(),
                        ow_core::fmt::fmt_f(final_dmg, 1),
                        ow_core::fmt::fmt_f(hp_after, 1),
                        ow_core::fmt::fmt_f(max_hp, 1),
                    );
                }
                self.push_damage_event(ProjectileDamageEvent {
                    step,
                    target: hit.target,
                    target_name: name,
                    kind: ProjectileDamageKind::Splash,
                    element: hit.element,
                    damage: final_dmg,
                    is_crit: false,
                    killed: predicted_killed,
                });
            }
            return;
        }
        if let Some((name, hp_after, max_hp, killed)) = self.target_registry.apply_damage(hit.target, final_dmg) {
            {
                let mut stats = self.stats.borrow_mut();
                stats.combat_hits = stats.combat_hits.saturating_add(1);
                if killed {
                    stats.combat_kills = stats.combat_kills.saturating_add(1);
                }
            }
            if killed {
                self.push_audio_cue(PlayAudioCue::EnemyDeath);
                self.status_tracker.clear_target(hit.target);
                self.mark_snapshot_dead_if_needed(&name);
                self.maybe_trigger_sweet_release_heal(&name);
                self.maybe_trigger_host_second_wind();
            } else if let Some(spec) = scaled_status {
                self.status_tracker.roll_and_apply(
                    hit.target,
                    spec,
                    1.0,
                    hit.status_radius_scale,
                    source_weapon_id,
                    &mut self.loadout_rng,
                );
            }
            if self.echo {
                let kill_tag = if killed { " [KILLED]" } else { "" };
                println!(
                    "splash [{}] {} dmg on {name} (HP {}/{}){kill_tag}",
                    hit.element.label(),
                    ow_core::fmt::fmt_f(final_dmg, 1),
                    ow_core::fmt::fmt_f(hp_after, 1),
                    ow_core::fmt::fmt_f(max_hp, 1),
                );
            }
            self.push_damage_event(ProjectileDamageEvent {
                step,
                target: hit.target,
                target_name: name,
                kind: ProjectileDamageKind::Splash,
                element: hit.element,
                damage: final_dmg,
                is_crit: false,
                killed,
            });
        }
    }

    /// Returns the registered [`ObjRef`] target handle for a live [`crate::ai::WorldEncounterDirector`]
    /// enemy, if synced into `target_registry` (`UNVERIFIED` host combat helper).
    pub fn world_enemy_target_obj(&self, entity_id: u64) -> Option<ObjRef> {
        let name = world_enemy_target_name(entity_id);
        self.target_registry.find_by_name(&name)
    }

    /// Applies a [`StatusEffectSpec`] directly to a live [`crate::ai::WorldEncounterDirector`] enemy
    /// inside [`PlayWorld::status_tracker`], synchronizing `target_registry` first when needed.
    ///
    /// Returns `false` cleanly if `entity_id` is absent, dead, or if `spec` is invalid/non-finite
    /// (`UNVERIFIED` host combat helper).
    pub fn apply_status_effect_to_world_enemy(
        &mut self,
        entity_id: u64,
        spec: StatusEffectSpec,
        source_weapon_id: Option<u32>,
    ) -> bool {
        if !spec.duration_s.is_finite()
            || spec.duration_s <= 0.0
            || !spec.dps.is_finite()
            || spec.dps < 0.0
        {
            return false;
        }
        let alive = self
            .world_encounters
            .as_ref()
            .and_then(|d| d.enemy(entity_id))
            .is_some_and(crate::ai::WorldEnemyInstance::is_alive);
        if !alive {
            return false;
        }
        let name = world_enemy_target_name(entity_id);
        let obj = match self.target_registry.find_by_name(&name) {
            Some(existing) => existing,
            None => {
                self.sync_world_encounters_snapshots_and_registry();
                match self.target_registry.find_by_name(&name) {
                    Some(synced) => synced,
                    None => return false,
                }
            }
        };
        self.status_tracker.apply(obj, spec, source_weapon_id)
    }

    /// Emits throttled elemental DoT tick VFX bursts (Burn flame embers, Shock electric arcs,
    /// Corrosive acid splatter, Slag purple droplets), subtle 3D-spatialized crackle/sizzle audio
    /// cues (per-element cooldown `>= 0.35 s`), and optional floating elemental tick damage numbers
    /// (`UNVERIFIED` host presentation tunings).
    #[allow(clippy::too_many_arguments)]
    fn emit_elemental_dot_tick_fx(
        &mut self,
        target_key: u64,
        element: DamageElement,
        position_uu: [f32; 3],
        damage_dealt: f32,
        target_alive: bool,
        discrete_tick: bool,
        emit_popups: bool,
    ) {
        let now_sec = if self.sim_time_sec.is_finite() && self.sim_time_sec >= 0.0 {
            self.sim_time_sec
        } else {
            0.0
        };
        let Some(fx) = self.skill_runtime.dot_fx_throttler_mut().evaluate_tick(
            target_key,
            element,
            position_uu,
            damage_dealt,
            target_alive,
            now_sec,
            discrete_tick,
        ) else {
            return;
        };
        if fx.emit_vfx && self.pending_elemental_bursts.len() < MAX_PENDING_ELEMENTAL_BURSTS {
            self.pending_elemental_bursts.push((
                fx.position_uu,
                damage_element_to_vfx(element),
                fx.vfx_radius_uu,
            ));
        }
        if fx.emit_audio && self.pending_world_sfx_events.len() < MAX_PENDING_WORLD_SFX_EVENTS {
            self.pending_world_sfx_events
                .push(crate::early_campaign::StoryWorldSfxEvent {
                    event_name: fx.sfx_event_name,
                    position_uu: fx.position_uu,
                    gain: fx.sfx_gain,
                    max_distance_uu: fx.sfx_max_distance_uu,
                });
        }
        if emit_popups
            && fx.emit_damage_number
            && fx.display_damage.is_finite()
            && fx.display_damage > 0.0
        {
            let popup = FloatingDamageView::new(
                fx.position_uu,
                fx.display_damage.round().max(1.0),
                damage_element_to_floating_rgba(element),
                false,
                true,
                0.0,
            );
            if self.early_campaign_floating_damage.len() >= 24 {
                self.early_campaign_floating_damage.remove(0);
            }
            self.early_campaign_floating_damage.push(popup);
            self.push_hud_floating_damage(
                [
                    f64::from(fx.position_uu[0]),
                    f64::from(fx.position_uu[1]),
                    f64::from(fx.position_uu[2]),
                ],
                fx.display_damage,
                false,
                damage_element_to_hud_number(element),
            );
        }
    }

    pub(super) fn apply_status_tick(&mut self, step: u64, tick: &StatusTickEvent) {
        if !tick.damage.is_finite() || tick.damage <= 0.0 {
            return;
        }
        let Some((target_name_init, _, _)) = self.target_registry.alive_target_info(tick.target) else {
            self.status_tracker.clear_target(tick.target);
            self.skill_runtime
                .dot_fx_throttler_mut()
                .clear_target(dot_fx_obj_target_key(tick.target));
            return;
        };
        let mode = self.skill_runtime.playthrough_mode();
        if let Some(entity_id) = parse_world_enemy_target_id(&target_name_init)
            && self.world_encounters.is_some()
        {
            let Some((enemy_surface, dir_slagged, enemy_fx_pos)) = self
                .world_encounters
                .as_ref()
                .and_then(|d| d.enemy(entity_id))
                .filter(|e| e.is_alive())
                .map(|e| {
                    let fx_pos = [
                        e.location[0] as f32,
                        e.location[1] as f32,
                        (e.location[2] + 44.0) as f32,
                    ];
                    (world_enemy_active_surface(e), e.is_slagged(), fx_pos)
                })
            else {
                self.status_tracker.clear_target(tick.target);
                self.skill_runtime
                    .dot_fx_throttler_mut()
                    .clear_target(entity_id);
                return;
            };
            let is_slagged = self.status_tracker.is_slagged(tick.target) || dir_slagged;
            let final_dmg = crate::skill_effects::eval_status_dot_tick_damage(
                tick.damage,
                tick.element,
                enemy_surface,
                is_slagged,
                mode,
            );
            if !(final_dmg.is_finite() && final_dmg > 0.0) {
                return;
            }
            let final_dmg_f32 = (final_dmg as f32)
                .clamp(0.0, crate::skill_effects::MAX_STATUS_DOT_TICK_DAMAGE as f32);
            let world_elem = weapon_element_to_world_dot(tick.element);
            if let Some(outcome) = self.damage_world_enemy_inner(
                entity_id,
                final_dmg_f32,
                world_elem,
                false,
                0.0,
                0.0,
                None,
                true,
                None,
            ) {
                if outcome.total_damage > 0.0 {
                    // `damage_world_enemy_inner` already emits the floating DoT damage popup &
                    // `FloatingDamageNumberFeed` entry; emit throttled VFX & spatial audio here.
                    self.emit_elemental_dot_tick_fx(
                        entity_id,
                        tick.element,
                        enemy_fx_pos,
                        outcome.total_damage,
                        true,
                        true,
                        false,
                    );
                }
                if outcome.killed {
                    self.status_tracker.clear_target(tick.target);
                    self.skill_runtime
                        .dot_fx_throttler_mut()
                        .clear_target(entity_id);
                }
                self.push_damage_event(ProjectileDamageEvent {
                    step,
                    target: tick.target,
                    target_name: target_name_init,
                    kind: ProjectileDamageKind::StatusDot,
                    element: tick.element,
                    damage: f64::from(outcome.total_damage),
                    is_crit: false,
                    killed: outcome.killed,
                });
            }
            return;
        }
        let surface = self.target_registry.target_surface(tick.target);
        let is_slagged = self.status_tracker.is_slagged(tick.target);
        let final_dmg = crate::skill_effects::eval_status_dot_tick_damage(
            tick.damage,
            tick.element,
            surface,
            is_slagged,
            mode,
        );
        if !(final_dmg.is_finite() && final_dmg > 0.0) {
            return;
        }
        let non_world_key = dot_fx_obj_target_key(tick.target);
        let target_fx_pos = self
            .target_registry
            .targets
            .iter()
            .find(|t| t.obj == tick.target && t.alive)
            .filter(|t| t.location.iter().all(|c| c.is_finite()))
            .map(|t| {
                [
                    t.location[0] as f32,
                    t.location[1] as f32,
                    (t.location[2] + 44.0) as f32,
                ]
            });
        if self.early_campaign.is_some()
            && parse_early_campaign_actor_target_id(&target_name_init).is_some()
        {
            let prev_log_len = self.projectile_damage_log.len();
            self.damage_early_campaign_target(
                step,
                tick.target,
                &target_name_init,
                ProjectileDamageKind::StatusDot,
                tick.element,
                final_dmg,
                None,
                None,
                1.0,
                None,
            );
            if self.projectile_damage_log.len() > prev_log_len
                && let Some(ev) = self.projectile_damage_log.last().cloned()
            {
                if ev.damage > 0.0
                    && let Some(pos) = target_fx_pos
                {
                    self.emit_elemental_dot_tick_fx(
                        non_world_key,
                        tick.element,
                        pos,
                        ev.damage as f32,
                        true,
                        true,
                        false,
                    );
                }
                if ev.killed {
                    self.skill_runtime
                        .dot_fx_throttler_mut()
                        .clear_target(non_world_key);
                }
            }
            return;
        }
        let is_range_target = self.is_sanctuary_range_target(&target_name_init);
        let vm_backed = !is_range_target
            && self.gameplay.is_some()
            && self.target_registry.is_from_snapshot(tick.target);
        if vm_backed {
            if let Some((name, hp_before, max_hp)) = self.target_registry.alive_target_info(tick.target) {
                self.pending_vm_projectile_hits.push(HostProjectileDamage {
                    target_path: name.clone(),
                    damage: final_dmg,
                    is_crit: false,
                    element: tick.element,
                });
                let hp_after = (hp_before - final_dmg).max(0.0);
                let predicted_killed = hp_before > 0.0 && hp_after <= 0.0;
                if let Some(pos) = target_fx_pos {
                    self.emit_elemental_dot_tick_fx(
                        non_world_key,
                        tick.element,
                        pos,
                        final_dmg as f32,
                        true,
                        true,
                        true,
                    );
                }
                if predicted_killed {
                    self.skill_runtime
                        .dot_fx_throttler_mut()
                        .clear_target(non_world_key);
                    self.maybe_trigger_sweet_release_heal(&name);
                }
                if self.echo {
                    let kill_tag = if predicted_killed { " [KILLED]" } else { "" };
                    println!(
                        "dot [{}] {} dmg on {name} (HP {}/{}){kill_tag}",
                        tick.element.label(),
                        ow_core::fmt::fmt_f(final_dmg, 1),
                        ow_core::fmt::fmt_f(hp_after, 1),
                        ow_core::fmt::fmt_f(max_hp, 1),
                    );
                }
                self.push_damage_event(ProjectileDamageEvent {
                    step,
                    target: tick.target,
                    target_name: name,
                    kind: ProjectileDamageKind::StatusDot,
                    element: tick.element,
                    damage: final_dmg,
                    is_crit: false,
                    killed: predicted_killed,
                });
            }
            return;
        }
        if let Some((name, hp_after, max_hp, killed)) = self.target_registry.apply_damage(tick.target, final_dmg) {
            {
                let mut stats = self.stats.borrow_mut();
                stats.combat_hits = stats.combat_hits.saturating_add(1);
                if killed {
                    stats.combat_kills = stats.combat_kills.saturating_add(1);
                }
            }
            if is_range_target {
                let range_elem = weapon_element_to_range(tick.element);
                // Pass raw `tick.damage` because `sanctuary_range.apply_elemental_damage` applies
                // Slag and elemental surface multipliers internally (avoiding double-multiplied DoTs).
                if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                    &name,
                    tick.damage,
                    range_elem,
                    false,
                    0.0,
                    0.0,
                    None,
                ) {
                    self.record_damaged_range_enemy(&name, dmg_ev.killed);
                }
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
            }
            if let Some(pos) = target_fx_pos {
                self.emit_elemental_dot_tick_fx(
                    non_world_key,
                    tick.element,
                    pos,
                    final_dmg as f32,
                    true,
                    true,
                    true,
                );
            }
            if killed {
                self.status_tracker.clear_target(tick.target);
                self.skill_runtime
                    .dot_fx_throttler_mut()
                    .clear_target(non_world_key);
                self.mark_snapshot_dead_if_needed(&name);
                self.maybe_trigger_sweet_release_heal(&name);
                self.maybe_trigger_host_second_wind();
            }
            if self.echo {
                let kill_tag = if killed { " [KILLED]" } else { "" };
                println!(
                    "dot [{}] {} dmg on {name} (HP {}/{}){kill_tag}",
                    tick.element.label(),
                    ow_core::fmt::fmt_f(final_dmg, 1),
                    ow_core::fmt::fmt_f(hp_after, 1),
                    ow_core::fmt::fmt_f(max_hp, 1),
                );
            }
            self.push_damage_event(ProjectileDamageEvent {
                step,
                target: tick.target,
                target_name: name,
                kind: ProjectileDamageKind::StatusDot,
                element: tick.element,
                damage: final_dmg,
                is_crit: false,
                killed,
            });
        }
    }

    pub(super) fn spawn_tediore_throw_if_pending(&mut self, throw_req: Option<crate::weapon::TedioreThrowRequest>) {
        let Some(req) = throw_req else {
            return;
        };
        let eye = self.mover.eye();
        let [fwd, _, _] = rotator_axes(self.mover.view);
        if let Some(proj_id) = self.projectile_world.spawn_tediore_throw(
            &req.spec,
            eye,
            fwd,
            req.card_damage,
            req.rounds_left,
            req.element,
            req.status,
            None,
        ) && self.echo
        {
            println!(
                "tediore throw #{proj_id}: {} rounds left, total dmg {} ({})",
                req.rounds_left,
                ow_core::fmt::fmt_f(req.card_damage * f64::from(req.rounds_left), 1),
                req.element.label(),
            );
        }
    }

    /// Active weapon's ADS base-spread modifier (e.g., `-0.25` for shotgun sights / Jakobs shotguns,
    /// `-0.50` for Jakobs/Dahl ARs & Jakobs pistols, `0.0` default; **UNVERIFIED** host fallback when
    /// `ZoomWeaponAttributeEffects` are not directly attached).
    pub fn active_ads_base_spread_modifier(&self) -> f32 {
        let sight_mod = crate::weapon::ads_spread_modifier(self.active_weapon_sight_part());
        if sight_mod.is_finite() && sight_mod < 0.0 {
            return sight_mod.clamp(-0.75, 0.0);
        }
        if let Some(slot) = self.loadout.as_ref().and_then(PlayLoadout::active_slot) {
            let mfr = slot.manufacturer.trim();
            return match slot.weapon_type {
                WeaponFamily::Shotgun if mfr.eq_ignore_ascii_case("Jakobs") => -0.25,
                WeaponFamily::AssaultRifle
                    if mfr.eq_ignore_ascii_case("Jakobs") || mfr.eq_ignore_ascii_case("Dahl") =>
                {
                    -0.5
                }
                WeaponFamily::Pistol if mfr.eq_ignore_ascii_case("Jakobs") => -0.5,
                _ => 0.0,
            };
        }
        0.0
    }

    /// Effective shot spread in degrees combining base weapon spread (scaled by ADS sight/weapon
    /// `active_ads_base_spread_modifier`, preserving multi-pellet shotgun spread in ADS) plus dynamic
    /// `accuracy_pool_bloom_deg` collapsed by `(1.0 - zoom_effect)`.
    pub fn effective_shot_spread_degrees(&self, accuracy_pool_bloom_deg: f64) -> f64 {
        compute_ads_shot_spread_degrees(
            self.gun.effective_spread_degrees(),
            accuracy_pool_bloom_deg,
            self.ads_state.zoom_effect(),
            self.active_ads_base_spread_modifier(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn collect_pawn_crit_targets(&self) -> Vec<crate::projectiles::PawnCritTarget> {
        let mut out = Vec::new();
        for t in &self.target_registry.targets {
            if !t.present || !t.alive {
                continue;
            }
            let Shape::Cylinder { radius, half_height } = t.shape else {
                continue;
            };
            let pt = PawnTarget::cylinder(t.obj, t.location, radius, half_height);
            let crit_spheres = parse_world_enemy_target_id(&t.name)
                .and_then(|eid| self.world_encounters.as_ref()?.enemy(eid))
                .map(crate::ai::WorldEnemyInstance::anatomical_crit_spheres)
                .unwrap_or_default();
            out.push(crate::projectiles::PawnCritTarget::from_target(pt).with_crit_spheres(crit_spheres));
        }
        out
    }

    pub(super) fn step_local_gun_and_spawn_projectiles(
        &mut self,
        step: u64,
        dt: f64,
        held: bool,
        reload_pressed: bool,
        _pawn_targets: &[PawnTarget],
        frame_arms_action: &mut Option<ArmsAction>,
        frame_shot_vfx: &mut Vec<ShotVfxEvent>,
        frame_visuals: &mut ProjectileVisualFrame,
    ) {
        self.gun.set_aiming_down_sights(self.ads_held);
        if reload_pressed {
            let was_empty_clip = self
                .gun
                .ammo()
                .is_some_and(|a| a.in_clip <= 0 && a.clip_size > 0);
            let (started, throw_req) = self.gun.begin_reload_with_throw();
            if started {
                *frame_arms_action = Some(ArmsAction::Reload);
                if self.front_end_menu.selected_class == VaultHunterClass::Mechromancer {
                    let _ = self.skill_runtime.on_reload_or_kill(!was_empty_clip);
                    self.sync_active_weapon_skill_modifiers();
                }
            }
            self.spawn_tediore_throw_if_pending(throw_req);
        }
        let was_reloading = self.gun.is_reloading();
        let eye = self.mover.eye();
        let view = self.mover.view;
        let fired = self.gun.step_combat(
            &self.empty_collision,
            &[],
            &mut self.trigger_rng,
            held,
            eye,
            view,
            dt,
            step,
        );
        if let Some(throw_req) = self.gun.take_pending_tediore_throw() {
            self.spawn_tediore_throw_if_pending(Some(throw_req));
        }
        if !was_reloading && self.gun.is_reloading() {
            frame_arms_action.get_or_insert(ArmsAction::Reload);
        }
        if let Some(combat_shot) = fired {
            *frame_arms_action = Some(ArmsAction::Fire);
            let family = self.active_weapon_family();
            let accuracy_pool_bloom_deg = {
                let pool = self.weapon_feel.accuracy_pool();
                (pool.value - pool.min_value).max(0.0)
            };
            if self.loadout.is_some() {
                self.weapon_feel.kick_fire(family);
                self.kick_crosshair_bloom(family);
            }
            let profile = self.gun.effective_firing_profile();
            let spread_deg = self.effective_shot_spread_degrees(accuracy_pool_bloom_deg);
            let pellet_count = combat_shot.pellets.len().max(1);
            let mut damage_val = combat_shot.damage.as_ref().copied().unwrap_or(0.0);
            if let Some(shattered) = self.try_shoot_wave21_boulder_along_view(
                eye,
                view,
                profile.max_range_uu.max(8_192.0),
                (damage_val as f32).max(1.0),
            ) {
                self.emit_boulder_shatter_feedback(&shattered, eye, Some(frame_visuals));
            }
            // Apply equipped gear / Badass Rank gun damage bonus + Gunzerking / Decepti0n multipliers
            // and Amp Shield bonus on full-shield shots (lane WD-INT / WD5 / WD6; UNVERIFIED host stand-in).
            let gear_gun_mult = (1.0 + f64::from(self.equipped_gear_stats.gun_damage_bonus)).max(0.1);
            // Note: Gunzerking / Anarchy / Maya Wreck gun-damage multipliers are already synced into
            // `self.gun` via `sync_active_weapon_skill_modifiers()`; apply only Zer0's cloak-breaking
            // ambush multiplier here to avoid double-stacking.
            let skill_gun_mult = if self.skill_runtime.is_cloaked() || self.action_skill.stealth_active() {
                let mult = if self.skill_runtime.is_cloaked() {
                    let (gun_mult, _) = self.skill_runtime.break_cloak_bonus();
                    let break_events = self.skill_runtime.on_player_attack();
                    self.process_skill_runtime_events(break_events, frame_visuals);
                    let _ = self.action_skill.break_deception_on_attack();
                    self.sync_active_weapon_skill_modifiers();
                    gun_mult
                } else {
                    self.action_skill.break_deception_on_attack().0
                };
                f64::from(mult)
            } else {
                1.0
            };
            damage_val *= gear_gun_mult * skill_gun_mult;
            // Evaluate `#1480` ShieldArchetype::Amp full-shield bonus + self-drain (preserving BL2
            // multi-pellet shotgun Amp split cleanly with finite/NaN guards; UNVERIFIED host stand-in).
            let active_shield_arch = self.active_shield_archetype();
            let (raw_amp_dmg, next_amp_shield) =
                active_shield_arch.try_fire_amp_shot(self.host_shield, self.host_max_shield);
            if raw_amp_dmg.is_finite() && raw_amp_dmg > 0.0 {
                let pellet_divisor = if let Ok(stats) = self.gun.stats() {
                    stats.listed_pellet_count().max(1) as f32
                } else {
                    (u32::try_from(pellet_count).unwrap_or(u32::MAX)).max(1) as f32
                };
                let amp_dmg = (raw_amp_dmg / pellet_divisor).max(0.0);
                if amp_dmg.is_finite() && amp_dmg > 0.0 {
                    damage_val += f64::from(amp_dmg);
                }
                let prev_sh = self.host_shield;
                if next_amp_shield.is_finite() && next_amp_shield < prev_sh {
                    self.host_shield = next_amp_shield.clamp(0.0, self.host_max_shield.max(0.0));
                    self.host_shield_delay_timer = self.effective_shield_recharge_delay();
                    self.handle_wave33_shield_damaged(prev_sh);
                }
            }
            let source_id = self.active_weapon_source_id();
            let crit_targets = self.collect_pawn_crit_targets();
            let spawn_rep = self.projectile_world.spawn_shot_with_crit(
                &profile,
                eye,
                view,
                pellet_count,
                spread_deg,
                damage_val,
                None,
                &mut self.projectile_pattern_index,
                &mut self.loadout_rng,
                &self.world,
                &crit_targets,
            );
            if !spawn_rep.instant_hits.is_empty() {
                let mut primary_hit: Option<ShotHit> = None;
                let mut primary_label: Option<String> = None;
                let mut best_dist = f64::INFINITY;
                let eye_f = [eye[0] as f32, eye[1] as f32, eye[2] as f32];
                let is_elemental = profile.element != DamageElement::Normal;
                for (idx, ih) in spawn_rep.instant_hits.iter().enumerate() {
                    let end_f = [ih.end_point[0] as f32, ih.end_point[1] as f32, ih.end_point[2] as f32];
                    let mut hit_normal = None;
                    if let Some(dh) = &ih.direct_hit {
                        hit_normal = Some([dh.normal[0] as f32, dh.normal[1] as f32, dh.normal[2] as f32]);
                        // Normal instant-hit spawns its impact sparks via `frame_shot_vfx`; only elemental instant-hit
                        // routes impact sparks through `frame_visuals.impacts` to avoid duplicate impact bursts.
                        let mut discarded_impacts = Vec::new();
                        let impact_sink = if is_elemental {
                            &mut frame_visuals.impacts
                        } else {
                            &mut discarded_impacts
                        };
                        self.apply_direct_hit(step, dh, source_id, impact_sink);
                        let dx = dh.point[0] - eye[0];
                        let dy = dh.point[1] - eye[1];
                        let dz = dh.point[2] - eye[2];
                        let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
                        if dist < best_dist {
                            best_dist = dist;
                            let brush = if dh.target.is_some() {
                                PAWN_HIT_BRUSH_SENTINEL
                            } else {
                                let ext = profile.trace_extent_uu.max(0.0);
                                self.world
                                    .trace(
                                        &Shape::Cylinder { radius: ext, half_height: ext },
                                        eye,
                                        add_v(eye, ih.direction, dist + 1.0),
                                    )
                                    .brush
                                    .unwrap_or(0)
                            };
                            primary_hit = Some(ShotHit {
                                point: dh.point,
                                normal: dh.normal,
                                brush,
                                distance: dist,
                            });
                            primary_label = dh.target.map(|_| "pawn".to_string());
                        }
                    }
                    for sh in &ih.splash_hits {
                        self.apply_splash_hit(step, sh, source_id);
                    }
                    if let Some(exp) = ih.explosion_vfx {
                        let _ = self.trigger_explosion_camera_shake(
                            exp.origin,
                            (exp.radius as f32 * 5.0).max(2_200.0),
                            0.65,
                        );
                        frame_visuals.explosions.push(exp);
                    }
                    if is_elemental {
                        frame_visuals.elemental_tracers.push((eye_f, end_f, profile.element));
                    } else {
                        frame_shot_vfx.push(ShotVfxEvent {
                            end_point: end_f,
                            hit_normal,
                            weapon_family: family,
                            primary_pellet: idx == 0,
                        });
                    }
                }
                let shot = Shot {
                    step: combat_shot.step,
                    origin: combat_shot.origin,
                    direction: combat_shot.aim_direction,
                    range: combat_shot.range,
                    range_source: combat_shot.range_source,
                    hit: primary_hit,
                    damage: combat_shot.damage,
                    projectiles: Some(pellet_count as f64),
                };
                self.record_shot(shot, primary_label);
            } else {
                // LightBullet / RocketProjectile launched into ProjectileWorld: live flying tracer
                // streaks render via `ProjectileVisualFrame::samples` and real impact bursts via
                // `ProjectileVisualFrame::impacts` (no fake `75 uu` stub `ShotVfxEvent` beam/sparks
                // in front of the player's face; lane W6-4). `record_shot` drives gunshot audio and
                // transient muzzle light flash cleanly.
                let shot = Shot {
                    step: combat_shot.step,
                    origin: combat_shot.origin,
                    direction: combat_shot.aim_direction,
                    range: combat_shot.range,
                    range_source: combat_shot.range_source,
                    hit: None,
                    damage: combat_shot.damage,
                    projectiles: Some(pellet_count as f64),
                };
                self.record_shot(shot, None);
            }
        }
        self.sync_active_slot_ammo(
            self.gun.ammo().map(|a| a.in_clip),
            self.gun.ammo().and_then(|a| a.total_ammo),
        );
    }

    pub(super) fn step_projectiles_and_statuses(
        &mut self,
        step: u64,
        dt: f64,
        _pawn_targets: &[PawnTarget],
        frame_visuals: &mut ProjectileVisualFrame,
    ) {
        let source_id = self.active_weapon_source_id();
        if !self.projectile_world.is_empty() {
            let crit_targets = self.collect_pawn_crit_targets();
            let rep = self
                .projectile_world
                .step_with_crit(dt, &self.world, &crit_targets, &mut self.loadout_rng);
            for dh in &rep.direct_hits {
                self.apply_direct_hit(step, dh, source_id, &mut frame_visuals.impacts);
            }
            for sh in &rep.splash_hits {
                self.apply_splash_hit(step, sh, source_id);
            }
            for exp in &rep.explosions {
                let _ = self.trigger_explosion_camera_shake(
                    exp.origin,
                    (exp.radius as f32 * 5.0).max(2_200.0),
                    0.65,
                );
            }
            frame_visuals.explosions.extend(rep.explosions);
            frame_visuals.samples = rep.render_samples;
        } else {
            frame_visuals.samples.clear();
        }
        let dot_ticks = self.status_tracker.step(dt);
        for tick in &dot_ticks {
            self.apply_status_tick(step, tick);
        }
    }

    /// Triggers Maya's Cloud Kill corrosive acid zone on gun hit when `cloud_kill_rank > 0`
    /// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub(super) fn maybe_trigger_maya_cloud_kill(&mut self, impact_pos: [f64; 3]) {
        if self.front_end_menu.selected_class != VaultHunterClass::Siren
            || self.live_skill_mods.cloud_kill_rank == 0
            || !impact_pos.iter().all(|c| c.is_finite())
        {
            return;
        }
        let pos = [impact_pos[0] as f32, impact_pos[1] as f32, impact_pos[2] as f32];
        let level = self.player_level.clamp(1, 80) as u8;
        if self
            .skill_runtime
            .trigger_cloud_kill(pos, &self.live_skill_mods, level)
        {
            self.pending_elemental_bursts
                .push((pos, VfxElement::Corrosive, 180.0));
        }
        let _ = self.trigger_wave17_cloud_kill_on_hit(pos);
    }

    /// Deterministic `[0.0, 1.0]` roll from `loadout_rng` for Maya skill chance checks (`UNVERIFIED`).
    fn next_maya_skill_roll_01(&mut self) -> f32 {
        ow_core::rand::frand_f32(self.loadout_rng.engine_seeded()).clamp(0.0, 1.0)
    }

    /// Returns `true` when `entity_id` is currently Maya's `Thoughtlock`-charmed ally/distraction
    /// (`UNVERIFIED` host stand-in).
    pub(super) fn is_thoughtlocked_world_enemy(&self, entity_id: u64) -> bool {
        if self.front_end_menu.selected_class != VaultHunterClass::Siren
            || !self.skill_runtime.is_phaselock_charmed()
        {
            return false;
        }
        let masked_id = (entity_id as u32) & !SKILL_RANGE_TARGET_ID_BIT;
        self.skill_runtime.phaselock_target_id() == Some(masked_id)
    }

    /// Harmony `Sustenance`: passive missing-health regeneration (`0.4%/rank` of missing HP/s)
    /// while Maya is alive outside FFYL (`UNVERIFIED` host stand-in).
    pub(super) fn tick_maya_sustenance_regen(&mut self, dt_sec: f32) {
        if self.front_end_menu.selected_class != VaultHunterClass::Siren
            || !dt_sec.is_finite()
            || dt_sec <= 0.0
            || self.host_down.phase() != DownPhase::Alive
            || self.is_player_downed_by_vm()
            || !self.host_health.is_finite()
            || !self.host_max_health.is_finite()
            || self.host_health <= 0.0
            || self.host_health >= self.host_max_health
        {
            return;
        }
        let regen_ps = self
            .live_skill_mods
            .active_sustenance_regen_per_sec(self.host_health, self.host_max_health);
        if regen_ps.is_finite() && regen_ps > 0.0 {
            self.heal_host_player(regen_ps * dt_sec);
        }
    }

    /// Read-only snapshot of Maya's live Wave 26 [`crate::skill_effects::BlightPhoenixAuraState`]
    /// (`UNVERIFIED` host live-glue).
    pub fn maya_blight_phoenix_aura_state(&self) -> crate::skill_effects::BlightPhoenixAuraState {
        self.target_registry.blight_phoenix_aura
    }

    /// Harmony `Life Tap` (Wave 26 [`crate::skill_effects::LifeTapHealCalc`], `0..=11` Class Mod
    /// rank-safe): converts combat damage dealt while kill skills are active into finite Maya HP
    /// clamped strictly to missing health (`UNVERIFIED` host live-glue).
    pub(super) fn apply_maya_life_tap_heal(&mut self, dealt_damage: f32) -> f32 {
        if !(dealt_damage.is_finite() && dealt_damage > 0.0)
            || self.front_end_menu.selected_class != VaultHunterClass::Siren
            || self.host_down.phase() != DownPhase::Alive
        {
            return 0.0;
        }
        let calc = crate::skill_effects::LifeTapHealCalc::from_modifiers(
            &self.live_skill_mods,
            self.skill_runtime.is_kill_skill_active(),
            dealt_damage,
        );
        if calc.effective_rank == 0 || !calc.kill_skill_active {
            return 0.0;
        }
        let missing_hp = if self.host_max_health.is_finite() && self.host_health.is_finite() {
            (self.host_max_health - self.host_health).max(0.0)
        } else {
            0.0
        };
        let heal = crate::skill_effects::LifeTapHealCalc::compute_capped(
            calc.effective_rank,
            calc.kill_skill_active,
            calc.dealt_damage,
            missing_hp,
        );
        if heal.is_finite() && heal > 0.0 {
            self.heal_host_player(heal);
            heal
        } else {
            0.0
        }
    }

    /// Cataclysm `Blight Phoenix` (Wave 26 [`crate::skill_effects::BlightPhoenixAuraState`],
    /// `0..=11` Class Mod rank-safe): ticks periodic Fire + Corrosive aura pulses while Maya's
    /// kill-skill window is active and damages nearby living `world_encounters` enemies within
    /// `pulse.radius_uu` (respecting Captain Flynt Fire immunity & finite damage guards, zero
    /// double-ticks against `skill_runtime`; `UNVERIFIED` host live-glue).
    pub(super) fn tick_maya_blight_phoenix_damage(&mut self, dt_sec: f32) {
        // Always drain legacy `skill_runtime` pulses so they never accumulate or double-tick.
        let _ = self.skill_runtime.drain_blight_phoenix_damage_pulses();

        if self.front_end_menu.selected_class != VaultHunterClass::Siren {
            self.target_registry.blight_phoenix_aura.clear();
            return;
        }
        let level_u8 = self.player_level.clamp(1, 80) as u8;
        let rank = self
            .live_skill_mods
            .effective_rank(crate::skill_effects::MayaSkillId::BlightPhoenix)
            .min(crate::skill_effects::MAX_BOOSTED_SKILL_RANK);
        if rank == 0 {
            self.target_registry.blight_phoenix_aura =
                crate::skill_effects::BlightPhoenixAuraState::new(0, level_u8);
            return;
        }
        if self.target_registry.blight_phoenix_aura.effective_rank != rank
            || self.target_registry.blight_phoenix_aura.player_level != level_u8
        {
            let prev = self.target_registry.blight_phoenix_aura;
            let mut rebuilt = crate::skill_effects::BlightPhoenixAuraState::from_modifiers(
                &self.live_skill_mods,
                level_u8,
            );
            rebuilt.active = prev.active;
            rebuilt.remaining_sec = prev.remaining_sec;
            rebuilt.tick_accum_sec = prev.tick_accum_sec;
            rebuilt.ticks_emitted = prev.ticks_emitted;
            self.target_registry.blight_phoenix_aura = rebuilt;
        }

        let clean_dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec
        } else {
            0.0
        };
        let kill_rem = self.skill_runtime.kill_skill_remaining_sec();
        if kill_rem > 0.0 {
            let desired_rem = kill_rem + clean_dt;
            if !self.target_registry.blight_phoenix_aura.active
                || desired_rem > self.target_registry.blight_phoenix_aura.remaining_sec + 1e-3
            {
                self.target_registry
                    .blight_phoenix_aura
                    .trigger_kill(desired_rem);
            }
        } else if self.target_registry.blight_phoenix_aura.active {
            if self.target_registry.blight_phoenix_aura.remaining_sec > clean_dt + 0.05 {
                // Kill skills were explicitly cleared before natural expiry (e.g. respec).
                self.target_registry.blight_phoenix_aura.clear();
                return;
            }
        } else {
            return;
        }

        let Some(pulse) = self.target_registry.blight_phoenix_aura.current_pulse() else {
            return;
        };
        let emitted = self.target_registry.blight_phoenix_aura.step(clean_dt);
        if emitted == 0 {
            return;
        }

        let origin = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            self.mover.location[2] as f32,
        ];
        if !origin.iter().all(|c| c.is_finite())
            || !pulse.radius_uu.is_finite()
            || pulse.radius_uu <= 0.0
        {
            return;
        }
        let r2 = f64::from(pulse.radius_uu) * f64::from(pulse.radius_uu);
        let status_dmg = if pulse.status_damage.is_finite() && pulse.status_damage >= 0.0 {
            pulse.status_damage
        } else {
            0.0
        };
        let targets: Vec<(u64, [f64; 3])> = self
            .world_encounters
            .as_ref()
            .map(|director| {
                director
                    .enemies()
                    .iter()
                    .filter(|(_, e)| {
                        e.is_alive() && e.location.iter().all(|c| c.is_finite())
                    })
                    .filter_map(|(&id, e)| {
                        let dx = e.location[0] - f64::from(origin[0]);
                        let dy = e.location[1] - f64::from(origin[1]);
                        let dz = e.location[2] - f64::from(origin[2]);
                        let d2 = dx * dx + dy * dy + dz * dz;
                        (d2.is_finite() && d2 <= r2).then_some((id, e.location))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if targets.is_empty() {
            return;
        }
        for _ in 0..emitted {
            self.pending_elemental_bursts.push((
                origin,
                VfxElement::Fire,
                pulse.radius_uu.clamp(64.0, 260.0),
            ));
            self.pending_elemental_bursts.push((
                origin,
                VfxElement::Corrosive,
                pulse.radius_uu.clamp(64.0, 260.0),
            ));
            for &(eid, loc) in &targets {
                if pulse.incendiary_damage.is_finite() && pulse.incendiary_damage > 0.0 {
                    let _ = self.damage_world_enemy(
                        eid,
                        pulse.incendiary_damage,
                        Some(crate::ai::ElementalDotKind::Fire),
                        false,
                        status_dmg,
                        3.0,
                        Some(loc),
                    );
                }
                if pulse.corrosive_damage.is_finite() && pulse.corrosive_damage > 0.0 {
                    let _ = self.damage_world_enemy(
                        eid,
                        pulse.corrosive_damage,
                        Some(crate::ai::ElementalDotKind::Corrosive),
                        false,
                        status_dmg,
                        3.0,
                        Some(loc),
                    );
                }
            }
        }
    }

    /// Cataclysm `Immolate`: applies bonus Incendiary damage on bullet hits fired while Maya is
    /// in Fight For Your Life (`UNVERIFIED` host stand-in).
    fn maybe_apply_maya_immolate_world_enemy(
        &mut self,
        step: u64,
        entity_id: u64,
        target: ObjRef,
        target_name: &str,
        base_hit_damage: f32,
        hit_point: [f64; 3],
    ) {
        if self.front_end_menu.selected_class != VaultHunterClass::Siren {
            return;
        }
        let in_ffyl = self.host_down.phase() == DownPhase::Downed || self.is_player_downed_by_vm();
        let level_u8 = self.player_level.clamp(1, 80) as u8;
        let Some(imm) = self
            .live_skill_mods
            .active_immolate_bonus_damage(in_ffyl, base_hit_damage, level_u8)
        else {
            return;
        };
        if let Some(imm_out) = self.damage_world_enemy(
            entity_id,
            imm.bonus_fire_damage,
            Some(crate::ai::ElementalDotKind::Fire),
            false,
            imm.status_damage,
            3.0,
            Some(hit_point),
        ) {
            if imm_out.killed {
                self.status_tracker.clear_target(target);
            }
            self.push_damage_event(ProjectileDamageEvent {
                step,
                target,
                target_name: target_name.to_string(),
                kind: ProjectileDamageKind::Direct,
                element: DamageElement::Fire,
                damage: f64::from(imm_out.total_damage),
                is_crit: false,
                killed: imm_out.killed,
            });
        }
    }

    /// Cataclysm `Chain Reaction` (Wave 26 [`crate::skill_effects::ChainReactionRoll`] +
    /// [`crate::projectiles::select_ricochet_redirect_excluding_victim`], `0..=11` Class Mod
    /// rank-safe): while Phaselock is active, bullet hits roll single-hop ricochet (`<= 0.88` at
    /// `11/5`) and redirect strictly once to a distinct nearby living hostile within
    /// `BULLET_REFLECTION_RADIUS_UU` (never self-hitting victim, never infinite bounce chains;
    /// `UNVERIFIED` host live-glue).
    #[allow(clippy::too_many_arguments)]
    fn maybe_trigger_maya_chain_reaction(
        &mut self,
        step: u64,
        excluded_entity_id: u64,
        victim_target: ObjRef,
        impact_point: [f64; 3],
        base_damage: f32,
        element: DamageElement,
        hops_used: u8,
        frame_impacts: &mut Vec<([f32; 3], [f32; 3], DamageElement)>,
    ) {
        if self.front_end_menu.selected_class != VaultHunterClass::Siren
            || hops_used >= crate::skill_effects::CHAIN_REACTION_MAX_HOPS
            || !base_damage.is_finite()
            || base_damage <= 0.0
            || !impact_point.iter().all(|c| c.is_finite())
        {
            return;
        }
        let phaselock_active = self.phaselock_play.is_active()
            || self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Active;
        if !phaselock_active
            || self
                .live_skill_mods
                .effective_rank(crate::skill_effects::MayaSkillId::ChainReaction)
                == 0
        {
            return;
        }
        let roll_u = self.next_maya_skill_roll_01().clamp(0.0, 0.999_999_94);
        let chain_roll = crate::skill_effects::ChainReactionRoll::from_modifiers(
            &self.live_skill_mods,
            phaselock_active,
            hops_used,
            roll_u,
        );
        if !chain_roll.is_triggered() {
            return;
        }
        let next_hops = chain_roll.next_hop_count();
        if next_hops > crate::skill_effects::CHAIN_REACTION_MAX_HOPS {
            return;
        }

        let mut candidates: Vec<(ObjRef, V3)> = Vec::new();
        let mut cand_entity_map: Vec<(ObjRef, u64)> = Vec::new();
        if let Some(director) = self.world_encounters.as_ref() {
            for (&id, enemy) in director.enemies() {
                if id == excluded_entity_id
                    || !enemy.is_alive()
                    || !enemy.location.iter().all(|c| c.is_finite())
                {
                    continue;
                }
                let cand_name = world_enemy_target_name(id);
                if let Some(cand_obj) = self.target_registry.find_by_name(&cand_name) {
                    if cand_obj == victim_target {
                        continue;
                    }
                    candidates.push((cand_obj, enemy.location));
                    cand_entity_map.push((cand_obj, id));
                }
            }
        }
        if candidates.is_empty() {
            return;
        }
        let ricochet_speed = (12_000.0 * crate::projectiles::RICOCHET_REFLECTION_SPEED_SCALE)
            .min(crate::projectiles::MAX_PROJECTILE_SPEED_UU_S);
        let max_radius_uu = f64::from(crate::skill_effects::BULLET_REFLECTION_RADIUS_UU);
        let Some((ricochet_obj, redirect)) =
            crate::projectiles::select_ricochet_redirect_excluding_victim(
                impact_point,
                victim_target,
                &candidates,
                ricochet_speed,
                max_radius_uu,
                hops_used,
            )
        else {
            return;
        };
        if redirect.hops_used > crate::projectiles::MAX_RICOCHET_HOPS {
            return;
        }
        let Some(&(_, ricochet_id)) = cand_entity_map.iter().find(|&&(obj, _)| obj == ricochet_obj)
        else {
            return;
        };
        if ricochet_id == excluded_entity_id {
            return;
        }
        let ricochet_loc = redirect.target_pos;
        let ric_pt_f32 = [
            ricochet_loc[0] as f32,
            ricochet_loc[1] as f32,
            ricochet_loc[2] as f32,
        ];
        frame_impacts.push((ric_pt_f32, [0.0, 0.0, 1.0], element));
        // Calls `damage_world_enemy` directly — strictly single-hop, never recurses into
        // `maybe_trigger_maya_chain_reaction` (`UNVERIFIED` host live-glue).
        if let Some(outcome) = self.damage_world_enemy(
            ricochet_id,
            base_damage,
            weapon_element_to_world_dot(element),
            false,
            0.0,
            0.0,
            Some(ricochet_loc),
        ) {
            let target_name = world_enemy_target_name(ricochet_id);
            if outcome.killed {
                self.status_tracker.clear_target(ricochet_obj);
            }
            self.push_damage_event(ProjectileDamageEvent {
                step,
                target: ricochet_obj,
                target_name,
                kind: ProjectileDamageKind::Direct,
                element,
                damage: f64::from(outcome.total_damage),
                is_crit: false,
                killed: outcome.killed,
            });
        }
    }

    /// Public entry point for deterministic host/E2E combat verification routing straight through
    /// `apply_direct_hit` on a `world_encounters` target (zero duplicate logic; `UNVERIFIED`).
    pub fn apply_maya_direct_hit_to_world_enemy(
        &mut self,
        entity_id: u64,
        base_damage: f64,
        element: DamageElement,
        is_crit: bool,
    ) -> bool {
        let target_name = world_enemy_target_name(entity_id);
        let Some((target, point)) = self
            .target_registry
            .targets
            .iter()
            .find(|t| t.alive && t.name == target_name)
            .map(|t| (t.obj, t.location))
        else {
            return false;
        };
        let hit = DirectHitEvent {
            projectile_id: 0,
            kind: ProjectileKind::LightBullet,
            target: Some(target),
            point,
            normal: [0.0, 0.0, 1.0],
            direction: [1.0, 0.0, 0.0],
            damage: base_damage,
            element,
            is_crit,
            bone_name: None,
            status: None,
            owner_pawn: None,
        };
        let mut impacts = Vec::new();
        self.apply_direct_hit(0, &hit, None, &mut impacts);
        true
    }

    /// Public entry point for deterministic host/E2E verification of incoming AI damage routing
    /// straight through `apply_incoming_ai_enemy_damage` (`UNVERIFIED`).
    pub fn apply_incoming_enemy_hit_for_test(
        &mut self,
        raw_damage: f32,
        attacker_pos: [f64; 3],
        attacker_id: &str,
        subsystem: &str,
    ) {
        self.apply_incoming_ai_enemy_damage(raw_damage, attacker_pos, attacker_id, subsystem, false);
    }

    /// Public helper refreshing Maya's kill-skill window for deterministic host/E2E tests (`UNVERIFIED`).
    pub fn trigger_maya_enemy_kill_for_test(&mut self) -> bool {
        self.skill_runtime.on_enemy_killed(1)
    }

    /// Routes direct, splash, melee, turret, companion, or vehicle damage into a live
    /// [`crate::ai::WorldEncounterDirector`] enemy, syncing `target_registry`, spawning loot & XP on kill,
    /// and advancing [`CampaignMissionRunner`] kill objectives (lane PHASE-BC-LIVE-WIRE, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn damage_world_enemy(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<crate::ai::ElementalDotKind>,
        is_crit: bool,
        status_dps: f32,
        status_duration: f32,
        hit_pos: Option<[f64; 3]>,
    ) -> Option<crate::ai::WorldEnemyDamageOutcome> {
        self.damage_world_enemy_inner(
            entity_id,
            raw_damage,
            element,
            is_crit,
            status_dps,
            status_duration,
            hit_pos,
            false,
            None,
        )
    }

    /// Routes directional player/turret gunfire or splash damage into a live
    /// [`crate::ai::WorldEncounterDirector`] enemy via
    /// [`crate::ai::WorldEncounterDirector::apply_damage_from_origin`], enforcing Bad Maw's frontal
    /// riot-shield deflection cone for non-splash shots while flanking, rear, splash/explosive,
    /// Phaselocked, and staggered hits deal full damage (`UNVERIFIED` host stand-in).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn damage_world_enemy_from_origin(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<crate::ai::ElementalDotKind>,
        is_crit: bool,
        status_dps: f32,
        status_duration: f32,
        hit_pos: Option<[f64; 3]>,
        shooter_origin: [f64; 3],
        is_splash: bool,
    ) -> Option<crate::ai::WorldEnemyDamageOutcome> {
        self.damage_world_enemy_inner(
            entity_id,
            raw_damage,
            element,
            is_crit,
            status_dps,
            status_duration,
            hit_pos,
            false,
            Some((shooter_origin, is_splash)),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn damage_world_enemy_inner(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<crate::ai::ElementalDotKind>,
        is_crit: bool,
        status_dps: f32,
        status_duration: f32,
        hit_pos: Option<[f64; 3]>,
        pre_multiplied_dot: bool,
        incoming_origin: Option<([f64; 3], bool)>,
    ) -> Option<crate::ai::WorldEnemyDamageOutcome> {
        if !raw_damage.is_finite() || raw_damage <= 0.0 {
            return None;
        }
        let player_level = self.player_level;
        let early_flynt_fire_immune = self
            .early_campaign
            .as_ref()
            .is_some_and(|ec| ec.is_boss_fire_immune(crate::early_campaign::BOSS_ID_CAPTAIN_FLYNT));
        let host_phaselocked =
            self.is_locked_phaselock_target(&world_enemy_target_name(entity_id));
        let skag_mouth_crit_mult = if is_crit && !pre_multiplied_dot {
            let m = self.skag_mouth_crit_multiplier(entity_id);
            if m.is_finite() && m > 1.0 { m } else { 1.0 }
        } else {
            1.0
        };
        let (
            archetype,
            is_boss,
            enemy_loc,
            boss_sync,
            outcome,
            pending_sfx,
            was_shield_blocked,
            was_flynt_fire_immune,
        ) = {
            let director = self.world_encounters.as_mut()?;
            let (
                archetype,
                is_boss,
                enemy_loc,
                enemy_level,
                boss_id,
                member_id,
                ai_flynt_cloak_immune,
                enemy_has_shield,
                enemy_is_slagged,
            ) = {
                let e = director.enemy(entity_id)?;
                if !e.is_alive() {
                    return None;
                }
                let member_id = e
                    .scripted_id
                    .clone()
                    .or_else(|| e.inferred_boss_member_id().map(str::to_string));
                let ai_cloak = e.flynt_state.is_some_and(|fs| {
                    fs.phase == crate::ai::FlyntPhase::FlameCloakActive
                        && fs.cloak_remaining_sec > 0.0
                });
                (
                    e.archetype,
                    e.is_boss,
                    e.location,
                    e.enemy_level,
                    e.boss_id.clone(),
                    member_id,
                    ai_cloak,
                    e.shield.is_finite() && e.shield > 0.0,
                    e.is_slagged(),
                )
            };
            let is_flynt = archetype == crate::ai::WorldEnemyKind::BossCaptainFlynt
                || boss_id.as_deref() == Some(crate::early_campaign::BOSS_ID_CAPTAIN_FLYNT);
            let flynt_fire_immune = early_flynt_fire_immune || ai_flynt_cloak_immune;
            if is_flynt
                && flynt_fire_immune
                && element == Some(crate::ai::ElementalDotKind::Fire)
            {
                // Captain Flynt's `FlameCloakActive` / `FlyntFlameCloakEnraged` phase is 100% FireImmune:
                // resist fire damage and fire DoTs to 0 without reducing HP (`UNVERIFIED` host stand-in).
                (
                    archetype,
                    is_boss,
                    enemy_loc,
                    None,
                    crate::ai::WorldEnemyDamageOutcome {
                        shield_damage: 0.0,
                        health_damage: 0.0,
                        total_damage: 0.0,
                        killed: false,
                        loot: None,
                    },
                    Vec::new(),
                    false,
                    true,
                )
            } else {
                let level_mult_raw =
                    level_difference_damage_multiplier(player_level, enemy_level, true);
                let level_mult = if level_mult_raw.is_finite() && level_mult_raw > 0.0 {
                    level_mult_raw
                } else {
                    1.0
                };
                let crit_flynt_mult = if is_flynt
                    && flynt_fire_immune
                    && is_crit
                    && element != Some(crate::ai::ElementalDotKind::Fire)
                {
                    1.25
                } else {
                    1.0
                };
                let scaled_damage =
                    raw_damage * level_mult * crit_flynt_mult * skag_mouth_crit_mult;
                if !scaled_damage.is_finite() || scaled_damage <= 0.0 {
                    return None;
                }
                // When `apply_status_tick` has already applied `slag_mult * surf_mult` (`pre_multiplied_dot`),
                // divide out `director.apply_damage`'s internal slag & active-layer surface multipliers so
                // they are applied exactly once while preserving Flynt fire-resistance, Technical windows,
                // and two-stage shield-to-health overflow.
                let director_damage = if pre_multiplied_dot {
                    let dir_slag = if enemy_is_slagged
                        && element != Some(crate::ai::ElementalDotKind::Slag)
                    {
                        crate::ai::SLAG_DAMAGE_MULTIPLIER
                    } else {
                        1.0
                    };
                    let dir_layer_mult = if enemy_has_shield {
                        element.map_or(1.0, crate::ai::ElementalDotKind::vs_shield_multiplier)
                    } else if archetype.is_armored() {
                        element.map_or(1.0, crate::ai::ElementalDotKind::vs_armor_multiplier)
                    } else {
                        element.map_or(1.0, crate::ai::ElementalDotKind::vs_flesh_multiplier)
                    };
                    let denom = dir_slag * dir_layer_mult;
                    if denom.is_finite() && denom > 1e-6 {
                        scaled_damage / denom
                    } else {
                        scaled_damage
                    }
                } else {
                    scaled_damage
                };
                let was_staggered_before = director
                    .enemy(entity_id)
                    .is_some_and(crate::ai::WorldEnemyInstance::is_staggered);
                let hit_impact = if incoming_origin.is_some_and(|(_, is_splash)| is_splash) {
                    crate::ai::EnemyHitImpactKind::ExplosiveHeavy
                } else if is_crit {
                    crate::ai::EnemyHitImpactKind::CriticalHit
                } else {
                    crate::ai::EnemyHitImpactKind::BodyHit
                };
                let (outcome, was_shield_blocked) =
                    if let Some((shooter_origin, is_splash)) = incoming_origin
                        && !pre_multiplied_dot
                    {
                        let blocks_before = director.pending_shield_blocks().len();
                        let shield_hit_zone = if is_crit {
                            crate::ai::EnemyShieldHitZone::Head
                        } else if let Some(hp) = hit_pos
                            && hp[2].is_finite()
                            && enemy_loc[2].is_finite()
                            && hp[2] < enemy_loc[2] - 28.0
                        {
                            crate::ai::EnemyShieldHitZone::Feet
                        } else {
                            crate::ai::EnemyShieldHitZone::Body
                        };
                        let out = director.apply_damage_from_origin_with_zone(
                            entity_id,
                            director_damage,
                            element,
                            hit_impact,
                            shooter_origin,
                            is_splash || host_phaselocked,
                            shield_hit_zone,
                        )?;
                        let blocked = director.pending_shield_blocks().len() > blocks_before
                            || (!is_splash
                                && !host_phaselocked
                                && out.total_damage <= 0.0
                                && out.shield_damage <= 0.0
                                && out.health_damage <= 0.0
                                && !out.killed);
                        (out, blocked)
                    } else {
                        (director.apply_damage(entity_id, director_damage, element)?, false)
                    };
                if outcome.killed {
                    let _ = director.trigger_death_collapse(entity_id);
                } else if !pre_multiplied_dot && !was_shield_blocked {
                    // Wave 36 (#1501): route live hit-stagger & crit-flinch cleanly through
                    // `resolve_stagger_window` -> `trigger_hit_flinch` / `apply_stagger` so every
                    // archetype (Bullymongs, Bandits, Psychos, Skags, Bruisers, Nomads, Bad Maw)
                    // honors its poise threshold and post-stagger immunity window (`UNVERIFIED`).
                    let src_xy = incoming_origin
                        .map(|(orig, _)| [orig[0], orig[1]])
                        .filter(|xy| xy[0].is_finite() && xy[1].is_finite())
                        .unwrap_or([self.mover.location[0], self.mover.location[1]]);
                    let dir_xy = [enemy_loc[0] - src_xy[0], enemy_loc[1] - src_xy[1]];
                    let impulse_spd = match hit_impact {
                        crate::ai::EnemyHitImpactKind::ExplosiveHeavy => 240.0,
                        crate::ai::EnemyHitImpactKind::CriticalHit => 220.0,
                        crate::ai::EnemyHitImpactKind::ShotgunBlast
                        | crate::ai::EnemyHitImpactKind::MeleeImpact => 165.0,
                        crate::ai::EnemyHitImpactKind::BodyHit => 145.0,
                    };
                    if let Some(stagger_sec) =
                        director.resolve_stagger_window(entity_id, outcome.total_damage, hit_impact)
                    {
                        if !director.trigger_hit_flinch(entity_id, dir_xy, impulse_spd, stagger_sec)
                        {
                            let _ = director.apply_stagger(entity_id, stagger_sec);
                        }
                    } else if !was_staggered_before
                        && director
                            .enemy(entity_id)
                            .is_some_and(crate::ai::WorldEnemyInstance::is_staggered)
                    {
                        // `apply_damage_from_origin_with_zone` just staggered this enemy on this
                        // hit; apply horizontal knockback impulse without altering its stagger
                        // duration or immunity window (`UNVERIFIED`).
                        let _ = director.trigger_hit_flinch(entity_id, dir_xy, impulse_spd, 0.0);
                    }
                }
                let pending_sfx = director.drain_pending_sfx_events();
                if !outcome.killed
                    && !was_shield_blocked
                    && let Some(dot_kind) = element
                    && status_duration.is_finite()
                    && status_duration > 0.0
                    && status_dps.is_finite()
                    && status_dps >= 0.0
                {
                    let _ = director.apply_elemental_dot(
                        entity_id,
                        crate::ai::ActiveElementalDot {
                            kind: dot_kind,
                            dps: status_dps,
                            remaining_sec: status_duration,
                        },
                    );
                }
                let boss_sync = director
                    .enemy(entity_id)
                    .filter(|e| e.is_alive())
                    .map(|e| (boss_id, member_id, e.hp, e.max_hp));
                (
                    archetype,
                    is_boss,
                    enemy_loc,
                    boss_sync,
                    outcome,
                    pending_sfx,
                    was_shield_blocked,
                    false,
                )
            }
        };
        if !pending_sfx.is_empty() {
            self.pending_world_sfx_events.extend(pending_sfx);
        }
        if was_flynt_fire_immune {
            // Captain Flynt full Fire immunity: emit zero-damage `RESIST!` callout (suppressing
            // fake "1") and `HitmarkerKind::Blocked` without HP damage or Fire DoT (`UNVERIFIED`).
            let popup_pos = hit_pos
                .filter(|p| p.iter().all(|c| c.is_finite()))
                .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32 + 32.0])
                .or_else(|| {
                    enemy_loc.iter().all(|c| c.is_finite()).then_some([
                        enemy_loc[0] as f32,
                        enemy_loc[1] as f32,
                        enemy_loc[2] as f32 + 48.0,
                    ])
                });
            if let Some(popup_pos) = popup_pos {
                let popup = FloatingDamageView::new_with_callout(
                    popup_pos,
                    0.0,
                    [156, 190, 224, 255],
                    crate::overlay::FloatingDamageCallout::Resist,
                    pre_multiplied_dot,
                    0.0,
                );
                if self.early_campaign_floating_damage.len() >= 24 {
                    self.early_campaign_floating_damage.remove(0);
                }
                self.early_campaign_floating_damage.push(popup);
            }
            if !pre_multiplied_dot {
                self.trigger_hitmarker_with_kind(
                    crate::overlay::HitmarkerKind::Blocked,
                    false,
                    Some([1.0, 0.42, 0.12]),
                );
            }
            return Some(outcome);
        }
        if was_shield_blocked {
            // Deflected by Bad Maw's frontal riot shield: emit metallic ricochet cue, zero-damage
            // `BLOCKED!` callout (suppressing fake "1"), `HitmarkerKind::Blocked`, and riot-shield
            // deflect spark VFX without HP damage or elemental DoT (`UNVERIFIED` host stand-in).
            self.push_audio_cue(PlayAudioCue::BulletImpactMetal);
            let impact_f32 = hit_pos
                .filter(|p| p.iter().all(|c| c.is_finite()))
                .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32])
                .or_else(|| {
                    enemy_loc.iter().all(|c| c.is_finite()).then_some([
                        enemy_loc[0] as f32,
                        enemy_loc[1] as f32,
                        enemy_loc[2] as f32 + 48.0,
                    ])
                });
            if let Some(impact_pos) = impact_f32 {
                let popup = FloatingDamageView::new_with_callout(
                    [impact_pos[0], impact_pos[1], impact_pos[2] + 32.0],
                    0.0,
                    [208, 216, 226, 255],
                    crate::overlay::FloatingDamageCallout::Blocked,
                    false,
                    0.0,
                );
                if self.early_campaign_floating_damage.len() >= 24 {
                    self.early_campaign_floating_damage.remove(0);
                }
                self.early_campaign_floating_damage.push(popup);
                let src = incoming_origin
                    .map(|(orig, _)| orig)
                    .filter(|o| o.iter().all(|c| c.is_finite()))
                    .unwrap_or_else(|| self.mover.eye());
                let shield_normal = if enemy_loc.iter().all(|c| c.is_finite())
                    && src.iter().all(|c| c.is_finite())
                {
                    [
                        (src[0] - enemy_loc[0]) as f32,
                        (src[1] - enemy_loc[1]) as f32,
                        ((src[2] - enemy_loc[2]) * 0.25) as f32,
                    ]
                } else {
                    [0.0, 0.0, 1.0]
                };
                self.push_wave13_vfx_event(super::world_impl_b::Wave13VfxEvent::RiotShieldDeflect {
                    hit_pos: impact_pos,
                    shield_normal,
                });
                self.push_audio_cue(PlayAudioCue::RiotShieldRicochet);
                self.push_wave14_spatial_audio_cue(
                    PlayAudioCue::RiotShieldRicochet,
                    impact_pos,
                    1_800.0,
                );
                let inline_feedback = self
                    .world_encounters
                    .as_ref()
                    .and_then(|d| d.pending_shield_blocks().last().cloned())
                    .map(|event| {
                        let is_boss_shield = event.cue_tag == crate::ai::BAD_MAW_SHIELD_RICOCHET_SFX
                            || is_boss;
                        let max_audible_distance_uu = if is_boss_shield { 3_400.0 } else { 2_600.0 };
                        crate::ai::LiveShieldBlockFeedback {
                            suggested_sfx_event: event.cue_tag,
                            is_boss_shield,
                            max_audible_distance_uu,
                            event,
                        }
                    });
                self.with_wave36_juice_mut(|st| {
                    st.inline_shield_blocks_this_tick =
                        st.inline_shield_blocks_this_tick.saturating_add(1);
                    st.inline_shield_blocks_left_in_director =
                        st.inline_shield_blocks_left_in_director.saturating_add(1);
                    if st.pending_inline_spark_impacts.len() < MAX_RETAINED_WAVE36_SHIELD_BLOCKS {
                        st.pending_inline_spark_impacts
                            .push((impact_pos, shield_normal));
                    }
                    if let Some(sb) = inline_feedback {
                        if st.dispatched_shield_blocks.len() >= MAX_RETAINED_WAVE36_SHIELD_BLOCKS {
                            st.dispatched_shield_blocks.pop_front();
                        }
                        st.dispatched_shield_blocks.push_back(sb);
                        st.total_shield_blocks_routed =
                            st.total_shield_blocks_routed.saturating_add(1);
                    }
                });
            }
            self.trigger_hitmarker_with_kind(
                crate::overlay::HitmarkerKind::Blocked,
                false,
                None,
            );
            return Some(outcome);
        }
        if let Some((ref bid, ref mid, cur_hp, cur_max_hp)) = boss_sync
            && let Some(ec) = self.early_campaign.as_mut()
        {
            let boss_key: Option<&'static str> = match bid.as_deref() {
                Some("knuckle_dragger") => Some(crate::early_campaign::BOSS_ID_KNUCKLE_DRAGGER),
                Some("boom_bewm") => Some(crate::early_campaign::BOSS_ID_BOOM_BEWM),
                Some("captain_flynt") => Some(crate::early_campaign::BOSS_ID_CAPTAIN_FLYNT),
                _ => match archetype {
                    crate::ai::WorldEnemyKind::BossKnuckleDragger => {
                        Some(crate::early_campaign::BOSS_ID_KNUCKLE_DRAGGER)
                    }
                    crate::ai::WorldEnemyKind::BossBoomBewm => {
                        Some(crate::early_campaign::BOSS_ID_BOOM_BEWM)
                    }
                    crate::ai::WorldEnemyKind::BossCaptainFlynt => {
                        Some(crate::early_campaign::BOSS_ID_CAPTAIN_FLYNT)
                    }
                    _ => None,
                },
            };
            if let Some(bk) = boss_key {
                let target_pos = hit_pos
                    .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32])
                    .unwrap_or([
                        self.mover.location[0] as f32,
                        self.mover.location[1] as f32,
                        self.mover.location[2] as f32,
                    ]);
                ec.sync_external_boss_health(bk, mid.as_deref(), cur_hp, cur_max_hp, target_pos);
            }
        }
        self.record_damaged_world_enemy(entity_id, is_boss, outcome.killed);

        if let Some(hp_pos) = hit_pos {
            self.maybe_trigger_maya_cloud_kill(hp_pos);
        }
        if outcome.total_damage > 0.0 {
            let popup_pos = hit_pos
                .filter(|p| p.iter().all(|c| c.is_finite()))
                .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32 + 32.0])
                .or_else(|| {
                    enemy_loc.iter().all(|c| c.is_finite()).then_some([
                        enemy_loc[0] as f32,
                        enemy_loc[1] as f32,
                        enemy_loc[2] as f32 + 48.0,
                    ])
                });
            if let Some(popup_pos) = popup_pos {
                let popup_rgba = if is_crit {
                    [255, 214, 72, 255]
                } else {
                    match element {
                        Some(crate::ai::ElementalDotKind::Fire) => [255, 118, 38, 255],
                        Some(crate::ai::ElementalDotKind::Shock) => [72, 198, 255, 255],
                        Some(crate::ai::ElementalDotKind::Corrosive) => [118, 245, 68, 255],
                        Some(crate::ai::ElementalDotKind::Slag) => [198, 76, 255, 255],
                        None => [255, 245, 224, 255],
                    }
                };
                let popup = FloatingDamageView::new_with_callout(
                    popup_pos,
                    outcome.total_damage.round().max(1.0),
                    popup_rgba,
                    if is_crit {
                        crate::overlay::FloatingDamageCallout::Critical
                    } else {
                        crate::overlay::FloatingDamageCallout::None
                    },
                    pre_multiplied_dot,
                    0.0,
                );
                if self.early_campaign_floating_damage.len() >= 24 {
                    self.early_campaign_floating_damage.remove(0);
                }
                self.early_campaign_floating_damage.push(popup);
                let hud_elem = match element {
                    Some(crate::ai::ElementalDotKind::Fire) => {
                        crate::hud_movie::DamageNumberElement::Incendiary
                    }
                    Some(crate::ai::ElementalDotKind::Shock) => {
                        crate::hud_movie::DamageNumberElement::Shock
                    }
                    Some(crate::ai::ElementalDotKind::Corrosive) => {
                        crate::hud_movie::DamageNumberElement::Corrosive
                    }
                    Some(crate::ai::ElementalDotKind::Slag) => {
                        crate::hud_movie::DamageNumberElement::Slag
                    }
                    None => crate::hud_movie::DamageNumberElement::Normal,
                };
                self.push_hud_floating_damage(
                    [
                        f64::from(popup_pos[0]),
                        f64::from(popup_pos[1]),
                        f64::from(popup_pos[2]),
                    ],
                    outcome.total_damage,
                    is_crit,
                    hud_elem,
                );
            }
            if is_crit {
                self.record_first_hour_challenge(
                    crate::challenges_movie::FirstHourChallengeKind::CriticalHits,
                    1,
                );
            }
            if element == Some(crate::ai::ElementalDotKind::Fire) {
                let amt_u32 = outcome.total_damage.round().clamp(1.0, u32::MAX as f32) as u32;
                self.record_first_hour_challenge(
                    crate::challenges_movie::FirstHourChallengeKind::IncendiaryDamage,
                    amt_u32,
                );
            }
        }
        let target_name = world_enemy_target_name(entity_id);
        if let Some(entry) = self
            .target_registry
            .targets
            .iter_mut()
            .find(|t| t.name == target_name)
        {
            if let Some(e) = self.world_encounters.as_ref().and_then(|d| d.enemy(entity_id)) {
                entry.hp = f64::from(e.hp.max(0.0));
                entry.max_hp = f64::from(e.max_hp.max(1.0));
                entry.alive = e.is_alive();
                entry.present = e.is_alive();
                entry.surface = world_enemy_active_surface(e);
            } else {
                entry.hp = 0.0;
                entry.alive = false;
                entry.present = false;
            }
        }
        {
            let mut stats = self.stats.borrow_mut();
            stats.combat_hits = stats.combat_hits.saturating_add(1);
        }
        // Harmony `Life Tap` (Wave 26 `LifeTapHealCalc`, 0..=11 Class Mod safe): kill-skill
        // lifesteal converting combat damage dealt into finite, max-health-clamped Maya HP (`UNVERIFIED`).
        let _ = self.apply_maya_life_tap_heal(outcome.total_damage);
        if !pre_multiplied_dot {
            if is_crit {
                self.push_audio_cue(PlayAudioCue::CritHit);
            } else {
                self.push_audio_cue(PlayAudioCue::EnemyHit);
            }
            let elem_rgb = element.map(|el| match el {
                crate::ai::ElementalDotKind::Fire => [1.0, 0.42, 0.12],
                crate::ai::ElementalDotKind::Shock => [0.24, 0.72, 1.0],
                crate::ai::ElementalDotKind::Corrosive => [0.44, 0.96, 0.24],
                crate::ai::ElementalDotKind::Slag => [0.74, 0.26, 0.98],
            });
            let hm_kind = if is_crit {
                crate::overlay::HitmarkerKind::Crit
            } else if outcome.shield_damage > 0.0 {
                crate::overlay::HitmarkerKind::Shield
            } else {
                crate::overlay::HitmarkerKind::Normal
            };
            self.trigger_hitmarker_with_kind(hm_kind, outcome.killed, elem_rgb);
        }

        // Wave 14/15 live enemy hit-flinch, emissive reaction flash, elemental death FX/dissolve,
        // and elemental agony collapse curves (`UNVERIFIED` host stand-in).
        let (w14_actor_id, w14_active_dot, w14_enemy_yaw_deg, w14_hh, w14_boss_id) = self
            .world_encounters
            .as_ref()
            .and_then(|d| d.enemy(entity_id))
            .map(|e| {
                (
                    e.scripted_id
                        .clone()
                        .unwrap_or_else(|| world_enemy_target_name(entity_id)),
                    e.active_dots.first().map(|d| d.kind),
                    e.yaw_deg,
                    e.collision_cylinder_uu().1,
                    e.boss_id.clone(),
                )
            })
            .unwrap_or_else(|| {
                (
                    world_enemy_target_name(entity_id),
                    None,
                    0.0,
                    archetype.collision_cylinder_uu().1,
                    None,
                )
            });
        let hit_dir_local = {
            let yaw_rad = f64::from(if w14_enemy_yaw_deg.is_finite() {
                w14_enemy_yaw_deg
            } else {
                0.0
            })
            .to_radians();
            let src = hit_pos
                .filter(|p| p.iter().all(|c| c.is_finite()))
                .unwrap_or(self.mover.location);
            let dx = src[0] - enemy_loc[0];
            let dy = src[1] - enemy_loc[1];
            let cy = cos_f64(yaw_rad);
            let sy = sin_f64(yaw_rad);
            [(dx * cy + dy * sy) as f32, (-dx * sy + dy * cy) as f32, 0.0]
        };
        let death_elem_kind = element
            .map(super::world_impl_b::ai_element_to_death_kind)
            .or_else(|| w14_active_dot.map(super::world_impl_b::ai_element_to_death_kind))
            .or_else(|| {
                let active_vfx = self.active_vfx_element();
                match active_vfx {
                    Some(VfxElement::Explosive) => Some(crate::vfx::ElementalDeathKind::ExplosiveGib),
                    Some(VfxElement::Fire) => Some(crate::vfx::ElementalDeathKind::IncendiaryAsh),
                    Some(VfxElement::Shock) => Some(crate::vfx::ElementalDeathKind::ShockElectrocute),
                    Some(VfxElement::Corrosive) => Some(crate::vfx::ElementalDeathKind::CorrosiveMelt),
                    Some(VfxElement::Slag) => Some(crate::vfx::ElementalDeathKind::SlagShatter),
                    _ => None,
                }
            });
        if outcome.total_damage > 0.0 && !outcome.killed {
            let heavy_stagger = outcome.total_damage >= 45.0
                || matches!(death_elem_kind, Some(crate::vfx::ElementalDeathKind::ExplosiveGib));
            self.record_wave14_enemy_hit(
                &w14_actor_id,
                hit_dir_local,
                is_crit,
                heavy_stagger,
                death_elem_kind,
            );
        }

        if outcome.killed {
            let boss_choreo_kind = match (w14_boss_id.as_deref(), archetype) {
                (Some("knuckle_dragger"), _) | (_, crate::ai::WorldEnemyKind::BossKnuckleDragger) => {
                    Some(crate::anim::pawns::FirstHourBossKind::KnuckleDragger)
                }
                (Some("boom_bewm"), _) | (_, crate::ai::WorldEnemyKind::BossBoomBewm) => {
                    Some(crate::anim::pawns::FirstHourBossKind::BoomBewm)
                }
                (Some("captain_flynt"), _) | (_, crate::ai::WorldEnemyKind::BossCaptainFlynt) => {
                    Some(crate::anim::pawns::FirstHourBossKind::CaptainFlynt)
                }
                _ => None,
            };
            let kill_origin = [
                enemy_loc[0] as f32,
                enemy_loc[1] as f32,
                (enemy_loc[2] - w14_hh * 0.25) as f32,
            ];
            let fx_scale = if boss_choreo_kind.is_some() { 1.45 } else { 1.0 };
            self.record_wave14_enemy_kill(
                &w14_actor_id,
                kill_origin,
                death_elem_kind,
                hit_dir_local,
                fx_scale,
                boss_choreo_kind,
            );
            self.handle_world_enemy_kill(entity_id, archetype, enemy_loc, outcome.loot.clone());
        }
        let preserve_inline_blocks = self
            .with_wave36_juice_ref(|st| st.is_some_and(|s| s.inline_shield_blocks_this_tick > 0));
        if preserve_inline_blocks {
            self.flush_live_combat_barks_and_sfx_only();
        } else {
            self.flush_live_combat_juice();
        }
        Some(outcome)
    }

    /// Processes a world enemy kill: spawns cash & weapon loot pickups, awards XP, advances
    /// [`CampaignMissionRunner::record_kill`], and fires Action Skill kill hooks
    /// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub(super) fn handle_world_enemy_kill(
        &mut self,
        entity_id: u64,
        archetype: crate::ai::WorldEnemyKind,
        enemy_loc: [f64; 3],
        loot: Option<crate::ai::EnemyLootExplosion>,
    ) {
        let target_name = world_enemy_target_name(entity_id);
        if let Some(obj) = self
            .target_registry
            .targets
            .iter()
            .find(|t| t.name == target_name)
            .map(|t| t.obj)
        {
            self.status_tracker.clear_target(obj);
        }
        self.skill_runtime
            .dot_fx_throttler_mut()
            .clear_target(entity_id);
        {
            let mut stats = self.stats.borrow_mut();
            stats.combat_kills = stats.combat_kills.saturating_add(1);
        }
        self.mark_snapshot_dead_if_needed(&target_name);
        self.push_audio_cue(PlayAudioCue::EnemyDeath);
        self.notify_phaselock_target_killed(&target_name);
        self.maybe_trigger_sweet_release_heal(&target_name);

        if self.front_end_menu.selected_class == VaultHunterClass::Siren {
            let _ = self.skill_runtime.on_enemy_killed(1);
        }

        let masked_world_id = (entity_id as u32) & !SKILL_RANGE_TARGET_ID_BIT;
        let siren_owned_by_phaselock_play =
            self.front_end_menu.selected_class == VaultHunterClass::Siren && self.loadout.is_some();
        if !siren_owned_by_phaselock_play
            && self.skill_runtime.phaselock_target_id() == Some(masked_world_id)
        {
            let mut dummy = ProjectileVisualFrame::default();
            let evs = self.skill_runtime.on_target_killed(Some(&self.live_skill_mods));
            self.process_skill_runtime_events(evs, &mut dummy);
        }
        if self.front_end_menu.selected_class == VaultHunterClass::Mechromancer {
            let _ = self.skill_runtime.on_reload_or_kill(false);
            self.sync_active_weapon_skill_modifiers();
        }
        if self.action_skill.on_kill_during_skill() {
            self.heal_host_player(self.host_max_health);
        }

        let (enemy_boss_id, enemy_enc_tag, enemy_member_id, enemy_hh, enemy_level) = self
            .world_encounters
            .as_ref()
            .and_then(|d| d.enemy(entity_id))
            .map(|e| {
                let member_id = e
                    .scripted_id
                    .clone()
                    .or_else(|| e.inferred_boss_member_id().map(str::to_string));
                (
                    e.boss_id.clone(),
                    e.encounter_tag.clone(),
                    member_id,
                    e.collision_cylinder_uu().1,
                    e.enemy_level,
                )
            })
            .unwrap_or((None, None, None, archetype.collision_cylinder_uu().1, self.player_level.max(1)));

        let mut boss_pool_spawned = false;
        let first_hour_boss_id = match (enemy_boss_id.as_deref(), archetype) {
            (Some("knuckle_dragger"), _) | (_, crate::ai::WorldEnemyKind::BossKnuckleDragger) => {
                Some(crate::loot::FirstHourBossId::KnuckleDragger)
            }
            (Some("boom_bewm"), _) | (_, crate::ai::WorldEnemyKind::BossBoomBewm) => {
                Some(crate::loot::FirstHourBossId::BoomBewm)
            }
            (Some("captain_flynt"), _) | (_, crate::ai::WorldEnemyKind::BossCaptainFlynt) => {
                Some(crate::loot::FirstHourBossId::CaptainFlynt)
            }
            (Some("midgemong" | "midge_mong"), _) => Some(crate::loot::FirstHourBossId::Midgemong),
            (Some("savage_lee"), _) => Some(crate::loot::FirstHourBossId::SavageLee),
            (Some("boll"), _) => Some(crate::loot::FirstHourBossId::Boll),
            (Some("doc_mercy"), _) => Some(crate::loot::FirstHourBossId::DocMercy),
            _ => None,
        };
        let boss_pool_opt = match (enemy_boss_id.as_deref(), archetype) {
            (Some("knuckle_dragger"), _) | (_, crate::ai::WorldEnemyKind::BossKnuckleDragger) => {
                Some(crate::loot::BossLootPoolKind::KnuckleDragger)
            }
            (Some("boom_bewm"), _) | (_, crate::ai::WorldEnemyKind::BossBoomBewm) => {
                Some(crate::loot::BossLootPoolKind::BoomBewm)
            }
            (Some("captain_flynt"), _) | (_, crate::ai::WorldEnemyKind::BossCaptainFlynt) => {
                Some(crate::loot::BossLootPoolKind::CaptainFlynt)
            }
            _ => None,
        };
        let feet_pos = [
            enemy_loc[0] as f32,
            enemy_loc[1] as f32,
            (enemy_loc[2] - enemy_hh) as f32,
        ];
        if let Some(boss_id) = first_hour_boss_id {
            let _ = self.spawn_first_hour_boss_dedicated_drop_live(
                boss_id,
                feet_pos,
                enemy_level.max(1),
            );
            match boss_id {
                crate::loot::FirstHourBossId::Midgemong => {
                    let _ = self.record_southern_shelf_midgemong_defeat();
                }
                crate::loot::FirstHourBossId::SavageLee => {
                    let _ = self.record_three_horns_miniboss_defeat("savage_lee");
                }
                crate::loot::FirstHourBossId::Boll => {
                    let _ = self.record_three_horns_miniboss_defeat("boll");
                }
                _ => {}
            }
            self.notify_wave17_boss_defeated();
        } else if enemy_boss_id.is_some() {
            self.notify_wave17_boss_defeated();
        }
        let killed_target_name = world_enemy_target_name(entity_id);
        let was_phaselocked_target = self.is_locked_phaselock_target(&killed_target_name)
            || self.skill_runtime.phaselock_target_id()
                == Some((entity_id as u32) & !SKILL_RANGE_TARGET_ID_BIT);
        if was_phaselocked_target {
            self.on_wave17_phaselocked_enemy_killed(entity_id, feet_pos);
        }
        if let Some(exp) = loot {
            self.award_player_xp(exp.xp_awarded);
            if let Some(pool) = boss_pool_opt {
                let _ = self.maybe_spawn_first_hour_boss_loot(pool, feet_pos, enemy_level.max(1));
                boss_pool_spawned = true;
            } else {
                if exp.cash_amount > 0 && exp.origin.iter().all(|c| c.is_finite()) {
                    let _ = self
                        .loot
                        .spawn_pickup(exp.origin, LootPickupKind::Cash { amount: exp.cash_amount }, None);
                }
                for idx in 0..exp.drop_count.min(3) {
                    let offset = (idx as f64) * 26.0;
                    self.spawn_range_weapon_drop([
                        enemy_loc[0] + offset,
                        enemy_loc[1] - offset * 0.5,
                        enemy_loc[2],
                    ]);
                }
            }
        } else {
            self.award_player_xp(archetype.xp_reward());
        }

        let tag = world_enemy_kind_campaign_tag(archetype);
        let mut toasts = self.campaign_missions.record_kill(tag, &self.map_label);
        if toasts.is_empty() {
            toasts = self
                .campaign_missions
                .record_kill(archetype.display_name(), &self.map_label);
        }
        if let Some(last_toast) = toasts.last() {
            self.push_audio_cue(PlayAudioCue::MissionObjective);
            self.set_status_toast(last_toast.clone());
        }

        // Notify `EarlyCampaignController` when a unified `WorldEncounterDirector` story boss or
        // wave member dies so quest items (`ClaptrapEye`), doors (`boom_bewm_gate`), boss loot
        // fountains, and story objectives advance seamlessly!
        let mut pending_boss_drop_positions: Vec<[f32; 3]> = Vec::new();
        if let Some(ec) = self.early_campaign.as_mut() {
            let boss_key: Option<&'static str> = match enemy_boss_id.as_deref() {
                Some("knuckle_dragger") => Some(crate::early_campaign::BOSS_ID_KNUCKLE_DRAGGER),
                Some("boom_bewm") => Some(crate::early_campaign::BOSS_ID_BOOM_BEWM),
                Some("captain_flynt") => Some(crate::early_campaign::BOSS_ID_CAPTAIN_FLYNT),
                _ => match archetype {
                    crate::ai::WorldEnemyKind::BossKnuckleDragger
                        if crate::ai::is_glacial_story_map(&self.map_label) =>
                    {
                        Some(crate::early_campaign::BOSS_ID_KNUCKLE_DRAGGER)
                    }
                    crate::ai::WorldEnemyKind::BossBoomBewm
                        if crate::ai::is_southern_shelf_story_map(&self.map_label) =>
                    {
                        Some(crate::early_campaign::BOSS_ID_BOOM_BEWM)
                    }
                    crate::ai::WorldEnemyKind::BossCaptainFlynt
                        if crate::ai::is_southern_shelf_story_map(&self.map_label) =>
                    {
                        Some(crate::early_campaign::BOSS_ID_CAPTAIN_FLYNT)
                    }
                    _ => None,
                },
            };
            if let Some(bk) = boss_key {
                let outcome = ec.notify_external_boss_defeated(
                    bk,
                    enemy_member_id.as_deref(),
                    feet_pos,
                    &mut self.doors,
                );
                pending_boss_drop_positions.extend(outcome.loot_drop_positions);
            }
            if let Some(etag) = enemy_enc_tag.as_deref() {
                match etag {
                    "liars_berg_wave" => ec.notify_external_encounter_member_defeated(
                        "liars_berg_wave",
                        enemy_member_id.as_deref(),
                        feet_pos,
                    ),
                    "reiss_bandit_wave" => ec.notify_external_encounter_member_defeated(
                        "reiss_bandit_wave",
                        enemy_member_id.as_deref(),
                        feet_pos,
                    ),
                    _ => {}
                }
            }
        }
        if !boss_pool_spawned && !pending_boss_drop_positions.is_empty() {
            let pool = boss_pool_opt.unwrap_or(crate::loot::BossLootPoolKind::KnuckleDragger);
            for drop_pos in pending_boss_drop_positions {
                if drop_pos.iter().all(|c| c.is_finite()) {
                    let _ = self.maybe_spawn_first_hour_boss_loot(pool, drop_pos, enemy_level.max(1));
                }
            }
        }
        // Advance first-hour Badass challenges for kills (pistol / Bullymong / Bandit; Wave 6).
        if self.active_weapon_family() == WeaponFamily::Pistol {
            self.record_first_hour_challenge(
                crate::challenges_movie::FirstHourChallengeKind::PistolKills,
                1,
            );
        }
        match archetype {
            crate::ai::WorldEnemyKind::BullymongMonglet
            | crate::ai::WorldEnemyKind::BullymongAdult
            | crate::ai::WorldEnemyKind::BossKnuckleDragger => {
                self.record_first_hour_challenge(
                    crate::challenges_movie::FirstHourChallengeKind::BullymongKills,
                    1,
                );
            }
            crate::ai::WorldEnemyKind::MarauderRanged
            | crate::ai::WorldEnemyKind::PsychoMelee
            | crate::ai::WorldEnemyKind::BossBoomBewm
            | crate::ai::WorldEnemyKind::BossCaptainFlynt => {
                self.record_first_hour_challenge(
                    crate::challenges_movie::FirstHourChallengeKind::BanditKills,
                    1,
                );
            }
            _ => {}
        }

        self.maybe_trigger_host_second_wind();
    }

    /// Returns true while Zer0's Decepti0n stealth cloak is active in either skill runtime (`UNVERIFIED`).
    pub(super) fn is_player_cloaked(&self) -> bool {
        self.skill_runtime.is_cloaked() || self.action_skill.stealth_active()
    }

    /// Active incoming-damage multiplier (`0.5` during Gunzerking / Buzz Axe Rampage, `1.0` otherwise; `UNVERIFIED`).
    pub(super) fn active_damage_reduction_mult(&self) -> f32 {
        if self.skill_runtime.is_dual_wielding()
            || self.skill_runtime.is_melee_rampage()
            || self.action_skill.is_dual_wielding()
        {
            self.skill_damage_taken_mult.clamp(0.1, 1.0)
        } else {
            1.0
        }
    }

    /// Applies incoming world enemy damage to player shield/health, honoring boss-intro freeze,
    /// stealth cloak, Gunzerking / Buzz Axe Rampage damage reduction, vehicle hull absorption, and
    /// Stage 15 AI health-gate protection (`down.rs`; **UNVERIFIED** host stand-in).
    #[cfg(test)]
    pub(super) fn apply_incoming_world_enemy_damage(&mut self, raw_damage: f32, attacker_pos: [f64; 3]) {
        self.apply_incoming_ai_enemy_damage(
            raw_damage,
            attacker_pos,
            "world_enemy",
            "world_encounter",
            false,
        );
    }

    /// Applies incoming AI-instigated damage from a named subsystem (`early_campaign`,
    /// `world_encounter_melee`, `world_encounter_projectile`, etc.) through
    /// [`crate::down::HostPlayDownRuntime::apply_ai_incoming_damage`] (Stage 15 health-gate
    /// protection), freezing completely while any boss intro card is active (lane L5-G1;
    /// **UNVERIFIED** host stand-in).
    pub(super) fn apply_incoming_ai_enemy_damage(
        &mut self,
        raw_damage: f32,
        attacker_pos: [f64; 3],
        attacker_id: &str,
        subsystem: &str,
        is_vehicle_ai: bool,
    ) {
        if !raw_damage.is_finite() || raw_damage <= 0.0 {
            return;
        }
        let player_vulnerable = self.host_down.phase() == DownPhase::Alive
            && !self.is_second_wind_invulnerable()
            && !self.is_player_downed_by_vm()
            && !self.is_in_respawn_cinematic()
            && !self.is_player_cloaked()
            && !self.is_boss_intro_freeze_active();
        if !player_vulnerable {
            return;
        }
        // Motion `Thoughtlock`: charmed enemy acts as an ally/distraction and does not harm Maya (`UNVERIFIED`).
        if self.front_end_menu.selected_class == VaultHunterClass::Siren
            && self.skill_runtime.is_phaselock_charmed()
            && let Some(eid) = attacker_id
                .strip_prefix("world_enemy_")
                .and_then(|s| s.parse::<u64>().ok())
            && self.is_thoughtlocked_world_enemy(eid)
        {
            return;
        }
        // Motion `Kinetic Reflection` (Wave 26 `KineticReflectionState`, 0..=11 Class Mod safe):
        // single-pass kill-skill incoming bullet DR (clamped strictly to 0.0..=1.0 so 10/5 and
        // 11/5 negate 100% cleanly with zero double-DR) + deflected bullet return (`UNVERIFIED`).
        let mut post_kr_damage = raw_damage;
        if self.front_end_menu.selected_class == VaultHunterClass::Siren
            && subsystem == "world_encounter_projectile"
        {
            let kill_active = self.skill_runtime.is_kill_skill_active();
            let on_foot = !self.vehicles.is_driving();
            let kr = if self.live_skill_mods.kinetic_reflection_damage_reduction_pct > 0.0
                || self.live_skill_mods.kinetic_reflection_reflect_damage_scale > 0.0
            {
                crate::skill_effects::KineticReflectionState::from_modifiers(
                    &self.live_skill_mods,
                    kill_active,
                    on_foot,
                )
            } else {
                crate::skill_effects::KineticReflectionState::evaluate(
                    self.live_skill_mods
                        .effective_rank(crate::skill_effects::MayaSkillId::KineticReflection),
                    kill_active,
                    on_foot,
                )
            };
            if kr.active {
                post_kr_damage = kr.mitigate_incoming_damage(raw_damage);
                let deflected = kr.deflected_bullet_damage(raw_damage);
                if deflected.is_finite() && deflected > 0.0 {
                    let target_eid = attacker_id
                        .strip_prefix("world_enemy_")
                        .and_then(|s| s.parse::<u64>().ok())
                        .filter(|&eid| {
                            self.world_encounters
                                .as_ref()
                                .and_then(|d| d.enemy(eid))
                                .is_some_and(crate::ai::WorldEnemyInstance::is_alive)
                        })
                        .or_else(|| {
                            let ref_pt = if attacker_pos.iter().all(|c| c.is_finite()) {
                                attacker_pos
                            } else {
                                self.mover.location
                            };
                            let max_r2 = f64::from(kr.reflect_radius_uu)
                                * f64::from(kr.reflect_radius_uu);
                            self.world_encounters.as_ref().and_then(|director| {
                                let mut best: Option<(f64, u64)> = None;
                                for (&id, e) in director.enemies() {
                                    if !e.is_alive() || !e.location.iter().all(|c| c.is_finite()) {
                                        continue;
                                    }
                                    let dx = e.location[0] - ref_pt[0];
                                    let dy = e.location[1] - ref_pt[1];
                                    let dz = e.location[2] - ref_pt[2];
                                    let d2 = dx * dx + dy * dy + dz * dz;
                                    if d2.is_finite()
                                        && d2 <= max_r2
                                        && best.is_none_or(|(bd, bid)| d2 < bd || (d2 == bd && id < bid))
                                    {
                                        best = Some((d2, id));
                                    }
                                }
                                best.map(|(_, id)| id)
                            })
                        });
                    if let Some(eid) = target_eid {
                        let _ = self.damage_world_enemy(eid, deflected, None, false, 0.0, 0.0, None);
                    }
                }
            }
        }
        let reduced_damage = (post_kr_damage * self.active_damage_reduction_mult()).max(0.0);
        if reduced_damage <= 0.0 {
            return;
        }
        // If driving an intact vehicle, absorb incoming damage into the vehicle hull first (UNVERIFIED).
        if let Some(veh) = self.vehicles.active_vehicle_mut() {
            let destroyed = veh.apply_damage(reduced_damage);
            if destroyed {
                let dismount = veh.exit_driver_with_collision(Some(&self.world)).position;
                self.vehicles.active_vehicle_idx = None;
                self.mover.location = dismount;
                self.mover.velocity = ZERO;
                let _ = self.mover.lift_out_of_solid(&self.world);
                self.prev_location = self.mover.location;
                self.prev_eye = self.mover.eye();
                self.set_status_toast("Vehicle Destroyed!");
            }
            return;
        }
        // Absorb Shield live check (Wave 13 #2 / Wave 13C): on incoming enemy projectile hits while
        // on foot with `host_shield > 0`, negate damage cleanly and add `+1` reserve ammo (`UNVERIFIED`).
        if subsystem == "world_encounter_projectile"
            && self.host_shield.is_finite()
            && self.host_shield > 0.0
        {
            let active_family = self
                .loadout
                .as_ref()
                .and_then(PlayLoadout::active_slot)
                .map(|slot| slot.weapon_type)
                .unwrap_or(WeaponFamily::Pistol);
            let absorb_roll = self.next_maya_skill_roll_01();
            let absorb = self.try_absorb_incoming_bullet(true, active_family, absorb_roll);
            if absorb.absorbed {
                self.push_audio_cue(PlayAudioCue::ShieldHit);
                self.push_audio_cue(PlayAudioCue::ShieldAbsorb);
                let player_pos = [
                    self.mover.location[0] as f32,
                    self.mover.location[1] as f32,
                    self.mover.location[2] as f32,
                ];
                let norm = if attacker_pos.iter().all(|c| c.is_finite()) {
                    [
                        (attacker_pos[0] - self.mover.location[0]) as f32,
                        (attacker_pos[1] - self.mover.location[1]) as f32,
                        (attacker_pos[2] - self.mover.location[2]) as f32,
                    ]
                } else {
                    [0.0, 0.0, 1.0]
                };
                self.pending_wave5_vfx
                    .shield_hits
                    .push((player_pos, norm, DamageElement::Shock));
                return;
            }
        }
        // Spike Shield live check (`#1480` ShieldArchetype::Spike): capture non-recursive elemental
        // melee retaliation while `host_shield > 0` prior to incoming damage depletion (`UNVERIFIED`).
        let is_melee_subsystem =
            subsystem == "world_encounter_melee" || subsystem == "flynt_melee_slam";
        let spike_melee_return = (is_melee_subsystem
            && self.host_shield.is_finite()
            && self.host_shield > 0.0)
            .then(|| {
                self.active_shield_archetype()
                    .spike_melee_reflection(self.host_shield)
                    .map(|(elem, dmg)| (dmg, stat_element_to_world_dot(elem)))
            })
            .flatten();
        let prev_shield = self.host_shield;
        let hp_before = self.host_health;
        let ev = self.host_down.apply_ai_incoming_damage(
            reduced_damage,
            &mut self.host_shield,
            &mut self.host_health,
            self.host_max_health,
            is_vehicle_ai,
        );
        trace_incoming_combat_damage(
            f64::from(self.sim_time_sec),
            subsystem,
            attacker_id,
            reduced_damage,
            self.host_health,
            self.host_max_health,
            self.host_shield,
            ev.entered_ffyl,
        );
        self.host_shield_delay_timer = self.effective_shield_recharge_delay();
        if prev_shield.is_finite() && prev_shield > 0.0 && self.host_shield < prev_shield {
            self.push_audio_cue(PlayAudioCue::ShieldHit);
            let player_pos = [
                self.mover.location[0] as f32,
                self.mover.location[1] as f32,
                self.mover.location[2] as f32,
            ];
            let norm = if attacker_pos.iter().all(|c| c.is_finite()) {
                let dx = (attacker_pos[0] - self.mover.location[0]) as f32;
                let dy = (attacker_pos[1] - self.mover.location[1]) as f32;
                let dz = (attacker_pos[2] - self.mover.location[2]) as f32;
                [dx, dy, dz]
            } else {
                [0.0, 0.0, 1.0]
            };
            self.pending_wave5_vfx
                .shield_hits
                .push((player_pos, norm, DamageElement::Shock));
            if self.host_shield <= 0.0 {
                self.pending_wave5_vfx
                    .shield_breaks
                    .push((player_pos, 96.0, Some(DamageElement::Shock)));
            } else {
                // Booster Shield live check (`#1480` ShieldArchetype::Booster): roll shield booster
                // pickup on shield hit while charge remains `> 0.0` (`UNVERIFIED`).
                let booster_roll = self.next_maya_skill_roll_01();
                self.maybe_spawn_wave33_booster_pickup(booster_roll);
            }
        }
        // Apply strictly non-recursive Spike Shield melee retaliation damage to the attacking enemy.
        if let Some((spike_dmg, spike_elem)) = spike_melee_return {
            let target_eid = attacker_id
                .strip_prefix("world_enemy_")
                .and_then(|s| s.parse::<u64>().ok())
                .or_else(|| {
                    self.world_encounters.as_ref().and_then(|director| {
                        director
                            .enemies()
                            .iter()
                            .find(|(_, e)| {
                                e.is_alive()
                                    && (e.scripted_id.as_deref() == Some(attacker_id)
                                        || e.boss_id.as_deref() == Some(attacker_id))
                            })
                            .map(|(&id, _)| id)
                    })
                });
            if let Some(eid) = target_eid {
                let _ = self.damage_world_enemy(
                    eid,
                    spike_dmg,
                    spike_elem,
                    false,
                    0.0,
                    0.0,
                    attacker_pos.iter().all(|c| c.is_finite()).then_some(attacker_pos),
                );
                self.push_audio_cue(PlayAudioCue::ShieldSpikeZap);
                if attacker_pos.iter().all(|c| c.is_finite()) {
                    self.push_wave14_spatial_audio_cue(
                        PlayAudioCue::ShieldSpikeZap,
                        [attacker_pos[0] as f32, attacker_pos[1] as f32, attacker_pos[2] as f32],
                        1_500.0,
                    );
                }
            }
        }
        self.handle_wave33_shield_damaged(prev_shield);
        let _ = self.action_skill.on_player_damaged(reduced_damage);
        if attacker_pos.iter().all(|c| c.is_finite()) {
            let is_shield_hit = prev_shield > 0.0 && self.host_health >= hp_before;
            self.push_directional_damage_arc(attacker_pos, is_shield_hit);
        }
        let flinch_sev = (reduced_damage / self.host_max_health.max(40.0)).clamp(0.18, 1.0);
        self.add_wave14_damage_flinch(attacker_pos, flinch_sev);
        if self.host_health < hp_before {
            self.host_down_health_override = true;
            // Harmony `Recompense`: non-recursive reflection of health damage taken onto the attacker (`UNVERIFIED`).
            let health_damage_taken = (hp_before - self.host_health).max(0.0);
            if self.front_end_menu.selected_class == VaultHunterClass::Siren
                && health_damage_taken > 0.0
                && !ev.entered_ffyl
                && self.host_down.phase() == DownPhase::Alive
                && !self.vehicles.is_driving()
                && let Some(eid) = attacker_id
                    .strip_prefix("world_enemy_")
                    .and_then(|s| s.parse::<u64>().ok())
            {
                let roll = self.next_maya_skill_roll_01();
                if let Some(crate::skill_effects::MayaCombatEvent::RecompenseReflected {
                    damage,
                    ..
                }) = self.skill_runtime.on_health_damage_taken(
                    eid as u32,
                    health_damage_taken,
                    false,
                    true,
                    roll,
                ) {
                    let _ = self.damage_world_enemy(eid, damage, None, false, 0.0, 0.0, None);
                }
            }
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

    /// Steps [`crate::ai::WorldEncounterDirector`] and in-flight enemy projectiles each fixed tick
    /// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub(super) fn step_world_encounters_and_enemy_projectiles(
        &mut self,
        dt_sec: f32,
        frame_visuals: &mut ProjectileVisualFrame,
    ) {
        if self.is_boss_intro_freeze_active() {
            return;
        }
        self.tick_maya_sustenance_regen(dt_sec);
        let _ = self.sync_shield_archetype_recharge();
        let player_loc = self.mover.location;
        self.tick_wave33_squad_cover_assignments(dt_sec, player_loc);
        let Some(report) = self
            .world_encounters
            .as_mut()
            .map(|d| d.step_with_collision(player_loc, dt_sec, Some(&self.world)))
        else {
            return;
        };
        self.tick_maya_blight_phoenix_damage(dt_sec);

        // Process 3D spatial combat audio events emitted during `director.step_with_collision`.
        if !report.world_sfx_events.is_empty() {
            self.pending_world_sfx_events.extend(report.world_sfx_events);
        }
        self.process_wave16_ai_events(report.suicide_detonations);

        // Emit throttled elemental DoT tick VFX bursts, spatial crackle/sizzle audio cues, and
        // accumulated floating elemental damage numbers for live world enemies (`UNVERIFIED` host
        // throttle intervals in `skill_effects::ElementalDotFxThrottler`).
        for (entity_id, dot_pos, dot_kind, dot_dmg) in report.dot_ticks {
            if !dot_dmg.is_finite() || dot_dmg <= 0.0 || !dot_pos.iter().all(|c| c.is_finite()) {
                continue;
            }
            let alive_or_killed_this_tick = self
                .world_encounters
                .as_ref()
                .and_then(|d| d.enemy(entity_id))
                .is_some_and(crate::ai::WorldEnemyInstance::is_alive)
                || report
                    .dot_killed
                    .iter()
                    .any(|(killed_id, _, _, _)| *killed_id == entity_id);
            if !alive_or_killed_this_tick {
                self.skill_runtime
                    .dot_fx_throttler_mut()
                    .clear_target(entity_id);
                continue;
            }
            self.emit_elemental_dot_tick_fx(
                entity_id,
                world_dot_to_damage_element(dot_kind),
                dot_pos,
                dot_dmg,
                true,
                false,
                true,
            );
        }

        // Process any DoT-triggered kills emitted during `director.step(...)` through the unified
        // kill handler so loot, XP, mission progress, and story boss/wave callbacks all fire!
        for (entity_id, archetype, loc, loot) in report.dot_killed {
            if let Some(d) = self.world_encounters.as_mut() {
                let _ = d.trigger_death_collapse(entity_id);
            }
            self.handle_world_enemy_kill(entity_id, archetype, loc, loot);
        }

        // Wave 36 (#1501): drain `LiveCombatJuiceFrame` (throttled Wwise combat barks, bounded
        // frontal riot-shield deflection feedback, spatial SFX, and overflow telemetry) alongside
        // any barks drained into `report.combat_barks` during `step_with_collision` (`UNVERIFIED`).
        // When `damage_world_enemy_inner` recorded an inline frontal shield block on this exact
        // tick, preserve `director.pending_shield_blocks` through this tick's return so external
        // callers inspecting `drain_pending_shield_blocks()` immediately after `step()` still see
        // the `RiotShieldBlockEvent`, while Wave 36 spark VFX, audio, and `LiveShieldBlockFeedback`
        // are already routed cleanly without duplication.
        let (had_inline_blocks_this_tick, inline_sparks) = self.with_wave36_juice_mut(|st| {
            let had = st.inline_shield_blocks_this_tick > 0;
            st.inline_shield_blocks_this_tick = 0;
            let sparks = std::mem::take(&mut st.pending_inline_spark_impacts);
            (had, sparks)
        });
        for (pos, norm) in inline_sparks {
            frame_visuals
                .impacts
                .push((pos, norm, DamageElement::Normal));
        }
        let mut juice_frame = if had_inline_blocks_this_tick {
            self.world_encounters
                .as_mut()
                .map(|d| crate::ai::LiveCombatJuiceFrame {
                    barks: d
                        .drain_pending_combat_barks()
                        .into_iter()
                        .map(|event| crate::ai::LiveCombatBarkDispatch {
                            wwise: event.wwise_route(),
                            event,
                        })
                        .collect(),
                    shield_blocks: Vec::new(),
                    sfx_events: d.drain_pending_sfx_events(),
                    ..crate::ai::LiveCombatJuiceFrame::default()
                })
                .unwrap_or_default()
        } else {
            self.world_encounters
                .as_mut()
                .map(crate::ai::WorldEncounterDirector::drain_live_combat_juice_frame)
                .unwrap_or_default()
        };
        if !report.combat_barks.is_empty() {
            let mut merged_barks: Vec<crate::ai::LiveCombatBarkDispatch> = report
                .combat_barks
                .into_iter()
                .map(|event| crate::ai::LiveCombatBarkDispatch {
                    wwise: event.wwise_route(),
                    event,
                })
                .collect();
            for extra in juice_frame.barks {
                if merged_barks.len() < crate::ai::MAX_PENDING_BARKS {
                    merged_barks.push(extra);
                } else if let Some((lowest_idx, lowest_prio)) = merged_barks
                    .iter()
                    .enumerate()
                    .min_by_key(|&(_, existing)| existing.event.priority)
                    .map(|(idx, existing)| (idx, existing.event.priority))
                    && extra.event.priority > lowest_prio
                {
                    merged_barks.remove(lowest_idx);
                    merged_barks.push(extra);
                    juice_frame.evicted_barks_priority =
                        juice_frame.evicted_barks_priority.saturating_add(1);
                } else {
                    juice_frame.dropped_barks_queue_cap =
                        juice_frame.dropped_barks_queue_cap.saturating_add(1);
                }
            }
            juice_frame.barks = merged_barks;
        }
        if !juice_frame.is_empty() {
            self.route_live_combat_juice_frame(juice_frame, Some(frame_visuals));
        } else if !had_inline_blocks_this_tick {
            self.with_wave36_juice_mut(|st| {
                st.inline_shield_blocks_left_in_director = 0;
            });
        }

        // Process boss & elite windup telegraphs (Big Bertha cannon, Bewm MIRV grenade, Flynt Flame Cloak;
        // Wave 2 live wiring, **UNVERIFIED** host presentation).
        for tel in &report.boss_telegraphs {
            if !tel.origin.iter().all(|c| c.is_finite()) {
                continue;
            }
            match tel.kind {
                crate::ai::BossTelegraphKind::FlyntFlameCloak => {
                    self.pending_elemental_bursts.push((
                        tel.origin,
                        VfxElement::Fire,
                        tel.radius_uu.clamp(120.0, 420.0),
                    ));
                    let _ = self.trigger_explosion_camera_shake(
                        [
                            f64::from(tel.origin[0]),
                            f64::from(tel.origin[1]),
                            f64::from(tel.origin[2]),
                        ],
                        tel.radius_uu.max(850.0),
                        0.50,
                    );
                }
                crate::ai::BossTelegraphKind::BigBerthaCannon => {
                    self.pending_elemental_bursts.push((
                        tel.origin,
                        VfxElement::Explosive,
                        120.0,
                    ));
                }
                crate::ai::BossTelegraphKind::TechnicalRocketVolley => {
                    self.pending_elemental_bursts.push((
                        tel.origin,
                        VfxElement::Explosive,
                        140.0,
                    ));
                    let _ = self.trigger_explosion_camera_shake(
                        [
                            f64::from(tel.origin[0]),
                            f64::from(tel.origin[1]),
                            f64::from(tel.origin[2]),
                        ],
                        1_800.0,
                        0.45,
                    );
                }
                crate::ai::BossTelegraphKind::BewmGrenade => {
                    self.push_audio_cue(PlayAudioCue::GrenadeThrow);
                }
                _ => {}
            }
        }
        self.last_boss_telegraphs = report.boss_telegraphs;

        // Apply melee hits against the player (scaled by cooked AIDamageScaleByLevelDifference when installed).
        // Captain Flynt's `FlameCloakActive` incendiary DoT aura & blazing charge shockwave emit fire bursts
        // and outward shockwave knockback cleanly through `play/combat.rs` (**UNVERIFIED** host tuning).
        for hit in report.melee_hits {
            let origin = [f64::from(hit.origin[0]), f64::from(hit.origin[1]), f64::from(hit.origin[2])];
            let (attacker_level, is_flynt_cloak_active) = self
                .world_encounters
                .as_ref()
                .and_then(|d| d.enemy(hit.attacker_id))
                .map_or((self.player_level, false), |e| {
                    let cloak = e.flynt_state.is_some_and(|fs| {
                        fs.phase == crate::ai::FlyntPhase::FlameCloakActive
                            && fs.cloak_remaining_sec > 0.0
                    });
                    (e.enemy_level, cloak)
                });
            let level_mult = level_difference_damage_multiplier(attacker_level, self.player_level, false);
            let is_flynt_fire = hit.archetype == crate::ai::WorldEnemyKind::BossCaptainFlynt
                && hit.element == Some(crate::ai::ElementalDotKind::Fire);
            let subsystem = if is_flynt_fire {
                if hit.origin.iter().all(|c| c.is_finite()) {
                    let burst_r = if is_flynt_cloak_active { 220.0 } else { 140.0 };
                    self.pending_elemental_bursts
                        .push((hit.origin, VfxElement::Fire, burst_r));
                    let _ = self.trigger_explosion_camera_shake(origin, 900.0, 0.72);
                }
                // Blazing charge shockwave pushes the player radially outward (`UNVERIFIED` host stand-in).
                if is_flynt_cloak_active && hit.damage >= 18.0 {
                    let _ = self.apply_radial_player_knockback(origin, 360.0, 180.0, 1200.0);
                    self.add_wave14_boss_slam_trauma(origin, 900.0, 0.85);
                    "flynt_flame_cloak_shockwave"
                } else {
                    "flynt_flame_cloak_aura"
                }
            } else if hit.archetype == crate::ai::WorldEnemyKind::BossCaptainFlynt
                && hit.damage >= 15.0
            {
                // Captain Flynt fiery melee slam knockback (`UNVERIFIED` host stand-in).
                let _ = self.apply_radial_player_knockback(origin, 260.0, 140.0, 1200.0);
                self.add_wave14_boss_slam_trauma(origin, 800.0, 0.78);
                "flynt_melee_slam"
            } else {
                "world_encounter_melee"
            };
            let attacker_id = format!("world_enemy_{}", hit.attacker_id);
            self.apply_incoming_ai_enemy_damage(
                hit.damage * level_mult,
                origin,
                &attacker_id,
                subsystem,
                false,
            );
        }

        // Spawn in-flight projectiles fired by ranged enemies:
        // - Bewm's Bonus Package MIRV grenades go into `self.enemy_grenade_pool` (`GrenadePool::spawn_from_enemy_shot`)
        //   so they bounce, emit fuse warning indicators (`active_warning_indicators`), detonate into MIRV children,
        //   and deal radial AoE damage against the player (never enemies).
        // - Boom's Big Bertha cannon shells and ballistic Bullymong boulders go EXCLUSIVELY into
        //   `self.enemy_projectile_world` (`ProjectileWorld::spawn_from_enemy_shot`) so they arc, render via
        //   `active_cannon_shell_visuals` / `active_thrown_rock_visuals`, detonate with AoE splash + knockback,
        //   and never self-hit enemies or credit player weapons.
        // - Straight ranged shots continue on `self.enemy_projectiles`.
        for mut shot in report.projectiles {
            if !shot.origin.iter().all(|c| c.is_finite())
                || !shot.direction.iter().all(|c| c.is_finite())
                || !shot.speed_uu.is_finite()
                || shot.speed_uu <= 0.0
            {
                continue;
            }
            if shot.projectile_kind == crate::ai::EnemyProjectileKind::BonusPackageGrenade {
                let v_len_sq = shot.initial_velocity[0] * shot.initial_velocity[0]
                    + shot.initial_velocity[1] * shot.initial_velocity[1]
                    + shot.initial_velocity[2] * shot.initial_velocity[2];
                if !shot.initial_velocity.iter().all(|c| c.is_finite()) || v_len_sq <= 1.0 {
                    shot.initial_velocity = [
                        shot.direction[0] * shot.speed_uu,
                        shot.direction[1] * shot.speed_uu,
                        shot.direction[2] * shot.speed_uu,
                    ];
                }
                let floor_z =
                    (self.mover.location[2] - self.mover.params.shape.half_height()) as f32;
                self.enemy_grenade_pool.set_floor_z(floor_z);
                if self.enemy_grenade_pool.spawn_from_enemy_shot(&shot).is_some() {
                    self.push_audio_cue(PlayAudioCue::GrenadeThrow);
                }
                continue;
            }
            if shot.projectile_kind == crate::ai::EnemyProjectileKind::BigBerthaCannonShell
                || shot.is_ballistic
            {
                let v_len_sq = shot.initial_velocity[0] * shot.initial_velocity[0]
                    + shot.initial_velocity[1] * shot.initial_velocity[1]
                    + shot.initial_velocity[2] * shot.initial_velocity[2];
                if !shot.initial_velocity.iter().all(|c| c.is_finite()) || v_len_sq <= 1.0 {
                    shot.initial_velocity = [
                        shot.direction[0] * shot.speed_uu,
                        shot.direction[1] * shot.speed_uu,
                        shot.direction[2] * shot.speed_uu,
                    ];
                }
                if self.enemy_projectile_world.spawn_from_enemy_shot(&shot, None).is_none() {
                    eprintln!(
                        "combat: failed to spawn ballistic enemy projectile at {:?} (speed={})",
                        shot.origin, shot.speed_uu
                    );
                }
                if shot.projectile_kind != crate::ai::EnemyProjectileKind::BigBerthaCannonShell {
                    let _ = self.register_wave21_boulder_from_shot(&shot);
                }
                continue;
            }
            if self.enemy_projectiles.len() >= MAX_ACTIVE_ENEMY_PROJECTILES {
                self.enemy_projectiles.remove(0);
            }
            let tracer_elem = match shot.element {
                Some(crate::ai::ElementalDotKind::Fire) => DamageElement::Fire,
                Some(crate::ai::ElementalDotKind::Shock) => DamageElement::Shock,
                Some(crate::ai::ElementalDotKind::Corrosive) => DamageElement::Corrosive,
                Some(crate::ai::ElementalDotKind::Slag) => DamageElement::Slag,
                None => DamageElement::Normal,
            };
            let end = [
                shot.origin[0] + shot.direction[0] * 240.0,
                shot.origin[1] + shot.direction[1] * 240.0,
                shot.origin[2] + shot.direction[2] * 240.0,
            ];
            frame_visuals
                .elemental_tracers
                .push((shot.origin, end, tracer_elem));
            let proj = ActiveEnemyProjectile {
                origin: shot.origin,
                position: [
                    f64::from(shot.origin[0]),
                    f64::from(shot.origin[1]),
                    f64::from(shot.origin[2]),
                ],
                velocity: [
                    f64::from(shot.direction[0]) * f64::from(shot.speed_uu),
                    f64::from(shot.direction[1]) * f64::from(shot.speed_uu),
                    f64::from(shot.direction[2]) * f64::from(shot.speed_uu),
                ],
                damage: shot.damage,
                element: shot.element,
                remaining_sec: ENEMY_PROJ_MAX_LIFETIME_SEC,
            };
            if shot.projectile_kind == crate::ai::EnemyProjectileKind::TechnicalRocket {
                if self.enemy_explosive_rockets.len() >= MAX_ACTIVE_ENEMY_PROJECTILES {
                    self.enemy_explosive_rockets.remove(0);
                }
                self.enemy_explosive_rockets.push(proj);
            } else {
                self.enemy_projectiles.push(proj);
            }
        }

        // Advance enemy ballistic boulders (`self.enemy_projectile_world`) strictly against
        // `CollisionWorld` + the player cylinder (never enemy targets!).
        let mut hits_to_apply: Vec<(f32, [f64; 3])> = Vec::new();
        let dt_f64 = f64::from(dt_sec);
        let player_center = [player_loc[0], player_loc[1], player_loc[2] + 40.0];
        if !self.enemy_projectile_world.is_empty() {
            let player_target = [PawnTarget::cylinder(
                self.target_registry.player_obj,
                player_center,
                PLAYER_ENEMY_PROJ_HIT_RADIUS_UU,
                80.0,
            )];
            let rock_rep = self.enemy_projectile_world.step(
                dt_f64,
                &self.world,
                &player_target,
                &mut self.loadout_rng,
            );
            let mut direct_hit_ids: Vec<u64> = Vec::new();
            for dh in &rock_rep.direct_hits {
                if dh.target == Some(self.target_registry.player_obj)
                    && dh.damage.is_finite()
                    && dh.damage > 0.0
                {
                    direct_hit_ids.push(dh.projectile_id);
                    hits_to_apply.push((dh.damage as f32, dh.point));
                    // Apply bounded radial knockback from Bullymong / Knuckle Dragger thrown boulder
                    // direct hits (`UNVERIFIED` host feel).
                    if dh.kind == crate::projectiles::ProjectileKind::ThrownRock {
                        let _ = self.apply_radial_player_knockback(dh.point, 280.0, 130.0, 1100.0);
                    }
                }
            }
            for sh in &rock_rep.splash_hits {
                let already_direct = direct_hit_ids.contains(&sh.projectile_id);
                if sh.target == self.target_registry.player_obj
                    && !already_direct
                    && sh.damage.is_finite()
                    && sh.damage > 0.0
                {
                    hits_to_apply.push((sh.damage as f32, sh.origin));
                }
                // Apply bounded radial knockback impulse from Big Bertha cannon shell blasts and
                // Bullymong / Knuckle Dragger thrown boulder impacts (`UNVERIFIED`).
                if sh.target == self.target_registry.player_obj
                    && !already_direct
                    && sh.origin.iter().all(|c| c.is_finite())
                {
                    match sh.kind {
                        crate::projectiles::ProjectileKind::CannonShell
                            if sh.momentum.iter().all(|c| c.is_finite()) =>
                        {
                            let mom_len = ow_core::num::sqrt_f64(
                                sh.momentum[0] * sh.momentum[0]
                                    + sh.momentum[1] * sh.momentum[1]
                                    + sh.momentum[2] * sh.momentum[2],
                            );
                            if mom_len.is_finite() && mom_len > 0.0 {
                                let push = (mom_len / 25.0).clamp(120.0, 720.0);
                                let hop = (push * 0.45).min(320.0);
                                let _ = self.apply_radial_player_knockback(
                                    sh.origin, push, hop, 1400.0,
                                );
                            }
                        }
                        crate::projectiles::ProjectileKind::ThrownRock => {
                            let _ = self.apply_radial_player_knockback(
                                sh.origin, 180.0, 90.0, 1100.0,
                            );
                        }
                        _ => {}
                    }
                }
            }
            for exp in &rock_rep.explosions {
                if exp.origin.iter().all(|c| c.is_finite()) {
                    let exp_pos_f32 = [
                        exp.origin[0] as f32,
                        exp.origin[1] as f32,
                        exp.origin[2] as f32,
                    ];
                    if exp.element == DamageElement::Explosive {
                        self.push_audio_cue(PlayAudioCue::GrenadeExplosion);
                        let _ = self.trigger_explosion_camera_shake(
                            exp.origin,
                            (exp.radius as f32 * 5.0).max(2_200.0),
                            0.85,
                        );
                        self.pending_elemental_bursts.push((
                            exp_pos_f32,
                            VfxElement::Explosive,
                            (exp.radius as f32).clamp(80.0, 600.0),
                        ));
                    } else {
                        self.pending_world_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                            event_name: "Ak_Play_Mon_BMong_Rock_Impact",
                            position_uu: exp_pos_f32,
                            gain: 0.88,
                            max_distance_uu: 2_600.0,
                        });
                    }
                }
            }
            frame_visuals.explosions.extend(rock_rep.explosions);
            frame_visuals.thrown_rocks = self.enemy_projectile_world.active_thrown_rock_visuals();
            self.last_cannon_shell_visuals = self.enemy_projectile_world.active_cannon_shell_visuals();
        } else {
            frame_visuals.thrown_rocks.clear();
            self.last_cannon_shell_visuals.clear();
        }

        // Advance Bewm's Bonus Package MIRV grenades (`self.enemy_grenade_pool`) strictly against
        // `CollisionWorld` + the player position, publishing live fuse warning indicators and dealing
        // radial AoE damage on parent and child cluster detonations (**UNVERIFIED** host stand-in).
        if !self.enemy_grenade_pool.is_empty() {
            let player_f32 = [
                player_center[0] as f32,
                player_center[1] as f32,
                player_center[2] as f32,
            ];
            let floor_z = (self.mover.location[2] - self.mover.params.shape.half_height()) as f32;
            self.enemy_grenade_pool.set_floor_z(floor_z);
            const RAY_SHAPE: Shape = Shape::Cylinder {
                radius: 4.0,
                half_height: 4.0,
            };
            let enemy_mirv_parents_before: Vec<(u64, [f32; 3], usize)> = self
                .enemy_grenade_pool
                .active()
                .iter()
                .filter(|g| {
                    !g.is_child
                        && (matches!(g.payload(), crate::projectiles::GrenadePayload::Mirv { .. })
                            || g.spec.delivery == crate::projectiles::GrenadeDelivery::Mirv)
                })
                .map(|g| {
                    let count = match g.payload() {
                        crate::projectiles::GrenadePayload::Mirv { child_count } => {
                            usize::from(child_count.max(1))
                        }
                        _ => usize::from(g.spec.child_count.clamp(2, 6)),
                    };
                    (g.id, g.pos, count)
                })
                .collect();
            let world = &self.world;
            let gre_rep = self.enemy_grenade_pool.step_with_signals(
                dt_sec,
                &[player_f32],
                |from, to| {
                    let start = [f64::from(from[0]), f64::from(from[1]), f64::from(from[2])];
                    let end = [f64::from(to[0]), f64::from(to[1]), f64::from(to[2])];
                    let tr = world.trace(&RAY_SHAPE, start, end);
                    if tr.blocked() && !tr.start_solid {
                        Some((
                            [tr.end[0] as f32, tr.end[1] as f32, tr.end[2] as f32],
                            [tr.normal[0] as f32, tr.normal[1] as f32, tr.normal[2] as f32],
                        ))
                    } else {
                        None
                    }
                },
            );
            if gre_rep.spawned_child_count > 0 {
                let mut emitted = false;
                for (pid, last_pos, expected_children) in &enemy_mirv_parents_before {
                    if !self.enemy_grenade_pool.active().iter().any(|g| g.id == *pid) {
                        let apex_pos = gre_rep
                            .detonations
                            .iter()
                            .find(|d| !d.is_child && d.pos.iter().all(|c| c.is_finite()))
                            .map(|d| d.pos)
                            .unwrap_or(*last_pos);
                        let children = (*expected_children)
                            .min(gre_rep.spawned_child_count)
                            .max(1);
                        self.push_wave13_vfx_event(
                            super::world_impl_b::Wave13VfxEvent::MirvSplitBurst {
                                apex_pos,
                                child_count: children,
                            },
                        );
                        emitted = true;
                    }
                }
                if !emitted
                    && let Some(det) = gre_rep
                        .detonations
                        .iter()
                        .find(|d| !d.is_child && d.pos.iter().all(|c| c.is_finite()))
                {
                    self.push_wave13_vfx_event(
                        super::world_impl_b::Wave13VfxEvent::MirvSplitBurst {
                            apex_pos: det.pos,
                            child_count: gre_rep.spawned_child_count,
                        },
                    );
                }
            }
            for det in gre_rep.detonations {
                self.push_audio_cue(PlayAudioCue::GrenadeExplosion);
                let _ = self.trigger_explosion_camera_shake(
                    [f64::from(det.pos[0]), f64::from(det.pos[1]), f64::from(det.pos[2])],
                    (det.blast_radius_uu * 5.0).max(2_000.0),
                    0.65,
                );
                self.pending_elemental_bursts
                    .push((det.pos, det.element, det.blast_radius_uu));
                frame_visuals.explosions.push(ExplosionVfxEvent {
                    origin: [
                        f64::from(det.pos[0]),
                        f64::from(det.pos[1]),
                        f64::from(det.pos[2]),
                    ],
                    normal: [0.0, 0.0, 1.0],
                    radius: f64::from(det.blast_radius_uu),
                    element: DamageElement::Explosive,
                    kind: ProjectileKind::Rocket,
                });
                let aoe_dmg = grenade_aoe_damage(&det, player_f32);
                if aoe_dmg.is_finite() && aoe_dmg > 0.0 {
                    hits_to_apply.push((
                        aoe_dmg,
                        [
                            f64::from(det.pos[0]),
                            f64::from(det.pos[1]),
                            f64::from(det.pos[2]),
                        ],
                    ));
                }
            }
            self.last_grenade_warnings = self.enemy_grenade_pool.active_warning_indicators();
        } else {
            self.last_grenade_warnings.clear();
        }

        // Advance active non-ballistic enemy projectiles and check player collision.
        let hit_r2 = PLAYER_ENEMY_PROJ_HIT_RADIUS_UU * PLAYER_ENEMY_PROJ_HIT_RADIUS_UU;
        self.enemy_projectiles.retain_mut(|proj| {
            proj.remaining_sec -= dt_sec;
            if proj.remaining_sec <= 0.0 {
                return false;
            }
            let next = [
                proj.position[0] + proj.velocity[0] * dt_f64,
                proj.position[1] + proj.velocity[1] * dt_f64,
                proj.position[2] + proj.velocity[2] * dt_f64,
            ];
            let dx = next[0] - player_center[0];
            let dy = next[1] - player_center[1];
            let dz = next[2] - player_center[2];
            if dx * dx + dy * dy + dz * dz <= hit_r2 {
                hits_to_apply.push((
                    proj.damage,
                    [f64::from(proj.origin[0]), f64::from(proj.origin[1]), f64::from(proj.origin[2])],
                ));
                return false;
            }
            proj.position = next;
            true
        });
        let mut rocket_impacts: Vec<[f64; 3]> = Vec::new();
        self.enemy_explosive_rockets.retain_mut(|proj| {
            proj.remaining_sec -= dt_sec;
            if proj.remaining_sec <= 0.0 {
                rocket_impacts.push(proj.position);
                return false;
            }
            let next = [
                proj.position[0] + proj.velocity[0] * dt_f64,
                proj.position[1] + proj.velocity[1] * dt_f64,
                proj.position[2] + proj.velocity[2] * dt_f64,
            ];
            let dx = next[0] - player_center[0];
            let dy = next[1] - player_center[1];
            let dz = next[2] - player_center[2];
            if dx * dx + dy * dy + dz * dz <= hit_r2 {
                hits_to_apply.push((
                    proj.damage,
                    [f64::from(proj.origin[0]), f64::from(proj.origin[1]), f64::from(proj.origin[2])],
                ));
                rocket_impacts.push(next);
                return false;
            }
            proj.position = next;
            true
        });
        for imp in rocket_impacts {
            if imp.iter().all(|c| c.is_finite()) {
                self.push_audio_cue(PlayAudioCue::GrenadeExplosion);
                self.pending_elemental_bursts.push((
                    [imp[0] as f32, imp[1] as f32, imp[2] as f32],
                    VfxElement::Explosive,
                    220.0,
                ));
                let _ = self.trigger_explosion_camera_shake(imp, 2_000.0, 0.72);
            }
        }
        for (dmg, orig) in hits_to_apply {
            self.apply_incoming_ai_enemy_damage(
                dmg,
                orig,
                "world_enemy_proj",
                "world_encounter_projectile",
                false,
            );
        }
    }

    /// Synchronizes live [`crate::ai::WorldEncounterDirector`] enemies into `target_registry` and
    /// `last_pawn_snapshots` so weapons, Phaselock, and the 3D pawn layer see them automatically
    /// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub(super) fn sync_world_encounters_snapshots_and_registry(&mut self) {
        let Some(director) = self.world_encounters.as_ref() else {
            return;
        };
        let mut world_snaps: Vec<WorldPawnSnapshot> = Vec::new();
        let mut seen_names: Vec<String> = Vec::new();
        for (&entity_id, enemy) in director.enemies() {
            if !enemy.location.iter().all(|c| c.is_finite()) {
                continue;
            }
            let name = world_enemy_target_name(entity_id);
            seen_names.push(name.clone());
            let surface = world_enemy_active_surface(enemy);
            let enemy_shape = if enemy
                .blueprint
                .as_ref()
                .and_then(|bp| bp.collision_cylinder_uu)
                .is_some()
            {
                enemy.collision_shape()
            } else {
                let (r, hh) = enemy.collision_cylinder_uu();
                Shape::Cylinder {
                    radius: r.max(42.0),
                    half_height: hh.max(82.0),
                }
            };
            if let Some(existing) = self
                .target_registry
                .targets
                .iter_mut()
                .find(|t| t.name == name)
            {
                existing.location = enemy.location;
                existing.shape = enemy_shape;
                existing.hp = f64::from(enemy.hp.max(0.0));
                existing.max_hp = f64::from(enemy.max_hp.max(1.0));
                existing.alive = enemy.is_alive();
                existing.present = enemy.is_alive();
                existing.surface = surface;
            } else if enemy.is_alive() {
                let obj = self.target_registry.register(
                    name.clone(),
                    enemy.location,
                    enemy_shape,
                    f64::from(enemy.max_hp.max(1.0)),
                    surface,
                    true,
                );
                if let Some(added) = self
                    .target_registry
                    .targets
                    .iter_mut()
                    .find(|t| t.obj == obj)
                {
                    added.hp = f64::from(enemy.hp.max(0.0));
                }
            }

            let yaw_ru = (f64::from(enemy.yaw_deg) * 65536.0 / 360.0).round() as i32;
            let actor = crate::world::PawnActor {
                path: name,
                class: "WillowGame.WillowAIPawn".to_string(),
                archetype: Some(enemy.archetype.display_name().to_string()),
                location: [
                    enemy.location[0] as f32,
                    enemy.location[1] as f32,
                    enemy.location[2] as f32,
                ],
                rotation: Rotator::new(0, frame::normalize_axis(yaw_ru), 0),
            };
            let pose_state = if enemy.is_alive() {
                let (clip_kind, clip_time) = enemy.recommended_anim_clip();
                PawnPoseState::from_enemy_clip(Some(clip_kind), clip_time)
            } else {
                PawnPoseState::Dead
            };
            world_snaps.push(WorldPawnSnapshot {
                actor,
                role: PawnRole::Enemy,
                pose_state,
                visible: Some(true),
            });
        }
        // Mark removed world enemies non-present in target_registry.
        for target in &mut self.target_registry.targets {
            if target.name.starts_with(WORLD_ENEMY_TARGET_PREFIX)
                && !seen_names.iter().any(|n| n == &target.name)
            {
                target.present = false;
                target.alive = false;
            }
        }
        let snaps = self.last_pawn_snapshots.get_or_insert_with(Vec::new);
        snaps.retain(|existing| !existing.actor.path.starts_with(WORLD_ENEMY_TARGET_PREFIX));
        snaps.extend(world_snaps);
    }

    /// Projects ALL active [`crate::ai::WorldEncounterDirector`] enemies (alive combatants AND
    /// collapsing corpses while `death_elapsed_sec <= 6.0`) into `Snapshot::story_actors` +
    /// `Snapshot::story_actor_pose_overrides` with real `StoryActorArchetype`, live feet Z, yaw,
    /// `StoryAnimRole` (including `TitleCard` during Knuckle Dragger's boss intro),
    /// `StoryCombatAnimRole` (`ThrowRock`, `Leap`, `PhaselockLifted`), monotonic
    /// `anim_time_override`, elemental DoT aura tint, and Knuckle Dragger's held `ClaptrapEye`
    /// (Wave G2-1; **UNVERIFIED**).
    pub(super) fn project_world_enemies_to_story_actors(
        &self,
        story_actors: &mut Vec<StoryActorDrawInstance>,
        pose_overrides: &mut Vec<(String, crate::story_actors::StoryActorPoseOverride)>,
    ) {
        use crate::anim::pawns::EnemyAnimClipKind;
        use crate::story_actors::{StoryActorPoseOverride, StoryCombatAnimRole};
        use ow_assets::story_cast::{StoryAnimRole, StoryHeldPropKind};

        let Some(director) = self.world_encounters.as_ref() else {
            return;
        };
        let active_boss_card_id = self.last_boss_intro_card_id.as_deref();
        let eye_rip_active = self
            .early_campaign
            .as_ref()
            .is_some_and(|ec| ec.active_eye_rip_cutscene().is_some());

        for (&entity_id, enemy) in director.enemies() {
            if !enemy.location.iter().all(|c| c.is_finite()) {
                continue;
            }
            // Keep collapsing corpses visible during their death animation (up to 6.0 s).
            if !enemy.is_alive() && enemy.death_elapsed_sec > 6.0 {
                continue;
            }
            // During the shelter Eye-Rip Matinee cutscene, `early_campaign` drives KD directly.
            let is_kd = enemy.archetype == crate::ai::WorldEnemyKind::BossKnuckleDragger
                || enemy.boss_id.as_deref() == Some(crate::early_campaign::BOSS_ID_KNUCKLE_DRAGGER);
            if eye_rip_active && is_kd {
                continue;
            }
            let actor_id = enemy
                .scripted_id
                .clone()
                .unwrap_or_else(|| world_enemy_target_name(entity_id));
            // Avoid duplicate rendering if `early_campaign` already emitted this exact live actor.
            if story_actors.iter().any(|a| a.id.eq_ignore_ascii_case(&actor_id)) {
                continue;
            }
            let (_, hh) = enemy.collision_cylinder_uu();
            let feet_pos_uu = [
                enemy.location[0] as f32,
                enemy.location[1] as f32,
                (enemy.location[2] - hh) as f32,
            ];
            let yaw_rad = (if enemy.yaw_deg.is_finite() { enemy.yaw_deg } else { 0.0 }).to_radians();
            let (clip_kind, clip_time) = enemy.recommended_anim_clip();
            let kd_titlecard = is_kd
                && enemy.is_alive()
                && active_boss_card_id
                    .is_some_and(|b| b.eq_ignore_ascii_case(crate::early_campaign::BOSS_ID_KNUCKLE_DRAGGER));

            let (anim_role, combat_role) = if kd_titlecard {
                (StoryAnimRole::TitleCard, None)
            } else {
                match clip_kind {
                    EnemyAnimClipKind::Idle => (StoryAnimRole::Idle, None),
                    EnemyAnimClipKind::Run => (StoryAnimRole::Move, None),
                    EnemyAnimClipKind::MeleeWindup | EnemyAnimClipKind::MeleeStrike => {
                        (StoryAnimRole::Attack, None)
                    }
                    EnemyAnimClipKind::ThrowRock => {
                        (StoryAnimRole::Attack, Some(StoryCombatAnimRole::ThrowRock))
                    }
                    EnemyAnimClipKind::Leap => {
                        (StoryAnimRole::Attack, Some(StoryCombatAnimRole::Leap))
                    }
                    EnemyAnimClipKind::HitStagger => (StoryAnimRole::HitReact, None),
                    EnemyAnimClipKind::PhaselockLifted => (
                        StoryAnimRole::HitReact,
                        Some(StoryCombatAnimRole::PhaselockLifted),
                    ),
                    EnemyAnimClipKind::Death => (StoryAnimRole::Death, None),
                }
            };

            let mut emissive_tint = [0.0f32; 3];
            if enemy.is_phaselocked() {
                emissive_tint = [0.35, 0.72, 1.35];
            } else if enemy.flynt_state.is_some_and(|fs| {
                fs.phase == crate::ai::FlyntPhase::FlameCloakActive
                    && fs.cloak_remaining_sec > 0.0
            }) && enemy.is_alive()
            {
                emissive_tint = [2.20, 0.65, 0.12];
            } else if let Some(dot) = enemy.active_dots.first() {
                emissive_tint = match dot.kind {
                    crate::ai::ElementalDotKind::Fire => [1.25, 0.42, 0.08],
                    crate::ai::ElementalDotKind::Shock => [0.22, 0.78, 1.30],
                    crate::ai::ElementalDotKind::Corrosive => [0.42, 1.25, 0.18],
                    crate::ai::ElementalDotKind::Slag => [0.85, 0.22, 1.30],
                };
            } else if enemy.enraged && enemy.is_alive() {
                emissive_tint = [0.65, 0.16, 0.08];
            }

            let effective_clip_time = if kd_titlecard && clip_time <= 1e-4 {
                self.sim_time_sec.max(0.0)
            } else {
                clip_time
            };
            let w14_mod = self.wave14_actor_visual_mod(&actor_id);
            let mut inst = StoryActorDrawInstance::new(
                actor_id.clone(),
                enemy.story_actor_archetype(),
                [
                    feet_pos_uu[0] + w14_mod.pos_offset_uu[0],
                    feet_pos_uu[1] + w14_mod.pos_offset_uu[1],
                    feet_pos_uu[2] + w14_mod.pos_offset_uu[2],
                ],
                yaw_rad,
            );
            inst.anim_role = anim_role;
            inst.anim_time_sec = effective_clip_time;
            inst.visible = !w14_mod.dissolved_out;
            inst.emissive_tint = [
                emissive_tint[0] + w14_mod.emissive_add[0],
                emissive_tint[1] + w14_mod.emissive_add[1],
                emissive_tint[2] + w14_mod.emissive_add[2],
            ];
            story_actors.push(inst);

            let held_prop = (is_kd && enemy.is_alive()).then_some(StoryHeldPropKind::ClaptrapEye);
            pose_overrides.push((
                actor_id,
                StoryActorPoseOverride {
                    anim_time_override: Some(effective_clip_time),
                    pitch_deg: w14_mod.pitch_deg_add,
                    roll_deg: w14_mod.roll_deg_add,
                    combat_role,
                    held_prop,
                },
            ));
        }
    }

    /// Synchronizes alive, visible, hostile [`crate::early_campaign::EarlyCampaignController`] story
    /// actors and intact destructible story props (`DestructibleFuseBox`, `CannonTurret`) into
    /// `self.target_registry` (`from_snapshot = false`) using ground-snapped `feet_pos_uu`,
    /// `actor_cylinder_radius_uu`, and `capsule_height_uu`, so `LightBullet`, `RocketProjectile`,
    /// `InstantHit`, `Beam`, and splash/DoT weapons hit story enemies directly (lane W6-4,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    ///
    /// Non-combat cutscene actors (e.g. Knuckle Dragger during shelter `EyeRipAmbush` while
    /// `active_eye_rip_cutscene().is_some()`) are strictly excluded.
    pub(super) fn sync_early_campaign_targets_into_registry(&mut self) {
        let Some(ec) = self.early_campaign.as_ref() else {
            for target in &mut self.target_registry.targets {
                if target.name.starts_with(EARLY_CAMPAIGN_ACTOR_TARGET_PREFIX)
                    || target.name.starts_with(EARLY_CAMPAIGN_PROP_TARGET_PREFIX)
                {
                    target.present = false;
                    target.alive = false;
                    self.status_tracker.clear_target(target.obj);
                }
            }
            return;
        };
        let eye_rip_active = ec.active_eye_rip_cutscene().is_some();

        // Snapshot live actor hitboxes & destructible props before mutating `self.target_registry`.
        let mut actor_entries: Vec<(String, V3, Shape, f64, f64)> = Vec::new();
        for actor in &self.last_early_campaign_actors {
            if !actor.hostile
                || !actor.alive
                || !actor.feet_pos_uu.iter().all(|c| c.is_finite())
            {
                continue;
            }
            if actor.anim_role == ow_assets::story_cast::StoryAnimRole::EyeRip
                || (eye_rip_active && actor.id == "knuckle_dragger")
            {
                continue;
            }
            let snapped_z = self.snap_story_actor_feet_z(actor.feet_pos_uu);
            if !snapped_z.is_finite() {
                continue;
            }
            let radius =
                f64::from(crate::early_campaign::actor_cylinder_radius_uu(actor.archetype))
                    .max(24.0);
            let half_height = (0.5 * f64::from(actor.archetype.capsule_height_uu())).max(32.0);
            let center = [
                f64::from(actor.feet_pos_uu[0]),
                f64::from(actor.feet_pos_uu[1]),
                f64::from(snapped_z) + half_height,
            ];
            let max_hp = f64::from(actor.max_health.max(1.0));
            let hp = f64::from(actor.health.max(0.0)).min(max_hp);
            actor_entries.push((
                early_campaign_actor_target_name(&actor.id),
                center,
                Shape::Cylinder { radius, half_height },
                hp,
                max_hp,
            ));
        }

        let mut prop_entries: Vec<(String, V3, Shape)> = Vec::new();
        if let Some(ec) = self.early_campaign.as_ref() {
            for item in ec.interactables().items() {
                if !matches!(
                    item.kind,
                    crate::doors::StoryInteractableKind::DestructibleFuseBox
                        | crate::doors::StoryInteractableKind::CannonTurret
                ) || item.state == crate::doors::StoryInteractableState::Destroyed
                    || !item.position_uu.iter().all(|c| c.is_finite())
                {
                    continue;
                }
                let r = f64::from(item.hit_radius_uu.clamp(48.0, 120.0));
                let center = [
                    f64::from(item.position_uu[0]),
                    f64::from(item.position_uu[1]),
                    f64::from(item.position_uu[2]),
                ];
                prop_entries.push((
                    early_campaign_prop_target_name(&item.id),
                    center,
                    Shape::Cylinder {
                        radius: r,
                        half_height: r,
                    },
                ));
            }
        }

        let mut seen_names: Vec<String> =
            Vec::with_capacity(actor_entries.len() + prop_entries.len());
        for (name, center, shape, hp, max_hp) in actor_entries {
            seen_names.push(name.clone());
            if let Some(existing) = self
                .target_registry
                .targets
                .iter_mut()
                .find(|t| !t.from_snapshot && t.name == name)
            {
                existing.location = center;
                existing.shape = shape;
                existing.hp = hp;
                existing.max_hp = max_hp;
                existing.alive = true;
                existing.present = true;
                existing.surface = TargetSurface::Flesh;
            } else {
                let obj = self.target_registry.register(
                    name,
                    center,
                    shape,
                    max_hp,
                    TargetSurface::Flesh,
                    false,
                );
                if let Some(added) = self
                    .target_registry
                    .targets
                    .iter_mut()
                    .find(|t| t.obj == obj)
                {
                    added.hp = hp;
                }
            }
        }
        for (name, center, shape) in prop_entries {
            seen_names.push(name.clone());
            if let Some(existing) = self
                .target_registry
                .targets
                .iter_mut()
                .find(|t| !t.from_snapshot && t.name == name)
            {
                existing.location = center;
                existing.shape = shape;
                existing.alive = true;
                existing.present = true;
                existing.surface = TargetSurface::Armor;
            } else {
                let _ = self.target_registry.register(
                    name,
                    center,
                    shape,
                    100.0,
                    TargetSurface::Armor,
                    false,
                );
            }
        }
        for target in &mut self.target_registry.targets {
            if (target.name.starts_with(EARLY_CAMPAIGN_ACTOR_TARGET_PREFIX)
                || target.name.starts_with(EARLY_CAMPAIGN_PROP_TARGET_PREFIX))
                && !seen_names.iter().any(|n| n == &target.name)
            {
                target.present = false;
                target.alive = false;
                self.status_tracker.clear_target(target.obj);
            }
        }
    }

    /// Routes direct, splash, or elemental status-DoT projectile damage against an
    /// `early_campaign_actor:<id>` or `early_campaign_prop:<id>` registry target into
    /// [`crate::early_campaign::EarlyCampaignController::apply_weapon_damage_at`] and
    /// [`Self::apply_early_campaign_damage_outcome`] (lane W6-4, AI-assisted (Antigravity / Gemini
    /// 4 Neon); **UNVERIFIED** host stand-in).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn damage_early_campaign_target(
        &mut self,
        step: u64,
        target: ObjRef,
        target_name: &str,
        kind: ProjectileDamageKind,
        element: DamageElement,
        damage: f64,
        direct_hit_point: Option<V3>,
        scaled_status: Option<StatusEffectSpec>,
        status_radius_scale: f64,
        source_weapon_id: Option<u32>,
    ) {
        if !(damage.is_finite() && damage > 0.0) {
            return;
        }
        let eye_rip_active = self
            .early_campaign
            .as_ref()
            .is_some_and(|ec| ec.active_eye_rip_cutscene().is_some());

        if let Some(actor_id) = parse_early_campaign_actor_target_id(target_name) {
            if eye_rip_active && actor_id == "knuckle_dragger" {
                return;
            }
            let actor_snapshot = self
                .last_early_campaign_actors
                .iter()
                .find(|a| a.id == actor_id && a.hostile && a.alive)
                .map(|a| (a.feet_pos_uu, a.archetype));
            let Some((feet_pos, archetype)) = actor_snapshot else {
                return;
            };
            let snapped_z_raw = self.snap_story_actor_feet_z(feet_pos);
            let snapped_z = if snapped_z_raw.is_finite() {
                snapped_z_raw
            } else {
                feet_pos[2]
            };
            let half_h = 0.5 * archetype.capsule_height_uu();
            let logical_center = [feet_pos[0], feet_pos[1], feet_pos[2] + half_h];
            let visual_center = [feet_pos[0], feet_pos[1], snapped_z + half_h];

            let (query_pos, query_radius, visual_pos) = match direct_hit_point {
                Some(pt) if pt.iter().all(|c| c.is_finite()) => {
                    let vis = [pt[0] as f32, pt[1] as f32, pt[2] as f32];
                    let logical = [vis[0], vis[1], vis[2] - snapped_z + feet_pos[2]];
                    (logical, 56.0_f32, vis)
                }
                _ => (logical_center, 4.0_f32, visual_center),
            };
            let dmg_f32 = damage as f32;
            let mut outcome = if let Some(ec) = self.early_campaign.as_mut() {
                ec.apply_weapon_damage_to_actor(
                    actor_id,
                    query_pos,
                    query_radius,
                    dmg_f32,
                    &mut self.doors,
                )
            } else {
                return;
            };
            // Guarantee cylinder-rim grazes on tall/narrow enemies still register on the struck actor.
            if outcome.hit_actor_ids.is_empty()
                && direct_hit_point.is_some()
                && let Some(ec) = self.early_campaign.as_mut()
            {
                outcome = ec.apply_weapon_damage_to_actor(
                    actor_id,
                    logical_center,
                    24.0,
                    dmg_f32,
                    &mut self.doors,
                );
            }
            if outcome.hit_actor_ids.is_empty() {
                return;
            }
            if let Some(hp_pos) = direct_hit_point {
                self.maybe_trigger_maya_cloud_kill(hp_pos);
            }
            self.apply_early_campaign_damage_outcome(&outcome, visual_pos);

            let killed = outcome.defeated_actor_ids.iter().any(|id| id == actor_id);
            let dealt = outcome.total_damage_dealt;
            let _ = self.apply_maya_life_tap_heal(dealt);
            let mut story_shield_hit = false;
            let mut story_shield_broke = false;
            if let Some(pose) = self
                .last_early_campaign_actors
                .iter_mut()
                .find(|a| a.id == actor_id)
            {
                let mut rem = dealt.max(0.0);
                if pose.shield > 0.0 {
                    let prev_sh = pose.shield;
                    let abs = pose.shield.min(rem);
                    pose.shield = (pose.shield - abs).max(0.0);
                    rem -= abs;
                    if abs > 0.0 {
                        story_shield_hit = true;
                        if prev_sh > 0.0 && pose.shield <= 0.0 {
                            story_shield_broke = true;
                        }
                    }
                }
                if rem > 0.0 {
                    pose.health = (pose.health - rem).max(0.0);
                }
                if killed || pose.health <= 0.0 {
                    pose.health = 0.0;
                    pose.alive = false;
                }
            }
            if story_shield_hit {
                self.push_audio_cue(PlayAudioCue::ShieldHit);
                self.pending_wave5_vfx
                    .shield_hits
                    .push((visual_pos, [0.0, 0.0, 1.0], element));
                if story_shield_broke {
                    self.pending_wave5_vfx
                        .shield_breaks
                        .push((visual_pos, 96.0, Some(element)));
                }
            }
            if killed {
                self.notify_phaselock_target_killed(target_name);
                self.maybe_trigger_sweet_release_heal(target_name);
            }
            if let Some(entry) = self
                .target_registry
                .targets
                .iter_mut()
                .find(|t| t.obj == target)
            {
                if killed {
                    entry.hp = 0.0;
                    entry.alive = false;
                    entry.present = false;
                } else {
                    entry.hp = (entry.hp - f64::from(dealt.max(0.0))).max(0.0);
                }
            }
            if killed {
                self.status_tracker.clear_target(target);
            } else if let Some(spec) = scaled_status {
                self.status_tracker.roll_and_apply(
                    target,
                    spec,
                    1.0,
                    status_radius_scale,
                    source_weapon_id,
                    &mut self.loadout_rng,
                );
            }
            self.push_damage_event(ProjectileDamageEvent {
                step,
                target,
                target_name: target_name.to_string(),
                kind,
                element,
                damage: f64::from(dealt),
                is_crit: outcome.is_critical,
                killed,
            });
            return;
        }

        if let Some(prop_id) = parse_early_campaign_prop_target_id(target_name) {
            let prop_pos = self
                .early_campaign
                .as_ref()
                .and_then(|ec| ec.interactables().get_by_id(prop_id))
                .map(|it| it.position_uu)
                .or_else(|| {
                    direct_hit_point.map(|p| [p[0] as f32, p[1] as f32, p[2] as f32])
                });
            let Some(pos) = prop_pos else {
                return;
            };
            let outcome = if let Some(ec) = self.early_campaign.as_mut() {
                ec.apply_weapon_damage_at(pos, 48.0, damage as f32, &mut self.doors)
            } else {
                return;
            };
            if outcome.destroyed_interactable_ids.is_empty() && outcome.hit_actor_ids.is_empty() {
                return;
            }
            let visual_pos = direct_hit_point
                .filter(|p| p.iter().all(|c| c.is_finite()))
                .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32])
                .unwrap_or(pos);
            self.apply_early_campaign_damage_outcome(&outcome, visual_pos);
            let destroyed = outcome
                .destroyed_interactable_ids
                .iter()
                .any(|id| id == prop_id);
            if destroyed
                && let Some(entry) = self
                    .target_registry
                    .targets
                    .iter_mut()
                    .find(|t| t.obj == target)
            {
                entry.hp = 0.0;
                entry.alive = false;
                entry.present = false;
            }
            self.push_damage_event(ProjectileDamageEvent {
                step,
                target,
                target_name: target_name.to_string(),
                kind,
                element,
                damage,
                is_crit: false,
                killed: destroyed,
            });
        }
    }

    /// Builds the combined `(id, pos, alive)` enemy list consumed by [`crate::skill_effects::ActionSkillRuntime`]
    /// across both [`crate::ai::WorldEncounterDirector`] and `sanctuary_range` (`UNVERIFIED`).
    pub(super) fn collect_skill_runtime_enemies(&self) -> Vec<(u32, [f32; 3], bool)> {
        let mut out = Vec::new();
        if let Some(director) = self.world_encounters.as_ref() {
            for (&entity_id, enemy) in director.enemies() {
                if enemy.location.iter().all(|c| c.is_finite()) {
                    let id = (entity_id as u32) & !SKILL_RANGE_TARGET_ID_BIT;
                    out.push((
                        id.max(1),
                        [
                            enemy.location[0] as f32,
                            enemy.location[1] as f32,
                            enemy.location[2] as f32,
                        ],
                        enemy.is_alive(),
                    ));
                }
            }
        }
        for (idx, c) in self.sanctuary_range.combatants().iter().enumerate() {
            if c.location.iter().all(|v| v.is_finite()) {
                let id = SKILL_RANGE_TARGET_ID_BIT | ((idx as u32) & 0x7FFF_FFFF);
                out.push((
                    id,
                    [c.location[0] as f32, c.location[1] as f32, c.location[2] as f32],
                    c.alive,
                ));
            }
        }
        out
    }

    /// Processes every [`crate::skill_effects::ActionSkillEffectEvent`] emitted by `skill_runtime.activate()`
    /// or `skill_runtime.tick()` across all 6 Vault Hunter classes (lane PHASE-BC-LIVE-WIRE, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub(super) fn process_skill_runtime_events(
        &mut self,
        events: Vec<crate::skill_effects::ActionSkillEffectEvent>,
        frame_visuals: &mut ProjectileVisualFrame,
    ) {
        use crate::skill_effects::{ActionSkillArchetype, ActionSkillEffectEvent};
        for ev in events {
            match ev {
                ActionSkillEffectEvent::ActionSkillStarted { class, archetype } => {
                    if archetype != ActionSkillArchetype::Phaselock {
                        self.push_audio_cue(action_skill_cue_for_class(vault_hunter_class_key(class)));
                        self.set_status_toast(format!(
                            "{} Activated!",
                            class.action_skill_name()
                        ));
                        let mut stats = self.stats.borrow_mut();
                        stats.phaselock_casts = stats.phaselock_casts.saturating_add(1);
                    }
                    if matches!(
                        archetype,
                        ActionSkillArchetype::DualWield | ActionSkillArchetype::MeleeRampage
                    ) {
                        self.skill_damage_taken_mult = 0.5;
                    }
                }
                ActionSkillEffectEvent::ActionSkillEnded { .. } => {
                    self.skill_damage_taken_mult = 1.0;
                }
                ActionSkillEffectEvent::DamageReduction { multiplier } => {
                    if multiplier.is_finite() && multiplier > 0.0 {
                        self.skill_damage_taken_mult = multiplier.clamp(0.1, 1.0);
                    }
                }
                ActionSkillEffectEvent::HealPlayer { amount } => {
                    self.heal_host_player(amount);
                }
                ActionSkillEffectEvent::AmmoRegen { fraction } => {
                    if fraction.is_finite() && fraction > 0.0 {
                        let fam = self.active_weapon_family();
                        let fi = family_index(fam);
                        let cap = self.ammo_caps[fi].max(1) as f32;
                        self.gunzerk_ammo_accum += cap * fraction;
                        let whole = self.gunzerk_ammo_accum.floor() as i32;
                        if whole > 0 {
                            self.gunzerk_ammo_accum -= whole as f32;
                            self.ammo_reserves[fi] = self.ammo_reserves[fi]
                                .saturating_add(whole)
                                .min(self.ammo_caps[fi]);
                            self.apply_ammo_reserve_to_loadout(fam);
                        }
                    }
                }
                ActionSkillEffectEvent::PhaselockHold {
                    target_id,
                    converge_pull_radius_uu,
                    ruin_slag_corrode_shock,
                    helios_burst_damage,
                } => {
                    let Some(tid) = target_id else {
                        continue;
                    };
                    if (tid & SKILL_RANGE_TARGET_ID_BIT) == 0 {
                        let entity_id = u64::from(tid);
                        if let Some(target_pos) = self
                            .world_encounters
                            .as_ref()
                            .and_then(|d| d.enemy(entity_id))
                            .map(|e| e.location)
                        {
                            let pos_f = [
                                target_pos[0] as f32,
                                target_pos[1] as f32,
                                target_pos[2] as f32,
                            ];
                            if converge_pull_radius_uu > 0.0 {
                                self.pending_elemental_bursts.push((
                                    pos_f,
                                    VfxElement::Slag,
                                    converge_pull_radius_uu.min(400.0),
                                ));
                            }
                            if helios_burst_damage > 0.0 {
                                let _ = self.damage_world_enemy(
                                    entity_id,
                                    helios_burst_damage,
                                    Some(crate::ai::ElementalDotKind::Fire),
                                    false,
                                    helios_burst_damage * 0.25,
                                    3.0,
                                    None,
                                );
                                self.pending_elemental_bursts.push((pos_f, VfxElement::Fire, 220.0));
                            }
                            if ruin_slag_corrode_shock {
                                if let Some(d) = self.world_encounters.as_mut() {
                                    for kind in [
                                        crate::ai::ElementalDotKind::Slag,
                                        crate::ai::ElementalDotKind::Corrosive,
                                        crate::ai::ElementalDotKind::Shock,
                                    ] {
                                        let _ = d.apply_elemental_dot(
                                            entity_id,
                                            crate::ai::ActiveElementalDot {
                                                kind,
                                                dps: 14.0,
                                                remaining_sec: 5.0,
                                            },
                                        );
                                    }
                                }
                                self.pending_elemental_bursts.push((pos_f, VfxElement::Slag, 240.0));
                            }
                        }
                    } else {
                        let range_idx = (tid & !SKILL_RANGE_TARGET_ID_BIT) as usize;
                        if let Some(c) = self.sanctuary_range.combatants().get(range_idx).cloned() {
                            let pos_f = [c.location[0] as f32, c.location[1] as f32, c.location[2] as f32];
                            if helios_burst_damage > 0.0 {
                                if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                                    &c.id,
                                    f64::from(helios_burst_damage),
                                    RangeDamageElement::Fire,
                                    false,
                                    f64::from(helios_burst_damage) * 0.25,
                                    1.0,
                                    None,
                                ) {
                                    self.record_damaged_range_enemy(&c.id, dmg_ev.killed);
                                }
                                self.pending_elemental_bursts.push((pos_f, VfxElement::Fire, 220.0));
                            }
                            if ruin_slag_corrode_shock {
                                for el in [
                                    RangeDamageElement::Slag,
                                    RangeDamageElement::Corrosive,
                                    RangeDamageElement::Shock,
                                ] {
                                    if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                                        &c.id,
                                        10.0,
                                        el,
                                        false,
                                        12.0,
                                        1.0,
                                        None,
                                    ) {
                                        self.record_damaged_range_enemy(&c.id, dmg_ev.killed);
                                    }
                                }
                                self.pending_elemental_bursts.push((pos_f, VfxElement::Slag, 240.0));
                            }
                            for kill_ev in self.sanctuary_range.drain_kill_events() {
                                self.handle_range_kill_event(kill_ev);
                            }
                        }
                    }
                }
                ActionSkillEffectEvent::TurretFire {
                    origin,
                    target_pos,
                    damage,
                } => {
                    frame_visuals
                        .elemental_tracers
                        .push((origin, target_pos, DamageElement::Normal));
                    self.damage_nearest_enemy_at(
                        [f64::from(target_pos[0]), f64::from(target_pos[1]), f64::from(target_pos[2])],
                        220.0,
                        damage,
                        None,
                    );
                }
                ActionSkillEffectEvent::CompanionAttack {
                    companion_pos,
                    target_id,
                    damage,
                    is_melee,
                } => {
                    let elem = if is_melee {
                        None
                    } else {
                        Some(crate::ai::ElementalDotKind::Shock)
                    };
                    if (target_id & SKILL_RANGE_TARGET_ID_BIT) == 0 {
                        let entity_id = u64::from(target_id);
                        if let Some(tpos) = self
                            .world_encounters
                            .as_ref()
                            .and_then(|d| d.enemy(entity_id))
                            .map(|e| [e.location[0] as f32, e.location[1] as f32, e.location[2] as f32])
                        {
                            frame_visuals.elemental_tracers.push((
                                companion_pos,
                                tpos,
                                if is_melee {
                                    DamageElement::Normal
                                } else {
                                    DamageElement::Shock
                                },
                            ));
                        }
                        let _ = self.damage_world_enemy(entity_id, damage, elem, false, 0.0, 0.0, None);
                    } else {
                        let range_idx = (target_id & !SKILL_RANGE_TARGET_ID_BIT) as usize;
                        if let Some(c) = self.sanctuary_range.combatants().get(range_idx).cloned() {
                            let tpos = [c.location[0] as f32, c.location[1] as f32, c.location[2] as f32];
                            frame_visuals.elemental_tracers.push((
                                companion_pos,
                                tpos,
                                if is_melee {
                                    DamageElement::Normal
                                } else {
                                    DamageElement::Shock
                                },
                            ));
                            let range_elem = if is_melee {
                                RangeDamageElement::Kinetic
                            } else {
                                RangeDamageElement::Shock
                            };
                            if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                                &c.id,
                                f64::from(damage),
                                range_elem,
                                false,
                                0.0,
                                0.0,
                                None,
                            ) {
                                self.record_damaged_range_enemy(&c.id, dmg_ev.killed);
                            }
                            let tbl = self.sanctuary_range.pawn_health_table();
                            self.target_registry.sync_range_health(&tbl);
                            for kill_ev in self.sanctuary_range.drain_kill_events() {
                                self.handle_range_kill_event(kill_ev);
                            }
                        }
                    }
                }
                ActionSkillEffectEvent::StealthDecoyPulse { .. } => {}
                ActionSkillEffectEvent::StealthDecoyShockBlast {
                    decoy_pos,
                    radius_uu,
                    shock_damage,
                } => {
                    self.pending_elemental_bursts
                        .push((decoy_pos, VfxElement::Shock, radius_uu));
                    self.damage_enemies_in_radius(
                        [f64::from(decoy_pos[0]), f64::from(decoy_pos[1]), f64::from(decoy_pos[2])],
                        f64::from(radius_uu),
                        shock_damage,
                        Some(crate::ai::ElementalDotKind::Shock),
                    );
                }
                ActionSkillEffectEvent::CloudKillTick {
                    origin,
                    radius_uu,
                    corrosive_damage,
                } => {
                    self.pending_elemental_bursts
                        .push((origin, VfxElement::Corrosive, radius_uu * 0.65));
                    self.damage_enemies_in_radius(
                        [f64::from(origin[0]), f64::from(origin[1]), f64::from(origin[2])],
                        f64::from(radius_uu),
                        corrosive_damage,
                        Some(crate::ai::ElementalDotKind::Corrosive),
                    );
                }
            }
        }
    }

    /// Deals damage to the nearest alive enemy (world encounter or Sanctuary range) within `max_radius_uu`
    /// of `point` (`UNVERIFIED` host stand-in).
    pub(super) fn damage_nearest_enemy_at(
        &mut self,
        point: [f64; 3],
        max_radius_uu: f64,
        damage: f32,
        element: Option<crate::ai::ElementalDotKind>,
    ) -> bool {
        let mut best_world: Option<(u64, f64)> = None;
        if let Some(director) = self.world_encounters.as_ref() {
            for (&id, e) in director.enemies() {
                if !e.is_alive() {
                    continue;
                }
                let dx = e.location[0] - point[0];
                let dy = e.location[1] - point[1];
                let dz = e.location[2] - point[2];
                let d = sqrt_f64(dx * dx + dy * dy + dz * dz);
                if d <= max_radius_uu && best_world.is_none_or(|(_, bd)| d < bd) {
                    best_world = Some((id, d));
                }
            }
        }
        let mut best_range: Option<(String, f64)> = None;
        for c in self.sanctuary_range.combatants() {
            if !c.alive {
                continue;
            }
            let dx = c.location[0] - point[0];
            let dy = c.location[1] - point[1];
            let dz = c.location[2] - point[2];
            let d = sqrt_f64(dx * dx + dy * dy + dz * dz);
            if d <= max_radius_uu && best_range.as_ref().is_none_or(|(_, bd)| d < *bd) {
                best_range = Some((c.id.clone(), d));
            }
        }
        match (best_world, best_range) {
            (Some((wid, wd)), Some((_, rd))) if wd <= rd => {
                self.damage_world_enemy(wid, damage, element, false, 0.0, 0.0, None)
                    .is_some()
            }
            (Some((wid, _)), None) => self
                .damage_world_enemy(wid, damage, element, false, 0.0, 0.0, None)
                .is_some(),
            (_, Some((rid, _))) => {
                let re = match element {
                    Some(crate::ai::ElementalDotKind::Fire) => RangeDamageElement::Fire,
                    Some(crate::ai::ElementalDotKind::Shock) => RangeDamageElement::Shock,
                    Some(crate::ai::ElementalDotKind::Corrosive) => RangeDamageElement::Corrosive,
                    Some(crate::ai::ElementalDotKind::Slag) => RangeDamageElement::Slag,
                    None => RangeDamageElement::Kinetic,
                };
                let dmg_res = self
                    .sanctuary_range
                    .apply_elemental_damage(&rid, f64::from(damage), re, false, 0.0, 0.0, None);
                if let Some(dmg_ev) = dmg_res {
                    self.record_damaged_range_enemy(&rid, dmg_ev.killed);
                    let tbl = self.sanctuary_range.pawn_health_table();
                    self.target_registry.sync_range_health(&tbl);
                    for kill_ev in self.sanctuary_range.drain_kill_events() {
                        self.handle_range_kill_event(kill_ev);
                    }
                    true
                } else {
                    false
                }
            }
            (None, None) => false,
        }
    }

    /// Deals AoE damage to all alive enemies (world encounters + Sanctuary range) within `radius_uu`
    /// of `center` (`UNVERIFIED` host stand-in).
    pub(super) fn damage_enemies_in_radius(
        &mut self,
        center: [f64; 3],
        radius_uu: f64,
        damage: f32,
        element: Option<crate::ai::ElementalDotKind>,
    ) {
        if !radius_uu.is_finite() || radius_uu <= 0.0 || !damage.is_finite() || damage <= 0.0 {
            return;
        }
        let world_ids: Vec<u64> = self
            .world_encounters
            .as_ref()
            .map(|d| {
                d.enemies()
                    .iter()
                    .filter_map(|(&id, e)| {
                        if !e.is_alive() {
                            return None;
                        }
                        let dx = e.location[0] - center[0];
                        let dy = e.location[1] - center[1];
                        let dz = e.location[2] - center[2];
                        (sqrt_f64(dx * dx + dy * dy + dz * dz) <= radius_uu).then_some(id)
                    })
                    .collect()
            })
            .unwrap_or_default();
        for id in world_ids {
            let _ = self.damage_world_enemy_from_origin(
                id,
                damage,
                element,
                false,
                0.0,
                0.0,
                None,
                center,
                true,
            );
        }
        let range_ids: Vec<String> = self
            .sanctuary_range
            .combatants()
            .iter()
            .filter_map(|c| {
                if !c.alive {
                    return None;
                }
                let dx = c.location[0] - center[0];
                let dy = c.location[1] - center[1];
                let dz = c.location[2] - center[2];
                (sqrt_f64(dx * dx + dy * dy + dz * dz) <= radius_uu).then(|| c.id.clone())
            })
            .collect();
        if !range_ids.is_empty() {
            let re = match element {
                Some(crate::ai::ElementalDotKind::Fire) => RangeDamageElement::Fire,
                Some(crate::ai::ElementalDotKind::Shock) => RangeDamageElement::Shock,
                Some(crate::ai::ElementalDotKind::Corrosive) => RangeDamageElement::Corrosive,
                Some(crate::ai::ElementalDotKind::Slag) => RangeDamageElement::Slag,
                None => RangeDamageElement::Kinetic,
            };
            for rid in range_ids {
                if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                    &rid,
                    f64::from(damage),
                    re,
                    false,
                    0.0,
                    0.0,
                    None,
                ) {
                    self.record_damaged_range_enemy(&rid, dmg_ev.killed);
                }
            }
            let tbl = self.sanctuary_range.pawn_health_table();
            self.target_registry.sync_range_health(&tbl);
            for kill_ev in self.sanctuary_range.drain_kill_events() {
                self.handle_range_kill_event(kill_ev);
            }
        }
    }

    /// Routes Catch-A-Ride mounted turret shots and high-speed roadkill ram impacts into live
    /// `world_encounters` and `sanctuary_range` enemies (lane PHASE-BC-LIVE-WIRE, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub(super) fn apply_vehicle_combat_step(
        &mut self,
        report: &crate::vehicles::VehicleStepReport,
        frame_visuals: &mut ProjectileVisualFrame,
    ) {
        const VEHICLE_TURRET_RANGE_UU: f64 = 4500.0;
        const VEHICLE_TURRET_HIT_PAD_UU: f64 = 96.0;
        for shot in &report.shots_fired {
            let orig = [
                f64::from(shot.origin[0]),
                f64::from(shot.origin[1]),
                f64::from(shot.origin[2]),
            ];
            let dir = [
                f64::from(shot.direction[0]),
                f64::from(shot.direction[1]),
                f64::from(shot.direction[2]),
            ];
            let mut best_t = VEHICLE_TURRET_RANGE_UU;
            let mut hit_world_id: Option<u64> = None;
            let mut hit_range_id: Option<String> = None;

            if let Some(director) = self.world_encounters.as_ref() {
                for (&id, e) in director.enemies() {
                    if !e.is_alive() {
                        continue;
                    }
                    let rel = [
                        e.location[0] - orig[0],
                        e.location[1] - orig[1],
                        e.location[2] + 40.0 - orig[2],
                    ];
                    let t = rel[0] * dir[0] + rel[1] * dir[1] + rel[2] * dir[2];
                    if t <= 0.0 || t >= best_t {
                        continue;
                    }
                    let px = rel[0] - dir[0] * t;
                    let py = rel[1] - dir[1] * t;
                    let pz = rel[2] - dir[2] * t;
                    if sqrt_f64(px * px + py * py + pz * pz) <= VEHICLE_TURRET_HIT_PAD_UU {
                        best_t = t;
                        hit_world_id = Some(id);
                        hit_range_id = None;
                    }
                }
            }
            for c in self.sanctuary_range.combatants() {
                if !c.alive {
                    continue;
                }
                let rel = [
                    c.location[0] - orig[0],
                    c.location[1] - orig[1],
                    c.location[2] + 40.0 - orig[2],
                ];
                let t = rel[0] * dir[0] + rel[1] * dir[1] + rel[2] * dir[2];
                if t <= 0.0 || t >= best_t {
                    continue;
                }
                let px = rel[0] - dir[0] * t;
                let py = rel[1] - dir[1] * t;
                let pz = rel[2] - dir[2] * t;
                if sqrt_f64(px * px + py * py + pz * pz) <= VEHICLE_TURRET_HIT_PAD_UU {
                    best_t = t;
                    hit_world_id = None;
                    hit_range_id = Some(c.id.clone());
                }
            }

            let impact = [
                orig[0] + dir[0] * best_t,
                orig[1] + dir[1] * best_t,
                orig[2] + dir[2] * best_t,
            ];
            let impact_f = [impact[0] as f32, impact[1] as f32, impact[2] as f32];
            let tracer_elem = if shot.explosive_radius_uu > 0.0 {
                DamageElement::Explosive
            } else {
                DamageElement::Normal
            };
            frame_visuals
                .elemental_tracers
                .push((shot.origin, impact_f, tracer_elem));

            if shot.explosive_radius_uu > 0.0 {
                self.pending_elemental_bursts.push((
                    impact_f,
                    VfxElement::Explosive,
                    shot.explosive_radius_uu,
                ));
                let _ = self.trigger_explosion_camera_shake(
                    impact,
                    (shot.explosive_radius_uu * 2.5).max(800.0),
                    0.55,
                );
                let amt_u32 = shot.damage.round().clamp(1.0, u32::MAX as f32) as u32;
                self.record_first_hour_challenge(
                    crate::challenges_movie::FirstHourChallengeKind::ExplosiveDamage,
                    amt_u32,
                );
                self.damage_enemies_in_radius(
                    impact,
                    f64::from(shot.explosive_radius_uu),
                    shot.damage,
                    None,
                );
            } else if let Some(wid) = hit_world_id {
                let _ = self.damage_world_enemy_from_origin(
                    wid,
                    shot.damage,
                    None,
                    false,
                    0.0,
                    0.0,
                    Some(impact),
                    orig,
                    false,
                );
            } else if let Some(rid) = hit_range_id {
                if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                    &rid,
                    f64::from(shot.damage),
                    RangeDamageElement::Kinetic,
                    false,
                    0.0,
                    0.0,
                    Some(impact),
                ) {
                    self.record_damaged_range_enemy(&rid, dmg_ev.killed);
                }
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
            }
        }

        // Roadkill ram damage when driving above `RAM_DAMAGE_MIN_SPEED_UU`.
        if self.vehicle_ram_cooldown_sec <= 0.0
            && let Some(veh) = self.vehicles.active_vehicle()
        {
            let ram_dmg = veh.ram_damage_at_current_speed();
            if ram_dmg > 0.0 {
                let pos = veh.position;
                let ram_radius = f64::from(veh.chassis.half_extents_uu()[0]) + 56.0;
                let kills_before = self.stats.borrow().combat_kills;
                if self.damage_nearest_enemy_at(pos, ram_radius, ram_dmg, None) {
                    self.vehicle_ram_cooldown_sec = 0.35;
                    self.set_status_toast("ROADKILL!");
                    if self.stats.borrow().combat_kills > kills_before {
                        self.record_first_hour_challenge(
                            crate::challenges_movie::FirstHourChallengeKind::VehicleRoadkills,
                            1,
                        );
                    }
                }
            }
        }
    }

    /// Records a recently damaged [`crate::ai::WorldEncounterDirector`] enemy for native `p1.ring`
    /// (`3.0` s) and `p1.bossModule` (`6.0` s) post-hit linger, clearing the tracked ID immediately on kill
    /// (lane UI-PARITY-A, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host linger timer).
    pub(super) fn record_damaged_world_enemy(&mut self, entity_id: u64, is_boss: bool, killed: bool) {
        if killed {
            if self.last_damaged_enemy_id == Some(entity_id) && !self.last_damaged_enemy_is_range {
                self.last_damaged_enemy_id = None;
                self.last_damaged_enemy_linger_sec = 0.0;
            }
            if self.last_damaged_boss_id == Some(entity_id) {
                self.last_damaged_boss_id = None;
                self.last_damaged_boss_linger_sec = 0.0;
            }
        } else {
            self.last_damaged_enemy_id = Some(entity_id);
            self.last_damaged_enemy_is_range = false;
            self.last_damaged_enemy_linger_sec = TARGET_ENEMY_DAMAGE_LINGER_SEC;
            if is_boss {
                self.last_damaged_boss_id = Some(entity_id);
                self.last_damaged_boss_linger_sec = BOSS_ENEMY_DAMAGE_LINGER_SEC;
            }
        }
    }

    /// Records a recently damaged `sanctuary_range` combatant for native `p1.ring` (`3.0` s) post-hit linger,
    /// clearing the tracked ID immediately on kill (lane UI-PARITY-A, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** host linger timer).
    pub(super) fn record_damaged_range_enemy(&mut self, range_id: &str, killed: bool) {
        let Some(idx) = self
            .sanctuary_range
            .combatants()
            .iter()
            .position(|c| c.id == range_id)
        else {
            return;
        };
        let key = idx as u64;
        if killed {
            if self.last_damaged_enemy_id == Some(key) && self.last_damaged_enemy_is_range {
                self.last_damaged_enemy_id = None;
                self.last_damaged_enemy_is_range = false;
                self.last_damaged_enemy_linger_sec = 0.0;
            }
        } else {
            self.last_damaged_enemy_id = Some(key);
            self.last_damaged_enemy_is_range = true;
            self.last_damaged_enemy_linger_sec = TARGET_ENEMY_DAMAGE_LINGER_SEC;
        }
    }

    /// Decrements post-hit target & boss linger timers each fixed tick and clears expired or dead targets
    /// (lane UI-PARITY-A, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host linger timer).
    pub(super) fn tick_target_enemy_linger(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        if self.last_damaged_enemy_linger_sec > 0.0 {
            self.last_damaged_enemy_linger_sec = (self.last_damaged_enemy_linger_sec - dt_sec).max(0.0);
        }
        let target_still_alive = match self.last_damaged_enemy_id {
            Some(id) if self.last_damaged_enemy_linger_sec > 0.0 => {
                if self.last_damaged_enemy_is_range {
                    self.sanctuary_range
                        .combatants()
                        .get(id as usize)
                        .is_some_and(|c| c.alive)
                } else {
                    self.world_encounters
                        .as_ref()
                        .and_then(|d| d.enemy(id))
                        .is_some_and(crate::ai::WorldEnemyInstance::is_alive)
                }
            }
            _ => false,
        };
        if !target_still_alive {
            self.last_damaged_enemy_id = None;
            self.last_damaged_enemy_is_range = false;
            self.last_damaged_enemy_linger_sec = 0.0;
        }

        if self.last_damaged_boss_linger_sec > 0.0 {
            self.last_damaged_boss_linger_sec = (self.last_damaged_boss_linger_sec - dt_sec).max(0.0);
        }
        let boss_still_alive = match self.last_damaged_boss_id {
            Some(id) if self.last_damaged_boss_linger_sec > 0.0 => self
                .world_encounters
                .as_ref()
                .and_then(|d| d.enemy(id))
                .is_some_and(|e| e.is_alive() && e.is_boss),
            _ => false,
        };
        if !boss_still_alive {
            self.last_damaged_boss_id = None;
            self.last_damaged_boss_linger_sec = 0.0;
        }
    }

    /// Returns `true` when a zero-radius ray from `eye` to `target_pt` has unobstructed world collision LOS.
    pub(super) fn has_clear_los_to_point(&self, eye: [f64; 3], target_pt: [f64; 3]) -> bool {
        if !eye.iter().all(|c| c.is_finite()) || !target_pt.iter().all(|c| c.is_finite()) {
            return false;
        }
        const RAY_SHAPE: Shape = Shape::Cylinder {
            radius: 0.0,
            half_height: 0.0,
        };
        let trace = self.world.trace(&RAY_SHAPE, eye, target_pt);
        !trace.blocked() && !trace.start_solid
    }

    /// Evaluates whether an enemy at `loc` with vertical torso/head span `[loc.z + 16, loc.z + spine_top_offset]`
    /// falls inside the crosshair aim cone (`dot >= min_cos`, `dist <= max_dist_uu`) with clear world LOS.
    /// Returns `Some((dot, dist))` when aimed and unobstructed.
    pub(super) fn enemy_aim_dot_and_los(
        &self,
        eye: [f64; 3],
        fwd: [f64; 3],
        loc: [f64; 3],
        spine_top_offset: f64,
        max_dist_uu: f64,
        min_cos: f64,
    ) -> Option<(f64, f64)> {
        if !loc.iter().all(|c| c.is_finite()) {
            return None;
        }
        let z_lo = loc[2] + 16.0;
        let z_hi = loc[2] + spine_top_offset.max(32.0);
        let z_mid = 0.5 * (z_lo + z_hi);
        let dx = loc[0] - eye[0];
        let dy = loc[1] - eye[1];
        let dz_mid = z_mid - eye[2];
        let t_proj = (dx * fwd[0] + dy * fwd[1] + dz_mid * fwd[2]).max(0.0);
        let z_aim = (eye[2] + fwd[2] * t_proj).clamp(z_lo, z_hi);
        let aim_pt = [loc[0], loc[1], z_aim];
        let rx = aim_pt[0] - eye[0];
        let ry = aim_pt[1] - eye[1];
        let rz = aim_pt[2] - eye[2];
        let dist = sqrt_f64(rx * rx + ry * ry + rz * rz);
        if !dist.is_finite() || dist > max_dist_uu {
            return None;
        }
        let dot = if dist <= 1e-4 {
            1.0
        } else {
            (rx * fwd[0] + ry * fwd[1] + rz * fwd[2]) / dist
        };
        if !dot.is_finite() || dot < min_cos {
            return None;
        }
        if !self.has_clear_los_to_point(eye, aim_pt) {
            return None;
        }
        Some((dot, dist))
    }

    /// Selects at most ONE active target enemy for native `UI_HUD.HUD` `p1.ring` (crosshair aim with clear
    /// world collision LOS within `<= 6.0` deg and `<= 3200.0` uu, else recently damaged linger for `3.0` s
    /// within `<= 4000.0` uu), at most ONE engaged boss for `p1.bossModule` (`is_boss` within `<= 2800.0` uu
    /// with LOS or damaged within `6.0` s), and the fallback `Snapshot::enemy_health_bars` containing at most
    /// that single targeted enemy (lane UI-PARITY-A, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**
    /// host visibility/timing stand-in).
    pub(super) fn select_enemy_hud_bars(
        &self,
        view: ViewPose,
        modal_active: bool,
    ) -> (
        Option<TargetEnemyHudState>,
        Option<BossEnemyHudState>,
        Vec<OverheadEnemyBarView>,
    ) {
        if modal_active {
            return (None, None, Vec::new());
        }
        let eye = [
            f64::from(view.eye[0]),
            f64::from(view.eye[1]),
            f64::from(view.eye[2]),
        ];
        if !eye.iter().all(|c| c.is_finite()) {
            return (None, None, Vec::new());
        }
        let [fwd, _, _] = rotator_axes(view.rotation);
        let min_cos = cos_f64(TARGET_ENEMY_AIM_MAX_ANGLE_DEG * (std::f64::consts::PI / 180.0));

        #[derive(Clone, Copy)]
        enum SelectedEnemy {
            World(u64),
            Range(usize),
        }

        // 1. Crosshair aim target with clear world collision LOS (`<= 6 deg`, `<= 3200 uu`),
        //    preferring smallest angular offset from crosshair center (highest dot product).
        let mut best_aim: Option<(SelectedEnemy, f64, f64)> = None;
        let is_better_aim = |cand_dot: f64, cand_dist: f64, prev: Option<(SelectedEnemy, f64, f64)>| {
            match prev {
                None => true,
                Some((_, best_dot, best_dist)) => {
                    cand_dot > best_dot + 1e-6
                        || ((cand_dot - best_dot).abs() <= 1e-6 && cand_dist < best_dist)
                }
            }
        };

        if let Some(director) = self.world_encounters.as_ref() {
            for (&entity_id, enemy) in director.enemies() {
                if !enemy.is_alive() {
                    continue;
                }
                let spine_top = if enemy.is_boss { 140.0 } else { 100.0 };
                if let Some((dot, dist)) = self.enemy_aim_dot_and_los(
                    eye,
                    fwd,
                    enemy.location,
                    spine_top,
                    TARGET_ENEMY_AIM_MAX_DIST_UU,
                    min_cos,
                ) && is_better_aim(dot, dist, best_aim)
                {
                    best_aim = Some((SelectedEnemy::World(entity_id), dot, dist));
                }
            }
        }
        for (idx, c) in self.sanctuary_range.combatants().iter().enumerate() {
            if !c.alive {
                continue;
            }
            let spine_top = if c.capsule_half_height_uu.is_finite() && c.capsule_half_height_uu > 0.0 {
                c.capsule_half_height_uu.max(64.0)
            } else {
                96.0
            };
            if let Some((dot, dist)) = self.enemy_aim_dot_and_los(
                eye,
                fwd,
                c.location,
                spine_top,
                TARGET_ENEMY_AIM_MAX_DIST_UU,
                min_cos,
            ) && is_better_aim(dot, dist, best_aim)
            {
                best_aim = Some((SelectedEnemy::Range(idx), dot, dist));
            }
        }

        // 2. Fallback to recently damaged enemy linger (`3.0` s, within `4000 uu`, still alive).
        let selected: Option<SelectedEnemy> = best_aim.map(|(sel, _, _)| sel).or_else(|| {
            let id = self.last_damaged_enemy_id?;
            if self.last_damaged_enemy_linger_sec <= 0.0 {
                return None;
            }
            if self.last_damaged_enemy_is_range {
                let c = self.sanctuary_range.combatants().get(id as usize)?;
                if !c.alive || !c.location.iter().all(|v| v.is_finite()) {
                    return None;
                }
                let dx = c.location[0] - eye[0];
                let dy = c.location[1] - eye[1];
                let dz = c.location[2] - eye[2];
                let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
                (dist.is_finite() && dist <= TARGET_ENEMY_LINGER_MAX_DIST_UU)
                    .then_some(SelectedEnemy::Range(id as usize))
            } else {
                let e = self.world_encounters.as_ref()?.enemy(id)?;
                if !e.is_alive() || !e.location.iter().all(|v| v.is_finite()) {
                    return None;
                }
                let dx = e.location[0] - eye[0];
                let dy = e.location[1] - eye[1];
                let dz = e.location[2] - eye[2];
                let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
                (dist.is_finite() && dist <= TARGET_ENEMY_LINGER_MAX_DIST_UU)
                    .then_some(SelectedEnemy::World(id))
            }
        });

        let mut target_enemy_hud: Option<TargetEnemyHudState> = None;
        let mut fallback_bars: Vec<OverheadEnemyBarView> = Vec::new();
        if let Some(sel) = selected {
            match sel {
                SelectedEnemy::World(entity_id) => {
                    if let Some(enemy) = self.world_encounters.as_ref().and_then(|d| d.enemy(entity_id)) {
                        let health_kind = if enemy.archetype.is_armored() {
                            EnemyBarHealthKind::Armor
                        } else {
                            EnemyBarHealthKind::Flesh
                        };
                        let threat = EnemyBarThreatKind::from_level_delta(
                            enemy.enemy_level.max(1),
                            self.player_level,
                        );
                        target_enemy_hud = Some(TargetEnemyHudState {
                            display_name: enemy.display_name().to_string(),
                            level: enemy.enemy_level.max(1),
                            health_frac: enemy.health_fraction(),
                            shield_frac: enemy.shield_fraction(),
                            has_shield: enemy.max_shield > 0.0,
                            health_kind,
                            threat,
                        });
                        let head_z = enemy.location[2] as f32 + if enemy.is_boss { 145.0 } else { 105.0 };
                        let mut view_bar = OverheadEnemyBarView::new(
                            [enemy.location[0] as f32, enemy.location[1] as f32, head_z],
                            enemy.display_name().to_string(),
                            enemy.enemy_level,
                            enemy.health_fraction(),
                            enemy.shield_fraction(),
                            enemy.max_shield > 0.0,
                        );
                        let pl_id = self.skill_runtime.phaselock_target_id();
                        view_bar.slagged = enemy.is_slagged();
                        view_bar.burning = enemy.active_dots.iter().any(|d| {
                            d.kind == crate::ai::ElementalDotKind::Fire && d.remaining_sec > 0.0
                        });
                        view_bar.electrocuted = enemy.active_dots.iter().any(|d| {
                            d.kind == crate::ai::ElementalDotKind::Shock && d.remaining_sec > 0.0
                        });
                        view_bar.corroding = enemy.active_dots.iter().any(|d| {
                            d.kind == crate::ai::ElementalDotKind::Corrosive && d.remaining_sec > 0.0
                        });
                        view_bar.phaselocked =
                            pl_id == Some((entity_id as u32) & !SKILL_RANGE_TARGET_ID_BIT);
                        fallback_bars.push(view_bar);
                    }
                }
                SelectedEnemy::Range(idx) => {
                    if let Some(c) = self.sanctuary_range.combatants().get(idx) {
                        let health_frac = if c.max_hp.is_finite() && c.max_hp > 0.0 && c.hp.is_finite() {
                            (c.hp / c.max_hp).clamp(0.0, 1.0) as f32
                        } else {
                            0.0
                        };
                        let shield_frac =
                            if c.max_shield.is_finite() && c.max_shield > 0.0 && c.shield.is_finite() {
                                (c.shield / c.max_shield).clamp(0.0, 1.0) as f32
                            } else {
                                0.0
                            };
                        let health_kind = match c.armor_kind {
                            crate::sanctuary_slice::EnemyArmorKind::Armored => EnemyBarHealthKind::Armor,
                            crate::sanctuary_slice::EnemyArmorKind::Flesh
                            | crate::sanctuary_slice::EnemyArmorKind::Shielded => EnemyBarHealthKind::Flesh,
                        };
                        let threat =
                            EnemyBarThreatKind::from_level_delta(c.level.max(1), self.player_level);
                        target_enemy_hud = Some(TargetEnemyHudState {
                            display_name: c.name.clone(),
                            level: c.level.max(1),
                            health_frac,
                            shield_frac,
                            has_shield: c.max_shield > 0.0,
                            health_kind,
                            threat,
                        });
                        let head_off = if c.capsule_half_height_uu.is_finite() && c.capsule_half_height_uu > 0.0 {
                            (c.capsule_half_height_uu + 26.0) as f32
                        } else {
                            108.0
                        };
                        let mut view_bar = OverheadEnemyBarView::new(
                            [c.location[0] as f32, c.location[1] as f32, c.location[2] as f32 + head_off],
                            c.name.clone(),
                            c.level.max(1),
                            health_frac,
                            shield_frac,
                            c.max_shield > 0.0,
                        );
                        view_bar.slagged = c.slag_remaining_sec > 0.0;
                        view_bar.burning = c.burn_dot.remaining_sec > 0.0;
                        view_bar.electrocuted = c.electrocute_dot.remaining_sec > 0.0;
                        view_bar.corroding = c.corrode_dot.remaining_sec > 0.0;
                        view_bar.phaselocked = c.phaselocked;
                        fallback_bars.push(view_bar);
                    }
                }
            }
        }

        // 3. Dedicated boss bar (`p1.bossModule`): ONLY when an active `is_boss` enemy is alive
        //    within `2800.0` uu AND (has clear LOS OR was recently damaged within `6.0` s).
        let mut best_boss: Option<(bool, f64, BossEnemyHudState)> = None;
        if let Some(director) = self.world_encounters.as_ref() {
            for (&entity_id, enemy) in director.enemies() {
                if !enemy.is_alive() || !enemy.is_boss || !enemy.location.iter().all(|c| c.is_finite()) {
                    continue;
                }
                let dx = enemy.location[0] - eye[0];
                let dy = enemy.location[1] - eye[1];
                let dz = enemy.location[2] - eye[2];
                let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
                if !dist.is_finite() || dist > BOSS_ENEMY_MAX_DIST_UU {
                    continue;
                }
                let recently_damaged = self.last_damaged_boss_id == Some(entity_id)
                    && self.last_damaged_boss_linger_sec > 0.0;
                let boss_chest = [enemy.location[0], enemy.location[1], enemy.location[2] + 56.0];
                let has_los = self.has_clear_los_to_point(eye, boss_chest);
                if !has_los && !recently_damaged {
                    continue;
                }
                let replace = match best_boss.as_ref() {
                    None => true,
                    Some((prev_recent, prev_dist, _)) => {
                        (recently_damaged && !*prev_recent)
                            || (recently_damaged == *prev_recent && dist < *prev_dist)
                    }
                };
                if replace {
                    best_boss = Some((
                        recently_damaged,
                        dist,
                        BossEnemyHudState {
                            display_name: enemy.display_name().to_string(),
                            level: enemy.enemy_level.max(1),
                            health_frac: enemy.health_fraction(),
                            shield_frac: enemy.shield_fraction(),
                            has_shield: enemy.max_shield > 0.0,
                        },
                    ));
                }
            }
        }
        let boss_enemy_hud = best_boss.map(|(_, _, b)| b);
        (target_enemy_hud, boss_enemy_hud, fallback_bars)
    }

    /// Routes live VM-native [`ow_mission::kismet::KismetPopulationCommand`] actions (`Enable`,
    /// `Disable`, `Spawn`, `ResetCount`) into [`Self::world_encounters`] using token-safe target
    /// matching (`Phase 4A`; **UNVERIFIED** in game).
    pub(super) fn apply_kismet_population_commands(
        &mut self,
        cmds: &[ow_mission::kismet::KismetPopulationCommand],
    ) {
        if cmds.is_empty() {
            return;
        }
        let mut any_changed = false;
        for cmd in cmds {
            self.kismet_live_telemetry.population_cmds_received = self
                .kismet_live_telemetry
                .population_cmds_received
                .saturating_add(1);

            let Some(director) = self.world_encounters.as_mut() else {
                continue;
            };

            let action_lower = cmd.action.trim().to_ascii_lowercase();
            let class_lower = cmd.op_class.trim().to_ascii_lowercase();
            let op_kind = if action_lower.contains("disable")
                || action_lower.contains("deactivate")
                || action_lower.contains("turnoff")
                || action_lower.contains("turn off")
                || action_lower.contains("stop")
                || (action_lower.is_empty() && class_lower.contains("disable"))
            {
                0u8 // Disable
            } else if action_lower.contains("reset")
                || (action_lower.is_empty() && class_lower.contains("reset"))
            {
                1u8 // ResetCount
            } else if action_lower.contains("spawn")
                || action_lower.contains("activate")
                || action_lower.contains("trigger")
                || (action_lower.is_empty() && class_lower.contains("spawn"))
            {
                2u8 // Spawn
            } else if action_lower.contains("enable")
                || action_lower.contains("turnon")
                || action_lower.contains("turn on")
                || (action_lower.is_empty() && class_lower.contains("enable"))
            {
                3u8 // Enable
            } else {
                continue;
            };

            // Collect normalized full-path and leaf target tokens (strictly rejecting tokens
            // shorter than 3 chars or pure numeric tokens like "01"/"02" so generic suffixes
            // never wildcard-match unrelated dens).
            let mut tokens: Vec<String> = Vec::new();
            let is_safe_token = |s: &str| {
                s.len() >= 3 && !s.bytes().all(|b| b.is_ascii_digit())
            };
            let push_token = |raw: &str, out: &mut Vec<String>| {
                let trimmed = raw.trim();
                if is_safe_token(trimmed) && !out.iter().any(|t| t.eq_ignore_ascii_case(trimmed)) {
                    out.push(trimmed.to_string());
                }
                if let Some(leaf) = trimmed.rsplit(['.', ':']).next()
                    && is_safe_token(leaf)
                    && !leaf.eq_ignore_ascii_case(trimmed)
                    && !out.iter().any(|t| t.eq_ignore_ascii_case(leaf))
                {
                    out.push(leaf.to_string());
                }
            };
            for target in &cmd.targets {
                push_token(target, &mut tokens);
            }
            if let Some(pop_def) = cmd.population_def.as_deref() {
                push_token(pop_def, &mut tokens);
            }

            let mut matched_any = false;
            for token in &tokens {
                match op_kind {
                    0 => {
                        if director.set_encounter_enabled(token, false) > 0 {
                            matched_any = true;
                        }
                    }
                    1 => {
                        let disabled = director.set_encounter_enabled(token, false);
                        let reenabled = director.set_encounter_enabled(token, true);
                        if disabled > 0 || reenabled > 0 {
                            matched_any = true;
                        }
                    }
                    2 => {
                        let enabled = director.set_encounter_enabled(token, true);
                        let spawned =
                            director.force_activate_encounter(token, Some(&self.world));
                        if enabled > 0 || !spawned.is_empty() {
                            matched_any = true;
                        }
                    }
                    3 => {
                        if director.set_encounter_enabled(token, true) > 0 {
                            matched_any = true;
                        }
                    }
                    _ => {}
                }
            }
            if matched_any {
                any_changed = true;
                self.kismet_live_telemetry.population_cmds_applied = self
                    .kismet_live_telemetry
                    .population_cmds_applied
                    .saturating_add(1);
            }
        }
        if any_changed {
            // Immediately clear stale target/boss health bar references if Kismet despawned them.
            if let Some(id) = self.last_damaged_enemy_id
                && !self.last_damaged_enemy_is_range
                && !self
                    .world_encounters
                    .as_ref()
                    .and_then(|d| d.enemy(id))
                    .is_some_and(|e| e.is_alive())
            {
                self.last_damaged_enemy_id = None;
                self.last_damaged_enemy_linger_sec = 0.0;
            }
            if let Some(id) = self.last_damaged_boss_id
                && !self
                    .world_encounters
                    .as_ref()
                    .and_then(|d| d.enemy(id))
                    .is_some_and(|e| e.is_alive())
            {
                self.last_damaged_boss_id = None;
                self.last_damaged_boss_linger_sec = 0.0;
            }
            self.sync_world_encounters_snapshots_and_registry();
        }
    }

    // --------------------------------------------------------------------------------------------
    // Wave 2 live wiring: Maya Lv 5 `activate_phaselock_detailed` + `evaluate_phaselock_orb_position`,
    // manufacturer gun-feel (`apply_manufacturer_feel_profile` / `MuzzleKickSpring` /
    // `evaluate_reload_phase_pose` / `evaluate_ads_viewmodel_lerp`), and boss projectile accessors
    // (**UNVERIFIED** host runtime tunings).
    // --------------------------------------------------------------------------------------------

    /// Active Big Bertha cannon shell render samples currently in flight in `enemy_projectile_world`
    /// (**UNVERIFIED** host visual stand-in).
    pub fn active_cannon_shell_visuals(&self) -> &[crate::projectiles::CannonShellVisualSample] {
        &self.last_cannon_shell_visuals
    }

    /// Active incoming boss/MIRV grenade fuse warning indicators from `enemy_grenade_pool`
    /// (**UNVERIFIED** host stand-in).
    pub fn active_grenade_warning_indicators(&self) -> &[crate::projectiles::GrenadeWarningIndicator] {
        &self.last_grenade_warnings
    }

    /// Read-only access to the enemy grenade pool (e.g. Bewm's Bonus Package MIRV grenades).
    pub fn enemy_grenade_pool(&self) -> &GrenadePool {
        &self.enemy_grenade_pool
    }

    /// Most recent boss & elite windup telegraphs emitted on the last encounter step.
    pub fn last_boss_telegraphs(&self) -> &[crate::ai::BossTelegraphEvent] {
        &self.last_boss_telegraphs
    }

    /// Most recently evaluated [`crate::viewmodel::ReloadPhasePose`] while reloading (`None` at rest).
    pub fn last_reload_phase_pose(&self) -> Option<crate::viewmodel::ReloadPhasePose> {
        self.last_reload_phase_pose
    }

    /// Most recently evaluated [`crate::viewmodel::AdsViewmodelLerpSample`] from `evaluate_ads_viewmodel_lerp`.
    pub fn last_ads_viewmodel_sample(&self) -> Option<crate::viewmodel::AdsViewmodelLerpSample> {
        self.last_ads_viewmodel_sample
    }

    /// Most recent near-plane-safe [`crate::viewmodel::MuzzleKickSpring`] offset `(pos_uu, rot_rad)`.
    pub fn last_muzzle_kick_offset(&self) -> ([f32; 3], [f32; 3]) {
        self.last_muzzle_kick_offset
    }

    /// Most recently evaluated [`crate::skill_effects::PhaselockOrbMotion`] while Phaselock is active.
    pub fn last_phaselock_orb_motion(&self) -> Option<crate::skill_effects::PhaselockOrbMotion> {
        self.last_phaselock_orb_motion
    }

    /// Collects live enemy samples with boss classification for Maya's
    /// [`crate::skill_effects::ActionSkillRuntime::activate_phaselock_detailed`] (**UNVERIFIED**).
    pub(super) fn collect_phaselock_detailed_samples(
        &self,
    ) -> Vec<crate::skill_effects::PhaselockEnemySample> {
        let mut samples = Vec::new();
        if let Some(director) = self.world_encounters.as_ref() {
            for (&entity_id, enemy) in director.enemies() {
                if !enemy.is_alive() || !enemy.location.iter().all(|c| c.is_finite()) {
                    continue;
                }
                let masked_id = (entity_id as u32) & !SKILL_RANGE_TARGET_ID_BIT;
                if masked_id == 0 {
                    continue;
                }
                let is_boss = enemy.is_boss
                    || matches!(
                        enemy.archetype,
                        crate::ai::WorldEnemyKind::BossKnuckleDragger
                            | crate::ai::WorldEnemyKind::BossBoomBewm
                            | crate::ai::WorldEnemyKind::BossCaptainFlynt
                    );
                let target_kind = crate::skill_effects::classify_phaselock_target(
                    is_boss,
                    enemy.archetype.display_name(),
                );
                samples.push(crate::skill_effects::PhaselockEnemySample::new(
                    masked_id,
                    [
                        enemy.location[0] as f32,
                        enemy.location[1] as f32,
                        enemy.location[2] as f32,
                    ],
                    true,
                    target_kind,
                ));
            }
        }
        for (idx, c) in self.sanctuary_range.combatants().iter().enumerate() {
            if !c.alive || !c.hostile || !c.location.iter().all(|v| v.is_finite()) {
                continue;
            }
            let id = SKILL_RANGE_TARGET_ID_BIT | (idx as u32);
            samples.push(crate::skill_effects::PhaselockEnemySample::new(
                id,
                [c.location[0] as f32, c.location[1] as f32, c.location[2] as f32],
                true,
                crate::skill_effects::PhaselockTargetKind::StandardLiftable,
            ));
        }
        samples
    }

    /// Executes Maya's Level 5+ [`crate::skill_effects::ActionSkillRuntime::activate_phaselock_detailed`]
    /// enforcing [`crate::skill_effects::MAYA_ACTION_SKILL_UNLOCK_LEVEL`] (`5`), routing standard
    /// enemies into smooth [`crate::skill_effects::evaluate_phaselock_orb_position`] lift/hover,
    /// immune bosses into instant Phaselock blast damage + shorter cooldown, and whiffs into the
    /// `~3.0 s` cooldown refund (**UNVERIFIED** host stand-in).
    pub fn activate_maya_phaselock_detailed(
        &mut self,
    ) -> crate::skill_effects::PhaselockActivationOutcome {
        use crate::skill_effects::{
            PhaselockActivationOutcome, evaluate_phaselock_orb_position,
            is_maya_phaselock_unlocked_at_level,
        };

        let level_u8 = self.player_level.clamp(1, 80) as u8;
        if !is_maya_phaselock_unlocked_at_level(level_u8, 1) {
            let cue = self.active_action_skill_hud_cue();
            self.set_status_toast(cue.prompt_label);
            return PhaselockActivationOutcome::NotReady;
        }
        self.sync_skill_runtime_profile();
        let player_pos = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            self.mover.location[2] as f32,
        ];
        let samples = self.collect_phaselock_detailed_samples();
        let outcome = self.skill_runtime.activate_phaselock_detailed(
            player_pos,
            &samples,
            Some(&self.live_skill_mods),
        );
        match &outcome {
            PhaselockActivationOutcome::Lifted(plan) => {
                let target_pos = samples
                    .iter()
                    .find(|s| s.id == plan.target_id)
                    .map(|s| s.position)
                    .unwrap_or(player_pos);
                if plan.charms_target {
                    // Motion `Thoughtlock`: charm target in place (no Z lift / immobile suspension)
                    // so it acts as a friendly distraction (`UNVERIFIED` host stand-in).
                    self.phaselock_lift_anchor = None;
                    self.last_phaselock_orb_motion = None;
                    self.pending_maya_vfx.push(MayaVfxEvent::PhaselockCast {
                        center: target_pos,
                        radius_uu: 44.0,
                    });
                    self.set_status_toast("Thoughtlock!");
                    self.trigger_maya_phaselock_capstones_at(
                        Some(plan.target_id),
                        target_pos,
                        false,
                        true,
                    );
                } else {
                    let motion =
                        evaluate_phaselock_orb_position(target_pos, 0.0, plan.hold_duration_sec);
                    self.phaselock_lift_anchor = Some((
                        plan.target_id,
                        target_pos,
                        0.0,
                        plan.hold_duration_sec.max(0.5),
                    ));
                    self.last_phaselock_orb_motion = Some(motion);
                    self.pending_maya_vfx.push(MayaVfxEvent::PhaselockCast {
                        center: motion.position_uu,
                        radius_uu: 38.0,
                    });
                    if (plan.target_id & SKILL_RANGE_TARGET_ID_BIT) == 0
                        && let Some(director) = self.world_encounters.as_mut()
                    {
                        let _ = director.apply_phaselock(
                            u64::from(plan.target_id),
                            plan.hold_duration_sec,
                            f64::from(crate::skill_effects::PHASELOCK_LIFT_HEIGHT_UU),
                        );
                    }
                    self.trigger_maya_phaselock_capstones_at(
                        Some(plan.target_id),
                        target_pos,
                        false,
                        false,
                    );
                }
                let mut stats = self.stats.borrow_mut();
                stats.phaselock_casts = stats.phaselock_casts.saturating_add(1);
            }
            PhaselockActivationOutcome::BossInstantBlast(plan) => {
                self.phaselock_lift_anchor = None;
                self.last_phaselock_orb_motion = None;
                let target_pos = samples
                    .iter()
                    .find(|s| s.id == plan.target_id)
                    .map(|s| s.position)
                    .unwrap_or(player_pos);
                self.pending_maya_vfx.push(MayaVfxEvent::PhaselockCast {
                    center: target_pos,
                    radius_uu: 56.0,
                });
                if plan.direct_burst_damage.is_finite()
                    && plan.direct_burst_damage > 0.0
                    && (plan.target_id & SKILL_RANGE_TARGET_ID_BIT) == 0
                {
                    let hit_pt = [
                        f64::from(target_pos[0]),
                        f64::from(target_pos[1]),
                        f64::from(target_pos[2]),
                    ];
                    let _ = self.damage_world_enemy(
                        u64::from(plan.target_id),
                        plan.direct_burst_damage,
                        None,
                        false,
                        0.0,
                        0.0,
                        Some(hit_pt),
                    );
                    // Wave 36 (#1501): Phaselock BossInstantBlast also staggers & exposes Bad Maw's
                    // frontal riot shield cleanly (honoring stagger immunity; `UNVERIFIED`).
                    if let Some(director) = self.world_encounters.as_mut() {
                        let _ = director.apply_stagger(
                            u64::from(plan.target_id),
                            crate::ai::BL2_STAGGER_REST_TIME_MIN_SEC,
                        );
                    }
                }
                self.set_status_toast("Phaselock: Boss Blast!");
                self.trigger_maya_phaselock_capstones_at(
                    Some(plan.target_id),
                    target_pos,
                    true,
                    false,
                );
                let mut stats = self.stats.borrow_mut();
                stats.phaselock_casts = stats.phaselock_casts.saturating_add(1);
            }
            PhaselockActivationOutcome::Whiffed { .. } => {
                self.phaselock_lift_anchor = None;
                self.last_phaselock_orb_motion = None;
                let [fwd, _, _] = rotator_axes(self.mover.view);
                let eye = self.mover.eye();
                let fwd_f = [fwd[0] as f32, fwd[1] as f32, fwd[2] as f32];
                let fizzle_pos = [
                    eye[0] as f32 + fwd_f[0] * 56.0,
                    eye[1] as f32 + fwd_f[1] * 56.0,
                    eye[2] as f32 + fwd_f[2] * 56.0 - 8.0,
                ];
                self.pending_maya_vfx.push(MayaVfxEvent::PhaselockMiss {
                    position: fizzle_pos,
                    forward: fwd_f,
                });
                self.push_audio_cue(PlayAudioCue::PhaselockMiss);
            }
            PhaselockActivationOutcome::NotReady => {}
        }
        outcome
    }

    /// Advances active Phaselock orb hover motion via
    /// [`crate::skill_effects::evaluate_phaselock_orb_position`] (smooth `0.45 s` lift + `±30 uu`
    /// vertical oscillation + subtle XY sway; **UNVERIFIED** host presentation).
    pub(super) fn step_phaselock_orb_motion(
        &mut self,
        dt_sec: f32,
    ) -> Option<crate::skill_effects::PhaselockOrbMotion> {
        let active = self.phaselock_play.is_active()
            || (self.front_end_menu.selected_class == VaultHunterClass::Siren
                && self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Active);
        if !active {
            self.phaselock_lift_anchor = None;
            self.last_phaselock_orb_motion = None;
            return None;
        }
        let (target_id, base_pos, elapsed, dur) = self.phaselock_lift_anchor.as_mut()?;
        if dt_sec.is_finite() && dt_sec > 0.0 {
            *elapsed += dt_sec;
        }
        let motion = crate::skill_effects::evaluate_phaselock_orb_position(*base_pos, *elapsed, *dur);
        self.last_phaselock_orb_motion = Some(motion);
        if *target_id != 0
            && (*target_id & SKILL_RANGE_TARGET_ID_BIT) == 0
            && let Some(snaps) = self.last_pawn_snapshots.as_mut()
        {
            let target_name = world_enemy_target_name(u64::from(*target_id));
            if let Some(snap) = snaps.iter_mut().find(|s| s.actor.path == target_name) {
                snap.actor.location = motion.position_uu;
            }
        }
        Some(motion)
    }

    /// Applies the active weapon's first-hour manufacturer gun-feel profile
    /// ([`Gun::apply_manufacturer_feel_profile`]) and re-calibrates [`MuzzleKickSpring`]
    /// while preserving explicit loaded magazine counts (**UNVERIFIED** host gun-feel wiring).
    pub(super) fn sync_active_weapon_manufacturer_feel(&mut self) {
        let family = self.active_weapon_family();
        let manufacturer = self
            .loadout
            .as_ref()
            .and_then(PlayLoadout::active_slot)
            .map(|s| s.manufacturer.clone())
            .filter(|m| !m.trim().is_empty());
        let mfr_ref = manufacturer.as_deref();
        let prev_ammo = self.gun.ammo();
        let _ = self.gun.apply_manufacturer_feel_profile(mfr_ref, family);
        if let Some(prev) = prev_ammo {
            self.gun.sync_ammo(prev.in_clip, prev.total_ammo);
        }
        let vm_class = crate::viewmodel::WeaponViewmodelClass::from_family(family);
        let mfr_feel = crate::weapon::WeaponManufacturerFeel::from_name(mfr_ref);
        self.muzzle_kick_spring = crate::viewmodel::MuzzleKickSpring::new(vm_class, mfr_feel);
        self.last_muzzle_kick_offset = ([0.0; 3], [0.0; 3]);
    }

    /// Advances [`MuzzleKickSpring`], evaluates [`crate::viewmodel::evaluate_reload_phase_pose`]
    /// during reloads, and evaluates [`crate::viewmodel::evaluate_ads_viewmodel_lerp`] for ADS
    /// framing & FOV (**UNVERIFIED** host gun-feel presentation).
    pub(super) fn step_live_gun_feel_and_viewmodel(&mut self, dt_sec: f32) {
        let _ = self.sync_shield_archetype_recharge();
        self.last_muzzle_kick_offset = self.muzzle_kick_spring.step(dt_sec);
        let family = self.active_weapon_family();
        let vm_class = crate::viewmodel::WeaponViewmodelClass::from_family(family);
        if let Some(rel) = self.gun.reload_state() {
            let progress = if rel.duration > 1e-4 && rel.elapsed.is_finite() {
                (rel.elapsed / rel.duration).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            let is_tediore = self.gun.manufacturer_feel()
                == crate::weapon::WeaponManufacturerFeel::Tediore
                || self.gun.stats().as_ref().is_ok_and(|ws| {
                    ws.firing_profile.quirks.tediore_reload_throw.enabled
                });
            let refill_pct = self
                .gun
                .stats()
                .as_ref()
                .ok()
                .and_then(|ws| {
                    let pct = ws.firing_profile.reload_complete_percent;
                    (pct.is_finite() && pct > 0.0).then_some(pct as f32)
                })
                .unwrap_or(0.75);
            self.last_reload_phase_pose = Some(crate::viewmodel::evaluate_reload_phase_pose(
                vm_class,
                progress,
                refill_pct,
                is_tediore,
            ));
        } else {
            self.last_reload_phase_pose = None;
        }
        let (w, h) = self.viewport;
        let aspect = if w > 0 && h > 0 {
            w as f32 / h.max(1) as f32
        } else {
            16.0 / 9.0
        };
        let base_fov = self.fov_deg as f32;
        let zoom_fov = self.ads_state.zoom_fov_deg;
        let reload_progress_for_w14 = self.gun.reload_state().map(|rel| {
            if rel.duration > 1e-4 && rel.elapsed.is_finite() {
                (rel.elapsed / rel.duration).clamp(0.0, 1.0) as f32
            } else {
                0.0
            }
        });
        let vx = self.mover.velocity[0];
        let vy = self.mover.velocity[1];
        let walk_blend = if self.mover.physics == Physics::Walking {
            (sqrt_f64(vx * vx + vy * vy) / self.mover.params.ground_speed.max(1.0)).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let is_scoped = matches!(self.ads_state.optic_kind(), WeaponOpticKind::MagnifyingScope);
        let (w14_p, w14_r) = self.step_wave14_viewmodel_feel(
            dt_sec,
            family,
            is_scoped,
            self.ads_state.blend,
            walk_blend,
            self.sprint_active,
            self.fire || self.fire_latched,
            reload_progress_for_w14,
        );
        // Native `Hands_Siren` clips (`Draw`, `Sprint`, `Reload_*`) already animate the arms and
        // weapon. Keep `step_wave14_viewmodel_feel` ticking above for telemetry, but when native
        // arms are active do NOT double-stack Wave 14 procedural draw / sprint-tilt / reload-cadence
        // pose offsets into `last_muzzle_kick_offset` — only layer subtle ADS breathing sway on top
        // of `MuzzleKickSpring` (**UNVERIFIED** host gun-feel calibration).
        if self.weapon_feel.native_arms_active() {
            let t = if self.sim_time_sec.is_finite() {
                self.sim_time_sec
            } else {
                0.0
            };
            let breath = crate::viewmodel::evaluate_ads_sway_and_breathing(
                vm_class,
                is_scoped,
                self.ads_state.blend,
                walk_blend,
                t,
            );
            self.last_muzzle_kick_offset = (
                [
                    self.last_muzzle_kick_offset.0[0] + breath.breath_pos_uu[0],
                    self.last_muzzle_kick_offset.0[1] + breath.breath_pos_uu[1],
                    self.last_muzzle_kick_offset.0[2] + breath.breath_pos_uu[2],
                ],
                [
                    self.last_muzzle_kick_offset.1[0] + breath.breath_rot_rad[0],
                    self.last_muzzle_kick_offset.1[1] + breath.breath_rot_rad[1],
                    self.last_muzzle_kick_offset.1[2] + breath.breath_rot_rad[2],
                ],
            );
        } else {
            self.last_muzzle_kick_offset = (
                [
                    self.last_muzzle_kick_offset.0[0] + w14_p[0],
                    self.last_muzzle_kick_offset.0[1] + w14_p[1],
                    self.last_muzzle_kick_offset.0[2] + w14_p[2],
                ],
                [
                    self.last_muzzle_kick_offset.1[0] + w14_r[0],
                    self.last_muzzle_kick_offset.1[1] + w14_r[1],
                    self.last_muzzle_kick_offset.1[2] + w14_r[2],
                ],
            );
        }
        self.last_ads_viewmodel_sample = Some(crate::viewmodel::evaluate_ads_viewmodel_lerp(
            family,
            self.ads_state.blend,
            base_fov,
            zoom_fov,
            aspect,
        ));
    }
}

// =================================================================================================
// Wave 33 Live Combat Wiring (`#1480` 6 Shield Archetypes, 5 Grenade Delivery Modes, Shootable
// Bullymong Boulders, Skag Open-Mouth Crits & Squad Cover Assignment; UNVERIFIED host stand-in).
// AI-assisted (Antigravity / Gemini 4 Neon).
// =================================================================================================

/// Keeps `play/mod.rs`'s legacy `eval_amp_shot` import referenced without editing `play/mod.rs`.
const _LEGACY_AMP_SHOT_FN: fn(f32, f32, &crate::loadout::EquippedShieldStats) -> (f32, f32) =
    eval_amp_shot;

/// Maximum per-world entries retained in the thread-local Wave 33 combat side table (`UNVERIFIED`).
const MAX_WAVE33_COMBAT_WORLDS: usize = 64;
/// Cadence (s) between automatic squad cover re-assignments on live encounter ticks (`UNVERIFIED`).
const WAVE33_SQUAD_COVER_INTERVAL_SEC: f32 = 0.25;

#[derive(Debug, Clone)]
struct Wave33CombatState {
    stats_weak: std::rc::Weak<std::cell::RefCell<PlayStats>>,
    shield_archetype_override: Option<crate::stats::ShieldArchetype>,
    nova_armed: bool,
    turtle_base_max_hp: Option<f32>,
    booster_pickups_spawned: u32,
    last_booster_restore: f32,
    grenade_delivery_override: Option<crate::projectiles::GrenadeDeliveryKind>,
    squad_cover_tick_acc_sec: f32,
}

impl Wave33CombatState {
    fn new(stats_weak: std::rc::Weak<std::cell::RefCell<PlayStats>>) -> Self {
        Self {
            stats_weak,
            shield_archetype_override: None,
            nova_armed: true,
            turtle_base_max_hp: None,
            booster_pickups_spawned: 0,
            last_booster_restore: 0.0,
            grenade_delivery_override: None,
            squad_cover_tick_acc_sec: WAVE33_SQUAD_COVER_INTERVAL_SEC,
        }
    }
}

thread_local! {
    static WAVE33_COMBAT_STATE: std::cell::RefCell<std::collections::BTreeMap<usize, Wave33CombatState>> =
        const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

const fn stat_element_to_vfx(elem: crate::stats::StatElement) -> VfxElement {
    match elem {
        crate::stats::StatElement::Kinetic => VfxElement::Kinetic,
        crate::stats::StatElement::Fire => VfxElement::Fire,
        crate::stats::StatElement::Shock => VfxElement::Shock,
        crate::stats::StatElement::Corrosive => VfxElement::Corrosive,
        crate::stats::StatElement::Slag => VfxElement::Slag,
        crate::stats::StatElement::Explosive => VfxElement::Explosive,
    }
}

const fn stat_element_to_damage_element(elem: crate::stats::StatElement) -> DamageElement {
    match elem {
        crate::stats::StatElement::Kinetic => DamageElement::Normal,
        crate::stats::StatElement::Fire => DamageElement::Fire,
        crate::stats::StatElement::Shock => DamageElement::Shock,
        crate::stats::StatElement::Corrosive => DamageElement::Corrosive,
        crate::stats::StatElement::Slag => DamageElement::Slag,
        crate::stats::StatElement::Explosive => DamageElement::Explosive,
    }
}

const fn stat_element_to_world_dot(
    elem: crate::stats::StatElement,
) -> Option<crate::ai::ElementalDotKind> {
    match elem {
        crate::stats::StatElement::Fire => Some(crate::ai::ElementalDotKind::Fire),
        crate::stats::StatElement::Shock => Some(crate::ai::ElementalDotKind::Shock),
        crate::stats::StatElement::Corrosive => Some(crate::ai::ElementalDotKind::Corrosive),
        crate::stats::StatElement::Slag => Some(crate::ai::ElementalDotKind::Slag),
        crate::stats::StatElement::Kinetic | crate::stats::StatElement::Explosive => None,
    }
}

impl PlayWorld {
    fn wave33_combat_key(&self) -> usize {
        std::rc::Rc::as_ptr(&self.stats) as usize
    }

    fn with_wave33_combat_mut<R>(&self, f: impl FnOnce(&mut Wave33CombatState) -> R) -> R {
        let key = self.wave33_combat_key();
        let weak = std::rc::Rc::downgrade(&self.stats);
        WAVE33_COMBAT_STATE.with(|cell| {
            let mut map = cell.borrow_mut();
            map.retain(|_, v| v.stats_weak.upgrade().is_some());
            if !map.contains_key(&key) && map.len() >= MAX_WAVE33_COMBAT_WORLDS {
                if let Some(first_key) = map.keys().next().copied() {
                    map.remove(&first_key);
                }
            }
            let entry = map
                .entry(key)
                .or_insert_with(|| Wave33CombatState::new(weak.clone()));
            if !entry.stats_weak.ptr_eq(&weak) {
                *entry = Wave33CombatState::new(weak);
            }
            f(entry)
        })
    }

    fn with_wave33_combat_ref<R>(&self, f: impl FnOnce(Option<&Wave33CombatState>) -> R) -> R {
        let key = self.wave33_combat_key();
        let weak = std::rc::Rc::downgrade(&self.stats);
        WAVE33_COMBAT_STATE.with(|cell| {
            let map = cell.borrow();
            let entry = map.get(&key).filter(|e| e.stats_weak.ptr_eq(&weak));
            f(entry)
        })
    }

    /// Equips a live `#1480` [`crate::stats::ShieldArchetype`] on this `PlayWorld` (`UNVERIFIED`
    /// host live-glue). Sanitizes all fields, applies `Turtle` max-HP penalties without
    /// double-subtracting (strictly clamped `>= 1.0`), and initializes `Nova` arm state cleanly.
    pub fn set_live_shield_archetype(&mut self, archetype: crate::stats::ShieldArchetype) {
        let clean = archetype.sanitized();
        let current_max_hp = if self.host_max_health.is_finite() && self.host_max_health > 0.0 {
            self.host_max_health
        } else {
            100.0
        };
        let next_max_hp = self.with_wave33_combat_mut(|st| {
            let base_hp = st.turtle_base_max_hp.unwrap_or(current_max_hp);
            let out_max_hp = match clean {
                crate::stats::ShieldArchetype::Turtle { .. } => {
                    st.turtle_base_max_hp = Some(base_hp);
                    clean.apply_turtle_max_hp(base_hp)
                }
                _ => {
                    if let Some(restored) = st.turtle_base_max_hp.take() {
                        restored.max(1.0)
                    } else {
                        current_max_hp
                    }
                }
            };
            if let crate::stats::ShieldArchetype::Nova { armed, .. } = clean {
                st.nova_armed = armed;
            }
            st.shield_archetype_override = Some(clean);
            out_max_hp
        });
        self.host_max_health = next_max_hp.max(1.0);
        if self.host_health.is_finite() {
            self.host_health = self.host_health.min(self.host_max_health);
        }
        if let Some(hud) = self.last_hud.as_mut() {
            hud.max_health = Some(self.host_max_health);
            hud.health = Some(self.host_health);
        }
    }

    /// Clears any explicit Wave 33 shield archetype override, falling back to
    /// `equipped_gear_stats.shield.to_shield_archetype(...)` and restoring any Turtle base HP.
    pub fn clear_live_shield_archetype(&mut self) {
        let restored = self.with_wave33_combat_mut(|st| {
            st.shield_archetype_override = None;
            st.turtle_base_max_hp.take()
        });
        if let Some(base_hp) = restored
            && base_hp.is_finite()
            && base_hp >= 1.0
        {
            self.host_max_health = base_hp;
            if self.host_health.is_finite() {
                self.host_health = self.host_health.min(self.host_max_health);
            }
        }
    }

    /// Returns the live host max health (`self.host_max_health`; `UNVERIFIED`).
    pub fn host_max_health_live(&self) -> f32 {
        self.host_max_health
    }

    /// Returns the active `#1480` [`crate::stats::ShieldArchetype`] for this `PlayWorld`
    /// (explicit override if set, otherwise projected from `equipped_gear_stats.shield` with
    /// persisted Nova arm state; `UNVERIFIED`).
    pub fn active_shield_archetype(&self) -> crate::stats::ShieldArchetype {
        self.with_wave33_combat_ref(|st| {
            if let Some(override_arch) = st.and_then(|s| s.shield_archetype_override) {
                return override_arch.sanitized();
            }
            let armed = st.map_or(true, |s| s.nova_armed);
            self.equipped_gear_stats
                .shield
                .to_shield_archetype(armed)
                .sanitized()
        })
    }

    /// Effective shield recharge delay (s) incorporating `#1480`'s `TedioreFastRecharge` multiplier
    /// (`0.55x` for Tediore fast-recharge shields, `1.0x` otherwise; `UNVERIFIED`).
    pub fn effective_shield_recharge_delay(&self) -> f32 {
        let base = if self.host_shield_recharge_delay.is_finite()
            && self.host_shield_recharge_delay > 0.0
        {
            self.host_shield_recharge_delay
        } else {
            0.0
        };
        let mult = self.active_shield_archetype().recharge_delay_multiplier();
        let scaled = if mult.is_finite() && mult > 0.0 {
            base * mult
        } else {
            base
        };
        if scaled.is_finite() {
            scaled.max(0.0)
        } else {
            0.0
        }
    }

    /// Notifies the active `#1480` [`crate::stats::ShieldArchetype`] of current shield charge so a
    /// disarmed `Nova` shield re-arms **only** upon full recharge (`UNVERIFIED`).
    ///
    /// Returns `true` when a disarmed Nova transitions back to `armed = true`.
    pub fn sync_shield_archetype_recharge(&mut self) -> bool {
        let mut arch = self.active_shield_archetype();
        let rearmed = crate::down::shield_archetype_on_recharge(
            &mut arch,
            self.host_shield,
            self.host_max_shield,
        );
        if rearmed {
            self.with_wave33_combat_mut(|st| {
                st.nova_armed = true;
                if st.shield_archetype_override.is_some() {
                    st.shield_archetype_override = Some(arch);
                }
            });
        }
        rearmed
    }

    /// Evaluates `#1480` `ShieldArchetype::Amp` on a single shot (`base_damage`), adding bonus Amp
    /// damage and draining `host_shield` **only** when at full shield (`UNVERIFIED`).
    pub fn apply_live_amp_shot_damage(&mut self, base_damage: f32) -> f32 {
        if !base_damage.is_finite() || base_damage < 0.0 {
            return 0.0;
        }
        let arch = self.active_shield_archetype();
        let (bonus_dmg, next_shield) = arch.try_fire_amp_shot(self.host_shield, self.host_max_shield);
        if bonus_dmg.is_finite() && bonus_dmg > 0.0 {
            let prev_sh = self.host_shield;
            if next_shield.is_finite() && next_shield < prev_sh {
                self.host_shield = next_shield.clamp(0.0, self.host_max_shield.max(0.0));
                self.host_shield_delay_timer = self.effective_shield_recharge_delay();
                self.handle_wave33_shield_damaged(prev_sh);
            }
            let total = base_damage + bonus_dmg;
            if total.is_finite() { total } else { base_damage }
        } else {
            base_damage
        }
    }

    /// Number of Booster shield pickups triggered via `#1480` `ShieldArchetype::Booster` in this
    /// session (`UNVERIFIED`).
    pub fn wave33_booster_pickups_spawned(&self) -> u32 {
        self.with_wave33_combat_ref(|st| st.map_or(0, |s| s.booster_pickups_spawned))
    }

    /// Most recent Booster shield restore amount rolled via `#1480` `ShieldArchetype::Booster`
    /// (`UNVERIFIED`).
    pub fn wave33_last_booster_restore(&self) -> f32 {
        self.with_wave33_combat_ref(|st| st.map_or(0.0, |s| s.last_booster_restore))
    }

    /// Evaluates `#1480` `ShieldArchetype::Booster` on a non-breaking shield hit (`UNVERIFIED`).
    fn maybe_spawn_wave33_booster_pickup(&mut self, roll_01: f32) {
        let arch = self.active_shield_archetype();
        let has_override =
            self.with_wave33_combat_ref(|st| st.is_some_and(|s| s.shield_archetype_override.is_some()));
        if has_override {
            if let Some(restore_amt) =
                arch.roll_booster_pickup(self.host_shield, self.host_max_shield, roll_01)
            {
                self.with_wave33_combat_mut(|st| {
                    st.booster_pickups_spawned = st.booster_pickups_spawned.saturating_add(1);
                    st.last_booster_restore = restore_amt;
                });
                self.push_audio_cue(PlayAudioCue::ShieldBoosterDrop);
            }
        } else if let Some(desc) = self.try_drop_booster_shield_live(roll_01) {
            self.with_wave33_combat_mut(|st| {
                st.booster_pickups_spawned = st.booster_pickups_spawned.saturating_add(1);
                st.last_booster_restore = desc.restore_amount;
            });
        }
    }

    /// Wave 33 shield-break edge handler powered by `#1480`'s `shield_archetype_on_damage`
    /// (`ShieldArchetype::try_trigger_nova`) with strict single-fire armed-after-recharge guard so
    /// Nova bursts NEVER re-fire without a full shield refill (`UNVERIFIED`).
    pub(super) fn handle_wave33_shield_damaged(&mut self, prev_shield: f32) {
        if !(prev_shield.is_finite()
            && prev_shield > 0.0
            && self.host_shield.is_finite()
            && self.host_shield <= 0.0)
        {
            return;
        }
        self.shield_breaking_pulse = true;
        self.trigger_wave24_shield_break_alert();

        let mut arch = self.active_shield_archetype();
        let nova = crate::down::shield_archetype_on_damage(&mut arch, prev_shield, self.host_shield);
        if let Some((stat_elem, nova_dmg, nova_rad)) = nova {
            self.with_wave33_combat_mut(|st| {
                st.nova_armed = false;
                if st.shield_archetype_override.is_some() {
                    st.shield_archetype_override = Some(arch);
                }
            });
            let center = [
                self.mover.location[0] as f32,
                self.mover.location[1] as f32,
                self.mover.location[2] as f32,
            ];
            let vfx_elem = stat_element_to_vfx(stat_elem);
            let dmg_elem = stat_element_to_damage_element(stat_elem);
            let range_elem = vfx_element_to_range(vfx_elem);
            self.pending_elemental_bursts
                .push((center, vfx_elem, nova_rad));
            self.pending_wave5_vfx
                .shield_breaks
                .push((center, nova_rad, Some(dmg_elem)));
            self.push_audio_cue(PlayAudioCue::GrenadeExplosion);

            // Damage Sanctuary range targets within `nova_rad`.
            let targets: Vec<(String, [f64; 3])> = self
                .sanctuary_range
                .combatants()
                .iter()
                .filter(|c| c.alive)
                .map(|c| (c.id.clone(), c.location))
                .collect();
            let rad_sq = f64::from(nova_rad) * f64::from(nova_rad);
            let mut hit_any = false;
            let mut killed_any = false;
            for (id, loc) in targets {
                let dx = loc[0] - self.mover.location[0];
                let dy = loc[1] - self.mover.location[1];
                let dz = loc[2] - self.mover.location[2];
                if dx * dx + dy * dy + dz * dz <= rad_sq
                    && let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                        &id,
                        f64::from(nova_dmg),
                        range_elem,
                        false,
                        f64::from(nova_dmg) * 0.25,
                        0.45,
                        Some(loc),
                    )
                {
                    self.record_damaged_range_enemy(&id, dmg_ev.killed);
                    self.push_hud_floating_damage(
                        loc,
                        dmg_ev.amount,
                        false,
                        damage_element_to_hud_number(dmg_elem),
                    );
                    hit_any = true;
                    killed_any |= dmg_ev.killed;
                    let mut stats = self.stats.borrow_mut();
                    stats.combat_hits = stats.combat_hits.saturating_add(1);
                    if dmg_ev.killed {
                        stats.combat_kills = stats.combat_kills.saturating_add(1);
                    }
                }
            }
            if hit_any {
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                self.trigger_hitmarker(false, killed_any, Some(range_elem.color_rgb()));
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
            }

            // Damage live `WorldEncounterDirector` enemies within `nova_rad`.
            self.damage_enemies_in_radius(
                self.mover.location,
                f64::from(nova_rad),
                nova_dmg,
                stat_element_to_world_dot(stat_elem),
            );
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Wave 33 Live 5 Grenade Delivery Modes (`#1480` GrenadeDeliveryKind)
    // ---------------------------------------------------------------------------------------------

    /// Sets the active `#1480` [`crate::projectiles::GrenadeDeliveryKind`] on this `PlayWorld` and
    /// synchronizes `equipped_gear_stats.grenade.delivery_tag` (`UNVERIFIED`).
    pub fn set_live_grenade_delivery_kind(
        &mut self,
        delivery: crate::projectiles::GrenadeDeliveryKind,
    ) {
        let clean = delivery.sanitized();
        self.with_wave33_combat_mut(|st| {
            st.grenade_delivery_override = Some(clean);
        });
        self.equipped_gear_stats.grenade.delivery_tag = match clean {
            crate::projectiles::GrenadeDeliveryKind::Lobbed => "Lobbed".to_string(),
            crate::projectiles::GrenadeDeliveryKind::Longbow => "Longbow".to_string(),
            crate::projectiles::GrenadeDeliveryKind::Rubberized => "Rubberized".to_string(),
            crate::projectiles::GrenadeDeliveryKind::Homing => "Homing".to_string(),
            crate::projectiles::GrenadeDeliveryKind::Mirv { .. } => "MIRV".to_string(),
        };
    }

    /// Returns the active `#1480` [`crate::projectiles::GrenadeDeliveryKind`] for this `PlayWorld`
    /// (`UNVERIFIED`).
    pub fn active_grenade_delivery_kind(&self) -> crate::projectiles::GrenadeDeliveryKind {
        self.with_wave33_combat_ref(|st| {
            if let Some(d) = st.and_then(|s| s.grenade_delivery_override) {
                return d.sanitized();
            }
            match grenade_delivery_from_tag(&self.equipped_gear_stats.grenade.delivery_tag) {
                GrenadeDelivery::Lobbed | GrenadeDelivery::Standard => {
                    crate::projectiles::GrenadeDeliveryKind::Lobbed
                }
                GrenadeDelivery::Longbow => crate::projectiles::GrenadeDeliveryKind::Longbow,
                GrenadeDelivery::Rubberized => crate::projectiles::GrenadeDeliveryKind::Rubberized,
                GrenadeDelivery::Homing => crate::projectiles::GrenadeDeliveryKind::Homing,
                GrenadeDelivery::Mirv => crate::projectiles::GrenadeDeliveryKind::Mirv {
                    child_count: 4,
                    child_spread_uu: 120.0,
                },
            }
        })
    }

    /// Throws a live grenade through `PlayWorld::grenade_pool` using `#1480`'s
    /// [`crate::projectiles::GrenadeDeliveryKind`] (`Lobbed`, `Longbow`, `Rubberized`, `Homing`,
    /// `Mirv`) with bounded MIRV child caps (`<= 10`) and finite damage/radius guards (`UNVERIFIED`).
    pub fn throw_live_grenade_with_delivery(
        &mut self,
        delivery: crate::projectiles::GrenadeDeliveryKind,
        damage: f32,
        blast_radius_uu: f32,
        fuse_time_s: f32,
        element: VfxElement,
    ) -> Option<u64> {
        if self.grenade_count == 0
            || !damage.is_finite()
            || damage <= 0.0
            || !blast_radius_uu.is_finite()
            || blast_radius_uu <= 0.0
            || !fuse_time_s.is_finite()
            || fuse_time_s < 0.0
        {
            return None;
        }
        let clean_delivery = delivery.sanitized();
        let eye = self.mover.eye();
        let [fwd, _, _] = rotator_axes(self.mover.view);
        if !eye.iter().all(|c| c.is_finite()) || !fwd.iter().all(|c| c.is_finite()) {
            return None;
        }
        let origin = [eye[0] as f32, eye[1] as f32, eye[2] as f32];
        let dir = [fwd[0] as f32, fwd[1] as f32, fwd[2] as f32];
        let floor_z = (self.mover.location[2] - self.mover.params.shape.half_height()) as f32;
        self.grenade_pool.set_floor_z(floor_z);

        let mirv_children = match clean_delivery {
            crate::projectiles::GrenadeDeliveryKind::Mirv { child_count, .. } => child_count,
            _ => 0,
        };
        let spec = GrenadeSpec {
            damage: damage.min(1e9),
            blast_radius_uu: blast_radius_uu.min(crate::weapon_firing_data::MAX_SPLASH_RADIUS_UU as f32),
            fuse_time_s: fuse_time_s.clamp(0.0, 15.0),
            element,
            delivery: clean_delivery.to_grenade_delivery(),
            child_count: mirv_children,
        }
        .sanitized();

        // Validate bounded MIRV child specifications through `#1480`'s `spawn_mirv_children_spec`.
        if matches!(
            clean_delivery,
            crate::projectiles::GrenadeDeliveryKind::Mirv { .. }
        ) {
            let planned_children = clean_delivery.spawn_mirv_children_spec(spec);
            let bounded_count =
                u8::try_from(planned_children.len().min(usize::from(crate::projectiles::MAX_MIRV_CHILD_COUNT)))
                    .unwrap_or(crate::projectiles::MAX_MIRV_CHILD_COUNT);
            let mut bounded_spec = spec;
            bounded_spec.child_count = bounded_count;
            let payload = if bounded_count > 0 {
                crate::projectiles::GrenadePayload::Mirv {
                    child_count: bounded_count,
                }
            } else {
                crate::projectiles::GrenadePayload::Standard
            };
            let archetype = crate::projectiles::GrenadeArchetypeSpec {
                base: bounded_spec,
                payload,
                use_distance_falloff: false,
                falloff_edge_scale: crate::projectiles::GRENADE_AOE_EDGE_FALLOFF,
            };
            let thrown = self
                .grenade_pool
                .throw_archetype_with_trace(origin, dir, archetype, |_, _| None)?;
            self.grenade_count = self.grenade_count.saturating_sub(1);
            self.grenade_throw_timer_s = GRENADE_THROW_ANIM_DURATION_S;
            self.push_audio_cue(PlayAudioCue::GrenadeThrow);
            return Some(thrown);
        }

        // For `Longbow`, compute exact instant-ray placement against both world geometry and live
        // enemies using `#1480`'s `GrenadeDeliveryKind::longbow_place_instant`.
        if matches!(
            clean_delivery,
            crate::projectiles::GrenadeDeliveryKind::Longbow
        ) {
            let max_range = crate::projectiles::MAX_LONGBOW_RANGE_UU;
            let ray_end = [
                eye[0] + fwd[0] * f64::from(max_range),
                eye[1] + fwd[1] * f64::from(max_range),
                eye[2] + fwd[2] * f64::from(max_range),
            ];
            const RAY_SHAPE: Shape = Shape::Cylinder {
                radius: 4.0,
                half_height: 4.0,
            };
            let tr = self.world.trace(&RAY_SHAPE, eye, ray_end);
            let mut best_dist = f64::INFINITY;
            let mut best_hit: Option<([f32; 3], [f32; 3])> = None;
            if tr.blocked() && !tr.start_solid && tr.end.iter().all(|c| c.is_finite()) {
                let dx = tr.end[0] - eye[0];
                let dy = tr.end[1] - eye[1];
                let dz = tr.end[2] - eye[2];
                let d = sqrt_f64(dx * dx + dy * dy + dz * dz);
                if d.is_finite() && d <= f64::from(max_range) {
                    best_dist = d;
                    best_hit = Some((
                        [tr.end[0] as f32, tr.end[1] as f32, tr.end[2] as f32],
                        [tr.normal[0] as f32, tr.normal[1] as f32, tr.normal[2] as f32],
                    ));
                }
            }
            if let Some(director) = self.world_encounters.as_ref() {
                for enemy in director.enemies().values() {
                    if !enemy.is_alive() || !enemy.location.iter().all(|c| c.is_finite()) {
                        continue;
                    }
                    let rel = [
                        enemy.location[0] - eye[0],
                        enemy.location[1] - eye[1],
                        enemy.location[2] - eye[2],
                    ];
                    let proj = rel[0] * fwd[0] + rel[1] * fwd[1] + rel[2] * fwd[2];
                    if !proj.is_finite() || proj <= 0.0 || proj > f64::from(max_range) || proj >= best_dist {
                        continue;
                    }
                    let perp_x = rel[0] - fwd[0] * proj;
                    let perp_y = rel[1] - fwd[1] * proj;
                    let ray_z = eye[2] + fwd[2] * proj;
                    let horiz_sq = perp_x * perp_x + perp_y * perp_y;
                    let dz_abs = (ray_z - enemy.location[2]).abs();
                    if horiz_sq.is_finite()
                        && dz_abs.is_finite()
                        && horiz_sq <= 64.0 * 64.0
                        && dz_abs <= 96.0
                    {
                        best_dist = proj;
                        best_hit = Some((
                            [
                                enemy.location[0] as f32,
                                enemy.location[1] as f32,
                                enemy.location[2] as f32,
                            ],
                            [-dir[0], -dir[1], -dir[2]],
                        ));
                    }
                }
            }
            let placed = crate::projectiles::GrenadeDeliveryKind::longbow_place_instant(
                origin,
                dir,
                max_range,
                best_hit,
            )?;
            let thrown = self
                .grenade_pool
                .throw_grenade_with_trace(origin, dir, spec, |_, _| {
                    Some((placed, [-dir[0], -dir[1], -dir[2]]))
                })?;
            self.grenade_count = self.grenade_count.saturating_sub(1);
            self.grenade_throw_timer_s = GRENADE_THROW_ANIM_DURATION_S;
            self.push_audio_cue(PlayAudioCue::GrenadeThrow);
            return Some(thrown);
        }

        const RAY_SHAPE: Shape = Shape::Cylinder {
            radius: 4.0,
            half_height: 4.0,
        };
        let world = &self.world;
        let thrown = self
            .grenade_pool
            .throw_grenade_with_trace(origin, dir, spec, |from, to| {
                let start = [f64::from(from[0]), f64::from(from[1]), f64::from(from[2])];
                let end = [f64::from(to[0]), f64::from(to[1]), f64::from(to[2])];
                let tr = world.trace(&RAY_SHAPE, start, end);
                if tr.blocked() && !tr.start_solid {
                    Some((
                        [tr.end[0] as f32, tr.end[1] as f32, tr.end[2] as f32],
                        [tr.normal[0] as f32, tr.normal[1] as f32, tr.normal[2] as f32],
                    ))
                } else {
                    None
                }
            })?;
        self.grenade_count = self.grenade_count.saturating_sub(1);
        self.grenade_throw_timer_s = GRENADE_THROW_ANIM_DURATION_S;
        self.push_audio_cue(PlayAudioCue::GrenadeThrow);
        Some(thrown)
    }

    /// Evaluates `#1480` `GrenadeDeliveryKind::homing_steer_velocity` toward the nearest alive
    /// world enemy (`UNVERIFIED`).
    pub fn eval_live_homing_grenade_steer(
        &self,
        current_pos: [f32; 3],
        current_vel: [f32; 3],
        speed_uu_s: f32,
        turn_rate_rad_s: f32,
        dt_s: f32,
    ) -> [f32; 3] {
        let mut nearest: Option<(f64, [f32; 3])> = None;
        if let Some(director) = self.world_encounters.as_ref() {
            for e in director.enemies().values() {
                if !e.is_alive() || !e.location.iter().all(|c| c.is_finite()) {
                    continue;
                }
                let dx = e.location[0] - f64::from(current_pos[0]);
                let dy = e.location[1] - f64::from(current_pos[1]);
                let dz = e.location[2] - f64::from(current_pos[2]);
                let d2 = dx * dx + dy * dy + dz * dz;
                if d2.is_finite() && nearest.is_none_or(|(best, _)| d2 < best) {
                    nearest = Some((
                        d2,
                        [e.location[0] as f32, e.location[1] as f32, e.location[2] as f32],
                    ));
                }
            }
        }
        if let Some((_, target_pos)) = nearest {
            crate::projectiles::GrenadeDeliveryKind::homing_steer_velocity(
                current_pos,
                current_vel,
                target_pos,
                speed_uu_s,
                turn_rate_rad_s,
                dt_s,
            )
        } else {
            current_vel
        }
    }

    /// Evaluates `#1480` `GrenadeDeliveryKind::rubberized_bounce_velocity` with finite guards
    /// (`UNVERIFIED`).
    pub fn eval_live_rubberized_grenade_bounce(
        vel: [f32; 3],
        normal: [f32; 3],
        damping: f32,
    ) -> [f32; 3] {
        crate::projectiles::GrenadeDeliveryKind::rubberized_bounce_velocity(vel, normal, damping)
    }

    // ---------------------------------------------------------------------------------------------
    // Wave 33 Live Boulder Counterplay Feedback & Squad Cover Tick
    // ---------------------------------------------------------------------------------------------

    /// Emits VFX & audio feedback when a Bullymong/Knuckle Dragger boulder is shattered mid-air
    /// (`#1428` / Wave 33; `UNVERIFIED`).
    fn emit_boulder_shatter_feedback(
        &mut self,
        shattered: &crate::ai::BoulderShatterEvent,
        eye: [f64; 3],
        frame_visuals: Option<&mut ProjectileVisualFrame>,
    ) {
        if !shattered.shatter_pos.iter().all(|c| c.is_finite()) {
            return;
        }
        let pos_f32 = [
            shattered.shatter_pos[0] as f32,
            shattered.shatter_pos[1] as f32,
            shattered.shatter_pos[2] as f32,
        ];
        let dx = eye[0] - shattered.shatter_pos[0];
        let dy = eye[1] - shattered.shatter_pos[1];
        let dz = eye[2] - shattered.shatter_pos[2];
        let len = sqrt_f64(dx * dx + dy * dy + dz * dz);
        let norm_f32 = if len.is_finite() && len > 1e-4 {
            [(dx / len) as f32, (dy / len) as f32, (dz / len) as f32]
        } else {
            [0.0, 0.0, 1.0]
        };
        self.push_audio_cue(PlayAudioCue::BulletImpactIce);
        self.pending_world_sfx_events
            .push(crate::early_campaign::StoryWorldSfxEvent {
                event_name: "Ak_Play_Mon_BMong_Rock_Impact",
                position_uu: pos_f32,
                gain: 0.92,
                max_distance_uu: 2_600.0,
            });
        self.pending_elemental_bursts
            .push((pos_f32, VfxElement::Kinetic, 96.0));
        if let Some(vis) = frame_visuals {
            vis.impacts
                .push((pos_f32, norm_f32, DamageElement::Normal));
            vis.explosions.push(ExplosionVfxEvent {
                origin: shattered.shatter_pos,
                normal: [f64::from(norm_f32[0]), f64::from(norm_f32[1]), f64::from(norm_f32[2])],
                radius: 96.0,
                element: DamageElement::Normal,
                kind: ProjectileKind::ThrownRock,
            });
        }
    }

    /// Performs a hitscan ray check against active thrown Bullymong boulders, shattering any
    /// intercepted boulder mid-air with VFX, audio, hitmarker, and bonus XP (`UNVERIFIED`).
    pub fn try_intercept_counterplay_boulder_ray(
        &mut self,
        ray_origin: [f64; 3],
        ray_dir: [f64; 3],
        max_range_uu: f64,
        damage: f32,
    ) -> Option<crate::ai::BoulderShatterEvent> {
        let shattered = self.try_shoot_wave21_boulder_ray(ray_origin, ray_dir, max_range_uu, damage)?;
        self.emit_boulder_shatter_feedback(&shattered, ray_origin, None);
        Some(shattered)
    }

    /// Periodically assigns vertical-aware cover/flank slots (`assign_squad_cover_for_enemy`) for
    /// live [`crate::ai::WorldEncounterDirector`] enemies during encounter ticks (`UNVERIFIED`).
    fn tick_wave33_squad_cover_assignments(&mut self, dt_sec: f32, player_loc: [f64; 3]) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 || self.world_encounters.is_none() {
            return;
        }
        let should_run = self.with_wave33_combat_mut(|st| {
            st.squad_cover_tick_acc_sec += dt_sec;
            if st.squad_cover_tick_acc_sec >= WAVE33_SQUAD_COVER_INTERVAL_SEC {
                st.squad_cover_tick_acc_sec = 0.0;
                true
            } else {
                false
            }
        });
        if !should_run {
            return;
        }
        let agents: Vec<(u64, [f64; 3], crate::ai::SquadRole)> = self
            .world_encounters
            .as_ref()
            .map(|director| {
                director
                    .enemies()
                    .iter()
                    .filter(|(_, e)| e.is_alive() && e.location.iter().all(|c| c.is_finite()))
                    .map(|(&id, e)| {
                        let role = match e.archetype {
                            crate::ai::WorldEnemyKind::MarauderRanged
                            | crate::ai::WorldEnemyKind::LoaderBot
                            | crate::ai::WorldEnemyKind::BossBoomBewm
                            | crate::ai::WorldEnemyKind::BossCaptainFlynt => {
                                if e.location[2] > player_loc[2] + 96.0 {
                                    crate::ai::SquadRole::CatwalkSniper
                                } else {
                                    crate::ai::SquadRole::MarauderRanged
                                }
                            }
                            crate::ai::WorldEnemyKind::PsychoMelee
                            | crate::ai::WorldEnemyKind::SkagPup
                            | crate::ai::WorldEnemyKind::BullymongMonglet
                            | crate::ai::WorldEnemyKind::BullymongAdult
                            | crate::ai::WorldEnemyKind::BossKnuckleDragger => {
                                crate::ai::SquadRole::PsychoFlanker
                            }
                        };
                        (id, e.location, role)
                    })
                    .collect()
            })
            .unwrap_or_default();
        for (id, pos, role) in agents {
            let _ = self.assign_squad_cover_for_enemy(id, pos, role);
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Wave 36 (#1501): Live Combat Barks, Riot Shield Ricochet Feedback, Bad Maw Gatekeeper
    // Encounter & Archetype Stagger Live Hooks (`UNVERIFIED` host stand-in tunings)
    // ---------------------------------------------------------------------------------------------

    fn wave36_juice_key(&self) -> usize {
        std::rc::Rc::as_ptr(&self.stats) as usize
    }

    fn with_wave36_juice_mut<R>(&self, f: impl FnOnce(&mut Wave36CombatJuiceState) -> R) -> R {
        let key = self.wave36_juice_key();
        let weak = std::rc::Rc::downgrade(&self.stats);
        WAVE36_COMBAT_JUICE_STATE.with(|cell| {
            let mut map = cell.borrow_mut();
            map.retain(|_, v| v.stats_weak.upgrade().is_some());
            if !map.contains_key(&key) && map.len() >= MAX_WAVE36_COMBAT_WORLDS {
                if let Some(first_key) = map.keys().next().copied() {
                    map.remove(&first_key);
                }
            }
            let entry = map
                .entry(key)
                .or_insert_with(|| Wave36CombatJuiceState::new(weak.clone()));
            if !entry.stats_weak.ptr_eq(&weak) {
                *entry = Wave36CombatJuiceState::new(weak);
            }
            f(entry)
        })
    }

    fn with_wave36_juice_ref<R>(&self, f: impl FnOnce(Option<&Wave36CombatJuiceState>) -> R) -> R {
        let key = self.wave36_juice_key();
        let weak = std::rc::Rc::downgrade(&self.stats);
        WAVE36_COMBAT_JUICE_STATE.with(|cell| {
            let map = cell.borrow();
            let entry = map.get(&key).filter(|e| e.stats_weak.ptr_eq(&weak));
            f(entry)
        })
    }

    /// Routes one drained [`crate::ai::LiveCombatJuiceFrame`] into `PlayWorld`'s audio/cue bridge,
    /// metallic riot-shield ricochet VFX/SFX pipelines, and bounded Wave 36 telemetry queues
    /// (`UNVERIFIED` host stand-in).
    fn route_live_combat_juice_frame(
        &mut self,
        juice: crate::ai::LiveCombatJuiceFrame,
        mut frame_visuals: Option<&mut ProjectileVisualFrame>,
    ) {
        // 1. Forward finite spatial SFX events emitted inside the frame bundle (capped).
        for sfx in juice.sfx_events {
            if !sfx.position_uu.iter().all(|c| c.is_finite())
                || !sfx.gain.is_finite()
                || !sfx.max_distance_uu.is_finite()
                || sfx.max_distance_uu <= 0.0
            {
                continue;
            }
            if self.pending_world_sfx_events.len() < MAX_PENDING_WORLD_SFX_EVENTS {
                self.pending_world_sfx_events.push(sfx);
            }
        }

        // 2. Route throttled `LiveCombatBarkDispatch` entries into `PlayWorld`'s spatial audio/cue
        //    bridge with strict finite-position guards and a per-tick audio cap (`UNVERIFIED`).
        let mut audio_barks_emitted_this_tick: usize = 0;
        let mut valid_barks: Vec<crate::ai::LiveCombatBarkDispatch> = Vec::new();
        let mut dropped_non_finite: u64 = 0;
        for bark in juice.barks {
            if !bark.event.position_uu.iter().all(|c| c.is_finite())
                || !bark.event.emitted_at_sim_sec.is_finite()
                || !bark.event.max_audible_distance_uu.is_finite()
                || bark.event.max_audible_distance_uu <= 0.0
                || !bark.wwise.max_audible_distance_uu.is_finite()
                || bark.wwise.max_audible_distance_uu <= 0.0
            {
                dropped_non_finite = dropped_non_finite.saturating_add(1);
                continue;
            }
            if audio_barks_emitted_this_tick < MAX_WAVE36_AUDIO_BARKS_PER_TICK {
                let gain = match bark.wwise.priority {
                    crate::ai::EnemyBarkPriority::Boss => 0.95,
                    crate::ai::EnemyBarkPriority::Urgent => 0.88,
                    crate::ai::EnemyBarkPriority::Tactical => 0.80,
                    crate::ai::EnemyBarkPriority::Ambient => 0.72,
                };
                let max_dist = bark.wwise.max_audible_distance_uu.clamp(600.0, 6_000.0);
                if self.pending_world_sfx_events.len() < MAX_PENDING_WORLD_SFX_EVENTS {
                    self.pending_world_sfx_events.push(
                        crate::early_campaign::StoryWorldSfxEvent {
                            event_name: bark.wwise.voice_bank_tag,
                            position_uu: bark.event.position_uu,
                            gain,
                            max_distance_uu: max_dist,
                        },
                    );
                }
                match bark.event.kind {
                    crate::ai::EnemyCombatBarkKind::BossPhaseShift => {
                        self.push_wave14_spatial_audio_cue(
                            PlayAudioCue::BadassEnemySpawnHorn,
                            bark.event.position_uu,
                            max_dist,
                        );
                    }
                    crate::ai::EnemyCombatBarkKind::DeathCry => {
                        self.push_wave14_spatial_audio_cue(
                            PlayAudioCue::EnemyDeath,
                            bark.event.position_uu,
                            max_dist,
                        );
                    }
                    crate::ai::EnemyCombatBarkKind::ThrowingGrenade => {
                        self.push_wave14_spatial_audio_cue(
                            PlayAudioCue::GrenadeThrow,
                            bark.event.position_uu,
                            max_dist,
                        );
                    }
                    _ => {}
                }
                audio_barks_emitted_this_tick = audio_barks_emitted_this_tick.saturating_add(1);
            }
            valid_barks.push(bark);
        }

        // 3. Route `LiveShieldBlockFeedback` into metallic ricochet spark VFX + clang audio cue
        //    (skipping any inline blocks already routed during `damage_world_enemy_inner` on a
        //    prior tick and left in `director.pending_shield_blocks` for backwards-compatible
        //    inspection; `UNVERIFIED`).
        let mut skip_already_routed_inline = self.with_wave36_juice_mut(|st| {
            let prev = st.inline_shield_blocks_left_in_director;
            if !juice.shield_blocks.is_empty() {
                st.inline_shield_blocks_left_in_director = 0;
            }
            prev
        });
        let eye = self.mover.eye();
        let mut valid_blocks: Vec<crate::ai::LiveShieldBlockFeedback> = Vec::new();
        for block in juice.shield_blocks {
            if skip_already_routed_inline > 0 {
                skip_already_routed_inline -= 1;
                continue;
            }
            if !block.event.hit_origin_uu.iter().all(|c| c.is_finite())
                || !block.event.facing_dot.is_finite()
                || !block.max_audible_distance_uu.is_finite()
                || block.max_audible_distance_uu <= 0.0
            {
                continue;
            }
            let shield_anchor = self
                .world_encounters
                .as_ref()
                .and_then(|d| d.enemy(block.event.entity_id))
                .map(|e| e.location)
                .filter(|loc| loc.iter().all(|c| c.is_finite()))
                .unwrap_or([
                    f64::from(block.event.hit_origin_uu[0]),
                    f64::from(block.event.hit_origin_uu[1]),
                    f64::from(block.event.hit_origin_uu[2]),
                ]);
            let hit_pos = [
                shield_anchor[0] as f32,
                shield_anchor[1] as f32,
                (shield_anchor[2] + 44.0) as f32,
            ];
            if !hit_pos.iter().all(|c| c.is_finite()) {
                continue;
            }
            let src_pos = [
                f64::from(block.event.hit_origin_uu[0]),
                f64::from(block.event.hit_origin_uu[1]),
                f64::from(block.event.hit_origin_uu[2]),
            ];
            let ref_origin = if src_pos.iter().all(|c| c.is_finite()) {
                src_pos
            } else {
                eye
            };
            let shield_normal = if ref_origin.iter().all(|c| c.is_finite()) {
                let dx = ref_origin[0] - shield_anchor[0];
                let dy = ref_origin[1] - shield_anchor[1];
                let dz = (ref_origin[2] - shield_anchor[2]) * 0.25;
                let len = sqrt_f64(dx * dx + dy * dy + dz * dz);
                if len.is_finite() && len > 1e-4 {
                    [(dx / len) as f32, (dy / len) as f32, (dz / len) as f32]
                } else {
                    [0.0, 0.0, 1.0]
                }
            } else {
                [0.0, 0.0, 1.0]
            };
            if let Some(vis) = frame_visuals.as_deref_mut() {
                vis.impacts
                    .push((hit_pos, shield_normal, DamageElement::Normal));
            }
            let max_dist = block.max_audible_distance_uu.clamp(800.0, 4_200.0);
            self.push_wave13_vfx_event(super::world_impl_b::Wave13VfxEvent::RiotShieldDeflect {
                hit_pos,
                shield_normal,
            });
            self.push_audio_cue(PlayAudioCue::BulletImpactMetal);
            self.push_audio_cue(PlayAudioCue::RiotShieldRicochet);
            self.push_wave14_spatial_audio_cue(
                PlayAudioCue::RiotShieldRicochet,
                hit_pos,
                max_dist,
            );
            if self.pending_world_sfx_events.len() < MAX_PENDING_WORLD_SFX_EVENTS {
                self.pending_world_sfx_events.push(
                    crate::early_campaign::StoryWorldSfxEvent {
                        event_name: block.suggested_sfx_event,
                        position_uu: hit_pos,
                        gain: if block.is_boss_shield { 0.94 } else { 0.85 },
                        max_distance_uu: max_dist,
                    },
                );
            }
            valid_blocks.push(block);
        }

        // 4. Record bounded telemetry & drained dispatches in per-world Wave 36 side-state.
        self.with_wave36_juice_mut(|st| {
            st.total_barks_dropped_non_finite = st
                .total_barks_dropped_non_finite
                .saturating_add(dropped_non_finite);
            st.dropped_shield_blocks = st
                .dropped_shield_blocks
                .saturating_add(juice.dropped_shield_blocks);
            st.dropped_barks_cooldown = st
                .dropped_barks_cooldown
                .saturating_add(juice.dropped_barks_cooldown);
            st.dropped_barks_queue_cap = st
                .dropped_barks_queue_cap
                .saturating_add(juice.dropped_barks_queue_cap);
            st.evicted_barks_priority = st
                .evicted_barks_priority
                .saturating_add(juice.evicted_barks_priority);
            for b in valid_barks {
                if st.dispatched_barks.len() >= MAX_RETAINED_WAVE36_BARKS {
                    st.dispatched_barks.pop_front();
                }
                st.dispatched_barks.push_back(b);
                st.total_barks_dispatched = st.total_barks_dispatched.saturating_add(1);
            }
            for sb in valid_blocks {
                if st.dispatched_shield_blocks.len() >= MAX_RETAINED_WAVE36_SHIELD_BLOCKS {
                    st.dispatched_shield_blocks.pop_front();
                }
                st.dispatched_shield_blocks.push_back(sb);
                st.total_shield_blocks_routed = st.total_shield_blocks_routed.saturating_add(1);
            }
        });
    }

    fn flush_live_combat_barks_and_sfx_only(&mut self) {
        let Some(juice) = self.world_encounters.as_mut().map(|d| {
            crate::ai::LiveCombatJuiceFrame {
                barks: d
                    .drain_pending_combat_barks()
                    .into_iter()
                    .map(|event| crate::ai::LiveCombatBarkDispatch {
                        wwise: event.wwise_route(),
                        event,
                    })
                    .collect(),
                shield_blocks: Vec::new(),
                sfx_events: d.drain_pending_sfx_events(),
                ..crate::ai::LiveCombatJuiceFrame::default()
            }
        }) else {
            return;
        };
        if !juice.is_empty() {
            self.route_live_combat_juice_frame(juice, None);
        }
    }

    /// Drains any pending [`crate::ai::LiveCombatJuiceFrame`] from [`PlayWorld::world_encounters`]
    /// and routes barks, riot-shield deflections, spatial SFX, and overflow telemetry immediately
    /// into `PlayWorld`'s audio/VFX bridges (Wave 36 `#1501`; `UNVERIFIED` host stand-in).
    pub fn flush_live_combat_juice(&mut self) {
        let Some(juice) = self
            .world_encounters
            .as_mut()
            .map(crate::ai::WorldEncounterDirector::drain_live_combat_juice_frame)
        else {
            return;
        };
        if !juice.is_empty() {
            self.route_live_combat_juice_frame(juice, None);
        }
    }

    /// Drains all routed [`crate::ai::LiveCombatBarkDispatch`] entries collected by `PlayWorld`
    /// during live encounter ticks (Wave 36 `#1501`; `UNVERIFIED` host stand-in).
    pub fn drain_live_combat_barks(&mut self) -> Vec<crate::ai::LiveCombatBarkDispatch> {
        self.with_wave36_juice_mut(|st| st.dispatched_barks.drain(..).collect())
    }

    /// Drains all routed [`crate::ai::LiveShieldBlockFeedback`] entries collected by `PlayWorld`
    /// during live encounter ticks (Wave 36 `#1501`; `UNVERIFIED` host stand-in).
    pub fn drain_live_shield_block_feedback(&mut self) -> Vec<crate::ai::LiveShieldBlockFeedback> {
        self.with_wave36_juice_mut(|st| st.dispatched_shield_blocks.drain(..).collect())
    }

    /// Returns cumulative Wave 36 live combat juice telemetry
    /// `(total_barks_dispatched, total_barks_dropped_non_finite, total_shield_blocks_routed,
    /// dropped_barks_cooldown, dropped_barks_queue_cap, evicted_barks_priority)` (`UNVERIFIED`).
    pub fn live_combat_juice_counts(&self) -> (u64, u64, u64, u64, u64, u64) {
        self.with_wave36_juice_ref(|st| {
            st.map_or((0, 0, 0, 0, 0, 0), |s| {
                (
                    s.total_barks_dispatched,
                    s.total_barks_dropped_non_finite,
                    s.total_shield_blocks_routed,
                    s.dropped_barks_cooldown,
                    s.dropped_barks_queue_cap,
                    s.evicted_barks_priority,
                )
            })
        })
    }

    /// Returns cumulative count of overflowed frontal riot-shield deflection events dropped at
    /// `MAX_PENDING_SHIELD_BLOCKS` (`UNVERIFIED`).
    pub fn live_combat_dropped_shield_blocks(&self) -> u64 {
        self.with_wave36_juice_ref(|st| st.map_or(0, |s| s.dropped_shield_blocks))
    }

    /// Spawns `#1501`'s Three Horns Divide (`Ice_P`) Bad Maw Gatekeeper & Merry Midgets multi-wave
    /// encounter into [`PlayWorld::world_encounters`] (lazily initializing a director if absent),
    /// synchronizes snapshots and `HostTargetRegistry`, and returns the spawned initial-wave
    /// entity IDs (Bad Maw + 3 Merry Midgets; `UNVERIFIED` host stand-in).
    ///
    /// Rejects non-finite `anchor` coordinates cleanly (returns empty `Vec`).
    pub fn spawn_bad_maw_gatekeeper_encounter_live(
        &mut self,
        anchor: [f64; 3],
        enemy_level: u32,
    ) -> Vec<u64> {
        if !anchor.iter().all(|c| c.is_finite()) {
            return Vec::new();
        }
        let lvl = enemy_level.max(1);
        let spec = crate::ai::bad_maw_gatekeeper_encounter_spec(anchor, lvl);
        let director = self
            .world_encounters
            .get_or_insert_with(|| WorldEncounterDirector::new(Vec::new(), 0xBAD0_0036).with_enemy_level(lvl));
        let ids = director.register_multi_wave_encounter(spec, Some(&self.world));
        self.sync_world_encounters_snapshots_and_registry();
        ids
    }

    /// Evaluates `#1501`'s [`crate::ai::bad_maw_riot_shield_blocks_hit`] live against `entity_id`
    /// in `PlayWorld`, automatically bypassing the shield when the enemy is currently Maya-Phaselocked
    /// (`UNVERIFIED` host stand-in).
    pub fn check_bad_maw_riot_shield_deflect_live(
        &self,
        entity_id: u64,
        shooter_origin: [f64; 3],
        is_splash: bool,
    ) -> Option<f64> {
        if self.is_locked_phaselock_target(&world_enemy_target_name(entity_id)) {
            return None;
        }
        let enemy = self.world_encounters.as_ref()?.enemy(entity_id)?;
        crate::ai::bad_maw_riot_shield_blocks_hit(enemy, shooter_origin, is_splash)
    }

    /// Routes a live combat hit impact (`BodyHit`, `CriticalHit`, `ShotgunBlast`, `ExplosiveHeavy`,
    /// `MeleeImpact`) through `#1501`'s `resolve_stagger_window` -> `trigger_hit_flinch` /
    /// `apply_stagger` so Bullymongs, Bandits, Psychos, Skags, Bruisers, Nomads, and Bad Maw
    /// stagger cleanly according to their archetype poise & immunity windows (`UNVERIFIED`).
    ///
    /// Returns `Some(stagger_duration_sec)` when stagger was applied, or `None` when the enemy
    /// powered through the hit, is stagger-immune, phaselocked, dead, or inputs are non-finite.
    pub fn apply_live_archetype_stagger(
        &mut self,
        entity_id: u64,
        total_damage: f32,
        impact: crate::ai::EnemyHitImpactKind,
        impulse_origin: Option<[f64; 3]>,
    ) -> Option<f32> {
        if !total_damage.is_finite() || total_damage <= 0.0 {
            return None;
        }
        let director = self.world_encounters.as_mut()?;
        let stagger_sec = director.resolve_stagger_window(entity_id, total_damage, impact)?;
        let enemy_loc = director.enemy(entity_id)?.location;
        let src = impulse_origin
            .filter(|o| o.iter().all(|c| c.is_finite()))
            .unwrap_or(self.mover.location);
        let dir_xy = [enemy_loc[0] - src[0], enemy_loc[1] - src[1]];
        let impulse_spd = match impact {
            crate::ai::EnemyHitImpactKind::ExplosiveHeavy => 240.0,
            crate::ai::EnemyHitImpactKind::CriticalHit => 220.0,
            crate::ai::EnemyHitImpactKind::ShotgunBlast
            | crate::ai::EnemyHitImpactKind::MeleeImpact => 165.0,
            crate::ai::EnemyHitImpactKind::BodyHit => 145.0,
        };
        if !director.trigger_hit_flinch(entity_id, dir_xy, impulse_spd, stagger_sec)
            && !director.apply_stagger(entity_id, stagger_sec)
        {
            return None;
        }
        Some(stagger_sec)
    }
}

/// Hard upper bound on live `PlayWorld` entries tracked in `WAVE36_COMBAT_JUICE_STATE` (`UNVERIFIED`).
const MAX_WAVE36_COMBAT_WORLDS: usize = 128;
/// Hard upper bound on retained `LiveCombatBarkDispatch` entries per `PlayWorld` (`UNVERIFIED`).
const MAX_RETAINED_WAVE36_BARKS: usize = 64;
/// Hard upper bound on retained `LiveShieldBlockFeedback` entries per `PlayWorld` (`UNVERIFIED`).
const MAX_RETAINED_WAVE36_SHIELD_BLOCKS: usize = 64;
/// Maximum number of combat barks forwarded into `PlayWorld`'s audio/SFX bridge in a single tick
/// so zero voice spam can occur even under zero-cooldown swarm tests (`UNVERIFIED`).
const MAX_WAVE36_AUDIO_BARKS_PER_TICK: usize = 4;

struct Wave36CombatJuiceState {
    stats_weak: std::rc::Weak<RefCell<PlayStats>>,
    dispatched_barks: std::collections::VecDeque<crate::ai::LiveCombatBarkDispatch>,
    dispatched_shield_blocks: std::collections::VecDeque<crate::ai::LiveShieldBlockFeedback>,
    total_barks_dispatched: u64,
    total_barks_dropped_non_finite: u64,
    total_shield_blocks_routed: u64,
    dropped_shield_blocks: u64,
    dropped_barks_cooldown: u64,
    dropped_barks_queue_cap: u64,
    evicted_barks_priority: u64,
    inline_shield_blocks_this_tick: usize,
    inline_shield_blocks_left_in_director: usize,
    pending_inline_spark_impacts: Vec<([f32; 3], [f32; 3])>,
}

impl Wave36CombatJuiceState {
    fn new(stats_weak: std::rc::Weak<RefCell<PlayStats>>) -> Self {
        Self {
            stats_weak,
            dispatched_barks: std::collections::VecDeque::new(),
            dispatched_shield_blocks: std::collections::VecDeque::new(),
            total_barks_dispatched: 0,
            total_barks_dropped_non_finite: 0,
            total_shield_blocks_routed: 0,
            dropped_shield_blocks: 0,
            dropped_barks_cooldown: 0,
            dropped_barks_queue_cap: 0,
            evicted_barks_priority: 0,
            inline_shield_blocks_this_tick: 0,
            inline_shield_blocks_left_in_director: 0,
            pending_inline_spark_impacts: Vec::new(),
        }
    }
}

thread_local! {
    static WAVE36_COMBAT_JUICE_STATE: RefCell<BTreeMap<usize, Wave36CombatJuiceState>> =
        const { RefCell::new(BTreeMap::new()) };
}

#[cfg(test)]
mod level_damage_tests {
    use super::*;
    use crate::loadout::{
        CookedGlobalsData, CookedLevelDamageEntry, LEVEL_DIFF_DAMAGE_MAX_MULT,
        LEVEL_DIFF_DAMAGE_MIN_MULT,
    };

    fn synthetic_damage_globals() -> CookedGlobalsData {
        CookedGlobalsData {
            rarity_colors: Vec::new(),
            player_damage_by_level_diff: vec![
                CookedLevelDamageEntry {
                    level_diff: 2,
                    higher_level_attacker_scale: 1.4,
                    lower_level_attacker_scale: 0.7,
                },
                CookedLevelDamageEntry {
                    level_diff: 6,
                    higher_level_attacker_scale: 2.2,
                    lower_level_attacker_scale: 0.2,
                },
                CookedLevelDamageEntry {
                    level_diff: 12,
                    higher_level_attacker_scale: 40.0, // tests upper safety clamp (10.0)
                    lower_level_attacker_scale: 0.002, // tests lower safety clamp (0.01)
                },
            ],
            ai_damage_by_level_diff: vec![
                CookedLevelDamageEntry {
                    level_diff: 1,
                    higher_level_attacker_scale: 1.25,
                    lower_level_attacker_scale: 0.85,
                },
                CookedLevelDamageEntry {
                    level_diff: 4,
                    higher_level_attacker_scale: 2.0,
                    lower_level_attacker_scale: 0.5,
                },
            ],
        }
    }

    #[test]
    fn level_difference_damage_multiplier_with_evaluates_player_and_ai_tables_with_interpolation_and_clamps() {
        let g = synthetic_damage_globals();

        // Equal levels always yield 1.0 for both player and AI attackers.
        assert!((level_difference_damage_multiplier_with(&g, 8, 8, true) - 1.0).abs() < 1e-6);
        assert!((level_difference_damage_multiplier_with(&g, 8, 8, false) - 1.0).abs() < 1e-6);

        // Exact player entries: higher attacker vs lower attacker.
        assert!((level_difference_damage_multiplier_with(&g, 10, 8, true) - 1.4).abs() < 1e-6);
        assert!((level_difference_damage_multiplier_with(&g, 8, 10, true) - 0.7).abs() < 1e-6);

        // Sparse midpoint interpolation (diff = 4 midway between 2 and 6).
        assert!((level_difference_damage_multiplier_with(&g, 12, 8, true) - 1.8).abs() < 1e-5);
        assert!((level_difference_damage_multiplier_with(&g, 8, 12, true) - 0.45).abs() < 1e-5);

        // Extreme synthetic entries clamp cleanly to 0.01..=10.0 (including diffs past max table entry).
        assert!(
            (level_difference_damage_multiplier_with(&g, 30, 8, true) - LEVEL_DIFF_DAMAGE_MAX_MULT).abs()
                < 1e-6
        );
        assert!(
            (level_difference_damage_multiplier_with(&g, 8, 30, true) - LEVEL_DIFF_DAMAGE_MIN_MULT).abs()
                < 1e-6
        );

        // AI attacker table (attacker_is_player = false).
        assert!((level_difference_damage_multiplier_with(&g, 9, 8, false) - 1.25).abs() < 1e-6);
        assert!((level_difference_damage_multiplier_with(&g, 8, 9, false) - 0.85).abs() < 1e-6);
        assert!((level_difference_damage_multiplier_with(&g, 20, 8, false) - 2.0).abs() < 1e-6);
        assert!((level_difference_damage_multiplier_with(&g, 8, 20, false) - 0.5).abs() < 1e-6);

        // Empty table returns 1.0 safely.
        let empty = CookedGlobalsData::default();
        assert!((level_difference_damage_multiplier_with(&empty, 15, 3, true) - 1.0).abs() < 1e-6);
        assert!((level_difference_damage_multiplier_with(&empty, 15, 3, false) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn ads_shotgun_retains_pellet_spread_while_collapsing_accuracy_pool() {
        // Synthetic 8-pellet shotgun: base_spread = 6.0 deg, ads_spread_mod = -0.25, dynamic pool bloom = 5.0 deg.
        let hip_spread = compute_ads_shot_spread_degrees(6.0, 5.0, 0.0, -0.25);
        assert!(
            (hip_spread - 11.0).abs() < 1e-6,
            "hip spread should equal base (6.0) + bloom (5.0), got {hip_spread}"
        );

        let ads_spread = compute_ads_shot_spread_degrees(6.0, 5.0, 1.0, -0.25);
        assert!(
            (ads_spread - 4.5).abs() < 1e-6,
            "full ADS shotgun must collapse dynamic bloom to 0 and scale base 6.0 by 0.75 (=4.5), got {ads_spread}"
        );
        // Zero-bloom ADS matches the exact same 4.5 deg (proving dynamic accuracy pool is collapsed to 0.0).
        let ads_zero_bloom = compute_ads_shot_spread_degrees(6.0, 0.0, 1.0, -0.25);
        assert!((ads_spread - ads_zero_bloom).abs() < 1e-9);

        // AR with -0.5 ADS modifier scales base spread by 0.5x; default sight (0.0) keeps 1.0x base spread.
        assert!((compute_ads_shot_spread_degrees(4.0, 3.0, 1.0, -0.5) - 2.0).abs() < 1e-6);
        assert!((compute_ads_shot_spread_degrees(6.0, 3.0, 1.0, 0.0) - 6.0).abs() < 1e-6);

        // Fire 8 pellets through ProjectileWorld at full ADS spread (4.5 deg) and verify non-zero cone spread!
        let mut pworld = ProjectileWorld::default();
        let mut profile = WeaponFiringProfile::default_hitscan();
        profile.fire_kind = crate::weapon_firing_data::WeaponFireKind::LightBullet;
        profile.speed_uu_s = 20_000.0;
        let eye = [0.0, 0.0, 100.0];
        let view = Rotator::default();
        let mut pat_idx = 0i32;
        let mut rng = GameRng::from_world_seed(0x5EED_5607, ow_core::ParityMode::Off);
        let empty_collision = CollisionWorld::new(Vec::new());
        let _rep = pworld.spawn_shot(
            &profile,
            eye,
            view,
            8,
            ads_spread,
            10.0,
            None,
            &mut pat_idx,
            &mut rng,
            &empty_collision,
            &[],
        );
        assert_eq!(pworld.len(), 8, "all 8 shotgun pellets must spawn");
        let dirs: Vec<[f64; 3]> = pworld
            .active()
            .iter()
            .map(|p| {
                let d = p.vel;
                let len = ow_core::num::sqrt_f64(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).max(1e-9);
                [d[0] / len, d[1] / len, d[2] / len]
            })
            .collect();
        let mut max_pair_angle_deg = 0.0_f64;
        for i in 0..dirs.len() {
            for j in (i + 1)..dirs.len() {
                let dot = (dirs[i][0] * dirs[j][0] + dirs[i][1] * dirs[j][1] + dirs[i][2] * dirs[j][2])
                    .clamp(-1.0, 1.0);
                let deg = ow_core::num::acos_f64(dot).to_degrees();
                max_pair_angle_deg = max_pair_angle_deg.max(deg);
            }
        }
        assert!(
            max_pair_angle_deg > 2.0,
            "ADS 8-pellet shotgun must retain a >2 deg pellet cone (never 0.0 deg), got max_pair={max_pair_angle_deg}"
        );
    }

    #[test]
    fn incoming_ai_enemy_damage_during_second_wind_invulnerability_does_not_reset_shield_delay() {
        let world = CollisionWorld::new(Vec::new());
        let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 100.0], Rotator::new(0, 0, 0));
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(world, mover, None, stats);
        sim.host_max_health = 100.0;
        sim.host_health = 0.0;
        sim.host_max_shield = 50.0;
        sim.host_shield = 0.0;
        sim.host_shield_recharge_delay = 4.0;
        sim.host_shield_delay_timer = 0.0;

        // Enter Downed then trigger Second Wind recovery to arm the 1.5 s invulnerability grace.
        let entered = sim.host_down.apply_ai_incoming_damage(
            500.0,
            &mut sim.host_shield,
            &mut sim.host_health,
            sim.host_max_health,
            false,
        );
        assert!(entered.entered_ffyl, "expected to enter FFYL");
        let sw = sim.host_down.apply_second_wind_recovery(
            &mut sim.host_health,
            sim.host_max_health,
            &mut sim.host_shield,
            sim.host_max_shield,
        );
        assert!(sw.second_wind.is_some(), "expected Second Wind recovery");
        assert!(sim.is_second_wind_invulnerable());

        let hp_before = sim.host_health;
        let shield_before = sim.host_shield;
        sim.host_shield_delay_timer = 0.25;

        sim.apply_incoming_ai_enemy_damage(25.0, [100.0, 0.0, 0.0], "bandit_test", "world_encounter", false);

        assert_eq!(sim.host_health, hp_before);
        assert_eq!(sim.host_shield, shield_before);
        assert!(
            (sim.host_shield_delay_timer - 0.25).abs() < 1e-6,
            "Second Wind invulnerability must not reset host_shield_delay_timer, got {}",
            sim.host_shield_delay_timer
        );
    }

    #[test]
    fn native_arms_suppresses_wave14_procedural_reload_sprint_draw_offsets_in_snapshot() {
        use crate::loadout::{FiringRangeElement, build_firing_range_elemental_weapon};
        use crate::sim::{HostCommand, PlayActions, PlayInput, Simulation};
        use std::time::Duration;

        let frame_60 = Duration::from_secs_f64(1.0 / 60.0);
        let make_armed_world = |native_arms: bool| -> PlayWorld {
            let world = CollisionWorld::new(Vec::new());
            let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 100.0], Rotator::new(0, 0, 0));
            let stats = Rc::new(RefCell::new(PlayStats::default()));
            let pistol = build_firing_range_elemental_weapon(FiringRangeElement::Fire, 1);
            let mut sim = PlayWorld::new(world, mover, None, stats)
                .with_loadout(PlayLoadout::new(vec![pistol]));
            sim.set_native_arms_active(native_arms);
            sim
        };

        // 1. Mid-reload with native_arms = true must NOT inject Wave 14 reload_cadence
        //    (pos ~[-1.20, -2.05, -6.45], pitch ~-0.32, roll ~+0.40 rad) into Snapshot::weapon_feel_offset,
        //    while Wave 14 telemetry state still ticks cleanly.
        let mut native_sim = make_armed_world(true);
        let mut proc_sim = make_armed_world(false);
        let mut native_mid = ([0.0f32; 3], [0.0f32; 3]);
        let mut proc_mid = ([0.0f32; 3], [0.0f32; 3]);
        for (idx, sim) in [&mut native_sim, &mut proc_sim].into_iter().enumerate() {
            // Drain 1 round so reload can trigger, then trigger reload via HostCommand::PlayActions.
            sim.gun.sync_ammo(1, Some(24));
            let _ = sim
                .step(
                    &[HostCommand::PlayActions(PlayActions::new(false, true, false))],
                    frame_60,
                )
                .expect("trigger reload step");
            let mut worst_pos_z = 0.0f32;
            let mut worst_rot_mag = 0.0f32;
            let mut sample = ([0.0f32; 3], [0.0f32; 3]);
            for _ in 0..45 {
                let snap = sim.step(&[], frame_60).expect("reload step");
                let (p, r) = snap.weapon_feel_offset;
                let mag = r[0].abs() + r[1].abs() + r[2].abs();
                if mag > worst_rot_mag || p[2].abs() > worst_pos_z {
                    worst_pos_z = worst_pos_z.max(p[2].abs());
                    worst_rot_mag = worst_rot_mag.max(mag);
                    sample = (p, r);
                }
            }
            if idx == 0 {
                native_mid = sample;
            } else {
                proc_mid = sample;
            }
        }
        let (np, nr) = native_mid;
        let (pp, pr) = proc_mid;
        assert!(
            native_sim.wave14_viewmodel_feel_state().2.is_some(),
            "Wave 14 reload cadence telemetry must keep ticking when native arms are active"
        );
        assert!(
            pp[2].abs() > 1.5 || pr[0].abs() > 0.12 || pr[2].abs() > 0.15,
            "procedural fallback should still apply Wave 14 reload cadence: pos={pp:?} rot={pr:?}"
        );
        assert!(
            np[0].abs() < 0.5
                && np[1].abs() < 0.5
                && np[2].abs() < 0.5
                && nr[0].abs() < 0.05
                && nr[1].abs() < 0.05
                && nr[2].abs() < 0.05,
            "native arms mid-reload must NOT inject Wave 14 reload_cadence into weapon_feel_offset: pos={np:?} rot={nr:?}"
        );

        // 2. Full sprint with native_arms = true must NOT inject Wave 14 sprint_tilt
        //    (pos.z ~-2.6, pitch ~-0.18, roll ~+0.16 rad) into last_muzzle_kick_offset or weapon_feel_offset.
        let mut native_sprint = make_armed_world(true);
        let mut proc_sprint = make_armed_world(false);
        let sprint_cmd = HostCommand::Play(PlayInput {
            forward: true,
            fast: true,
            ..PlayInput::default()
        });
        let mut native_sprint_off = ([0.0f32; 3], [0.0f32; 3]);
        let mut proc_sprint_off = ([0.0f32; 3], [0.0f32; 3]);
        for (idx, sim) in [&mut native_sprint, &mut proc_sprint].into_iter().enumerate() {
            sim.sprint_active = true;
            sim.sprint_blend = 1.0;
            let mut last = ([0.0f32; 3], [0.0f32; 3]);
            for _ in 0..40 {
                let snap = sim.step(&[sprint_cmd.clone()], frame_60).expect("sprint step");
                sim.sprint_active = true;
                sim.sprint_blend = 1.0;
                last = snap.weapon_feel_offset;
            }
            if idx == 0 {
                native_sprint_off = last;
            } else {
                proc_sprint_off = last;
            }
        }
        let (_, tilt_blend_native, _) = native_sprint.wave14_viewmodel_feel_state();
        assert!(
            tilt_blend_native > 0.5,
            "Wave 14 sprint_tilt telemetry must keep ticking when native arms are active, got {tilt_blend_native:?}"
        );
        let (nsp, nsr) = native_sprint_off;
        let (psp, psr) = proc_sprint_off;
        assert!(
            psr[0] < -0.10 || psr[2] > 0.10 || psp[2] < -1.5,
            "procedural fallback should still apply Wave 14 sprint_tilt: pos={psp:?} rot={psr:?}"
        );
        assert!(
            nsr[0].abs() < 0.05 && nsr[1].abs() < 0.05 && nsr[2].abs() < 0.05 && nsp[2].abs() < 0.5,
            "native arms sprint must NOT inject Wave 14 sprint_tilt into weapon_feel_offset: pos={nsp:?} rot={nsr:?}"
        );
    }
}
