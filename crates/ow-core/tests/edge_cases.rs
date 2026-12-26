//! Edge-case tests for `ow-core` identifiers, math conversions, RNGs, parity mode, and SimClock.
//!
//! Synthetic fixtures only. AI-assisted (Antigravity / swarm worker w27-ow-ai-attr-bal).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use ow_core::num::{RoundingMode, round_half_away_f32, round_mode, trunc_i32, trunc_i32_f64};
use ow_core::rand::{CrtRand, ScriptRng, VmLcg};
use ow_core::sim::SimClock;
use ow_core::{IdentError, ObjectPath, PackageName, ParityMode, mode_from_value};

fn hash_of<T: Hash>(v: &T) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

#[test]
fn object_path_and_package_name_validation_and_folding() {
    assert_eq!(ObjectPath::parse(""), Err(IdentError::Empty));
    assert_eq!(ObjectPath::parse(".A"), Err(IdentError::EmptyComponent { at: 0 }));
    assert_eq!(ObjectPath::parse("A."), Err(IdentError::EmptyComponent { at: 2 }));
    assert_eq!(ObjectPath::parse("A..B"), Err(IdentError::EmptyComponent { at: 2 }));
    assert_eq!(ObjectPath::parse("A::B"), Err(IdentError::EmptyComponent { at: 2 }));
    assert!(matches!(
        ObjectPath::parse("A\x01B"),
        Err(IdentError::ControlCharacter { at: 1 })
    ));

    let p1 = ObjectPath::parse("Pkg.Group:SubObj").unwrap();
    let p2 = ObjectPath::parse("pkg.group.subobj").unwrap();
    assert_eq!(p1, p2);
    assert_eq!(hash_of(&p1), hash_of(&p2));
    assert_eq!(p1.package(), "Pkg");
    assert_eq!(p1.name(), "SubObj");

    assert_eq!(PackageName::parse(""), Err(IdentError::Empty));
    assert!(matches!(PackageName::parse("a/b"), Err(IdentError::Separator { at: 1 })));
    assert!(matches!(PackageName::parse("a\\b"), Err(IdentError::Separator { at: 1 })));
    assert!(matches!(PackageName::parse("a.b"), Err(IdentError::Separator { at: 1 })));
    assert!(matches!(PackageName::parse("a:b"), Err(IdentError::Separator { at: 1 })));
}

#[test]
fn numeric_truncation_and_rounding_edge_cases() {
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e20, -1e20] {
        assert_eq!(trunc_i32(bad), i32::MIN);
    }
    assert_eq!(trunc_i32(3.9), 3);
    assert_eq!(trunc_i32(-3.9), -3);
    assert_eq!(trunc_i32_f64(f64::NAN), i32::MIN);
    assert_eq!(trunc_i32_f64(f64::INFINITY), i32::MIN);
    assert_eq!(trunc_i32_f64(f64::NEG_INFINITY), i32::MIN);

    assert_eq!(round_mode(-2.5, RoundingMode::HalfUp), -2.0);
    assert_eq!(round_half_away_f32(-2.5), -3.0);
    assert_eq!(round_mode(2.1, RoundingMode::Ceiling), 3.0);
    assert_eq!(round_mode(2.9, RoundingMode::Floor), 2.0);
}

#[test]
fn rng_non_positive_limits_and_bounds() {
    let mut crt = CrtRand::new(42);
    let before = crt.state;
    assert_eq!(crt.rand_limit(0), 0);
    assert_eq!(crt.rand_limit(-7), 0);
    assert_eq!(crt.state, before);
    assert_eq!(crt.rand_limit(1), 0);
    let v = crt.rand_limit(10);
    assert!((0..10).contains(&v));

    let mut lcg = VmLcg::new(123);
    assert_eq!(lcg.rand_limit(0), 0);
    assert_ne!(lcg.state, 123); // steps even on non-positive limit
    assert_eq!(lcg.rand_limit(1), 0);
}

#[test]
fn parity_mode_and_sim_clock_edges() {
    assert_eq!(mode_from_value(None), Ok(ParityMode::Off));
    assert_eq!(mode_from_value(Some("")), Ok(ParityMode::Off));
    assert_eq!(mode_from_value(Some("reference")), Ok(ParityMode::Reference));
    assert!(mode_from_value(Some("invalid")).is_err());

    let mut clock = SimClock::new_empty();
    let s0 = clock.advance(0.0);
    assert_eq!(s0.dt, 0.0);
    assert_eq!(s0.tick, 1);
    clock.set_time_dilation(0.0).unwrap();
    let s1 = clock.advance(0.25);
    assert_eq!(s1.dt, 0.0);
    assert_eq!(s1.real_dt, 0.25);
    assert_eq!(clock.time_seconds(), 0.0);
}
