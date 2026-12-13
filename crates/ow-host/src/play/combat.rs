//! Projectile, direct/splash/status hit, and combat target helpers for [`PlayWorld`].
//! Extracted from `play.rs` without behaviour change (AI-assisted (Antigravity / Gemini 4 Neon)).

use super::*;

/// Per-frame live projectile & explosion visual samples published from [`PlayWorld`] to [`PlayDrawer`] over
/// [`ActionBridge`] (zero overhead when no projectiles or explosions are active; lane W2B, **UNVERIFIED**).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectileVisualFrame {
    pub samples: Vec<ProjectileRenderSample>,
    pub explosions: Vec<ExplosionVfxEvent>,
    pub impacts: Vec<([f32; 3], [f32; 3], DamageElement)>,
    pub elemental_tracers: Vec<([f32; 3], [f32; 3], DamageElement)>,
}

impl ProjectileVisualFrame {
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
            && self.explosions.is_empty()
            && self.impacts.is_empty()
            && self.elemental_tracers.is_empty()
    }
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
    pub(super) targets: Vec<HostCombatTarget>,
}

impl HostTargetRegistry {
    pub(super) fn new() -> Self {
        let mut space = ObjectSpace::new();
        let dummy_cls = space
            .classes
            .define("OpenWillow.HostCombatTarget", None, Vec::new())
            .expect("synthetic HostCombatTarget class");
        Self { space, dummy_cls, targets: Vec::new() }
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

    pub(super) fn apply_direct_hit(
        &mut self,
        step: u64,
        hit: &DirectHitEvent,
        source_weapon_id: Option<u32>,
        frame_impacts: &mut Vec<([f32; 3], [f32; 3], DamageElement)>,
    ) {
        frame_impacts.push((
            [hit.point[0] as f32, hit.point[1] as f32, hit.point[2] as f32],
            [hit.normal[0] as f32, hit.normal[1] as f32, hit.normal[2] as f32],
            hit.element,
        ));
        let Some(target) = hit.target else {
            return;
        };
        let surface = self.target_registry.target_surface(target);
        let slag_mult = self.status_tracker.slag_damage_multiplier(target, hit.element);
        let surf_mult = element_surface_multiplier(hit.element, surface);
        let crit_skill_mult = f64::from(self.gun.skill_modifiers().crit_damage_mult);
        let crit_mult = if hit.is_crit { 2.0 * crit_skill_mult } else { 1.0 }; // host stand-in crit multiplier (UNVERIFIED)
        let final_dmg = hit.damage * slag_mult * surf_mult * crit_mult;
        let elem_chance_mult = f64::from(self.gun.skill_modifiers().elemental_chance_mult);
        let scaled_status = hit.status.map(|mut spec| {
            if (elem_chance_mult - 1.0).abs() > 1e-6 {
                spec.base_chance = (spec.base_chance * elem_chance_mult).clamp(0.0, 1.0);
            }
            spec
        });
        let is_range_target = self
            .target_registry
            .alive_target_info(target)
            .is_some_and(|(name, _, _)| self.is_sanctuary_range_target(&name));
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
                (card_dps, card_chance)
            };
            // Scale critical bonus by Maya's live skill crit multiplier (`apply_elemental_damage` applies base 2.0x).
            let raw_scaled = if is_crit && crit_skill_mult.is_finite() && crit_skill_mult > 0.0 {
                hit.damage * crit_skill_mult
            } else {
                hit.damage
            };
            if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                &name,
                raw_scaled,
                range_elem,
                is_crit,
                status_dps,
                status_chance,
                Some(hit.point),
            ) {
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
                    self.push_audio_cue(PlayAudioCue::CritHit);
                } else {
                    self.push_audio_cue(PlayAudioCue::EnemyHit);
                }
                let elem_rgb = (range_elem != RangeDamageElement::Kinetic)
                    .then(|| range_elem.color_rgb());
                self.trigger_hitmarker(dmg_ev.is_critical, dmg_ev.killed, elem_rgb);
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
                self.trigger_hitmarker(hit.is_crit, predicted_killed, None);
                if predicted_killed {
                    self.push_audio_cue(PlayAudioCue::EnemyDeath);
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
            self.trigger_hitmarker(hit.is_crit, killed, None);
            if killed {
                self.push_audio_cue(PlayAudioCue::EnemyDeath);
                self.award_player_xp(75u32.saturating_add(self.player_level.saturating_mul(15)));
                self.status_tracker.clear_target(target);
                self.mark_snapshot_dead_if_needed(&name);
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
        let is_range_target = self
            .target_registry
            .alive_target_info(hit.target)
            .is_some_and(|(name, _, _)| self.is_sanctuary_range_target(&name));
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
                self.trigger_hitmarker(false, dmg_ev.killed, elem_rgb);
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

    pub(super) fn apply_status_tick(&mut self, step: u64, tick: &StatusTickEvent) {
        let surface = self.target_registry.target_surface(tick.target);
        let slag_mult = self.status_tracker.slag_damage_multiplier(tick.target, tick.element);
        let surf_mult = element_surface_multiplier(tick.element, surface);
        let final_dmg = tick.damage * slag_mult * surf_mult;
        let is_range_target = self
            .target_registry
            .alive_target_info(tick.target)
            .is_some_and(|(name, _, _)| self.is_sanctuary_range_target(&name));
        let vm_backed = !is_range_target && self.gameplay.is_some() && self.target_registry.is_from_snapshot(tick.target);
        if vm_backed {
            if !(final_dmg.is_finite() && final_dmg > 0.0) {
                return;
            }
            if let Some((name, hp_before, max_hp)) = self.target_registry.alive_target_info(tick.target) {
                self.pending_vm_projectile_hits.push(HostProjectileDamage {
                    target_path: name.clone(),
                    damage: final_dmg,
                    is_crit: false,
                    element: tick.element,
                });
                let hp_after = (hp_before - final_dmg).max(0.0);
                let predicted_killed = hp_before > 0.0 && hp_after <= 0.0;
                if predicted_killed {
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
                let _ = self.sanctuary_range.apply_elemental_damage(
                    &name,
                    tick.damage,
                    range_elem,
                    false,
                    0.0,
                    0.0,
                    None,
                );
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
            }
            if killed {
                self.status_tracker.clear_target(tick.target);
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

    #[allow(clippy::too_many_arguments)]
    pub(super) fn step_local_gun_and_spawn_projectiles(
        &mut self,
        step: u64,
        dt: f64,
        held: bool,
        reload_pressed: bool,
        pawn_targets: &[PawnTarget],
        frame_arms_action: &mut Option<ArmsAction>,
        frame_shot_vfx: &mut Vec<ShotVfxEvent>,
        frame_visuals: &mut ProjectileVisualFrame,
    ) {
        self.gun.set_aiming_down_sights(self.ads_held);
        if reload_pressed {
            let (started, throw_req) = self.gun.begin_reload_with_throw();
            if started {
                *frame_arms_action = Some(ArmsAction::Reload);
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
            if self.loadout.is_some() {
                self.weapon_feel.kick_fire(family);
                self.kick_crosshair_bloom(family);
            }
            let profile = self.gun.effective_firing_profile();
            let spread_deg =
                self.gun.effective_spread_degrees() * f64::from(self.ads_state.spread_multiplier());
            let pellet_count = combat_shot.pellets.len().max(1);
            let mut damage_val = combat_shot.damage.as_ref().copied().unwrap_or(0.0);
            // Apply equipped gear / Badass Rank gun damage bonus + Gunzerking / Decepti0n multipliers
            // and Amp Shield bonus on full-shield shots (lane WD-INT / WD5 / WD6; UNVERIFIED host stand-in).
            let gear_gun_mult = (1.0 + f64::from(self.equipped_gear_stats.gun_damage_bonus)).max(0.1);
            let skill_gun_mult = if self.action_skill.stealth_active() {
                f64::from(self.action_skill.break_deception_on_attack().0)
            } else {
                f64::from(self.action_skill.gun_damage_multiplier())
            };
            damage_val *= gear_gun_mult * skill_gun_mult;
            let (amp_dmg, amp_drain) = eval_amp_shot(
                self.host_shield,
                self.host_max_shield,
                &self.equipped_gear_stats.shield,
            );
            if amp_dmg > 0.0 {
                damage_val += f64::from(amp_dmg);
                if amp_drain > 0.0 {
                    let prev_sh = self.host_shield;
                    self.host_shield = (self.host_shield - amp_drain).max(0.0);
                    self.host_shield_delay_timer = self.host_shield_recharge_delay;
                    self.on_player_shield_damaged(prev_sh);
                }
            }
            let source_id = self.active_weapon_source_id();
            let spawn_rep = self.projectile_world.spawn_shot(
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
                pawn_targets,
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
                // LightBullet / RocketProjectile launched into ProjectileWorld: emit muzzle-exit flash VFX & log shot.
                let muzzle_end = add_v(eye, combat_shot.aim_direction, 75.0);
                frame_shot_vfx.push(ShotVfxEvent {
                    end_point: [muzzle_end[0] as f32, muzzle_end[1] as f32, muzzle_end[2] as f32],
                    hit_normal: None,
                    weapon_family: family,
                    primary_pellet: true,
                });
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
        pawn_targets: &[PawnTarget],
        frame_visuals: &mut ProjectileVisualFrame,
    ) {
        let source_id = self.active_weapon_source_id();
        if !self.projectile_world.is_empty() {
            let rep = self
                .projectile_world
                .step(dt, &self.world, pawn_targets, &mut self.loadout_rng);
            for dh in &rep.direct_hits {
                self.apply_direct_hit(step, dh, source_id, &mut frame_visuals.impacts);
            }
            for sh in &rep.splash_hits {
                self.apply_splash_hit(step, sh, source_id);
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
}
