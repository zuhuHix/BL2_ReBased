//! Clean-room deterministic runtime simulator for cooked UE3 `ParticleSystemTemplate` emitters
//! (`ow_assets::particle`), emitting billboard quads ready for `ow-host`'s GPU VFX renderer.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Replaces per-actor hardcoded VFX stand-ins with a
//! single data-driven Cascade emitter interpreter evaluated directly from cooked `RawDistribution*`
//! lookup tables. Zero `unsafe`, zero `HashMap`, bounded capacities, NaN/Inf-safe (`AGENTS.md`
//! Rules 1, 5, 7, 9).
//!
//! **Verification status (`AGENTS.md` Rule 7):** Emitter stepping, burst timing, and curve
//! evaluation follow `research/particle_system.py` and remain **`UNVERIFIED`** in the running game.

use ow_assets::particle::{CookedEmitterTemplate, ParticleSystemTemplate};

/// Hard upper bound on live simulated cooked particle instances across all active emitters.
pub const MAX_COOKED_PARTICLES: usize = 2048;

/// Hard upper bound on simultaneously active cooked particle system instances.
pub const MAX_COOKED_SYSTEMS: usize = 128;

/// Maximum `dt` accepted by one [`CookedParticleRuntime::step`] call (seconds).
pub const MAX_PARTICLE_STEP_DT_SEC: f32 = 0.25;

/// One rendered camera-facing billboard emitted by a cooked Cascade emitter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CookedParticleQuad {
    pub world_pos_uu: [f32; 3],
    pub size_uu: [f32; 2],
    pub color_rgba: [f32; 4],
    pub age_frac: f32,
}

#[derive(Debug, Clone, Copy)]
struct LiveParticle {
    emitter_slot: u16,
    pos_uu: [f32; 3],
    vel_uu_s: [f32; 3],
    base_size_uu: [f32; 2],
    base_color: [f32; 3],
    base_alpha: f32,
    age_sec: f32,
    lifetime_sec: f32,
    rand_seed: f32,
}

#[derive(Debug, Clone)]
struct ActiveEmitter {
    template: CookedEmitterTemplate,
    origin_uu: [f32; 3],
    elapsed_sec: f32,
    spawn_accum: f32,
    bursts_fired: u64,
    loops_done: i32,
    finished: bool,
}

/// Deterministic, data-driven Cascade particle simulator over [`ParticleSystemTemplate`].
#[derive(Debug, Clone)]
pub struct CookedParticleRuntime {
    emitters: Vec<ActiveEmitter>,
    particles: Vec<LiveParticle>,
    rng_state: u64,
}

impl Default for CookedParticleRuntime {
    fn default() -> Self {
        Self::new(0x9E37_79B9_7F4A_7C15)
    }
}

impl CookedParticleRuntime {
    pub const fn new(seed: u64) -> Self {
        Self {
            emitters: Vec::new(),
            particles: Vec::new(),
            rng_state: if seed == 0 { 1 } else { seed },
        }
    }

    fn next_unit_f32(&mut self) -> f32 {
        // Deterministic splitmix64 step -> [0.0, 1.0]
        self.rng_state = self.rng_state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng_state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        ((z >> 40) as f32) / 16_777_215.0
    }

    /// Spawns all emitters of `template` at `origin_uu`. Returns number of emitters added.
    pub fn spawn_system(&mut self, template: &ParticleSystemTemplate, origin_uu: [f32; 3]) -> usize {
        self.spawn_system_returning_slots(template, origin_uu).len()
    }

    /// Spawns all emitters of `template` at `origin_uu`, returning the allocated emitter slot
    /// indices so attached/moving emitters (e.g. actor antenna beacons) can update their origin
    /// each frame via [`Self::set_emitter_origin`].
    pub fn spawn_system_returning_slots(
        &mut self,
        template: &ParticleSystemTemplate,
        origin_uu: [f32; 3],
    ) -> Vec<usize> {
        if !origin_uu.iter().all(|v| v.is_finite()) {
            return Vec::new();
        }
        let mut slots = Vec::with_capacity(template.emitters.len());
        for em in &template.emitters {
            if self.emitters.len() >= MAX_COOKED_SYSTEMS {
                break;
            }
            let slot = self.emitters.len();
            self.emitters.push(ActiveEmitter {
                template: em.clone(),
                origin_uu,
                elapsed_sec: 0.0,
                spawn_accum: 0.0,
                bursts_fired: 0,
                loops_done: 0,
                finished: false,
            });
            slots.push(slot);
        }
        slots
    }

    /// Updates the world origin (uu) of a previously spawned emitter slot (no-op if out of bounds
    /// or non-finite).
    pub fn set_emitter_origin(&mut self, slot: usize, origin_uu: [f32; 3]) {
        if !origin_uu.iter().all(|v| v.is_finite()) {
            return;
        }
        if let Some(em) = self.emitters.get_mut(slot) {
            em.origin_uu = origin_uu;
        }
    }

    /// Clears all active emitters and live particles (preserving RNG state).
    pub fn clear(&mut self) {
        self.emitters.clear();
        self.particles.clear();
    }

    /// True when neither active emitters nor live cooked particles exist.
    pub fn is_empty(&self) -> bool {
        self.emitters.is_empty() && self.particles.is_empty()
    }

    /// Advances all cooked emitters and live particles by `dt_sec`.
    pub fn step(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        let dt = dt_sec.min(MAX_PARTICLE_STEP_DT_SEC);

        // 1. Spawn new particles from active emitters
        let n_emitters = self.emitters.len();
        for em_idx in 0..n_emitters {
            if self.emitters[em_idx].finished {
                continue;
            }
            let prev_t = self.emitters[em_idx].elapsed_sec;
            let duration = self.emitters[em_idx].template.emitter_duration.max(0.01);
            let mut next_t = prev_t + dt;
            let norm_t = (prev_t / duration).clamp(0.0, 1.0);

            // Continuous spawn rate
            let r_rate = self.next_unit_f32();
            let rate = self.emitters[em_idx]
                .template
                .spawn_rate
                .eval_float(norm_t, r_rate, 0.0)
                .clamp(0.0, 500.0);
            self.emitters[em_idx].spawn_accum += rate * dt;
            let mut to_spawn = self.emitters[em_idx].spawn_accum as usize;
            self.emitters[em_idx].spawn_accum -= to_spawn as f32;

            // Burst list
            let burst_count = self.emitters[em_idx].template.bursts.len().min(64);
            for b_idx in 0..burst_count {
                let bit = 1u64 << b_idx;
                if (self.emitters[em_idx].bursts_fired & bit) != 0 {
                    continue;
                }
                let burst = self.emitters[em_idx].template.bursts[b_idx];
                if prev_t <= burst.time_sec && next_t >= burst.time_sec {
                    self.emitters[em_idx].bursts_fired |= bit;
                    let cnt = if burst.count_low >= 0 && (burst.count_low as u32) < burst.count {
                        let lo = burst.count_low as u32;
                        let u = self.next_unit_f32();
                        lo + ((burst.count - lo) as f32 * u) as u32
                    } else {
                        burst.count
                    };
                    to_spawn = to_spawn.saturating_add(cnt as usize);
                }
            }

            // Emit particles (bounded)
            let room = MAX_COOKED_PARTICLES.saturating_sub(self.particles.len());
            for _ in 0..to_spawn.min(room) {
                let r_life = self.next_unit_f32();
                let r_size = self.next_unit_f32();
                let r_vel = self.next_unit_f32();
                let r_col = self.next_unit_f32();
                let r_alpha = self.next_unit_f32();
                let r_seed = self.next_unit_f32();

                let em = &self.emitters[em_idx];
                let life = em.template.lifetime.eval_float(norm_t, r_life, 1.0).clamp(0.05, 60.0);
                let sz = em.template.initial_size.eval_vec(norm_t, r_size, [16.0, 16.0, 16.0]);
                let vel = em.template.initial_velocity.eval_vec(norm_t, r_vel, [0.0; 3]);
                let col = em.template.initial_color.eval_vec(norm_t, r_col, [1.0, 1.0, 1.0]);
                let alpha = em.template.initial_alpha.eval_float(norm_t, r_alpha, 1.0).clamp(0.0, 1.0);

                self.particles.push(LiveParticle {
                    emitter_slot: em_idx as u16,
                    pos_uu: em.origin_uu,
                    vel_uu_s: vel,
                    base_size_uu: [sz[0].abs().max(0.5), sz[1].abs().max(0.5)],
                    base_color: col,
                    base_alpha: alpha,
                    age_sec: 0.0,
                    lifetime_sec: life,
                    rand_seed: r_seed,
                });
            }

            // Loop / finish check
            if next_t >= duration {
                self.emitters[em_idx].loops_done += 1;
                let loops = self.emitters[em_idx].template.emitter_loops;
                if loops > 0 && self.emitters[em_idx].loops_done >= loops {
                    self.emitters[em_idx].finished = true;
                } else {
                    next_t -= duration;
                    self.emitters[em_idx].bursts_fired = 0;
                }
            }
            self.emitters[em_idx].elapsed_sec = next_t;
        }

        // 2. Integrate live particles
        let emitters_ref = &self.emitters;
        self.particles.retain_mut(|p| {
            p.age_sec += dt;
            if p.age_sec >= p.lifetime_sec {
                return false;
            }
            let frac = (p.age_sec / p.lifetime_sec).clamp(0.0, 1.0);
            if let Some(em) = emitters_ref.get(usize::from(p.emitter_slot)) {
                if let Some(ref accel_dist) = em.template.acceleration {
                    let a = accel_dist.eval_vec(frac, p.rand_seed, [0.0; 3]);
                    p.vel_uu_s[0] += a[0] * dt;
                    p.vel_uu_s[1] += a[1] * dt;
                    p.vel_uu_s[2] += a[2] * dt;
                }
            }
            p.pos_uu[0] += p.vel_uu_s[0] * dt;
            p.pos_uu[1] += p.vel_uu_s[1] * dt;
            p.pos_uu[2] += p.vel_uu_s[2] * dt;
            p.pos_uu.iter().all(|v| v.is_finite())
        });
    }

    /// Evaluates current color-over-life and size-by-life curves into renderable quads.
    pub fn collect_quads(&self, out: &mut Vec<CookedParticleQuad>) {
        out.clear();
        for p in &self.particles {
            let frac = (p.age_sec / p.lifetime_sec).clamp(0.0, 1.0);
            let mut size = p.base_size_uu;
            let mut rgb = p.base_color;
            let mut alpha = p.base_alpha;

            if let Some(em) = self.emitters.get(usize::from(p.emitter_slot)) {
                if let Some(ref sbl) = em.template.size_by_life {
                    let mul = sbl.eval_vec(frac, p.rand_seed, [1.0, 1.0, 1.0]);
                    size[0] = (size[0] * mul[0]).abs().max(0.1);
                    size[1] = (size[1] * mul[1]).abs().max(0.1);
                }
                if let Some(ref col) = em.template.color_over_life {
                    let c = col.eval_vec(frac, p.rand_seed, [1.0, 1.0, 1.0]);
                    rgb = [rgb[0] * c[0], rgb[1] * c[1], rgb[2] * c[2]];
                }
                if let Some(ref aol) = em.template.alpha_over_life {
                    let a = aol.eval_float(frac, p.rand_seed, 1.0);
                    alpha = (alpha * a).clamp(0.0, 1.0);
                }
            }

            out.push(CookedParticleQuad {
                world_pos_uu: p.pos_uu,
                size_uu: size,
                color_rgba: [rgb[0], rgb[1], rgb[2], alpha],
                age_frac: frac,
            });
        }
    }

    pub fn live_particle_count(&self) -> usize {
        self.particles.len()
    }

    pub fn active_emitter_count(&self) -> usize {
        self.emitters.len()
    }
}

/// Hard cap on world-placed cooked Cascade systems attached from one map load, reserving headroom
/// in [`MAX_COOKED_SYSTEMS`] for dynamic combat/actor emitters.
pub const MAX_WORLD_COOKED_SYSTEMS: usize = MAX_COOKED_SYSTEMS / 2;

/// Decodes real cooked `Engine.ParticleSystem` templates across `scene.levels` via
/// [`ow_assets::particle::extract_particle_systems`] and matches them to non-weather placed
/// world emitters discovered by [`crate::ambient_vfx::AmbientVfxState`].
///
/// Snow / blowing-snow weather emitters remain driven camera-locally by `AmbientVfxState` to
/// avoid double-rendering map-wide blizzard sheets (`UNVERIFIED`).
pub fn collect_placed_cooked_systems(
    defs: &ow_defs::DefStore,
    scene: &ow_assets::scene::Scene,
    ambient: &crate::ambient_vfx::AmbientVfxState,
) -> Vec<(ParticleSystemTemplate, [f32; 3])> {
    use crate::ambient_vfx::AmbientEmitterKind;

    if ambient.emitters().is_empty() || scene.levels.is_empty() {
        return Vec::new();
    }

    let mut by_full: ow_core::DetMap<String, ParticleSystemTemplate> = ow_core::DetMap::new();
    let mut by_leaf: ow_core::DetMap<String, ParticleSystemTemplate> = ow_core::DetMap::new();
    for lvl in &scene.levels {
        let pkg = defs.packages().get(lvl.package);
        for tpl in ow_assets::particle::extract_particle_systems(pkg) {
            if tpl.emitters.is_empty() {
                continue;
            }
            let full_key = tpl.path.to_ascii_lowercase();
            let leaf_key = tpl
                .path
                .rsplit(['.', ':'])
                .next()
                .unwrap_or(&tpl.path)
                .to_ascii_lowercase();
            by_full.entry(full_key).or_insert_with(|| tpl.clone());
            by_leaf.entry(leaf_key).or_insert(tpl);
        }
    }
    if by_full.is_empty() {
        return Vec::new();
    }

    let mut placed = Vec::new();
    let mut used_emitters = 0usize;
    for em in ambient.emitters() {
        if matches!(
            em.kind,
            AmbientEmitterKind::Snowfall | AmbientEmitterKind::BlowingSnow
        ) {
            continue;
        }
        if !em.location.iter().all(|v| v.is_finite()) {
            continue;
        }
        let full_key = em.template.to_ascii_lowercase();
        let leaf_key = em
            .template
            .rsplit(['.', ':'])
            .next()
            .unwrap_or(&em.template)
            .to_ascii_lowercase();
        let Some(tpl) = by_full.get(&full_key).or_else(|| by_leaf.get(&leaf_key)) else {
            continue;
        };
        if used_emitters.saturating_add(tpl.emitters.len()) > MAX_WORLD_COOKED_SYSTEMS {
            break;
        }
        used_emitters += tpl.emitters.len();
        placed.push((tpl.clone(), em.location));
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;
    use ow_assets::particle::{BakedDistribution, ParticleBurst};

    #[test]
    fn cooked_particle_runtime_spawns_burst_and_integrates_curves() {
        let mut em = CookedEmitterTemplate::default();
        em.emitter_loops = 1;
        em.spawn_rate = BakedDistribution::constant_float(0.0);
        em.bursts.push(ParticleBurst {
            count: 4,
            count_low: -1,
            time_sec: 0.0,
        });
        em.lifetime = BakedDistribution::constant_float(1.0);
        em.initial_velocity = BakedDistribution::constant_vec3([0.0, 0.0, 100.0]);
        em.alpha_over_life = Some(BakedDistribution {
            width: 1,
            op: 0,
            num_elements: 1,
            chunk_size: 1,
            time_scale: 1.0,
            start_time: 0.0,
            lookup_table: vec![0.0, 1.0, 1.0, 0.0],
        });
        let sys = ParticleSystemTemplate {
            path: "SynthFX.Part_Beacon".to_string(),
            emitters: vec![em],
        };

        let mut rt = CookedParticleRuntime::default();
        let slots = rt.spawn_system_returning_slots(&sys, [10.0, 20.0, 30.0]);
        assert_eq!(slots, vec![0]);
        assert!(!rt.is_empty());
        rt.step(0.25);
        assert_eq!(rt.live_particle_count(), 4);

        let mut quads = Vec::new();
        rt.collect_quads(&mut quads);
        assert_eq!(quads.len(), 4);
        assert!((quads[0].world_pos_uu[2] - 55.0).abs() < 1e-3);
        assert!((quads[0].color_rgba[3] - 0.75).abs() < 1e-3);

        // Moving origin updates emitter position safely and ignores NaN.
        rt.set_emitter_origin(0, [100.0, 200.0, 300.0]);
        rt.set_emitter_origin(0, [f32::NAN, 0.0, 0.0]);

        // Advance past lifetime -> particles expire cleanly
        rt.step(0.25);
        rt.step(0.25);
        rt.step(0.25);
        rt.step(0.10);
        assert_eq!(rt.live_particle_count(), 0);
        rt.clear();
        assert!(rt.is_empty());
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 Glacial_P packages to verify live cooked ParticleSystem extraction & VfxState quad emission"]
    fn real_install_glacial_cooked_particles_decode_and_emit_vfx_quads() {
        let root = std::env::var_os("OPENWILLOW_GAME")
            .or_else(|| std::env::var_os("OW_GAME_DIR"))
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked = root.join("WillowGame").join("CookedPCConsole");
        let glacial_upk = cooked.join("Glacial_P.upk");
        if !glacial_upk.is_file() {
            eprintln!("Skipping real_install_glacial_cooked_particles_decode_and_emit_vfx_quads: {glacial_upk:?} missing");
            return;
        }
        let raw = std::fs::read(&glacial_upk).expect("read Glacial_P.upk");
        let pkg = ow_package::package::Package::from_bytes(
            glacial_upk.clone(),
            "Glacial_P".to_string(),
            &raw,
        )
        .expect("parse Glacial_P.upk");
        let systems = ow_assets::particle::extract_particle_systems(&pkg);
        assert!(
            !systems.is_empty(),
            "Glacial_P.upk must decode at least one cooked ParticleSystem template"
        );
        let mut vfx = crate::vfx::VfxState::new();
        let mut spawned = 0usize;
        for sys in systems.iter().take(8) {
            spawned += vfx.spawn_cooked_particle_system(sys, [0.0, 0.0, 100.0]);
        }
        assert!(spawned > 0, "must spawn at least one cooked emitter into VfxState");
        for _ in 0..8 {
            vfx.step(0.125);
        }
        let (bytes, quads) = crate::vfx::build_vfx_vertices(
            [0.0, -300.0, 100.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            &vfx,
        )
        .expect("build_vfx_vertices");
        eprintln!(
            "Glacial_P cooked ParticleSystems decoded={}, spawned_emitters={}, live_particles={}, gpu_quads={}, bytes={}",
            systems.len(),
            spawned,
            vfx.cooked_particle_count(),
            quads,
            bytes.len(),
        );
        assert!(
            vfx.cooked_particle_count() > 0 && quads > 0 && !bytes.is_empty(),
            "cooked Glacial_P ParticleSystems must simulate and emit non-empty GPU VFX quads"
        );
    }
}
