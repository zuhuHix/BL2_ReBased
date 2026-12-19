//! Comprehensive 6-Weapon-Family x 8-Manufacturer runtime gunplay, projectile, ADS, reload & spread parity test suite.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Wave E Lane WE-10 (Flaw #50).
//!
//! - Default tests run 100% on synthetic fixtures (`AGENTS.md` rule 9) covering all 6 Borderlands 2 weapon families
//!   (`Pistol`, `Smg`, `AssaultRifle`, `Shotgun`, `SniperRifle`, `Launcher`) x 8 manufacturers (`Dahl`, `Hyperion`,
//!   `Jakobs`, `Maliwan`, `Tediore`, `Torgue`, `Vladof`, `Bandit`), verifying live firing through `ProjectileWorld`,
//!   arena range target hits (`400`, `1200`, `2500` uu) without near-muzzle stub hits (`> 75` uu), ammo consumption,
//!   reload refill, ADS FOV/sensitivity/spread tightening, multi-pellet shotgun emission, projectile speeds & gravity
//!   arcs, rocket/gyrojet splash falloff, all 5 elemental channels (`Fire`, `Shock`, `Corrosive`, `Slag`, `Explosive`),
//!   and manufacturer quirks (Dahl ADS burst, Torgue gyrojet explosive splash, Maliwan elemental status/DOT/Slag,
//!   Jakobs semi-auto trigger discipline, Hyperion reverse recoil, Tediore reload throw, Vladof spin-up, Bandit mag).
//! - The `#[ignore]` test (`real_install_all_six_families_fire_ads_and_hit_targets`) reads the user's own installed
//!   `Startup.upk` (via `BL2_GAME_DIR`, `OW_GAME_DIR`, or Steam default paths) and runs every real cooked weapon type
//!   across all 6 families through `ProjectileWorld`, ADS FOV/spread checks, ammo, reload, and range target impacts.
//!   Zero game-derived payloads are stored in this file.
//!
//! Run synthetic suite:
//! `cargo test -p ow-host --test all_weapons_runtime_parity -- --nocapture`
//!
//! Run real-install suite:
//! `cargo test -p ow-host --test all_weapons_runtime_parity -- --ignored --nocapture`

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ow_combat::firing::DOT_PERIOD;
use ow_core::ParityMode;
use ow_core::num::{acos_f64, tan_f64};
use ow_core::rand::GameRng;
use ow_core::units::Rotator;
use ow_host::loadout::WeaponFamily;
use ow_host::movement::collide::{Brush, CollisionWorld};
use ow_host::movement::geom::{V3, dot, is_finite, length};
use ow_host::projectiles::{
    EXPLOSIVE_FALLOFF, MAX_PROJECTILE_SPEED_UU_S, ProjectileKind, ProjectileWorld, TargetStatusTracker, distance_3d,
};
use ow_host::weapon::{
    ADS_IN_DURATION_S, AdsState, DefenseSurface, ElementalType, Gun, PawnTarget, StatusEffectAccumulator,
    WeaponOpticKind, WeaponStats, ads_spread_modifier, infer_weapon_optic_kind,
    zoom_fov_for_sight_and_manufacturer,
};
use ow_host::weapon_firing_data::{
    DamageElement, ManufacturerQuirks, SpinUpSpec, SplashSpec, StatusEffectSpec, TedioreThrowSpec, WeaponFireKind,
    WeaponFiringProfile, WeaponPackageQuery, extract_firing_profile_from_package_objects,
};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::ObjRef;
use ow_package::package::Package;
use ow_package::props::{self, PropEntry, PropValue};
use ow_package::schema::SchemaTyper;

const SIM_DT: f64 = 1.0 / 60.0;
const MUZZLE_ORIGIN: V3 = [0.0, 0.0, 80.0];
const NEAR_MUZZLE_STUB_LIMIT_UU: f64 = 75.0;
const ARENA_RANGES_UU: [f64; 3] = [400.0, 1_200.0, 2_500.0];
const HIP_FOV_DEG: f32 = 90.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Manufacturer {
    Dahl,
    Hyperion,
    Jakobs,
    Maliwan,
    Tediore,
    Torgue,
    Vladof,
    Bandit,
}

impl Manufacturer {
    const ALL: [Manufacturer; 8] = [
        Manufacturer::Dahl,
        Manufacturer::Hyperion,
        Manufacturer::Jakobs,
        Manufacturer::Maliwan,
        Manufacturer::Tediore,
        Manufacturer::Torgue,
        Manufacturer::Vladof,
        Manufacturer::Bandit,
    ];

    const fn name(self) -> &'static str {
        match self {
            Manufacturer::Dahl => "Dahl",
            Manufacturer::Hyperion => "Hyperion",
            Manufacturer::Jakobs => "Jakobs",
            Manufacturer::Maliwan => "Maliwan",
            Manufacturer::Tediore => "Tediore",
            Manufacturer::Torgue => "Torgue",
            Manufacturer::Vladof => "Vladof",
            Manufacturer::Bandit => "Bandit",
        }
    }

    /// Canonical 33 valid Borderlands 2 `(WeaponFamily, Manufacturer)` pairings (28 bullet + 5 launcher).
    fn is_canonical_for(self, family: WeaponFamily) -> bool {
        match family {
            WeaponFamily::Pistol => true,
            WeaponFamily::Smg => matches!(
                self,
                Manufacturer::Bandit
                    | Manufacturer::Dahl
                    | Manufacturer::Hyperion
                    | Manufacturer::Maliwan
                    | Manufacturer::Tediore
            ),
            WeaponFamily::AssaultRifle => matches!(
                self,
                Manufacturer::Bandit
                    | Manufacturer::Dahl
                    | Manufacturer::Jakobs
                    | Manufacturer::Torgue
                    | Manufacturer::Vladof
            ),
            WeaponFamily::Shotgun => matches!(
                self,
                Manufacturer::Bandit
                    | Manufacturer::Hyperion
                    | Manufacturer::Jakobs
                    | Manufacturer::Tediore
                    | Manufacturer::Torgue
            ),
            WeaponFamily::SniperRifle => matches!(
                self,
                Manufacturer::Dahl
                    | Manufacturer::Hyperion
                    | Manufacturer::Jakobs
                    | Manufacturer::Maliwan
                    | Manufacturer::Vladof
            ),
            WeaponFamily::Launcher => matches!(
                self,
                Manufacturer::Bandit
                    | Manufacturer::Maliwan
                    | Manufacturer::Tediore
                    | Manufacturer::Torgue
                    | Manufacturer::Vladof
            ),
            other => panic!("unexpected WeaponFamily: {other:?}"),
        }
    }

    /// Synthetic sight part token matching BL2 sight naming conventions for ADS optic/grade/spread checks.
    fn synthetic_sight_token(self, family: WeaponFamily) -> String {
        let prefix = match family {
            WeaponFamily::Pistol => "Pistol_Sight_",
            WeaponFamily::Smg => "SMG_Sight_",
            WeaponFamily::AssaultRifle => "AR_Sight_",
            WeaponFamily::Shotgun => "SG_Sight_",
            WeaponFamily::SniperRifle => "Sniper_Sight_",
            WeaponFamily::Launcher => "RL_Sight_",
            other => panic!("unexpected WeaponFamily: {other:?}"),
        };
        format!("{prefix}{}", self.name())
    }
}

/// Synthetic weapon fixture holding stats, family, manufacturer, and sight part for runtime verification.
struct SyntheticWeaponCase {
    family: WeaponFamily,
    manufacturer: Manufacturer,
    sight_token: String,
    stats: WeaponStats,
    expected_pellets: usize,
}

fn synth_obj_refs(count: usize) -> Vec<ObjRef> {
    let mut space = ObjectSpace::new();
    let cls = space
        .classes
        .define("Test.SyntheticRangePawn", None, Vec::new())
        .expect("define synthetic pawn class");
    (0..count)
        .map(|i| {
            space
                .alloc(cls, &format!("RangePawn{i}"), None, Origin::Runtime)
                .expect("alloc synthetic pawn")
        })
        .collect()
}

fn box_brush(lo: V3, hi: V3, source: u32) -> Brush {
    let pts = [
        [lo[0], lo[1], lo[2]],
        [hi[0], lo[1], lo[2]],
        [lo[0], hi[1], lo[2]],
        [hi[0], hi[1], lo[2]],
        [lo[0], lo[1], hi[2]],
        [hi[0], lo[1], hi[2]],
        [lo[0], hi[1], hi[2]],
        [hi[0], hi[1], hi[2]],
    ];
    Brush::from_hull(&pts, &[], source).expect("valid synthetic box brush")
}

/// Synthetic shooting-range `CollisionWorld`:
/// - Floor below the shooter (`z in [-40, 0]`) so shots at `z = 80` never clip the floor near the muzzle.
/// - Side walls at `y = +-600`, ceiling at `z = 600`, and a backstop wall at `x = 3200` past the 2,500 uu lane.
fn build_synthetic_range_collision() -> CollisionWorld {
    let brushes = vec![
        // Floor
        box_brush([-400.0, -640.0, -40.0], [3_400.0, 640.0, 0.0], 1),
        // Ceiling
        box_brush([-400.0, -640.0, 560.0], [3_400.0, 640.0, 600.0], 2),
        // Left & right gallery walls
        box_brush([-400.0, -640.0, 0.0], [3_400.0, -600.0, 560.0], 3),
        box_brush([-400.0, 600.0, 0.0], [3_400.0, 640.0, 560.0], 4),
        // Far backstop wall beyond 2,500 uu range
        box_brush([3_200.0, -640.0, 0.0], [3_260.0, 640.0, 560.0], 5),
    ];
    CollisionWorld::new(brushes)
}

/// Computes effective ADS spread multiplier matching `PlayWorld::effective_ads_spread_multiplier`:
/// combines `AdsState::spread_multiplier()` with live-confirmed `ads_spread_modifier(sight)` and the
/// `0.10..=1.0` floor when aiming so precision families strictly tighten and multi-pellet shotguns tighten cleanly.
fn host_effective_ads_spread_multiplier(ads: &AdsState, sight_part: Option<&str>, zoom_spread_scale: f64) -> f64 {
    let base = ads.spread_multiplier();
    let sight_mod = ads_spread_modifier(sight_part);
    let blend = ads.smooth_blend();
    let sight_scale = if sight_mod.is_finite() {
        (1.0 + sight_mod * blend).clamp(0.25, 1.0)
    } else {
        1.0
    };
    let host_mult = f64::from((base * sight_scale).clamp(0.10, 1.0));
    let cooked_scale = if zoom_spread_scale.is_finite() && zoom_spread_scale > 0.0 {
        let b = f64::from(blend);
        (1.0 + (zoom_spread_scale - 1.0) * b).clamp(0.05, 1.0)
    } else {
        1.0
    };
    (host_mult * cooked_scale).clamp(0.05, 1.0)
}

/// Builds a synthetic, deterministic `(WeaponFamily, Manufacturer)` weapon fixture (AGENTS.md rule 9).
fn build_synthetic_weapon_case(family: WeaponFamily, mfr: Manufacturer) -> SyntheticWeaponCase {
    let (base_damage, base_interval, pellets, base_spread, base_clip, base_reload, base_speed, is_rocket) = match family
    {
        WeaponFamily::Pistol => (42.0, 0.16, 1usize, 2.2, 14i32, 1.8, 21_500.0, false),
        WeaponFamily::Smg => (28.0, 0.10, 1usize, 2.8, 28i32, 2.1, 20_000.0, false),
        WeaponFamily::AssaultRifle => (48.0, 0.12, 1usize, 2.4, 30i32, 2.4, 25_000.0, false),
        WeaponFamily::Shotgun => (34.0, 0.55, 8usize, 4.4, 8i32, 2.6, 20_000.0, false),
        WeaponFamily::SniperRifle => (145.0, 0.65, 1usize, 0.9, 8i32, 2.8, 45_000.0, false),
        WeaponFamily::Launcher => (380.0, 1.10, 1usize, 1.6, 5i32, 3.6, 3_600.0, true),
        other => panic!("unexpected WeaponFamily: {other:?}"),
    };

    let mut damage = base_damage;
    let mut fire_interval = base_interval;
    let mut spread_degrees = base_spread;
    let mut clip_size = base_clip;
    let mut reload_time = base_reload;
    let mut speed_uu_s = base_speed;
    let mut auto_burst = 0i32;
    let mut burst_interval = 0.0;
    let mut air_friction = 0.0;
    let mut element = if is_rocket {
        DamageElement::Explosive
    } else {
        DamageElement::Normal
    };
    let mut impact_splash = if is_rocket {
        Some(SplashSpec {
            radius: 300.0,
            damage_scale: 1.0,
            full_damage: false,
            falloff: EXPLOSIVE_FALLOFF,
            momentum: 12_000.0,
            element: DamageElement::Explosive,
        })
    } else {
        None
    };
    let mut status: Option<StatusEffectSpec> = None;
    let mut spin_up = SpinUpSpec::default();
    let mut quirks = ManufacturerQuirks::for_manufacturer_name(mfr.name());
    let mut zoomed_recoil_anim_scale = 0.1;

    match mfr {
        Manufacturer::Dahl => {
            if matches!(family, WeaponFamily::Pistol | WeaponFamily::SniperRifle) {
                auto_burst = 1;
            }
            quirks.dahl_ads_burst_count = if family == WeaponFamily::Pistol { 2 } else { 3 };
            burst_interval = 0.28;
            spread_degrees *= 0.85;
        }
        Manufacturer::Hyperion => {
            speed_uu_s *= 1.6;
            quirks.hyperion_reverse_recoil = true;
        }
        Manufacturer::Jakobs => {
            damage *= 1.35;
            speed_uu_s *= 1.3;
            auto_burst = 1;
            quirks.jakobs_semi_auto = true;
            element = DamageElement::Normal;
        }
        Manufacturer::Maliwan => {
            element = match family {
                WeaponFamily::Pistol => DamageElement::Fire,
                WeaponFamily::Smg => DamageElement::Shock,
                WeaponFamily::SniperRifle => DamageElement::Corrosive,
                WeaponFamily::Launcher => DamageElement::Slag,
                _ => DamageElement::Fire,
            };
            status = Some(StatusEffectSpec {
                element,
                dps: if element == DamageElement::Slag { 0.0 } else { 24.0 },
                duration_s: if element == DamageElement::Slag { 8.0 } else { 5.0 },
                base_chance: 0.25,
            });
            zoomed_recoil_anim_scale = 0.9;
            match family {
                WeaponFamily::Pistol => {
                    speed_uu_s = 12_000.0;
                    impact_splash = Some(SplashSpec {
                        radius: 106.0,
                        damage_scale: 0.8,
                        full_damage: true,
                        falloff: EXPLOSIVE_FALLOFF,
                        momentum: 1_000.0,
                        element,
                    });
                }
                WeaponFamily::SniperRifle => {
                    impact_splash = Some(SplashSpec {
                        radius: 170.0,
                        damage_scale: 0.5,
                        full_damage: true,
                        falloff: EXPLOSIVE_FALLOFF,
                        momentum: 1_000.0,
                        element,
                    });
                }
                WeaponFamily::Launcher => {
                    impact_splash = Some(SplashSpec {
                        radius: 320.0,
                        damage_scale: 1.0,
                        full_damage: false,
                        falloff: EXPLOSIVE_FALLOFF,
                        momentum: 12_000.0,
                        element,
                    });
                }
                _ => {}
            }
        }
        Manufacturer::Tediore => {
            reload_time *= 0.7;
            quirks.tediore_reload_throw = TedioreThrowSpec {
                enabled: true,
                speed: match family {
                    WeaponFamily::Launcher => 900.0,
                    WeaponFamily::Shotgun => 2_000.0,
                    _ => 2_700.0,
                },
                gravity_scale: match family {
                    WeaponFamily::Launcher => 0.1,
                    WeaponFamily::Pistol => 0.85,
                    _ => 0.9,
                },
                splash_radius: match family {
                    WeaponFamily::Launcher => 360.0,
                    WeaponFamily::Shotgun => 200.0,
                    WeaponFamily::Smg => 160.0,
                    _ => 120.0,
                },
                direct_fraction: 0.5,
                splash_fraction: 0.5,
                upward_velocity_bonus: match family {
                    WeaponFamily::Shotgun => 400.0,
                    WeaponFamily::Launcher => 0.0,
                    _ => 170.0,
                },
                full_damage: family == WeaponFamily::Smg,
            };
        }
        Manufacturer::Torgue => {
            element = DamageElement::Explosive;
            damage *= 1.2;
            if is_rocket {
                impact_splash = Some(SplashSpec {
                    radius: 340.0,
                    damage_scale: 1.0,
                    full_damage: false,
                    falloff: EXPLOSIVE_FALLOFF,
                    momentum: 15_000.0,
                    element: DamageElement::Explosive,
                });
            } else {
                let (gyro_speed, gyro_fric, splash_r) = match family {
                    WeaponFamily::Pistol => (800.0, -8.0, 90.0),
                    WeaponFamily::AssaultRifle => (1_000.0, -10.0, 100.0),
                    WeaponFamily::Shotgun => (600.0, -6.0, 90.0),
                    _ => (900.0, -8.0, 95.0),
                };
                speed_uu_s = gyro_speed;
                air_friction = gyro_fric;
                impact_splash = Some(SplashSpec {
                    radius: splash_r,
                    damage_scale: 0.85,
                    full_damage: false,
                    falloff: EXPLOSIVE_FALLOFF,
                    momentum: 4_000.0,
                    element: DamageElement::Explosive,
                });
            }
        }
        Manufacturer::Vladof => {
            fire_interval *= 0.75;
            if family == WeaponFamily::AssaultRifle {
                spin_up = SpinUpSpec {
                    spins_up_to_full_rate: true,
                    start_multiplier: 2.0,
                    spin_up_duration: 1.0,
                    spin_down_duration: 0.5,
                };
            }
        }
        Manufacturer::Bandit => {
            clip_size = (clip_size * 2).max(10);
            reload_time *= 1.25;
        }
    }

    let mut profile = WeaponFiringProfile::default_hitscan();
    profile.fire_kind = if is_rocket {
        WeaponFireKind::RocketProjectile
    } else {
        WeaponFireKind::LightBullet
    };
    profile.speed_uu_s = speed_uu_s;
    profile.air_friction = air_friction;
    profile.gravity_scale = 0.0;
    profile.max_range_uu = 100_000.0;
    profile.max_lifetime_s = 6.0;
    profile.spin_up = spin_up;
    profile.impact_splash = impact_splash;
    profile.status = status;
    profile.quirks = quirks;
    profile.element = element;
    profile.zoomed_recoil_anim_scale = zoomed_recoil_anim_scale;

    let mut stats = WeaponStats::new(damage, fire_interval, Some(pellets as f64), Some(100_000.0));
    stats.automatic_burst_count = auto_burst;
    stats.burst_interval = burst_interval;
    stats.spread_degrees = spread_degrees;
    stats.clip_size = Some(clip_size);
    stats.shot_cost = 1;
    stats.reload_time = Some(reload_time);
    stats.initial_clip = Some(clip_size);
    stats.initial_total_ammo = Some(clip_size * 6);
    stats.firing_profile = profile;

    SyntheticWeaponCase {
        family,
        manufacturer: mfr,
        sight_token: mfr.synthetic_sight_token(family),
        stats,
        expected_pellets: pellets,
    }
}

struct ShotFlightOutcome {
    direct_target_hits: usize,
    splash_target_hits: usize,
    explosions_count: usize,
    total_target_damage: f64,
    min_hit_distance_uu: f64,
    direct_elements: Vec<DamageElement>,
    splash_elements: Vec<DamageElement>,
    ticks_to_resolve: usize,
}

/// Spawns one shot through `ProjectileWorld` toward `target_pawn` and advances simulation until all projectiles clear.
#[allow(clippy::too_many_arguments)]
fn fire_and_simulate_to_impact(
    profile: &WeaponFiringProfile,
    pellet_count: usize,
    spread_degrees: f64,
    damage_per_pellet: f64,
    shooter_pawn: ObjRef,
    target_pawn: ObjRef,
    collision: &CollisionWorld,
    targets: &[PawnTarget],
    rng: &mut GameRng,
) -> ShotFlightOutcome {
    let mut pw = ProjectileWorld::new();
    let mut pat_idx = 0;
    let spawn_rep = pw.spawn_shot(
        profile,
        MUZZLE_ORIGIN,
        Rotator::default(),
        pellet_count,
        spread_degrees,
        damage_per_pellet,
        Some(shooter_pawn),
        &mut pat_idx,
        rng,
        collision,
        targets,
    );
    assert_eq!(
        spawn_rep.pellet_directions.len(),
        pellet_count,
        "expected exactly {pellet_count} pellet directions"
    );
    for dir in &spawn_rep.pellet_directions {
        assert!(is_finite(*dir), "pellet direction must be finite: {dir:?}");
        let len = length(*dir);
        assert!(
            (len - 1.0).abs() < 1e-5,
            "pellet direction must be unit-length, got {len:?}"
        );
    }

    let mut direct_target_hits = 0usize;
    let mut splash_target_hits = 0usize;
    let mut explosions_count = 0usize;
    let mut total_target_damage = 0.0_f64;
    let mut min_hit_distance_uu = f64::INFINITY;
    let mut direct_elements = Vec::new();
    let mut splash_elements = Vec::new();
    let mut ticks_to_resolve = 0usize;

    // Handle any immediate hits if a profile were InstantHit/Beam.
    for ih in &spawn_rep.instant_hits {
        if let Some(dh) = &ih.direct_hit {
            let d = distance_3d(MUZZLE_ORIGIN, dh.point);
            min_hit_distance_uu = min_hit_distance_uu.min(d);
            assert_ne!(dh.target, Some(shooter_pawn), "shooter must never hit self");
            if dh.target == Some(target_pawn) {
                direct_target_hits += 1;
                total_target_damage += dh.damage;
                direct_elements.push(dh.element);
            }
        }
        for sh in &ih.splash_hits {
            assert_ne!(sh.target, shooter_pawn, "shooter must never self-splash");
            if sh.target == target_pawn {
                splash_target_hits += 1;
                total_target_damage += sh.damage;
                splash_elements.push(sh.element);
            }
        }
        if let Some(ex) = ih.explosion_vfx {
            let d = distance_3d(MUZZLE_ORIGIN, ex.origin);
            min_hit_distance_uu = min_hit_distance_uu.min(d);
            explosions_count += 1;
        }
    }

    for tick in 1..=360usize {
        if pw.is_empty() {
            break;
        }
        ticks_to_resolve = tick;
        let step_rep = pw.step(SIM_DT, collision, targets, rng);
        for dh in step_rep.direct_hits {
            assert!(is_finite(dh.point), "direct hit point must be finite");
            assert!(
                dh.damage.is_finite() && dh.damage > 0.0,
                "direct hit damage must be positive & finite, got {:?}",
                dh.damage
            );
            assert_ne!(dh.target, Some(shooter_pawn), "owner pawn must never be hit near muzzle");
            let d = distance_3d(MUZZLE_ORIGIN, dh.point);
            min_hit_distance_uu = min_hit_distance_uu.min(d);
            if dh.target == Some(target_pawn) {
                direct_target_hits += 1;
                total_target_damage += dh.damage;
                direct_elements.push(dh.element);
            }
        }
        for sh in step_rep.splash_hits {
            assert!(
                sh.damage.is_finite() && sh.damage > 0.0,
                "splash hit damage must be positive & finite, got {:?}",
                sh.damage
            );
            assert_ne!(sh.target, shooter_pawn, "owner pawn must never be self-splashed");
            if sh.target == target_pawn {
                splash_target_hits += 1;
                total_target_damage += sh.damage;
                splash_elements.push(sh.element);
            }
        }
        for ex in step_rep.explosions {
            assert!(is_finite(ex.origin), "explosion origin must be finite");
            assert!(ex.radius.is_finite() && ex.radius > 0.0, "explosion radius must be positive");
            let d = distance_3d(MUZZLE_ORIGIN, ex.origin);
            min_hit_distance_uu = min_hit_distance_uu.min(d);
            explosions_count += 1;
        }
    }

    ShotFlightOutcome {
        direct_target_hits,
        splash_target_hits,
        explosions_count,
        total_target_damage,
        min_hit_distance_uu,
        direct_elements,
        splash_elements,
        ticks_to_resolve,
    }
}

/// Angle in degrees between unit direction `dir` and `+X` aim forward `[1, 0, 0]`, using `ow_core::num::acos_f64` (N3).
fn deviation_deg_from_forward(dir: V3) -> f64 {
    let cos_theta = dot(dir, [1.0, 0.0, 0.0]).clamp(-1.0, 1.0);
    acos_f64(cos_theta).to_degrees()
}

// ===============================================================================================================
// 1. Always-Run Synthetic Matrix Tests (default `cargo test`)
// ===============================================================================================================

#[test]
fn synthetic_all_33_valid_family_manufacturer_matrix_fires_hits_ammo_and_reloads() {
    let collision = build_synthetic_range_collision();
    let refs = synth_obj_refs(2);
    let (shooter_pawn, target_pawn) = (refs[0], refs[1]);
    let shooter_target = PawnTarget::cylinder(shooter_pawn, [0.0, 0.0, 60.0], 42.0, 60.0);

    let mut families_tested: BTreeSet<WeaponFamily> = BTreeSet::new();
    let mut manufacturers_tested: BTreeSet<Manufacturer> = BTreeSet::new();
    let mut pairs_tested = 0usize;
    let mut range_firings = 0usize;

    for (pair_idx, family) in WeaponFamily::ALL.iter().copied().enumerate() {
        for (mfr_idx, mfr) in Manufacturer::ALL.iter().copied().enumerate() {
            if !mfr.is_canonical_for(family) {
                continue;
            }
            families_tested.insert(family);
            manufacturers_tested.insert(mfr);
            pairs_tested += 1;

            let case = build_synthetic_weapon_case(family, mfr);
            assert_eq!(case.family, family);
            assert_eq!(case.manufacturer, mfr);
            let clip_size = case.stats.clip_size.expect("synthetic weapon must configure clip_size");
            let shot_cost = case.stats.shot_cost;
            let mut gun = Gun::new(Ok(case.stats.clone()));
            let init_ammo = gun.ammo().expect("gun must track ammo");
            assert_eq!(init_ammo.clip_size, clip_size);
            assert_eq!(init_ammo.in_clip, clip_size);
            assert!(init_ammo.has_active_ammo());
            assert!(init_ammo.has_spare_ammo());

            // Configure ADS for aimed shooting across all 3 arena ranges (400 / 1200 / 2500 uu).
            let mut ads = AdsState::new(family);
            let zoom_fov =
                zoom_fov_for_sight_and_manufacturer(family, Some(mfr.name()), Some(case.sight_token.as_str()));
            ads.set_zoom_fov_deg(zoom_fov);
            ads.set_aiming(true);
            ads.step(0.25);
            let ads_spread = case.stats.spread_degrees
                * host_effective_ads_spread_multiplier(
                    &ads,
                    Some(case.sight_token.as_str()),
                    case.stats.firing_profile.zoom_spread_scale,
                );

            let mut rng = GameRng::from_world_seed(
                ((pair_idx as u64) + 1) * 1_009 + ((mfr_idx as u64) + 1) * 97,
                ParityMode::Off,
            );
            let mut step_counter = 0u64;
            let mut expected_in_clip = clip_size;

            for &range_uu in &ARENA_RANGES_UU {
                let target = PawnTarget::cylinder(target_pawn, [range_uu, 0.0, 60.0], 36.0, 64.0);
                let targets = [shooter_target.clone(), target];

                // Step Gun::step_combat to advance trigger cooldown and consume exact shot_cost ammo.
                // Release between pulls so semi-auto Jakobs and Dahl weapons are ready for each range shot.
                if step_counter > 0 {
                    for _ in 0..80 {
                        step_counter += 1;
                        let _ = gun.step_combat(
                            &collision,
                            &targets,
                            &mut rng,
                            false,
                            MUZZLE_ORIGIN,
                            Rotator::default(),
                            SIM_DT,
                            step_counter,
                        );
                    }
                }

                step_counter += 1;
                let combat_shot = gun
                    .step_combat(
                        &collision,
                        &targets,
                        &mut rng,
                        true,
                        MUZZLE_ORIGIN,
                        Rotator::default(),
                        SIM_DT,
                        step_counter,
                    )
                    .unwrap_or_else(|| {
                        panic!(
                            "{} {} failed to fire at range {range_uu:?}",
                            family.label(),
                            mfr.name()
                        )
                    });
                assert_eq!(
                    combat_shot.ammo_spent, shot_cost,
                    "{} {} ammo_spent mismatch",
                    family.label(),
                    mfr.name()
                );
                expected_in_clip -= shot_cost;
                let ammo_after = gun.ammo().expect("ammo present");
                assert_eq!(
                    ammo_after.in_clip, expected_in_clip,
                    "{} {} in_clip after shot at {range_uu:?} uu",
                    family.label(),
                    mfr.name()
                );
                assert_eq!(
                    combat_shot.pellets.len(),
                    case.expected_pellets,
                    "{} {} pellet count mismatch in Gun::step_combat",
                    family.label(),
                    mfr.name()
                );

                // Fire through live ProjectileWorld and verify target impact without near-muzzle stub hits.
                let profile = gun.effective_firing_profile();
                let dmg_per_pellet = gun.effective_damage().expect("positive synthetic damage");
                let outcome = fire_and_simulate_to_impact(
                    &profile,
                    case.expected_pellets,
                    ads_spread,
                    dmg_per_pellet,
                    shooter_pawn,
                    target_pawn,
                    &collision,
                    &targets,
                    &mut rng,
                );

                assert!(
                    outcome.min_hit_distance_uu.is_finite()
                        && outcome.min_hit_distance_uu > NEAR_MUZZLE_STUB_LIMIT_UU,
                    "{} {} premature near-muzzle stub hit at range {range_uu:?} uu: min_dist={:?}",
                    family.label(),
                    mfr.name(),
                    outcome.min_hit_distance_uu
                );
                assert!(
                    outcome.total_target_damage.is_finite() && outcome.total_target_damage > 0.0,
                    "{} {} dealt no damage at range {range_uu:?} uu (ticks={})",
                    family.label(),
                    mfr.name(),
                    outcome.ticks_to_resolve
                );
                match profile.fire_kind {
                    WeaponFireKind::LightBullet => {
                        assert!(
                            outcome.direct_target_hits >= 1,
                            "{} {} LightBullet expected >= 1 direct target hit at {range_uu:?} uu",
                            family.label(),
                            mfr.name()
                        );
                        assert!(
                            outcome.direct_elements.iter().all(|&e| e == profile.element),
                            "{} {} direct hit element mismatch: {:?}",
                            family.label(),
                            mfr.name(),
                            outcome.direct_elements
                        );
                        if let Some(sp) = profile.impact_splash {
                            assert!(
                                outcome.explosions_count >= 1 && outcome.splash_target_hits >= 1,
                                "{} {} splash LightBullet expected explosion + splash hit at {range_uu:?} uu",
                                family.label(),
                                mfr.name()
                            );
                            assert!(
                                outcome.splash_elements.iter().all(|&e| e == sp.element),
                                "{} {} splash element mismatch: {:?}",
                                family.label(),
                                mfr.name(),
                                outcome.splash_elements
                            );
                        }
                    }
                    WeaponFireKind::RocketProjectile => {
                        assert!(
                            outcome.explosions_count >= 1 && outcome.splash_target_hits >= 1,
                            "{} {} Rocket expected explosion + splash hit at {range_uu:?} uu",
                            family.label(),
                            mfr.name()
                        );
                        let expected_splash_elem = profile
                            .impact_splash
                            .map_or(profile.element, |sp| sp.element);
                        assert!(
                            outcome.splash_elements.iter().all(|&e| e == expected_splash_elem),
                            "{} {} rocket splash element mismatch: {:?}",
                            family.label(),
                            mfr.name(),
                            outcome.splash_elements
                        );
                    }
                    other => panic!("unexpected fire kind {other:?}"),
                }
                range_firings += 1;
            }

            // Reload back to full clip and confirm Tediore throw request when reloading with rounds remaining.
            let (started, throw_req) = gun.begin_reload_with_throw();
            assert!(
                started && gun.is_reloading(),
                "{} {} reload must start when magazine is below clip_size",
                family.label(),
                mfr.name()
            );
            if mfr == Manufacturer::Tediore {
                let req = throw_req.expect("Tediore reload with remaining clip must emit throw request");
                assert_eq!(req.rounds_left, expected_in_clip);
                assert!(req.card_damage > 0.0 && req.card_damage.is_finite());
            } else {
                assert!(
                    throw_req.is_none(),
                    "{} {} non-Tediore must not emit Tediore throw request",
                    family.label(),
                    mfr.name()
                );
            }

            let max_reload_ticks = ((case.stats.reload_time.unwrap_or(2.5) / SIM_DT) as usize) + 30;
            for _ in 0..max_reload_ticks {
                step_counter += 1;
                let _ = gun.step_combat(
                    &collision,
                    &[],
                    &mut rng,
                    false,
                    MUZZLE_ORIGIN,
                    Rotator::default(),
                    SIM_DT,
                    step_counter,
                );
                if !gun.is_reloading() {
                    break;
                }
            }
            assert!(
                !gun.is_reloading(),
                "{} {} reload failed to complete within budget",
                family.label(),
                mfr.name()
            );
            let reloaded_ammo = gun.ammo().expect("ammo present after reload");
            assert_eq!(
                reloaded_ammo.in_clip, clip_size,
                "{} {} reload must restore full clip ({clip_size}), got {}",
                family.label(),
                mfr.name(),
                reloaded_ammo.in_clip
            );
        }
    }

    assert_eq!(families_tested.len(), 6, "all 6 weapon families must be tested");
    assert_eq!(manufacturers_tested.len(), 8, "all 8 manufacturers must be tested");
    assert_eq!(pairs_tested, 33, "expected all 33 canonical BL2 family x manufacturer pairs");
    assert_eq!(range_firings, 99, "expected 33 pairs x 3 ranges = 99 range firings");
}

#[test]
fn synthetic_all_48_family_x_manufacturer_ads_fov_sensitivity_and_spread_parity() {
    let collision = build_synthetic_range_collision();
    let mut combinations_checked = 0usize;

    for (f_idx, family) in WeaponFamily::ALL.iter().copied().enumerate() {
        for (m_idx, mfr) in Manufacturer::ALL.iter().copied().enumerate() {
            combinations_checked += 1;
            let sight_token = mfr.synthetic_sight_token(family);

            // 1. ADS FOV strictly narrows vs hipfire (at 90 deg and 110 deg) and sensitivity scales cleanly.
            for sight_opt in [None, Some(sight_token.as_str())] {
                let zoom_fov = zoom_fov_for_sight_and_manufacturer(family, Some(mfr.name()), sight_opt);
                let optic = infer_weapon_optic_kind(family, sight_opt);
                let mut ads = AdsState::new(family);
                ads.set_weapon_family_and_optic(family, optic);
                ads.set_zoom_fov_deg(zoom_fov);
                ads.set_manufacturer_recoil_scale(Some(mfr.name()));

                // Hipfire baseline.
                let hip_fov = ads.effective_fov_deg(HIP_FOV_DEG);
                assert!(
                    (hip_fov - HIP_FOV_DEG).abs() < 1e-4,
                    "hip FOV must equal base {HIP_FOV_DEG:?}, got {hip_fov:?}"
                );
                assert!((ads.fov_sensitivity_scale(f64::from(HIP_FOV_DEG)) - 1.0).abs() < 1e-6);
                assert!((ads.spread_multiplier() - 1.0).abs() < 1e-6);
                assert!((ads.recoil_multiplier() - 1.0).abs() < 1e-6);

                // Full ADS transition (> ADS_IN_DURATION_S = 0.20 s).
                ads.set_aiming(true);
                ads.step(ADS_IN_DURATION_S + 0.05);
                assert!((ads.blend - 1.0).abs() < 1e-6);

                for base_fov in [HIP_FOV_DEG, 110.0_f32] {
                    let ads_fov = ads.effective_fov_deg(base_fov);
                    assert!(
                        ads_fov < base_fov && ads_fov > 5.0 && ads_fov.is_finite(),
                        "{} {} sight={sight_opt:?} must narrow FOV below {base_fov:?}, got {ads_fov:?}",
                        family.label(),
                        mfr.name()
                    );
                    let ads_sens = ads.fov_sensitivity_scale(f64::from(base_fov));
                    let expected_sens = (tan_f64(f64::from(ads_fov).to_radians() * 0.5)
                        / tan_f64(f64::from(base_fov).to_radians() * 0.5))
                    .clamp(0.05, 1.0);
                    assert!(
                        ads_sens < 1.0 && ads_sens >= 0.05 && (ads_sens - expected_sens).abs() < 1e-5,
                        "{} {} sight={sight_opt:?} sensitivity mismatch: got {ads_sens:?}, expected {expected_sens:?}",
                        family.label(),
                        mfr.name()
                    );
                }

                assert!(ads.zoom_magnification(HIP_FOV_DEG) > 1.0);
                assert!((ads.accuracy_pool_scale() - 0.0).abs() < 1e-6);
                assert!(ads_spread_modifier(sight_opt) <= 0.0);

                // Maliwan retains 0.9 zoomed recoil animation scale; other brands damp to 0.1.
                let expected_recoil = if mfr == Manufacturer::Maliwan { 0.9 } else { 0.1 };
                assert!(
                    (ads.recoil_multiplier() - expected_recoil).abs() < 1e-5,
                    "{} {} ADS recoil multiplier expected {expected_recoil:?}, got {:?}",
                    family.label(),
                    mfr.name(),
                    ads.recoil_multiplier()
                );

                // Sighted scopes hide viewmodel at full ADS; iron/reflex sights keep viewmodel visible.
                if optic == WeaponOpticKind::MagnifyingScope {
                    assert!(ads.should_hide_viewmodel());
                } else {
                    assert!(!ads.should_hide_viewmodel());
                }
            }

            // 2. ADS spread strictly tightens vs hipfire for precision families, while Shotguns preserve all pellets.
            let case = build_synthetic_weapon_case(family, mfr);
            let mut ads = AdsState::new(family);
            ads.set_zoom_fov_deg(zoom_fov_for_sight_and_manufacturer(
                family,
                Some(mfr.name()),
                Some(case.sight_token.as_str()),
            ));
            ads.set_aiming(true);
            ads.step(0.25);

            let hip_spread = case.stats.spread_degrees;
            let ads_spread = hip_spread
                * host_effective_ads_spread_multiplier(
                    &ads,
                    Some(case.sight_token.as_str()),
                    case.stats.firing_profile.zoom_spread_scale,
                );
            assert!(
                ads_spread < hip_spread && ads_spread > 0.0,
                "{} {} ADS spread ({ads_spread:?}) must strictly tighten vs hipfire ({hip_spread:?})",
                family.label(),
                mfr.name()
            );

            // AccuracyPool cone offset vanishes at full ADS (zoom_effect = 1.0) vs non-zero at hipfire (0.0).
            let mut gun = Gun::new(Ok(case.stats.clone()));
            gun.set_aiming_down_sights(false);
            let hip_pool_off = gun.accuracy_pool_offset(0.75, 0.25);
            assert!(
                hip_pool_off.pitch.abs() + hip_pool_off.yaw.abs() > 1.0,
                "hip accuracy pool offset should be non-zero"
            );
            gun.set_aiming_down_sights(true);
            let ads_pool_off = gun.accuracy_pool_offset(0.75, 0.25);
            assert!(
                ads_pool_off.pitch.abs() < 1e-9 && ads_pool_off.yaw.abs() < 1e-9,
                "full-ADS accuracy pool offset must vanish, got {ads_pool_off:?}"
            );

            let seed = ((f_idx as u64) + 1) * 4_099 + ((m_idx as u64) + 1) * 131;
            let mut rng_hip = GameRng::from_world_seed(seed, ParityMode::Off);
            let mut rng_ads = GameRng::from_world_seed(seed, ParityMode::Off);
            let mut pw_hip = ProjectileWorld::new();
            let mut pw_ads = ProjectileWorld::new();
            let mut pat_hip = 0;
            let mut pat_ads = 0;

            let sample_shots = if family == WeaponFamily::Shotgun { 8usize } else { 32usize };
            let mut hip_angle_sum = 0.0_f64;
            let mut ads_angle_sum = 0.0_f64;
            let mut hip_angle_max = 0.0_f64;
            let mut ads_angle_max = 0.0_f64;
            let mut total_pellets_hip = 0usize;
            let mut total_pellets_ads = 0usize;

            for _ in 0..sample_shots {
                let rep_hip = pw_hip.spawn_shot(
                    &case.stats.firing_profile,
                    MUZZLE_ORIGIN,
                    Rotator::default(),
                    case.expected_pellets,
                    hip_spread,
                    case.stats.damage,
                    None,
                    &mut pat_hip,
                    &mut rng_hip,
                    &collision,
                    &[],
                );
                let rep_ads = pw_ads.spawn_shot(
                    &case.stats.firing_profile,
                    MUZZLE_ORIGIN,
                    Rotator::default(),
                    case.expected_pellets,
                    ads_spread,
                    case.stats.damage,
                    None,
                    &mut pat_ads,
                    &mut rng_ads,
                    &collision,
                    &[],
                );

                assert_eq!(rep_hip.pellet_directions.len(), case.expected_pellets);
                assert_eq!(rep_ads.pellet_directions.len(), case.expected_pellets);
                assert_eq!(rep_hip.spawned_ids.len(), case.expected_pellets);
                assert_eq!(rep_ads.spawned_ids.len(), case.expected_pellets);

                for d in &rep_hip.pellet_directions {
                    let a = deviation_deg_from_forward(*d);
                    hip_angle_sum += a;
                    hip_angle_max = hip_angle_max.max(a);
                    total_pellets_hip += 1;
                }
                for d in &rep_ads.pellet_directions {
                    let a = deviation_deg_from_forward(*d);
                    ads_angle_sum += a;
                    ads_angle_max = ads_angle_max.max(a);
                    total_pellets_ads += 1;
                }
                pw_hip.clear();
                pw_ads.clear();
            }

            let hip_mean = hip_angle_sum / (total_pellets_hip as f64);
            let ads_mean = ads_angle_sum / (total_pellets_ads as f64);
            assert!(
                ads_mean < hip_mean && ads_angle_max < hip_angle_max,
                "{} {} measured ADS cone must strictly tighten: ads_mean={ads_mean:?} hip_mean={hip_mean:?}, ads_max={ads_angle_max:?} hip_max={hip_angle_max:?}",
                family.label(),
                mfr.name()
            );
        }
    }

    // Explicit multi-pellet shotgun verification for 8, 12, and 18 pellet configurations in both hipfire and ADS.
    for pellet_count in [8usize, 12usize, 18usize] {
        let mut case = build_synthetic_weapon_case(WeaponFamily::Shotgun, Manufacturer::Jakobs);
        case.stats.projectiles = Some(pellet_count as f64);
        let mut pw = ProjectileWorld::new();
        let mut rng = GameRng::from_world_seed(777 + pellet_count as u64, ParityMode::Off);
        let mut pat = 0;

        let hip_rep = pw.spawn_shot(
            &case.stats.firing_profile,
            MUZZLE_ORIGIN,
            Rotator::default(),
            pellet_count,
            5.0,
            25.0,
            None,
            &mut pat,
            &mut rng,
            &collision,
            &[],
        );
        assert_eq!(hip_rep.pellet_directions.len(), pellet_count);
        assert_eq!(hip_rep.spawned_ids.len(), pellet_count);
        pw.clear();

        let ads_rep = pw.spawn_shot(
            &case.stats.firing_profile,
            MUZZLE_ORIGIN,
            Rotator::default(),
            pellet_count,
            0.5,
            25.0,
            None,
            &mut pat,
            &mut rng,
            &collision,
            &[],
        );
        assert_eq!(ads_rep.pellet_directions.len(), pellet_count);
        assert_eq!(ads_rep.spawned_ids.len(), pellet_count);
    }

    assert_eq!(combinations_checked, 48, "all 6 x 8 = 48 combinations must be verified");
}

#[test]
fn synthetic_projectile_speed_gravity_arcs_splash_and_all_five_elements() {
    let collision = build_synthetic_range_collision();
    let refs = synth_obj_refs(4);
    let (shooter_pawn, primary_pawn, nearby_pawn, distant_pawn) = (refs[0], refs[1], refs[2], refs[3]);

    // 1. LightBullet flat flight speed & exact range hits across 400 / 1200 / 2500 uu.
    {
        let mut bullet_prof = WeaponFiringProfile::default_hitscan();
        bullet_prof.fire_kind = WeaponFireKind::LightBullet;
        bullet_prof.speed_uu_s = 24_000.0;
        bullet_prof.gravity_scale = 0.0;
        bullet_prof.max_lifetime_s = 5.0;

        let mut rng = GameRng::from_world_seed(101, ParityMode::Off);
        for &range_uu in &ARENA_RANGES_UU {
            let targets = [
                PawnTarget::cylinder(shooter_pawn, [0.0, 0.0, 60.0], 42.0, 60.0),
                PawnTarget::cylinder(primary_pawn, [range_uu, 0.0, 60.0], 30.0, 60.0),
            ];
            let outcome = fire_and_simulate_to_impact(
                &bullet_prof,
                1,
                0.0,
                60.0,
                shooter_pawn,
                primary_pawn,
                &collision,
                &targets,
                &mut rng,
            );
            assert_eq!(outcome.direct_target_hits, 1);
            assert!((outcome.total_target_damage - 60.0).abs() < 1e-6);
            assert!(outcome.min_hit_distance_uu > NEAR_MUZZLE_STUB_LIMIT_UU);
            // Distance to cylinder face is range_uu - 30.0; verify hit landed near target face.
            assert!(
                (outcome.min_hit_distance_uu - (range_uu - 30.0)).abs() < 5.0,
                "expected hit near {:?} uu, got {:?}",
                range_uu - 30.0,
                outcome.min_hit_distance_uu
            );
        }
    }

    // 2. Gravity arcs: flat rocket stays level, PHYS_Falling projectile drops by 0.5*g*t^2,
    //    arcing LightBullet (Acceleration.Z = -1300) drops by 0.5*1300*t^2, and Tediore throw arcs upward then falls.
    {
        let empty_col = CollisionWorld::new(Vec::new());
        let mut pw = ProjectileWorld::new();
        let mut rng = GameRng::from_world_seed(202, ParityMode::Off);
        let mut pat = 0;
        let launch_z = 500.0;
        let launch_origin = [0.0, 0.0, launch_z];

        let mut flat_rocket = WeaponFiringProfile::default_hitscan();
        flat_rocket.fire_kind = WeaponFireKind::RocketProjectile;
        flat_rocket.speed_uu_s = 3_600.0;
        flat_rocket.gravity_scale = 0.0;

        let mut falling_rocket = flat_rocket.clone();
        falling_rocket.speed_uu_s = 2_100.0;
        falling_rocket.gravity_scale = 0.8;

        let mut arcing_bullet = WeaponFiringProfile::default_hitscan();
        arcing_bullet.fire_kind = WeaponFireKind::LightBullet;
        arcing_bullet.speed_uu_s = 2_400.0;
        arcing_bullet.acceleration_uu_s2 = [0.0, 0.0, -1_300.0];

        let id_flat = pw
            .spawn_shot(&flat_rocket, launch_origin, Rotator::default(), 1, 0.0, 100.0, None, &mut pat, &mut rng, &empty_col, &[])
            .spawned_ids[0];
        let id_fall = pw
            .spawn_shot(&falling_rocket, launch_origin, Rotator::default(), 1, 0.0, 100.0, None, &mut pat, &mut rng, &empty_col, &[])
            .spawned_ids[0];
        let id_arc = pw
            .spawn_shot(&arcing_bullet, launch_origin, Rotator::default(), 1, 0.0, 100.0, None, &mut pat, &mut rng, &empty_col, &[])
            .spawned_ids[0];
        let tediore_spec = TedioreThrowSpec {
            enabled: true,
            speed: 2_000.0,
            gravity_scale: 0.85,
            splash_radius: 140.0,
            direct_fraction: 0.5,
            splash_fraction: 0.5,
            upward_velocity_bonus: 250.0,
            full_damage: false,
        };
        let id_throw = pw
            .spawn_tediore_throw(
                &tediore_spec,
                launch_origin,
                [1.0, 0.0, 0.0],
                50.0,
                6,
                DamageElement::Explosive,
                None,
                None,
            )
            .expect("tediore throw spawns");

        let mut throw_peak_z = launch_z;
        let sub_dt = 0.005;
        let steps = 100usize; // t = 0.5 s
        for _ in 0..steps {
            pw.step(sub_dt, &empty_col, &[], &mut rng);
            if let Some(th) = pw.active().iter().find(|p| p.id == id_throw) {
                throw_peak_z = throw_peak_z.max(th.pos[2]);
            }
        }
        let t = (steps as f64) * sub_dt;
        let p_flat = pw.active().iter().find(|p| p.id == id_flat).expect("flat rocket alive");
        let p_fall = pw.active().iter().find(|p| p.id == id_fall).expect("falling rocket alive");
        let p_arc = pw.active().iter().find(|p| p.id == id_arc).expect("arcing bullet alive");
        let p_throw = pw.active().iter().find(|p| p.id == id_throw).expect("thrown weapon alive");

        assert!(
            (p_flat.pos[2] - launch_z).abs() < 1e-6,
            "flat rocket must stay level, z={:?}",
            p_flat.pos[2]
        );
        let expected_fall = 0.5 * 800.0 * t * t;
        assert!(
            ((launch_z - p_fall.pos[2]) - expected_fall).abs() < 3.0,
            "PHYS_Falling drop expected ~{expected_fall:?}, got {:?}",
            launch_z - p_fall.pos[2]
        );
        let expected_arc = 0.5 * 1_300.0 * t * t;
        assert!(
            ((launch_z - p_arc.pos[2]) - expected_arc).abs() < 5.0,
            "arcing bullet drop expected ~{expected_arc:?}, got {:?}",
            launch_z - p_arc.pos[2]
        );
        assert!(
            throw_peak_z > launch_z + 20.0 && p_throw.vel[2] < 0.0,
            "Tediore throw must rise with upward_velocity_bonus then fall: peak_z={throw_peak_z:?}, vz={:?}",
            p_throw.vel[2]
        );
    }

    // 3. Rocket explosion with positive splash radius, falloff curve, and distant bystander safety.
    {
        let targets = [
            PawnTarget::cylinder(shooter_pawn, [0.0, 0.0, 60.0], 42.0, 60.0),
            PawnTarget::cylinder(primary_pawn, [1_000.0, 0.0, 60.0], 30.0, 60.0),
            PawnTarget::cylinder(nearby_pawn, [1_000.0, 200.0, 60.0], 30.0, 60.0),
            PawnTarget::cylinder(distant_pawn, [1_000.0, 480.0, 60.0], 30.0, 60.0),
        ];
        let mut rocket_prof = WeaponFiringProfile::default_hitscan();
        rocket_prof.fire_kind = WeaponFireKind::RocketProjectile;
        rocket_prof.speed_uu_s = 4_000.0;
        rocket_prof.element = DamageElement::Explosive;
        rocket_prof.impact_splash = Some(SplashSpec {
            radius: 300.0,
            damage_scale: 1.0,
            full_damage: false,
            falloff: EXPLOSIVE_FALLOFF,
            momentum: 12_000.0,
            element: DamageElement::Explosive,
        });

        let mut pw = ProjectileWorld::new();
        let mut rng = GameRng::from_world_seed(303, ParityMode::Off);
        let mut pat = 0;
        pw.spawn_shot(
            &rocket_prof,
            MUZZLE_ORIGIN,
            Rotator::default(),
            1,
            0.0,
            400.0,
            Some(shooter_pawn),
            &mut pat,
            &mut rng,
            &collision,
            &targets,
        );

        let mut splashes_by_target: BTreeMap<ObjRef, f64> = BTreeMap::new();
        let mut explosion_radii = Vec::new();
        for _ in 0..120 {
            if pw.is_empty() {
                break;
            }
            let rep = pw.step(SIM_DT, &collision, &targets, &mut rng);
            for ex in rep.explosions {
                assert_eq!(ex.kind, ProjectileKind::Rocket);
                assert_eq!(ex.element, DamageElement::Explosive);
                explosion_radii.push(ex.radius);
            }
            for sh in rep.splash_hits {
                assert_eq!(sh.element, DamageElement::Explosive);
                *splashes_by_target.entry(sh.target).or_insert(0.0) += sh.damage;
            }
        }
        assert_eq!(explosion_radii.len(), 1);
        assert!((explosion_radii[0] - 300.0).abs() < 1e-6);
        let primary_dmg = *splashes_by_target.get(&primary_pawn).expect("primary target splashed");
        let nearby_dmg = *splashes_by_target.get(&nearby_pawn).expect("nearby target splashed");
        assert!(
            primary_dmg > nearby_dmg && nearby_dmg > 0.0,
            "rocket splash falloff expected primary ({primary_dmg:?}) > nearby ({nearby_dmg:?}) > 0"
        );
        assert!(
            !splashes_by_target.contains_key(&distant_pawn),
            "distant target outside 300 uu radius must not take splash damage"
        );
        assert!(
            !splashes_by_target.contains_key(&shooter_pawn),
            "shooter pawn must not self-splash"
        );
    }

    // 4. All 5 elemental profiles (Fire, Shock, Corrosive, Slag, Explosive) propagate exact DamageElement
    //    and StatusEffectSpec tags through both direct and splash hit reports.
    let elements = [
        DamageElement::Fire,
        DamageElement::Shock,
        DamageElement::Corrosive,
        DamageElement::Slag,
        DamageElement::Explosive,
    ];
    let elem_targets = [
        PawnTarget::cylinder(shooter_pawn, [0.0, 0.0, 60.0], 42.0, 60.0),
        PawnTarget::cylinder(primary_pawn, [800.0, 0.0, 60.0], 30.0, 60.0),
        PawnTarget::cylinder(nearby_pawn, [800.0, 70.0, 60.0], 30.0, 60.0),
    ];

    for (idx, elem) in elements.iter().copied().enumerate() {
        let status_spec = elem.has_status_effect().then_some(StatusEffectSpec {
            element: elem,
            dps: if elem == DamageElement::Slag { 0.0 } else { 30.0 },
            duration_s: if elem == DamageElement::Slag { 8.0 } else { 5.0 },
            base_chance: 0.40,
        });
        let mut prof = WeaponFiringProfile::default_hitscan();
        prof.fire_kind = WeaponFireKind::LightBullet;
        prof.speed_uu_s = 18_000.0;
        prof.element = elem;
        prof.status = status_spec;
        prof.impact_splash = Some(SplashSpec {
            radius: 150.0,
            damage_scale: 0.75,
            full_damage: true,
            falloff: EXPLOSIVE_FALLOFF,
            momentum: 1_500.0,
            element: elem,
        });

        let mut pw = ProjectileWorld::new();
        let mut rng = GameRng::from_world_seed(500 + idx as u64, ParityMode::Off);
        let mut pat = 0;
        pw.spawn_shot(
            &prof,
            MUZZLE_ORIGIN,
            Rotator::default(),
            1,
            0.0,
            80.0,
            Some(shooter_pawn),
            &mut pat,
            &mut rng,
            &collision,
            &elem_targets,
        );

        let mut saw_direct = false;
        let mut splash_targets: BTreeSet<ObjRef> = BTreeSet::new();
        let mut saw_explosion = false;
        for _ in 0..60 {
            if pw.is_empty() {
                break;
            }
            let rep = pw.step(SIM_DT, &collision, &elem_targets, &mut rng);
            for dh in rep.direct_hits {
                assert_eq!(dh.target, Some(primary_pawn));
                assert_eq!(dh.element, elem, "direct hit DamageElement mismatch for {elem:?}");
                assert_eq!(dh.status, status_spec, "direct hit StatusEffectSpec mismatch for {elem:?}");
                assert!((dh.damage - 80.0).abs() < 1e-6);
                saw_direct = true;
            }
            for sh in rep.splash_hits {
                assert_eq!(sh.element, elem, "splash hit DamageElement mismatch for {elem:?}");
                assert_eq!(sh.status, status_spec, "splash hit StatusEffectSpec mismatch for {elem:?}");
                assert!((sh.damage - 60.0).abs() < 1e-6);
                splash_targets.insert(sh.target);
            }
            for ex in rep.explosions {
                assert_eq!(ex.element, elem, "explosion VFX DamageElement mismatch for {elem:?}");
                saw_explosion = true;
            }
        }
        assert!(saw_direct, "{elem:?} direct hit missing");
        assert!(saw_explosion, "{elem:?} explosion VFX missing");
        assert!(
            splash_targets.contains(&primary_pawn) && splash_targets.contains(&nearby_pawn),
            "{elem:?} splash must reach primary and nearby pawns, hit {splash_targets:?}"
        );
    }
}

#[test]
fn synthetic_manufacturer_quirks_dahl_torgue_maliwan_jakobs_and_peers() {
    let collision = build_synthetic_range_collision();
    let refs = synth_obj_refs(3);
    let (shooter_pawn, primary_pawn, nearby_pawn) = (refs[0], refs[1], refs[2]);

    // 1. Dahl ADS burst behavior vs hipfire mode (AR full-auto hip -> 3-round ADS burst; Pistol semi hip -> 2-round ADS).
    {
        let ar_case = build_synthetic_weapon_case(WeaponFamily::AssaultRifle, Manufacturer::Dahl);
        let mut gun = Gun::new(Ok(ar_case.stats));
        let mut rng = GameRng::from_world_seed(1_111, ParityMode::Off);

        gun.set_aiming_down_sights(false);
        assert_eq!(gun.effective_burst_count(), 0);
        let mut hip_shots = 0usize;
        for step in 1..=45u64 {
            if gun
                .step_combat(&collision, &[], &mut rng, true, MUZZLE_ORIGIN, Rotator::default(), SIM_DT, step)
                .is_some()
            {
                hip_shots += 1;
            }
        }
        assert!(hip_shots >= 5, "Dahl AR hipfire should be full-auto, got {hip_shots}");

        // Release and settle cooldown, then switch to ADS: single tap fires exactly 3 rounds.
        let _ = gun.step_combat(&collision, &[], &mut rng, false, MUZZLE_ORIGIN, Rotator::default(), 0.5, 46);
        gun.set_aiming_down_sights(true);
        assert_eq!(gun.effective_burst_count(), 3);
        let mut ads_burst_shots = 0usize;
        for step in 47..=110u64 {
            let held = step == 47;
            if gun
                .step_combat(&collision, &[], &mut rng, held, MUZZLE_ORIGIN, Rotator::default(), SIM_DT, step)
                .is_some()
            {
                ads_burst_shots += 1;
            }
        }
        assert_eq!(ads_burst_shots, 3, "Dahl AR ADS single tap must fire exact 3-round burst");

        // Dahl Pistol: semi-auto hipfire (1), 2-round burst in ADS.
        let pistol_case = build_synthetic_weapon_case(WeaponFamily::Pistol, Manufacturer::Dahl);
        let mut p_gun = Gun::new(Ok(pistol_case.stats));
        p_gun.set_aiming_down_sights(false);
        assert_eq!(p_gun.effective_burst_count(), 1);
        p_gun.set_aiming_down_sights(true);
        assert_eq!(p_gun.effective_burst_count(), 2);
        let mut p_ads_shots = 0usize;
        for step in 1..=60u64 {
            let held = step == 1;
            if p_gun
                .step_combat(&collision, &[], &mut rng, held, MUZZLE_ORIGIN, Rotator::default(), SIM_DT, step)
                .is_some()
            {
                p_ads_shots += 1;
            }
        }
        assert_eq!(p_ads_shots, 2, "Dahl Pistol ADS single tap must fire exact 2-round burst");
    }

    // 2. Torgue gyrojet negative-AirFriction acceleration + explosive splash on primary and nearby targets.
    {
        let torgue_ar = build_synthetic_weapon_case(WeaponFamily::AssaultRifle, Manufacturer::Torgue);
        let prof = &torgue_ar.stats.firing_profile;
        assert_eq!(prof.element, DamageElement::Explosive);
        assert!(prof.air_friction < 0.0, "Torgue AR gyrojet must have negative AirFriction");
        let splash_spec = prof.impact_splash.expect("Torgue AR must have explosive impact splash");
        assert_eq!(splash_spec.element, DamageElement::Explosive);

        let targets = [
            PawnTarget::cylinder(shooter_pawn, [0.0, 0.0, 60.0], 42.0, 60.0),
            PawnTarget::cylinder(primary_pawn, [1_200.0, 0.0, 60.0], 30.0, 60.0),
            PawnTarget::cylinder(nearby_pawn, [1_200.0, 60.0, 60.0], 25.0, 60.0),
        ];
        let mut pw = ProjectileWorld::new();
        let mut rng = GameRng::from_world_seed(2_222, ParityMode::Off);
        let mut pat = 0;
        pw.spawn_shot(
            prof,
            MUZZLE_ORIGIN,
            Rotator::default(),
            1,
            0.0,
            torgue_ar.stats.damage,
            Some(shooter_pawn),
            &mut pat,
            &mut rng,
            &collision,
            &targets,
        );

        let mut prev_speed = prof.speed_uu_s;
        let mut accelerated_ticks = 0usize;
        let mut saw_direct_explosive = false;
        let mut splashed_pawns: BTreeSet<ObjRef> = BTreeSet::new();
        for _ in 0..120 {
            if pw.is_empty() {
                break;
            }
            let rep = pw.step(SIM_DT, &collision, &targets, &mut rng);
            if let Some(sample) = rep.render_samples.first() {
                let speed = length(sample.vel);
                assert!(speed.is_finite() && speed <= MAX_PROJECTILE_SPEED_UU_S);
                if speed > prev_speed {
                    accelerated_ticks += 1;
                }
                prev_speed = speed;
            }
            for dh in rep.direct_hits {
                assert_eq!(dh.element, DamageElement::Explosive);
                if dh.target == Some(primary_pawn) {
                    saw_direct_explosive = true;
                }
            }
            for sh in rep.splash_hits {
                assert_eq!(sh.element, DamageElement::Explosive);
                assert!(sh.damage > 0.0 && sh.damage.is_finite());
                splashed_pawns.insert(sh.target);
            }
        }
        assert!(accelerated_ticks >= 5, "Torgue gyrojet must visibly accelerate in flight");
        assert!(saw_direct_explosive, "Torgue gyrojet must land explosive direct hit");
        assert!(
            splashed_pawns.contains(&primary_pawn) && splashed_pawns.contains(&nearby_pawn),
            "Torgue explosive splash must hit primary and nearby targets, got {splashed_pawns:?}"
        );
    }

    // 3. Maliwan elemental status propagation into TargetStatusTracker & StatusEffectAccumulator (Fire, Shock, Corrosive, Slag).
    {
        let targets = [
            PawnTarget::cylinder(shooter_pawn, [0.0, 0.0, 60.0], 42.0, 60.0),
            PawnTarget::cylinder(primary_pawn, [600.0, 0.0, 60.0], 30.0, 60.0),
        ];
        let mut tracker = TargetStatusTracker::new();
        let mut accum = StatusEffectAccumulator::new();
        let mut rng = GameRng::from_world_seed(3_333, ParityMode::Off);

        for family in [
            WeaponFamily::Pistol,      // Fire
            WeaponFamily::Smg,         // Shock
            WeaponFamily::SniperRifle, // Corrosive
            WeaponFamily::Launcher,    // Slag
        ] {
            let case = build_synthetic_weapon_case(family, Manufacturer::Maliwan);
            let prof = &case.stats.firing_profile;
            let expected_elem = prof.element;
            assert!(expected_elem.has_status_effect());

            let mut pw = ProjectileWorld::new();
            let mut pat = 0;
            pw.spawn_shot(
                prof,
                MUZZLE_ORIGIN,
                Rotator::default(),
                1,
                0.0,
                case.stats.damage,
                Some(shooter_pawn),
                &mut pat,
                &mut rng,
                &collision,
                &targets,
            );

            let mut propagated_status: Option<StatusEffectSpec> = None;
            for _ in 0..90 {
                if pw.is_empty() {
                    break;
                }
                let rep = pw.step(SIM_DT, &collision, &targets, &mut rng);
                for dh in rep.direct_hits {
                    if dh.target == Some(primary_pawn) && dh.status.is_some() {
                        propagated_status = dh.status;
                    }
                }
                for sh in rep.splash_hits {
                    if sh.target == primary_pawn && sh.status.is_some() {
                        propagated_status = sh.status;
                    }
                }
            }
            let st = propagated_status.unwrap_or_else(|| {
                panic!("Maliwan {} must propagate StatusEffectSpec on hit", family.label())
            });
            assert_eq!(st.element, expected_elem);
            assert!(tracker.apply(primary_pawn, st, Some(1)));
            accum.apply(ElementalType::from_damage_element(st.element), st.dps, Some(st.duration_s));
        }

        // Verify Slag 2x amplification on non-Slag elements and 1x on Slag.
        assert!(tracker.is_slagged(primary_pawn));
        assert!((tracker.slag_damage_multiplier(primary_pawn, DamageElement::Fire) - 2.0).abs() < 1e-6);
        assert!((tracker.slag_damage_multiplier(primary_pawn, DamageElement::Slag) - 1.0).abs() < 1e-6);

        // Step 1.0 s (~3 ticks at BL2's live-confirmed 0.33 s DOT_PERIOD): Fire, Shock, Corrosive tick; Slag does not.
        let mut dot_by_elem: BTreeMap<DamageElement, f64> = BTreeMap::new();
        for _ in 0..60 {
            for tick in tracker.step(SIM_DT) {
                assert_eq!(tick.target, primary_pawn);
                assert!(tick.damage > 0.0 && tick.damage.is_finite());
                *dot_by_elem.entry(tick.element).or_insert(0.0) += tick.damage;
            }
        }
        assert!(dot_by_elem.get(&DamageElement::Fire).copied().unwrap_or(0.0) > 0.0);
        assert!(dot_by_elem.get(&DamageElement::Shock).copied().unwrap_or(0.0) > 0.0);
        assert!(dot_by_elem.get(&DamageElement::Corrosive).copied().unwrap_or(0.0) > 0.0);
        assert!(!dot_by_elem.contains_key(&DamageElement::Slag));

        // Verify elemental surface effectiveness + Slag via Gun::compute_shot_damage_against.
        let fire_gun = Gun::new(Ok(build_synthetic_weapon_case(WeaponFamily::Pistol, Manufacturer::Maliwan).stats));
        let dmg_flesh = fire_gun
            .compute_shot_damage_against(DefenseSurface::Flesh, false, false, 2.0)
            .expect("fire damage vs flesh");
        let dmg_flesh_slagged = fire_gun
            .compute_shot_damage_against(DefenseSurface::Flesh, true, false, 2.0)
            .expect("slagged fire damage vs flesh");
        assert!((dmg_flesh_slagged - dmg_flesh * 2.0).abs() < 1e-6);
        let base_fire = fire_gun.effective_damage().expect("base damage");
        assert!((dmg_flesh - base_fire * 1.5).abs() < 1e-6);
        // Step accumulator over 2 * DOT_PERIOD and confirm amplified surface ticks fire cleanly.
        let accum_ticks = accum.step(DOT_PERIOD * 2.1, DefenseSurface::Flesh);
        assert!(accum_ticks.iter().any(|t| t.slagged_amplified && t.surface_damage > t.raw_damage));
    }

    // 4. Jakobs semi-auto trigger discipline across all 4 Jakobs families (Pistol, AR, Shotgun, Sniper).
    {
        let mut rng = GameRng::from_world_seed(4_444, ParityMode::Off);
        for family in [
            WeaponFamily::Pistol,
            WeaponFamily::AssaultRifle,
            WeaponFamily::Shotgun,
            WeaponFamily::SniperRifle,
        ] {
            let mut case = build_synthetic_weapon_case(family, Manufacturer::Jakobs);
            // Even if automatic_burst_count is 0, jakobs_semi_auto quirk enforces semi-auto (1).
            case.stats.automatic_burst_count = 0;
            let mut gun = Gun::new(Ok(case.stats));
            assert_eq!(gun.effective_burst_count(), 1);

            // Holding trigger continuously for 90 ticks (1.5 s) fires strictly 1 shot.
            let mut held_shots = 0usize;
            for step in 1..=90u64 {
                if gun
                    .step_combat(&collision, &[], &mut rng, true, MUZZLE_ORIGIN, Rotator::default(), SIM_DT, step)
                    .is_some()
                {
                    held_shots += 1;
                }
            }
            assert_eq!(
                held_shots, 1,
                "Jakobs {} must fire strictly 1 shot while trigger held continuously",
                family.label()
            );

            // 3 distinct release-and-tap cycles fire strictly 3 additional shots.
            let mut tapped_shots = 0usize;
            let mut step = 90u64;
            for _ in 0..3 {
                // Release long enough for cooldown to finish.
                for _ in 0..50 {
                    step += 1;
                    let _ = gun.step_combat(&collision, &[], &mut rng, false, MUZZLE_ORIGIN, Rotator::default(), SIM_DT, step);
                }
                step += 1;
                if gun
                    .step_combat(&collision, &[], &mut rng, true, MUZZLE_ORIGIN, Rotator::default(), SIM_DT, step)
                    .is_some()
                {
                    tapped_shots += 1;
                }
            }
            assert_eq!(
                tapped_shots, 3,
                "Jakobs {} must fire 1 shot per distinct trigger pull",
                family.label()
            );
        }
    }

    // 5. Hyperion reverse recoil narrows spread on sustained fire and recovers on release.
    {
        let mut case = build_synthetic_weapon_case(WeaponFamily::Smg, Manufacturer::Hyperion);
        case.stats.spread_degrees = 8.0;
        let mut gun = Gun::new(Ok(case.stats));
        let mut rng = GameRng::from_world_seed(5_555, ParityMode::Off);
        let initial = gun.effective_spread_degrees();
        for step in 1..=90u64 {
            let _ = gun.step_combat(&collision, &[], &mut rng, true, MUZZLE_ORIGIN, Rotator::default(), SIM_DT, step);
        }
        let sustained = gun.effective_spread_degrees();
        assert!(
            sustained < initial * 0.35,
            "Hyperion reverse recoil must tighten spread sharply: initial={initial:?}, sustained={sustained:?}"
        );
        for step in 91..=240u64 {
            let _ = gun.step_combat(&collision, &[], &mut rng, false, MUZZLE_ORIGIN, Rotator::default(), SIM_DT, step);
        }
        assert!((gun.effective_spread_degrees() - initial).abs() < 1e-6);
    }

    // 6. Vladof spin-up accelerates fire rate on sustained fire.
    {
        let case = build_synthetic_weapon_case(WeaponFamily::AssaultRifle, Manufacturer::Vladof);
        let mut gun = Gun::new(Ok(case.stats));
        let mut rng = GameRng::from_world_seed(6_666, ParityMode::Off);
        let mut shot_steps = Vec::new();
        for step in 1..=120u64 {
            if gun
                .step_combat(&collision, &[], &mut rng, true, MUZZLE_ORIGIN, Rotator::default(), SIM_DT, step)
                .is_some()
            {
                shot_steps.push(step);
            }
        }
        assert!(shot_steps.len() >= 10, "Vladof spin-up AR must fire >= 10 rounds in 2 s");
        assert!((gun.spin_percent() - 1.0).abs() < 1e-6);
        let early_gap = shot_steps[1] - shot_steps[0];
        let late_gap = shot_steps[shot_steps.len() - 1] - shot_steps[shot_steps.len() - 2];
        assert!(
            early_gap > late_gap,
            "Vladof spin-up must shorten fire interval: early_gap={early_gap}, late_gap={late_gap}"
        );
    }
}

// ===============================================================================================================
// 2. Real-Install 6-Family Full Runtime Sweep (`#[ignore]`)
// ===============================================================================================================

fn discover_bl2_cooked_dir() -> PathBuf {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for env_key in ["BL2_GAME_DIR", "OW_GAME_DIR"] {
        if let Ok(env_dir) = std::env::var(env_key)
            && !env_dir.trim().is_empty()
        {
            candidates.push(PathBuf::from(env_dir));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let h = PathBuf::from(home);
        candidates.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        candidates.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
    }
    candidates.push(PathBuf::from(
        "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"D:\SteamLibrary\steamapps\common\Borderlands 2",
    ));

    for root in &candidates {
        if let Ok(install) = ow_host::find_install(root) {
            return install.cooked;
        }
        if root.is_dir()
            && ow_core::install::resolve_or_join(root, "Startup.upk").is_ok_and(|p| p.is_file())
        {
            return root.clone();
        }
    }

    panic!(
        "Borderlands 2 installation not found. Set BL2_GAME_DIR or OW_GAME_DIR to the Borderlands 2 install root \
         (or CookedPCConsole directory) before running `--ignored` real-install tests. Checked: {candidates:?}"
    );
}

fn load_cooked_package(cooked: &Path, filename: &str) -> Package {
    let path = ow_core::install::resolve_or_join(cooked, filename)
        .unwrap_or_else(|e| panic!("failed to resolve {filename} under {}: {e}", cooked.display()));
    assert!(
        path.is_file(),
        "expected {filename} at {} in installed Borderlands 2 directory",
        path.display()
    );
    let arc = Package::load(&path)
        .unwrap_or_else(|e| panic!("failed to load {}: {e}", path.display()));
    std::sync::Arc::try_unwrap(arc).unwrap_or_else(|a| (*a).clone())
}

fn export_class_name(pkg: &Package, idx: i32) -> String {
    let Ok(obj) = pkg.object(idx) else {
        return String::new();
    };
    if obj.class == 0 {
        return String::new();
    }
    pkg.object(obj.class).map(|c| c.name.clone()).unwrap_or_default()
}

fn exports_of_class(pkg: &Package, class_short_name: &str) -> Vec<(i32, String)> {
    let mut out = Vec::new();
    for idx in 1..=pkg.exports.len() {
        let Ok(export_i32) = i32::try_from(idx) else {
            break;
        };
        if export_class_name(pkg, export_i32).eq_ignore_ascii_case(class_short_name)
            && let Ok(path) = pkg.path_of(export_i32)
        {
            out.push((export_i32, path));
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

fn find_prop<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
}

fn prop_f64(entries: &[PropEntry], name: &str) -> Option<f64> {
    match find_prop(entries, name)? {
        PropValue::Float(v) if v.is_finite() => Some(f64::from(*v)),
        PropValue::Int(i) => Some(f64::from(*i)),
        _ => None,
    }
}

fn family_from_wt_path(path: &str) -> WeaponFamily {
    let lower = path.to_ascii_lowercase();
    if lower.contains("pistol") {
        WeaponFamily::Pistol
    } else if lower.contains("smg") {
        WeaponFamily::Smg
    } else if lower.contains("shotgun") {
        WeaponFamily::Shotgun
    } else if lower.contains("assaultrifle") || lower.contains("assault") {
        WeaponFamily::AssaultRifle
    } else if lower.contains("sniper") {
        WeaponFamily::SniperRifle
    } else if lower.contains("launcher") {
        WeaponFamily::Launcher
    } else {
        panic!("unrecognized weapon family in path: {path}");
    }
}

fn family_from_sight_path(path: &str) -> WeaponFamily {
    let short = path.rsplit('.').next().unwrap_or(path).to_ascii_lowercase();
    if short.starts_with("pistol_") {
        WeaponFamily::Pistol
    } else if short.starts_with("smg_") {
        WeaponFamily::Smg
    } else if short.starts_with("sg_") {
        WeaponFamily::Shotgun
    } else if short.starts_with("ar_") {
        WeaponFamily::AssaultRifle
    } else if short.starts_with("sniper_") {
        WeaponFamily::SniperRifle
    } else if short.starts_with("rl_") {
        WeaponFamily::Launcher
    } else {
        panic!("unrecognized weapon family in sight path: {path}");
    }
}

fn manufacturer_from_wt_path(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.contains("bandit") {
        "Bandit"
    } else if lower.contains("dahl") {
        "Dahl"
    } else if lower.contains("hyperion") {
        "Hyperion"
    } else if lower.contains("jakobs") {
        "Jakobs"
    } else if lower.contains("maliwan") {
        "Maliwan"
    } else if lower.contains("tediore") {
        "Tediore"
    } else if lower.contains("torgue") {
        "Torgue"
    } else if lower.contains("vladof") {
        "Vladof"
    } else {
        panic!("unrecognized manufacturer in path: {path}");
    }
}

#[test]
#[ignore = "requires local Borderlands 2 installation (Startup.upk)"]
fn real_install_all_six_families_fire_ads_and_hit_targets() {
    let cooked = discover_bl2_cooked_dir();
    let startup = load_cooked_package(&cooked, "Startup.upk");

    let mut typer = SchemaTyper::new_empty();
    let _ = typer.add_text("AttributeSlotUpgrades=StructProperty:AttributeSlotUpgradeData\n");

    let wts = exports_of_class(&startup, "WeaponTypeDefinition");
    assert_eq!(
        wts.len(),
        33,
        "expected exactly 33 WeaponTypeDefinition exports in Startup.upk, found {}",
        wts.len()
    );

    // Collect compatible sights per family directly from installed Startup.upk.
    let mut sights_by_family: BTreeMap<WeaponFamily, Vec<String>> = BTreeMap::new();
    for (_, path) in exports_of_class(&startup, "WeaponPartDefinition") {
        if path.to_ascii_lowercase().contains("sight") {
            let fam = family_from_sight_path(&path);
            let short = path.rsplit('.').next().unwrap_or(&path).to_string();
            sights_by_family.entry(fam).or_default().push(short);
        }
    }

    let collision = build_synthetic_range_collision();
    let refs = synth_obj_refs(2);
    let (shooter_pawn, target_pawn) = (refs[0], refs[1]);
    let shooter_target = PawnTarget::cylinder(shooter_pawn, [0.0, 0.0, 60.0], 42.0, 60.0);

    let mut families_verified: BTreeMap<WeaponFamily, usize> = BTreeMap::new();

    for (wt_seq, (idx, wt_path)) in wts.iter().enumerate() {
        let mut rng = GameRng::from_world_seed(0x5745_3130 + ((wt_seq as u64) + 1) * 97, ParityMode::Off);
        let family = family_from_wt_path(wt_path);
        let mfr = manufacturer_from_wt_path(wt_path);

        // Extract cooked firing profile directly from installed Startup.upk.
        let mut query = WeaponPackageQuery::new(wt_path);
        query.manufacturer = Some(mfr);
        query.card_damage = 100.0;
        if mfr == "Maliwan" {
            query.element_hint = Some(DamageElement::Shock);
            query.status_dps = 25.0;
            query.status_duration_s = 2.0;
            query.status_chance = 0.20;
        }
        let prof = extract_firing_profile_from_package_objects(&startup, Some(&startup), &query);

        // 1. Verify cooked projectile kind & positive speed.
        assert_ne!(
            prof.fire_kind,
            WeaponFireKind::InstantHit,
            "{wt_path} must not resolve to InstantHit"
        );
        assert!(
            prof.speed_uu_s.is_finite() && prof.speed_uu_s >= 600.0,
            "{wt_path} expected finite cooked speed >= 600 uu/s, got {:?}",
            prof.speed_uu_s
        );
        if family == WeaponFamily::Launcher {
            assert_eq!(prof.fire_kind, WeaponFireKind::RocketProjectile, "{wt_path} must be RocketProjectile");
        } else {
            assert_eq!(prof.fire_kind, WeaponFireKind::LightBullet, "{wt_path} must be LightBullet");
        }

        // 2. Verify cooked ZoomedEndFOV, ADS zoom narrowing, sensitivity scaling, and spread tightening.
        let entries = props::read_tagged(&startup, *idx, 4, &typer)
            .expect("decode WeaponTypeDefinition")
            .entries;
        let cooked_zoom_fov = prop_f64(&entries, "ZoomedEndFOV").expect("cooked ZoomedEndFOV present") as f32;
        let family_sights = sights_by_family.get(&family).expect("family sights present in Startup.upk");
        let chosen_sight = family_sights
            .iter()
            .find(|s| s.to_ascii_lowercase().contains(&mfr.to_ascii_lowercase()))
            .or_else(|| family_sights.first())
            .expect("at least one sight for family");

        let zoom_fov = zoom_fov_for_sight_and_manufacturer(family, Some(mfr), Some(chosen_sight.as_str()));
        assert!(
            zoom_fov <= cooked_zoom_fov + 1e-3,
            "{wt_path} + {chosen_sight} zoomed FOV ({zoom_fov:?}) must not exceed base cooked ZoomedEndFOV ({cooked_zoom_fov:?})"
        );
        let mut ads = AdsState::new(family);
        ads.set_zoom_fov_deg(zoom_fov);
        ads.set_aiming(true);
        ads.step(0.25);

        let ads_fov = ads.effective_fov_deg(HIP_FOV_DEG);
        assert!(
            ads_fov < HIP_FOV_DEG && ads_fov > 5.0,
            "{wt_path} + {chosen_sight} must narrow FOV below {HIP_FOV_DEG:?}, got {ads_fov:?}"
        );
        let ads_sens = ads.fov_sensitivity_scale(f64::from(HIP_FOV_DEG));
        assert!(
            ads_sens < 1.0 && ads_sens >= 0.05,
            "{wt_path} + {chosen_sight} ADS sensitivity out of bounds: {ads_sens:?}"
        );

        let hip_spread = match family {
            WeaponFamily::Shotgun => 4.2,
            WeaponFamily::SniperRifle => 0.8,
            _ => 2.2,
        };
        let ads_spread = hip_spread
            * host_effective_ads_spread_multiplier(&ads, Some(chosen_sight.as_str()), prof.zoom_spread_scale);
        assert!(
            ads_spread < hip_spread && ads_spread > 0.0,
            "{wt_path} + {chosen_sight} ADS spread ({ads_spread:?}) must tighten vs hipfire ({hip_spread:?})"
        );

        // 3. Verify real cooked manufacturer quirks & fire through ProjectileWorld at 400 / 1200 / 2500 uu,
        //    plus verify Gun ammo consumption & reload completion with each real cooked profile.
        match mfr {
            "Dahl" => assert!(
                prof.quirks.dahl_ads_burst_count >= 2,
                "{wt_path} expected cooked Dahl ADS burst >= 2, got {}",
                prof.quirks.dahl_ads_burst_count
            ),
            "Jakobs" => assert!(prof.quirks.jakobs_semi_auto, "{wt_path} expected cooked jakobs_semi_auto"),
            "Tediore" => assert!(
                prof.quirks.tediore_reload_throw.enabled,
                "{wt_path} expected cooked Tediore reload throw"
            ),
            "Torgue" => assert!(
                prof.impact_splash.is_some(),
                "{wt_path} expected cooked Torgue explosive splash"
            ),
            _ => {}
        }

        let pellets = if family == WeaponFamily::Shotgun { 8usize } else { 1usize };
        let card_dmg = if family == WeaponFamily::Launcher { 350.0 } else { 55.0 };
        let mut real_stats = WeaponStats::new(card_dmg, 0.25, Some(pellets as f64), Some(100_000.0));
        real_stats.clip_size = Some(6);
        real_stats.initial_clip = Some(6);
        real_stats.initial_total_ammo = Some(60);
        real_stats.reload_time = Some(1.5);
        real_stats.spread_degrees = hip_spread;
        real_stats.firing_profile = prof.clone();
        let mut gun = Gun::new(Ok(real_stats));
        let mut step_n = 0u64;

        for &range_uu in &ARENA_RANGES_UU {
            let target = PawnTarget::cylinder(target_pawn, [range_uu, 0.0, 60.0], 36.0, 64.0);
            let targets = [shooter_target.clone(), target];
            if step_n > 0 {
                for _ in 0..30 {
                    step_n += 1;
                    let _ = gun.step_combat(
                        &collision,
                        &targets,
                        &mut rng,
                        false,
                        MUZZLE_ORIGIN,
                        Rotator::default(),
                        SIM_DT,
                        step_n,
                    );
                }
            }
            step_n += 1;
            let shot = gun
                .step_combat(
                    &collision,
                    &targets,
                    &mut rng,
                    true,
                    MUZZLE_ORIGIN,
                    Rotator::default(),
                    SIM_DT,
                    step_n,
                )
                .unwrap_or_else(|| panic!("real-install {wt_path} Gun::step_combat failed at {range_uu:?} uu"));
            assert_eq!(shot.ammo_spent, 1);

            // Weapons with cooked multi-angle FiringPatternLines (e.g. Torgue Shotgun gyrojet line fan)
            // distribute pellets across a wide angular line; at 2,500 uu allow a short 4-shot aimed volley
            // while still requiring single-shot hits at 400/1200 uu and for every non-pattern weapon.
            let volley_shots = if !prof.pattern.lines.is_empty() && range_uu >= 2_000.0 {
                4usize
            } else {
                1usize
            };
            let mut volley_damage = 0.0_f64;
            let mut volley_min_dist = f64::INFINITY;
            let mut last_ticks = 0usize;
            for _ in 0..volley_shots {
                let outcome = fire_and_simulate_to_impact(
                    &prof,
                    pellets,
                    ads_spread,
                    card_dmg,
                    shooter_pawn,
                    target_pawn,
                    &collision,
                    &targets,
                    &mut rng,
                );
                volley_min_dist = volley_min_dist.min(outcome.min_hit_distance_uu);
                volley_damage += outcome.total_target_damage;
                last_ticks = outcome.ticks_to_resolve;
                if volley_damage > 0.0 {
                    break;
                }
            }
            assert!(
                volley_min_dist.is_finite() && volley_min_dist > NEAR_MUZZLE_STUB_LIMIT_UU,
                "real-install {wt_path} near-muzzle stub hit at {range_uu:?} uu: min_dist={volley_min_dist:?}"
            );
            assert!(
                volley_damage.is_finite() && volley_damage > 0.0,
                "real-install {wt_path} dealt zero damage at {range_uu:?} uu (speed={:?}, air_fric={:?}, life={:?}, pat_lines={}, accel={:?}, ads_spread={ads_spread:?}, ticks={last_ticks})",
                prof.speed_uu_s,
                prof.air_friction,
                prof.max_lifetime_s,
                prof.pattern.lines.len(),
                prof.acceleration_uu_s2
            );
        }

        assert_eq!(gun.ammo().expect("ammo present").in_clip, 3);
        assert!(gun.begin_reload());
        for _ in 0..120 {
            step_n += 1;
            let _ = gun.step_combat(
                &collision,
                &[],
                &mut rng,
                false,
                MUZZLE_ORIGIN,
                Rotator::default(),
                SIM_DT,
                step_n,
            );
            if !gun.is_reloading() {
                break;
            }
        }
        assert!(!gun.is_reloading());
        assert_eq!(gun.ammo().expect("ammo present").in_clip, 6);

        *families_verified.entry(family).or_insert(0) += 1;
    }

    assert_eq!(
        families_verified.len(),
        6,
        "expected all 6 weapon families verified from Startup.upk, got {families_verified:?}"
    );
    let total_types: usize = families_verified.values().sum();
    assert_eq!(total_types, 33, "expected all 33 cooked WeaponTypeDefinitions verified");
    println!(
        "real_install_all_six_families_fire_ads_and_hit_targets: verified {total_types} WeaponTypeDefinitions across 6 families: {families_verified:?}"
    );
}
